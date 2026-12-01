use super::native::wide;
use std::ffi::c_void;
use std::fs;
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{
        Foundation::HWND,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        UI::Shell::{
            FOF_WANTNUKEWARNING, FOFX_ADDUNDORECORD, FOFX_RECYCLEONDELETE, FileOperation,
            SHCreateItemFromParsingName,
        },
    },
    core::{GUID, HRESULT},
};

type Interface = *mut c_void;
const SHELL_ITEM: GUID = GUID::from_u128(0x43826d1e_e718_42ee_bc55_a1e261c37bfe);
const FILE_OPERATION: GUID = GUID::from_u128(0x947aab5f_0a5c_4c13_b4d6_4bf7836fc9f8);

// windows-sys exposes the Shell functions but not these COM interface layouts.
// Field order follows IUnknown and IFileOperation in the Windows SDK's shobjidl_core.h.
#[repr(C)]
struct UnknownVtable {
    query_interface: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(Interface) -> u32,
}
#[repr(C)]
struct FileOperationVtable {
    unknown: UnknownVtable,
    advise: usize,
    unadvise: usize,
    set_flags: unsafe extern "system" fn(Interface, u32) -> HRESULT,
    set_progress_message: usize,
    set_progress_dialog: usize,
    set_properties: usize,
    set_owner: unsafe extern "system" fn(Interface, HWND) -> HRESULT,
    apply_properties_to_item: usize,
    apply_properties_to_items: usize,
    rename_item: usize,
    rename_items: usize,
    move_item: unsafe extern "system" fn(
        Interface,
        Interface,
        Interface,
        *const u16,
        Interface,
    ) -> HRESULT,
    move_items: usize,
    copy_item: usize,
    copy_items: usize,
    delete_item: unsafe extern "system" fn(Interface, Interface, Interface) -> HRESULT,
    delete_items: usize,
    new_item: usize,
    perform: unsafe extern "system" fn(Interface) -> HRESULT,
    was_aborted: unsafe extern "system" fn(Interface, *mut i32) -> HRESULT,
}

struct ComPtr(Interface);
impl Drop for ComPtr {
    fn drop(&mut self) {
        unsafe {
            let table = *self.0.cast::<*const UnknownVtable>();
            ((*table).release)(self.0);
        }
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn check(hr: HRESULT) -> Result<(), String> {
    if hr < 0 {
        Err(format!("Windows Shell 操作失败（{hr:#010x}）。"))
    } else {
        Ok(())
    }
}

fn shell_item(path: &Path) -> Result<ComPtr, String> {
    let mut name = wide(path);
    // SHCreateItemFromParsingName accepts long DOS/UNC paths but rejects their
    // verbatim prefixes. filesystem_path has ruled out components that would
    // identify a different entry when parsed using DOS naming rules.
    if let Some(Component::Prefix(prefix)) = path.components().next() {
        match prefix.kind() {
            Prefix::VerbatimDisk(_) => {
                name.drain(..4);
            }
            Prefix::VerbatimUNC(_, _) => {
                name.drain(2..8);
            }
            _ => {}
        }
    }
    let mut item = null_mut();
    check(unsafe {
        SHCreateItemFromParsingName(name.as_ptr(), null_mut(), &SHELL_ITEM, &mut item)
    })
    .map_err(|e| format!("{} · {e}", path.display()))?;
    Ok(ComPtr(item))
}

fn filesystem_path(path: &Path) -> bool {
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(),
            Prefix::Disk(_) | Prefix::VerbatimDisk(_) | Prefix::UNC(_, _) | Prefix::VerbatimUNC(_, _)))
        && !path.as_os_str().as_encoded_bytes().contains(&0)
        && path.components().all(|part| match part {
            Component::Normal(name) => super::valid_file_name(name),
            Component::ParentDir | Component::CurDir => false,
            _ => true,
        })
}

