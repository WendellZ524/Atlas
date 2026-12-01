mod broker;
mod record;
mod tree;
mod volume;
use crate::scan::ScanResult;
use record::R;
use std::{
    ffi::{OsStr, OsString},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use windows_sys::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetVolumeInformationW, QueryDosDeviceW,
};
pub(super) fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}
fn letter(path: &Path) -> Option<char> {
    let text = path.as_os_str().to_str()?.replace('/', "\\");
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let bytes = text.as_bytes();
    if bytes.len() < 3
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || !bytes[2..].iter().all(|x| *x == b'\\')
    {
        return None;
    }
    Some((bytes[0] as char).to_ascii_uppercase())
}
pub fn eligible(path: &Path) -> bool {
    let Some(drive) = letter(path) else {
        return false;
    };
    let root = wide(OsStr::new(&format!("{drive}:\\")));
    let dev = wide(OsStr::new(&format!("{drive}:")));
    let mut target = [0u16; 1024];
    let mut fs = [0u16; 32];
    unsafe {
        matches!(GetDriveTypeW(root.as_ptr()), 2 | 3)
            && QueryDosDeviceW(dev.as_ptr(), target.as_mut_ptr(), 1024) > 0
            && target.starts_with(&r"\Device\".encode_utf16().collect::<Vec<_>>())
            && GetVolumeInformationW(
                root.as_ptr(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                fs.as_mut_ptr(),
                32,
            ) != 0
            && fs.starts_with(&[78, 84, 70, 83, 0])
    }
}
pub fn scan(path: &Path, c: &AtomicBool) -> R<ScanResult> {
    if !eligible(path) {
        return Err("MFT 扫描需要本地 NTFS 卷根目录".into());
    }
    let drive = letter(path).unwrap();
    let mut builder = tree::Builder::new();
    if broker::elevated()? {
        volume::records(drive, c, |r| builder.add(r))?
    } else {
        broker::collect(drive, c, |r| builder.add(r))?
    }
    builder.finish(PathBuf::from(format!("{drive}:\\")), c)
}
pub fn helper(args: &[OsString]) -> R<()> {
    broker::helper(args)
}
