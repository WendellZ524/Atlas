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

fn make_block(data: &[u8]) -> Result<HGLOBAL, String> {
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
        Ok(mem)
    }
}

fn write_block(format: u32, data: &[u8]) -> Result<(), String> {
    let mem = make_block(data)?;
    unsafe {
        if SetClipboardData(format, mem).is_null() {
            GlobalFree(mem);
            return Err("无法写入剪贴板。".into());
        }
    }
    Ok(())
}

fn drop_data(paths: &[PathBuf]) -> Result<Vec<u8>, String> {
    let names = multi(paths)?;
    let header = std::mem::size_of::<DROPFILES>();
    let mut data = vec![0; header];
    data[..4].copy_from_slice(&(header as u32).to_le_bytes());
    data[16..20].copy_from_slice(&1u32.to_le_bytes());
    for unit in names {
        data.extend_from_slice(&unit.to_le_bytes());
    }
    Ok(data)
}

pub fn copy(hwnd: HWND, paths: &[PathBuf], cut: bool) -> Result<(), String> {
    let data = drop_data(paths)?;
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

const BAD_DROP: &str = "剪贴板文件列表不完整或无效，请重新复制。";

// Only HGLOBAL-backed formats. The caller must keep the clipboard open or
// own this memory. Never retain the pointer or free the producer's memory.
unsafe fn read_block<T>(
    mem: HGLOBAL,
    limit: usize,
    parse: impl FnOnce(&[u8]) -> Result<T, String>,
) -> Result<T, String> {
    unsafe {
        if mem.is_null() {
            return Err(BAD_DROP.into());
        }
        let len = GlobalSize(mem);
        if len == 0 || len > limit {
            return Err(BAD_DROP.into());
        }
        let ptr = GlobalLock(mem);
        if ptr.is_null() {
            return Err(BAD_DROP.into());
        }
        let result = parse(std::slice::from_raw_parts(ptr.cast(), len));
        GlobalUnlock(mem);
        result
    }
}

impl Clipboard {
    fn copies(&self) -> Result<Vec<PathBuf>, String> {
        if unsafe { IsClipboardFormatAvailable(HDROP_FORMAT) } == 0 {
            return Err("剪贴板中没有可粘贴的文件。".into());
        }
        let format = unsafe { RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr()) };
        if format == 0 {
            return Err(BAD_DROP.into());
        }
        let effect = if unsafe { IsClipboardFormatAvailable(format) } != 0 {
            unsafe { read_block(GetClipboardData(format), 4096, dword)? }
        } else {
            1 // A plain file drop list can only be copied.
        };
        require_copy(effect)?;
        unsafe { read_block(GetClipboardData(HDROP_FORMAT), 32 * 1024 * 1024, parse_drop) }
    }
}

fn require_copy(effect: u32) -> Result<(), String> {
    match effect {
        // Explorer may offer COPY | LINK. Only copy the files, never create links.
        1 | 5 => Ok(()),
        2 => Err("不支持从其他应用剪切，请用 Ctrl+C 复制。".into()),
        _ => Err("不支持此剪贴板操作，请使用 Ctrl+C 复制文件。".into()),
    }
}

fn dword(bytes: &[u8]) -> Result<u32, String> {
    Ok(u32::from_le_bytes(
        bytes.first_chunk().copied().ok_or(BAD_DROP)?,
    ))
}

