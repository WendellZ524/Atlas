use super::native::wide;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::{Com::*, DataExchange::*, Memory::*};
use windows_sys::Win32::UI::{Shell::*, WindowsAndMessaging::*};

pub fn folder(hwnd: HWND) -> Option<PathBuf> {
    unsafe {
        let title = wide("选择文件夹");
        let mut display = [0; 260];
        let mut info: BROWSEINFOW = std::mem::zeroed();
        info.hwndOwner = hwnd;
        info.pszDisplayName = display.as_mut_ptr();
        info.lpszTitle = title.as_ptr();
        info.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX;
        let item = SHBrowseForFolderW(&info);
        if item.is_null() {
            return None;
        }
        let mut value = vec![0; 32768];
        let ok = SHGetPathFromIDListEx(item, value.as_mut_ptr(), value.len() as _, 0);
        CoTaskMemFree(item.cast());
        (ok != 0).then(|| {
            PathBuf::from(OsString::from_wide(
                &value[..value.iter().position(|v| *v == 0).unwrap_or(value.len())],
            ))
        })
    }
}

pub fn known_folder(id: u32) -> Option<PathBuf> {
    unsafe {
        let mut buf = [0; 260];
        (SHGetFolderPathW(null_mut(), id as _, null_mut(), 0, buf.as_mut_ptr()) >= 0).then(|| {
            PathBuf::from(OsString::from_wide(
                &buf[..buf.iter().position(|v| *v == 0).unwrap_or(260)],
            ))
        })
    }
}

pub fn open(hwnd: HWND, path: &Path) -> Result<(), String> {
    unsafe {
        let code = ShellExecuteW(
            hwnd,
            wide("open").as_ptr(),
            wide(path).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        ) as isize;
        if code <= 32 {
            Err(format!("Windows 无法打开该项目（{code}）。"))
        } else {
            Ok(())
        }
    }
}

fn multi(paths: &[PathBuf]) -> Result<Vec<u16>, String> {
    let mut buf = Vec::new();
    if paths.is_empty() {
        return Err("请先选择文件或目录。".into());
    }
    for path in paths {
        if !path.is_absolute() || path.file_name().is_none() {
            return Err("请选择具有完整路径的文件或子目录。".into());
        }
        buf.extend(wide(path));
    }
    buf.push(0);
    Ok(buf)
}

pub fn operate(owner: usize, paths: &[PathBuf], target: Option<&Path>) -> Result<(), String> {
    super::shell_operation::operate(owner, paths, target)
}

const HDROP_FORMAT: u32 = 15;
struct Clipboard;
impl Clipboard {
    fn open(hwnd: HWND) -> Result<Self, String> {
        // Explorer and clipboard history can briefly own the clipboard after a copy.
        for delay in [0, 8, 16, 32, 64, 96] {
            if delay != 0 {
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            if unsafe { OpenClipboard(hwnd) } != 0 {
                return Ok(Self);
            }
        }
        Err("Windows 剪贴板正被占用，请重试。".into())
    }
}
impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

fn write_block(format: u32, data: &[u8]) -> Result<(), String> {
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, data.len());
        if mem.is_null() {
            return Err("剪贴板内存不足。".into());
        }
        let dest = GlobalLock(mem);
        if dest.is_null() {
            GlobalFree(mem);
            return Err("无法写入剪贴板。".into());
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), dest.cast(), data.len());
        GlobalUnlock(mem);
        if SetClipboardData(format, mem).is_null() {
            GlobalFree(mem);
            return Err("无法写入剪贴板。".into());
        }
    }
    Ok(())
}

pub fn copy(hwnd: HWND, paths: &[PathBuf], cut: bool) -> Result<(), String> {
    let names = multi(paths)?;
    let header = std::mem::size_of::<DROPFILES>();
    let mut data = vec![0; header];
    data[..4].copy_from_slice(&(header as u32).to_le_bytes());
    data[16..20].copy_from_slice(&1u32.to_le_bytes());
    for unit in names {
        data.extend_from_slice(&unit.to_le_bytes());
    }
    let _open = Clipboard::open(hwnd)?;
    unsafe {
        if EmptyClipboard() == 0 {
            return Err("无法写入剪贴板。".into());
        }
    }
    write_block(HDROP_FORMAT, &data)?;
    let format = unsafe { RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr()) };
    write_block(format, &(if cut { 2u32 } else { 1u32 }).to_le_bytes())
}

pub enum Paste {
    Copy(Vec<PathBuf>),
    Move(Vec<PathBuf>, u32),
}

/// Return false while the completed cut is still on a busy clipboard. Check
/// again under the clipboard lock so newer content can never be erased.
pub fn clear_completed_cut(hwnd: HWND, sequence: u32) -> bool {
    unsafe {
        if GetClipboardSequenceNumber() != sequence {
            return true;
        }
        if OpenClipboard(hwnd) == 0 {
            return false;
        }
        let _open = Clipboard;
        GetClipboardSequenceNumber() != sequence || EmptyClipboard() != 0
    }
}

pub fn paste(hwnd: HWND, completed: Option<u32>) -> Result<Paste, String> {
    let _open = Clipboard::open(hwnd)?;
    unsafe {
        let data = GetClipboardData(HDROP_FORMAT);
        if data.is_null() {
            return Err("剪贴板中没有可粘贴的文件。".into());
        }
        let count = DragQueryFileW(data, u32::MAX, null_mut(), 0);
        let mut paths = Vec::new();
        for index in 0..count {
            let len = DragQueryFileW(data, index, null_mut(), 0);
            let mut buf = vec![0; len as usize + 1];
            let read = DragQueryFileW(data, index, buf.as_mut_ptr(), len + 1);
            if read > 0 {
                paths.push(PathBuf::from(OsString::from_wide(&buf[..read as usize])))
            }
        }
        let effect = GetClipboardData(RegisterClipboardFormatW(
            wide("Preferred DropEffect").as_ptr(),
        ));
        let mut cut = false;
        if !effect.is_null() && GlobalSize(effect) >= 4 {
            let p = GlobalLock(effect);
            if !p.is_null() {
                cut = (std::ptr::read_unaligned(p as *const u32) & 2) != 0;
                GlobalUnlock(effect);
            }
        }
        multi(&paths)?;
        if cut {
            let sequence = GetClipboardSequenceNumber();
            if completed == Some(sequence) {
                return Err("这份剪切选区已移动。".into());
            }
            Ok(Paste::Move(paths, sequence))
        } else {
            Ok(Paste::Copy(paths))
        }
    }
}
