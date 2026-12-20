//! Single-file Ctrl+C / Ctrl+V for the opt-in terminal lab.
use atlas_rust::transfer::{self, Engine, Existing, TransferOptions};
use std::{
    cell::RefCell,
    fs::File,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    sync::atomic::AtomicBool,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetDriveTypeW, GetFileInformationByHandle,
};
use windows_sys::Win32::System::DataExchange::{
    GetClipboardOwner, GetClipboardSequenceNumber, IsClipboardFormatAvailable,
};

#[derive(Default)]
struct Clipboard {
    private: bool,
    selected: Option<Selection>,
}

thread_local! {
    static CLIPBOARD: RefCell<Clipboard> = RefCell::new(Clipboard::default());
}

/// Default window tests use a private clipboard, including the IME checks.
pub fn use_private_clipboard() {
    CLIPBOARD.with_borrow_mut(|c| {
        *c = Clipboard {
            private: true,
            selected: None,
        }
    });
}

fn sequence(hwnd: isize, private: bool) -> Result<u32, String> {
    if private {
        return Ok(1);
    }
    const CF_HDROP: u32 = 15;
    // The app publishes a shell file list but deliberately consumes only its own
    // current copy. Never interpret moves, arbitrary lists or untrusted paths.
    unsafe {
        let seq = GetClipboardSequenceNumber();
        if seq != 0
            && GetClipboardOwner() as isize == hwnd
            && IsClipboardFormatAvailable(CF_HDROP) != 0
            && seq == GetClipboardSequenceNumber()
        {
            return Ok(seq);
        }
    }
    Err("请先在本窗口复制文件。".into())
}

fn local_path(path: &Path) -> Result<(), String> {
    let mut parts = path.components();
    let local = matches!(
        parts.next(),
        Some(Component::Prefix(prefix)) if matches!(
            prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)
        )
    );
    let valid = path.is_absolute()
        && local
        && parts.all(|p| match p {
            Component::RootDir => true,
            Component::Normal(name) => !name.encode_wide().any(|c| c < 32 || c == b':' as u16),
            _ => false,
        });
    if !valid {
        return Err("请选择本地磁盘上的完整路径。".into());
    }
    let drive: Vec<_> = path
        .ancestors()
        .last()
        .unwrap()
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    // Accept local removable, fixed and RAM drives only.
    if !matches!(unsafe { GetDriveTypeW(drive.as_ptr()) }, 2 | 3 | 6) {
        return Err("实验版仅支持本地驱动器。".into());
    }
    Ok(())
}

struct Selection {
    owner: isize,
    sequence: u32,
    source: PathBuf,
    id: FileId,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileId(u32, u32, u32);

enum Kind {
    SourceFile,
    Destination,
}

// A job must never expand into a directory tree or write into a replacement
// folder. Keep each component open without delete sharing while transferring.
// The handles taken on Ctrl+C/Ctrl+V are released before returning to the UI.
fn pin(path: &Path, kind: Kind) -> Result<(Vec<File>, FileId), String> {
    local_path(path)?;
    let mut handles = Vec::new();
    for part in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let handle = File::options()
            .access_mode(0)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(part)
            .map_err(|e| e.to_string())?;
        let meta = handle.metadata().map_err(|e| e.to_string())?;
        let regular_file = part == path && matches!(kind, Kind::SourceFile);
        if meta.file_attributes() & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_REPARSE_POINT) != 0
            || (regular_file && !meta.is_file())
            || (!regular_file && !meta.is_dir())
        {
            return Err("实验版仅能复制本地普通文件，路径不能包含链接。".into());
        }
        handles.push(handle);
    }
    let file = handles.last().ok_or("请选择文件或目录。")?;
    // A successful GetFileInformationByHandle initializes the entire structure.
    let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let info = unsafe { info.assume_init() };
    if info.nFileIndexHigh == 0 && info.nFileIndexLow == 0 {
        return Err("无法确认项目标识。".into());
    }
    Ok((
        handles,
        FileId(
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        ),
    ))
}

