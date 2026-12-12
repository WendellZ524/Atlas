use std::cmp::Ordering;
use std::ffi::{OsStr, OsString, c_void};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
};

use super::invalid;

const REPARSE: u32 = 0x400;
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const BACKUP_SEMANTICS: u32 = 0x0200_0000;

type Callback = unsafe extern "system" fn(
    i64,
    i64,
    i64,
    i64,
    u32,
    u32,
    *mut c_void,
    *mut c_void,
    *mut c_void,
) -> u32;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn CompareStringOrdinal(
        a: *const u16,
        na: i32,
        b: *const u16,
        nb: i32,
        ignore_case: i32,
    ) -> i32;
    fn CopyFileExW(
        from: *const u16,
        to: *const u16,
        callback: Callback,
        context: *mut c_void,
        cancel: *mut i32,
        flags: u32,
    ) -> i32;
    fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
}

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

#[derive(Clone)]
pub(super) struct Key(Vec<u16>);
impl Key {
    pub fn new(value: &OsStr) -> Self {
        Self(value.encode_wide().collect())
    }
}
impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering {
        // CompareStringOrdinal uses Windows' invariant uppercase mapping and preserves unpaired surrogates.
        let r = unsafe {
            CompareStringOrdinal(
                self.0.as_ptr(),
                self.0.len() as i32,
                other.0.as_ptr(),
                other.0.len() as i32,
                1,
            )
        };
        match r {
            1 => Ordering::Less,
            2 => Ordering::Equal,
            3 => Ordering::Greater,
            _ => self.0.cmp(&other.0),
        }
    }
}
impl PartialOrd for Key {
    fn partial_cmp(&self, b: &Self) -> Option<Ordering> {
        Some(self.cmp(b))
    }
}
impl PartialEq for Key {
    fn eq(&self, b: &Self) -> bool {
        self.cmp(b).is_eq()
    }
}
impl Eq for Key {}

pub(super) fn check_path(p: &Path) -> io::Result<()> {
    let mut parts = p.components();
    if !p.is_absolute()
        || !matches!(parts.next(), Some(Component::Prefix(c)) if matches!(c.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_) | Prefix::UNC(_,_) | Prefix::VerbatimUNC(_,_)))
    {
        return Err(invalid("请输入磁盘或网络共享上的完整路径"));
    }
    for part in parts {
        match part {
            Component::ParentDir => return Err(invalid("路径包含上级目录，请使用完整路径")),
            Component::Normal(name)
                if name
                    .encode_wide()
                    .any(|c| c < 32 || [34, 42, 47, 58, 60, 62, 63, 92, 124].contains(&c)) =>
            {
                return Err(invalid("文件路径包含通配符、附加数据流或无效字符"));
            }
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn linked(meta: &fs::Metadata) -> bool {
    meta.file_attributes() & REPARSE != 0
}

pub(super) fn entry_handle(p: &Path, share: u32) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(0)
        .share_mode(share)
        .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
        .open(p)
}

fn info(f: &File) -> io::Result<BY_HANDLE_FILE_INFORMATION> {
    let mut detail = std::mem::MaybeUninit::uninit();
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), detail.as_mut_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { detail.assume_init() })
}

pub(super) fn same(a: &File, b: &File) -> io::Result<bool> {
    let (a, b) = (info(a)?, info(b)?);
    let id = |i: &BY_HANDLE_FILE_INFORMATION| {
        (i.dwVolumeSerialNumber, i.nFileIndexHigh, i.nFileIndexLow)
    };
    Ok((a.nFileIndexHigh != 0 || a.nFileIndexLow != 0) && id(&a) == id(&b))
}
pub(super) fn multiple_links(f: &File) -> io::Result<bool> {
    Ok(info(f)?.nNumberOfLinks > 1)
}

pub(super) fn lock_source(p: &Path) -> io::Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(OPEN_REPARSE_POINT)
        .open(p)?;
    let meta = f.metadata()?;
    if linked(&meta) || !meta.is_file() {
        return Err(invalid("来源已变为链接或非普通文件"));
    }
    Ok(f)
}

#[derive(Default)]
pub(super) struct Anchor(Vec<(PathBuf, File)>);
impl Anchor {
    #[cfg(feature = "sibling-copy-lab")]
    pub fn local_ntfs(&self) -> bool {
        self.0
            .last()
            .is_some_and(|(_, handle)| crate::storage::local_ntfs(handle))
    }

    #[cfg(feature = "sibling-copy-lab")]
    pub fn volume_guid(&self) -> Option<String> {
        use windows_sys::Win32::Storage::FileSystem::{
            GetFinalPathNameByHandleW, VOLUME_NAME_GUID,
        };
        let (_, root) = self.0.first()?;
        let mut name = [0u16; 64];
        let n = unsafe {
            GetFinalPathNameByHandleW(
                root.as_raw_handle(),
                name.as_mut_ptr(),
                name.len() as u32,
                VOLUME_NAME_GUID,
            )
        } as usize;
        if n == 0 || n >= name.len() {
            return None;
        }
        Some(String::from_utf16(&name[..n]).ok()?.to_ascii_lowercase())
    }