// Decode the entire double-NUL-terminated list in one bounded pass. A malformed
// element must abort the whole selection, never leave a partial batch.
fn parse_drop(data: &[u8]) -> Result<Vec<PathBuf>, String> {
    let offset = dword(data)? as usize;
    if offset < std::mem::size_of::<DROPFILES>() || offset >= data.len() {
        return Err(BAD_DROP.into());
    }
    let names = &data[offset..];
    let wide = if dword(&data[16..])? != 0 {
        if !offset.is_multiple_of(2) {
            return Err(BAD_DROP.into());
        }
        names
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect::<Vec<_>>()
    } else {
        use windows_sys::Win32::Globalization::{
            CP_ACP, MB_ERR_INVALID_CHARS, MultiByteToWideChar,
        };
        let len = names.windows(2).position(|w| w == [0, 0]).ok_or(BAD_DROP)? + 2;
        let mut buf = vec![0u16; len];
        // Both buffers have len elements, bounded by the input block limit.
        let n = unsafe {
            MultiByteToWideChar(
                CP_ACP,
                MB_ERR_INVALID_CHARS,
                names.as_ptr(),
                len as i32,
                buf.as_mut_ptr(),
                len as i32,
            )
        };
        if n == 0 {
            return Err(BAD_DROP.into());
        }
        buf.truncate(n as usize);
        buf
    };
    let mut paths = Vec::new();
    let mut rest = wide.as_slice();
    while let Some(end) = rest.iter().position(|u| *u == 0) {
        if end == 0 {
            break;
        }
        if end >= 32768 || paths.len() >= 100_000 {
            return Err(BAD_DROP.into());
        }
        let path = PathBuf::from(OsString::from_wide(&rest[..end]));
        if !path.is_absolute() || path.file_name().is_none() {
            return Err(BAD_DROP.into());
        }
        paths.push(path);
        rest = &rest[end + 1..];
    }
    if paths.is_empty() || rest.first() != Some(&0) {
        return Err(BAD_DROP.into());
    }
    Ok(paths)
}

/// Read-only import for GPUI. Never hand a foreign cut to the move path.
pub fn copied_files(
    hwnd: isize,
    owner: isize,
    sequence: u32,
) -> Result<(Vec<PathBuf>, u32), String> {
    let open = Clipboard::open(hwnd as _)?;
    if owner == hwnd
        || sequence == 0
        || unsafe {
            GetClipboardOwner() as isize != owner || GetClipboardSequenceNumber() != sequence
        }
    {
        return Err("剪贴板已更改，请重新粘贴。".into());
    }
    let paths = open.copies()?;
    // Delayed rendering can advance the sequence while the clipboard is open.
    Ok((paths, unsafe { GetClipboardSequenceNumber() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_file_lists_round_trip_without_the_system_clipboard() {
        let paths = vec![
            PathBuf::from(r"C:\目录\📂.txt"),
            PathBuf::from(r"C:\目录\sub"),
        ];
        let data = drop_data(&paths).unwrap();
        assert_eq!(parse_drop(&data).unwrap(), paths);
        let mut ansi = data[..20].to_vec();
        ansi[16] = 0;
        ansi.extend_from_slice(b"C:\\notes.txt\0\0");
        assert_eq!(parse_drop(&ansi).unwrap(), [PathBuf::from(r"C:\notes.txt")]);
        for truncated in 0..data.len() {
            assert!(parse_drop(&data[..truncated]).is_err());
        }
        for offset in [0u32, 19, 21, u32::MAX] {
            let mut invalid = data.clone();
            invalid[..4].copy_from_slice(&offset.to_le_bytes());
            assert!(parse_drop(&invalid).is_err());
        }
    }

    #[test]
    fn private_hdrop_is_read_identically_by_windows_and_atlas() {
        let paths = [
            PathBuf::from(r"C:\测试\文件 📝.txt"),
            PathBuf::from(r"C:\测试\子目录"),
        ];
        let data = drop_data(&paths).unwrap();
        let mem = make_block(&data).unwrap();
        // Real native HGLOBAL owned by this test. No clipboard access.
        unsafe {
            assert_eq!(DragQueryFileW(mem, u32::MAX, null_mut(), 0), 2);
            let decoded = read_block(mem, 4096, parse_drop).unwrap();
            assert_eq!(decoded, paths);
            for (i, path) in decoded.iter().enumerate() {
                let mut buf = [0; 260];
                let n = DragQueryFileW(mem, i as _, buf.as_mut_ptr(), buf.len() as _);
                assert_eq!(path.as_os_str(), OsString::from_wide(&buf[..n as usize]));
            }
            assert!(read_block(mem, 8, parse_drop).is_err());
            assert!(GlobalFree(mem).is_null());
        }
    }

    #[test]
    fn only_copy_effects_expose_files_for_external_paste() {
        for effect in [1, 5] {
            assert!(require_copy(effect).is_ok());
        }
        for effect in [0, 2, 3, 4, 6, 7, u32::MAX] {
            assert!(require_copy(effect).is_err());
        }
        assert!(dword(&[1, 0, 0]).is_err());
    }
}