/// Called on the UI thread only when the file list has keyboard focus.
pub fn copy(path: &Path, hwnd: isize) -> Result<(), String> {
    let private = CLIPBOARD.with_borrow_mut(|c| {
        c.selected = None;
        c.private
    });
    if hwnd == 0 {
        return Err("没有可用的文件窗口。".into());
    }
    let (_handles, id) = pin(path, Kind::SourceFile)?;
    if !private {
        atlas_rust::desktop::copy_files(hwnd as _, &[path.to_path_buf()], false)?;
    }
    let seq = sequence(hwnd, private)?;
    CLIPBOARD.with_borrow_mut(|c| {
        c.selected = Some(Selection {
            owner: hwnd,
            sequence: seq,
            source: path.to_owned(),
            id,
        })
    });
    Ok(())
}

/// Capture the current file and destination on the same UI thread.
pub fn paste(directory: &Path, hwnd: isize) -> Result<PendingCopy, String> {
    let (source, id) = CLIPBOARD.with_borrow(|c| -> Result<_, String> {
        let seq = sequence(hwnd, c.private)?;
        let Some(selection) = &c.selected else {
            return Err("请先在本窗口复制文件。".into());
        };
        if selection.owner != hwnd || selection.sequence != seq {
            return Err("剪贴板已更改，请重新复制。".into());
        }
        Ok((selection.source.clone(), selection.id))
    })?;
    let (_, directory_id) = pin(directory, Kind::Destination)?;
    Ok(PendingCopy {
        source,
        id,
        directory: directory.to_owned(),
        directory_id,
    })
}

pub struct PendingCopy {
    source: PathBuf,
    id: FileId,
    directory: PathBuf,
    directory_id: FileId,
}

impl PendingCopy {
    /// Execute on a background worker. No clipboard access or navigation here.
    pub fn run(self) -> Result<PathBuf, String> {
        let (_source_guard, id) = pin(&self.source, Kind::SourceFile)?;
        if id != self.id {
            return Err("来源已更换，请重新复制。".into());
        }
        let (_destination_guard, directory_id) = pin(&self.directory, Kind::Destination)?;
        if directory_id != self.directory_id {
            return Err("目标目录已更换，请重新粘贴。".into());
        }
        let target = self
            .directory
            .join(self.source.file_name().ok_or("请选择文件。")?);
        let report = transfer::run(
            &[self.source],
            &self.directory,
            &TransferOptions {
                engine: Engine::Safe,
                existing: Existing::Skip,
                workers: 1,
                ..Default::default()
            },
            &AtomicBool::new(false),
            |_| {},
        );
        if report.files == 1 && report.errors == 0 && !report.canceled && report.skipped == 0 {
            Ok(target)
        } else {
            Err(report
                .notes
                .into_iter()
                .next()
                .unwrap_or_else(|| "文件未复制。".into()))
        }
    }
}

use crate::{Action, Browser, terminal::native_handle};
use gpui::{AppContext, Context, Window};

impl Browser {
    pub fn file_shortcut(&mut self, copying: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        if self.copying || self.pending.is_some() {
            return;
        }
        let result = (|| -> Result<(), String> {
            let hwnd = native_handle(window)?;
            if copying {
                let Some(i) = self.selected else {
                    return Err("请先选择一个文件".into());
                };
                let file = self.listing.entry(self.visible[i]);
                copy(&self.path.join(&file.name), hwnd)?;
                if self.system_clipboard_check
                    && let Some(dock) = &self.dock
                {
                    dock.update(cx, |d, _| d.note_publication());
                }
                self.notice = Some(format!(
                    "已复制到剪贴板  ·  {}",
                    file.name.to_string_lossy()
                ));
            } else {
                let task = paste(&self.path, hwnd)?;
                self.copying = true;
                self.notice = Some("正在复制文件…".into());
                let worker = cx.background_spawn(async move { task.run() });
                cx.spawn_in(window, async move |this, cx| {
                    let result = worker.await;
                    let _ = cx.update(|window, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.copying = false;
                            match result {
                                Ok(path) => {
                                    this.notice = Some(format!("复制完成  ·  {}", path.display()));
                                    if path.parent() == Some(this.path.as_path())
                                        && this.pending.is_none()
                                    {
                                        this.act(Action::Reload, window, cx);
                                    }
                                }
                                Err(message) => {
                                    this.notice = None;
                                    this.error = Some(message);
                                }
                            }
                            cx.notify();
                        });
                    });
                })
                .detach();
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.error = Some(error);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn fixture() -> PathBuf {
        use_private_clipboard();
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("atlas-file-keys-{}-{nonce}", std::process::id()));
        fs::create_dir(&root).unwrap();
        root
    }