    pub fn hold(&mut self, dir: &Path) -> io::Result<()> {
        if self.0.last().is_some_and(|(p, _)| p == dir) {
            return Ok(());
        }
        let mut parts: Vec<_> = dir.ancestors().collect();
        parts.reverse();
        let keep = self
            .0
            .iter()
            .zip(&parts)
            .take_while(|((p, _), next)| p == *next)
            .count();
        self.0.truncate(keep);
        for &p in &parts[keep..] {
            let handle = entry_handle(p, 3)?;
            let meta = handle.metadata()?;
            if !meta.is_dir() || linked(&meta) {
                return Err(invalid(format!("路径包含重解析点或非目录 {}", p.display())));
            }
            self.0.push((p.to_owned(), handle));
        }
        Ok(())
    }
}

pub(super) fn local_fixed(p: &Path) -> bool {
    let Some(root) = p.ancestors().last() else {
        return false;
    };
    unsafe { GetDriveTypeW(wide(root).as_ptr()) == 3 }
}

pub(super) fn robocopy_path() -> io::Result<PathBuf> {
    let mut buf = vec![0u16; 32768];
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(io::Error::last_os_error());
    }
    Ok(PathBuf::from(OsString::from_wide(&buf[..n])).join("robocopy.exe"))
}

struct Context<'a> {
    callback: &'a mut dyn FnMut(u64) -> bool,
}
unsafe extern "system" fn copy_progress(
    _: i64,
    done: i64,
    _: i64,
    _: i64,
    _: u32,
    _: u32,
    _: *mut c_void,
    _: *mut c_void,
    data: *mut c_void,
) -> u32 {
    // CopyFileEx calls synchronously, on this thread, before it returns.
    let state = unsafe { &mut *data.cast::<Context<'_>>() };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        (state.callback)(done.max(0) as u64)
    })) {
        Ok(true) => 0,
        _ => 1, // PROGRESS_CANCEL
    }
}
pub(super) fn copy(
    from: &Path,
    to: &Path,
    mut callback: impl FnMut(u64) -> bool,
) -> io::Result<()> {
    let mut context = Context {
        callback: &mut callback,
    };
    let ok = unsafe {
        CopyFileExW(
            wide(from).as_ptr(),
            wide(to).as_ptr(),
            copy_progress,
            (&mut context as *mut Context<'_>).cast(),
            ptr::null_mut(),
            1, /* FAIL_IF_EXISTS */
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn publish(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
    if unsafe { MoveFileExW(wide(from).as_ptr(), wide(to).as_ptr(), u32::from(replace)) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

// Reserve the staging name atomically as a directory. Even when CopyFileEx fails before creating
// output we only clean up our own directory. The final move stays on the destination volume.
pub(super) struct Stage<'a> {
    job: &'a super::Job<'a>,
    path: PathBuf,
    pub data: PathBuf,
    handle: Option<File>,
}
impl<'a> Stage<'a> {
    pub fn new(parent: &Path, job: &'a super::Job<'a>) -> io::Result<Self> {
        use std::hash::{BuildHasher, RandomState};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let random = RandomState::new();
        loop {
            let id = random.hash_one(NEXT.fetch_add(1, AtomicOrdering::Relaxed));
            let path = parent.join(format!(".atlas-{id:016x}.partial"));
            match fs::create_dir(&path) {
                Ok(()) => {
                    let mut stage = Self {
                        job,
                        data: path.join("data"),
                        path,
                        handle: None,
                    };
                    let h = entry_handle(&stage.path, 1)?;
                    if linked(&h.metadata()?) {
                        return Err(invalid("暂存目录已变为链接"));
                    }
                    stage.handle = Some(h);
                    return Ok(stage);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }
}
impl Drop for Stage<'_> {
    fn drop(&mut self) {
        if self.handle.is_some() {
            if let Ok(meta) = fs::symlink_metadata(&self.data) {
                let mut permissions = meta.permissions();
                if permissions.readonly() && !linked(&meta) {
                    permissions.set_readonly(false);
                    let _ = fs::set_permissions(&self.data, permissions);
                }
                let _ = fs::remove_file(&self.data);
            }
        }
        self.handle.take();
        if let Err(error) = fs::remove_dir(&self.path) {
            if error.kind() != io::ErrorKind::NotFound && !std::thread::panicking() {
                self.job.note(
                    &self.path,
                    format!("暂存目录清理失败：{error}"),
                    true,
                    false,
                );
            }
        }
    }
}