pub(super) fn operate(
    owner: usize,
    paths: &[PathBuf],
    target: Option<&Path>,
) -> Result<(), String> {
    if paths.is_empty()
        || paths
            .iter()
            .any(|p| !filesystem_path(p) || p.file_name().is_none())
    {
        return Err("请选择具有完整路径的文件或子目录。".into());
    }
    if let Some(target) = target {
        if !filesystem_path(target) || !target.is_dir() {
            return Err("请选择已有的目标目录。".into());
        }
        let actual = fs::canonicalize(target).map_err(|e| e.to_string())?;
        for path in paths {
            let source = fs::canonicalize(path).map_err(|e| e.to_string())?;
            let dest = target.join(path.file_name().unwrap());
            let occupied = match fs::symlink_metadata(&dest) {
                Ok(_) => true,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
                Err(err) => return Err(err.to_string()),
            };
            if occupied || actual.starts_with(&source) {
                return Err(format!("目标与源重叠或已有同名项目：{}", path.display()));
            }
        }
    }
    unsafe {
        check(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as _))?;
        let _apartment = Apartment;
        let mut raw = null_mut();
        check(CoCreateInstance(
            &FileOperation,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &FILE_OPERATION,
            &mut raw,
        ))?;
        let operation = ComPtr(raw);
        let table = &**operation.0.cast::<*const FileOperationVtable>();
        check((table.set_owner)(operation.0, owner as HWND))?;
        let flags = if target.is_none() {
            FOFX_ADDUNDORECORD | FOFX_RECYCLEONDELETE | FOF_WANTNUKEWARNING
        } else {
            FOFX_ADDUNDORECORD
        };
        check((table.set_flags)(operation.0, flags))?;
        let folder = target.map(shell_item).transpose()?;
        for path in paths {
            let item = shell_item(path)?;
            match &folder {
                Some(dest) => check((table.move_item)(
                    operation.0,
                    item.0,
                    dest.0,
                    null(),
                    null_mut(),
                ))?,
                None => check((table.delete_item)(operation.0, item.0, null_mut()))?,
            }
        }
        check((table.perform)(operation.0))?;
        let mut aborted = 0;
        check((table.was_aborted)(operation.0, &mut aborted))?;
        if aborted != 0 {
            return Err("操作已取消。".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn shell_moves_long_paths_and_preserves_an_existing_target() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("atlas-shell-{}-{nonce}", std::process::id()));
        fs::create_dir(&root).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                fs::remove_dir_all(&self.0).unwrap();
            }
        }
        let _cleanup = Cleanup(root.clone());
        let mut parent = root;
        while parent.as_os_str().encode_wide().count() <= 270 {
            parent.push("long-shell-path-component");
        }
        let from = parent.join("source");
        let to = parent.join("destination");
        fs::create_dir_all(&from).unwrap();
        fs::create_dir(&to).unwrap();
        let input = from.join("测试 long file.txt");
        fs::write(&input, b"long path move").unwrap();
        let paths = std::slice::from_ref(&input);
        operate(0, paths, Some(&to)).unwrap();
        assert!(!input.exists());
        let output = to.join(input.file_name().unwrap());
        assert_eq!(fs::read(&output).unwrap(), b"long path move");
        fs::write(&input, b"keep source").unwrap();
        assert!(operate(0, paths, Some(&to)).is_err());
        assert_eq!(fs::read(&output).unwrap(), b"long path move");
        assert_eq!(fs::read(&input).unwrap(), b"keep source");
        fs::remove_file(&input).unwrap();
        let verbatim_source = fs::canonicalize(&output).unwrap();
        let verbatim_target = fs::canonicalize(&from).unwrap();
        operate(0, &[verbatim_source], Some(&verbatim_target)).unwrap();
        assert!(!output.exists());
        assert_eq!(fs::read(input).unwrap(), b"long path move");

        // A literal trailing dot is legal on NTFS through a verbatim path.
        // Neither it nor its DOS spelling may be moved by this request.
        let ambiguous = verbatim_target.join("ambiguous.");
        let ordinary = verbatim_target.join("ambiguous");
        fs::write(&ambiguous, b"literal").unwrap();
        fs::write(&ordinary, b"ordinary").unwrap();
        assert!(operate(0, std::slice::from_ref(&ambiguous), Some(&to)).is_err());
        assert_eq!(fs::read(&ambiguous).unwrap(), b"literal");
        assert_eq!(fs::read(&ordinary).unwrap(), b"ordinary");
    }
}