    #[test]
    fn paste_captures_the_selected_file_and_destination_before_worker_runs() {
        let root = fixture();
        let dir = root.join("目标 1");
        fs::create_dir(&dir).unwrap();
        let source = root.join("材料 📁.txt");
        fs::write(&source, "原件").unwrap();
        copy(&source, 1).unwrap();
        let work = paste(&dir, 1).unwrap();
        let another = root.join("其他.txt");
        fs::write(&another, "other").unwrap();
        copy(&another, 1).unwrap();
        let target = std::thread::spawn(move || work.run())
            .join()
            .unwrap()
            .unwrap();
        assert_eq!(target, dir.join("材料 📁.txt"));
        assert_eq!(fs::read_to_string(&target).unwrap(), "原件");
        assert_eq!(fs::read_to_string(&source).unwrap(), "原件");
        fs::remove_file(target).unwrap();
        fs::remove_file(source).unwrap();
        fs::remove_file(another).unwrap();
        fs::remove_dir(dir).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn reject_invalid_clipboard_sources_and_nonlocal_destinations() {
        let root = fixture();
        let file = root.join("示例.txt");
        fs::write(&file, "real").unwrap();
        assert!(copy(&file, 0).is_err());
        assert!(copy(&root, 1).is_err());
        assert!(copy(Path::new(r"\\server\share\file"), 1).is_err());
        assert!(copy(Path::new(r"\\?\GLOBALROOT\Device\HarddiskVolume1\work"), 1).is_err());
        assert!(copy(Path::new(r"C:\work\..\file"), 1).is_err());
        assert!(copy(Path::new(r"C:\work\file:stream"), 1).is_err());
        assert!(paste(&root, 1).is_err());
        copy(&file, 1).unwrap();
        assert!(paste(&root, 2).is_err());
        assert!(paste(Path::new(r"\\server\share"), 1).is_err());
        assert!(paste(Path::new(r".\relative"), 1).is_err());
        fs::remove_file(file).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn a_changed_source_can_never_turn_a_single_file_paste_into_a_tree_copy() {
        let root = fixture();
        let source = root.join("source");
        let dir = root.join("target");
        fs::write(&source, "original").unwrap();
        fs::create_dir(&dir).unwrap();
        copy(&source, 1).unwrap();
        let work = paste(&dir, 1).unwrap();
        let held = root.join("original");
        fs::rename(&source, &held).unwrap();
        fs::create_dir(&source).unwrap();
        fs::write(source.join("child"), "child").unwrap();
        assert!(work.run().is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_file(source.join("child")).unwrap();
        fs::remove_dir(&source).unwrap();
        fs::write(&source, "replacement").unwrap();
        assert!(paste(&dir, 1).unwrap().run().is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_file(source).unwrap();
        fs::remove_file(held).unwrap();
        fs::remove_dir(dir).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn destination_replaced_before_start_is_not_written() {
        let root = fixture();
        let source = root.join("file.txt");
        fs::write(&source, "source").unwrap();
        let dir = root.join("selected");
        fs::create_dir(&dir).unwrap();
        copy(&source, 1).unwrap();
        let work = paste(&dir, 1).unwrap();
        let moved = root.join("renamed");
        fs::rename(&dir, &moved).unwrap();
        fs::create_dir(&dir).unwrap();
        assert!(work.run().is_err());
        fs::remove_file(source).unwrap();
        fs::remove_dir(moved).unwrap();
        fs::remove_dir(dir).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn conflict_stays_untouched_and_new_clipboard_content_cancels_a_later_paste() {
        let root = fixture();
        let dir = root.join("dest");
        fs::create_dir(&dir).unwrap();
        let source = root.join("sample.txt");
        let target = dir.join("sample.txt");
        fs::write(&source, "mine").unwrap();
        copy(&source, 1).unwrap();
        let work = paste(&dir, 1).unwrap();
        fs::write(&target, "different").unwrap();
        assert!(work.run().is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "different");
        use_private_clipboard();
        assert!(paste(&dir, 1).is_err());
        fs::remove_file(target).unwrap();
        fs::remove_file(source).unwrap();
        fs::remove_dir(dir).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
