//! Read icon resources on preview workers. Never launch a target or ask the
//! shell to resolve a missing shortcut (which can search disks or the network).
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use std::{
    ffi::OsString,
    fs,
    os::windows::{ffi::OsStringExt, fs::MetadataExt},
    path::{Component, Path, PathBuf, Prefix},
    ptr::{null, null_mut},
};
use windows::{
    Win32::{
        Foundation::RPC_E_CHANGED_MODE,
        Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory,
            WICConvertBitmapSource,
        },
        Storage::FileSystem::GetDriveTypeW,
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize, IPersistFile, STGM_READ,
            },
            Environment::ExpandEnvironmentStringsW,
            WindowsProgramming::GetPrivateProfileStringW,
        },
        UI::{
            Shell::{IShellLinkW, SHDefExtractIconW, SLGP_RAWPATH, ShellLink},
            WindowsAndMessaging::{DestroyIcon, HICON},
        },
    },
    core::{HSTRING, Interface, PCWSTR, w},
};

const EDGE: u32 = 128;
const MAX_LINK: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Program,
    Shortcut,
    Internet,
}

impl Kind {
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?;
        if ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("ico") {
            Some(Self::Program)
        } else if ext.eq_ignore_ascii_case("lnk") {
            Some(Self::Shortcut)
        } else if ext.eq_ignore_ascii_case("url") {
            Some(Self::Internet)
        } else {
            None
        }
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

struct Icon(HICON);
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.0);
        }
    }
}

pub fn load(path: &Path, kind: Kind) -> Option<RenderImage> {
    let length = local_file(path)?;
    if kind != Kind::Program && length > MAX_LINK {
        return None;
    }
    // GPUI may reuse a COM-initialized worker. Only balance our own S_OK/S_FALSE.
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let _apartment = if hr.is_ok() {
        Some(Apartment)
    } else if hr == RPC_E_CHANGED_MODE {
        None
    } else {
        return None;
    };
    match kind {
        Kind::Program => extract(path, 0),
        Kind::Shortcut => shortcut(path),
        Kind::Internet => internet_shortcut(path),
    }
}

fn local_file(path: &Path) -> Option<u64> {
    let mut parts = path.components();
    let Component::Prefix(prefix) = parts.next()? else {
        return None;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return None;
    };
    if parts.next() != Some(Component::RootDir)
        || !parts
            .all(|c| matches!(c, Component::Normal(n) if !n.as_encoded_bytes().contains(&b':')))
    {
        return None;
    }
    let root = [u16::from(letter), b':' as u16, b'\\' as u16, 0];
    if !matches!(unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }, 2 | 3 | 6) {
        return None;
    }
    // Check parents from the volume down before following any redirected path.
    let mut length = None;
    for part in path
        .ancestors()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .skip(1)
    {
        let meta = fs::symlink_metadata(part).ok()?;
        // Reparse, offline, recall-on-open and recall-on-data-access.
        if meta.file_attributes() & (0x400 | 0x1000 | 0x0044_0000) != 0 {
            return None;
        }
        if part == path && meta.is_file() {
            length = Some(meta.len());
        }
    }
    length
}

fn referenced_icon(link: &Path, value: &[u16], index: i32) -> Option<RenderImage> {
    let end = value.iter().position(|c| *c == 0)?;
    let mut value = &value[..end];
    if matches!(value, [34, .., 34]) {
        value = &value[1..value.len() - 1];
    }
    if value.is_empty() {
        return None;
    }
    let raw = HSTRING::from_wide(value);
    let mut buffer = vec![0; 32768];
    let count = unsafe { ExpandEnvironmentStringsW(&raw, Some(&mut buffer)) } as usize;
    if !(2..=buffer.len()).contains(&count) {
        return None;
    }
    let path = PathBuf::from(OsString::from_wide(&buffer[..count - 1]));
    let path = if path.is_absolute() {
        path
    } else if matches!(
        path.components().next(),
        Some(Component::Normal(_) | Component::CurDir | Component::ParentDir)
    ) {
        std::path::absolute(link.parent()?.join(path)).ok()?
    } else {
        return None;
    };
    let ext = path.extension()?;
    if !["exe", "ico", "dll", "icl", "cpl", "mui", "ocx"]
        .iter()
        .any(|s| ext.eq_ignore_ascii_case(s))
    {
        return None;
    }
    local_file(&path)?;
    extract(&path, index)
}

fn shortcut(path: &Path) -> Option<RenderImage> {
    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let file: IPersistFile = link.cast().ok()?;
    unsafe { file.Load(&HSTRING::from(path.as_os_str()), STGM_READ) }.ok()?;
    let mut buffer = vec![0; 32768];
    let mut index = 0;
    if unsafe { link.GetIconLocation(&mut buffer, &mut index) }.is_ok()
        && let Some(image) = referenced_icon(path, &buffer, index)
    {
        return Some(image);
    }
    buffer.fill(0);
    unsafe { link.GetPath(&mut buffer, null_mut(), SLGP_RAWPATH.0 as u32) }.ok()?;
    referenced_icon(path, &buffer, 0)
}

fn internet_shortcut(path: &Path) -> Option<RenderImage> {
    // Read only local icon metadata. Do not hand the URL to a browser or a URL handler.
    let filename = HSTRING::from(path.as_os_str());
    let read = |key: PCWSTR, buf: &mut [u16]| unsafe {
        GetPrivateProfileStringW(
            w!("InternetShortcut"),
            key,
            PCWSTR::null(),
            Some(buf),
            &filename,
        ) as usize
    };
    let mut file = vec![0; 32768];
    let n = read(w!("IconFile"), &mut file);
    if n == 0 || n >= file.len() - 1 {
        return None;
    }
    let mut index = [0; 16];
    let n = read(w!("IconIndex"), &mut index);
    let index = String::from_utf16_lossy(&index[..n])
        .trim()
        .parse()
        .unwrap_or(0);
    referenced_icon(path, &file, index)
}

fn extract(path: &Path, index: i32) -> Option<RenderImage> {
    let mut handle = HICON::default();
    // The shell indexes a resource in an EXE/DLL or reads an ICO. No code is run.
    let hr = unsafe {
        SHDefExtractIconW(
            &HSTRING::from(path.as_os_str()),
            index,
            0,
            Some(&mut handle),
            None,
            EDGE,
        )
    };
    if handle.is_invalid() {
        return None;
    }
    let icon = Icon(handle);
    hr.ok().ok()?;
    let factory: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let bitmap = unsafe { factory.CreateBitmapFromHICON(icon.0) }.ok()?;
    // GPUI wants straight BGRA, including transparency from legacy icon masks.
    let source = unsafe { WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &bitmap) }.ok()?;
    let (mut w, mut h) = (0, 0);
    unsafe { source.GetSize(&mut w, &mut h) }.ok()?;
    if w == 0 || h == 0 || w > EDGE || h > EDGE {
        return None;
    }
    let mut pixels = RgbaImage::new(w, h);
    unsafe { source.CopyPixels(null(), w * 4, &mut pixels) }.ok()?;
    if !pixels.pixels().any(|p| p[3] != 0) {
        return None;
    }
    Some(RenderImage::new([Frame::new(pixels)]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_drive_resources_are_eligible() {
        for name in [
            r"\\example.invalid\share\app.exe",
            r"\\?\UNC\example.invalid\share\app.exe",
            r"\\.\C:\app.exe",
            r"C:\app.exe:stream.ico",
            r"C:app.exe",
            r"\app.exe",
            r"relative\app.exe",
        ] {
            assert_eq!(local_file(Path::new(name)), None, "{name}");
        }
    }

    #[test]
    fn reads_a_local_icon_by_environment_path_and_signed_resource_index() {
        let link = std::env::temp_dir().join("sample.lnk");
        let value = r#""%SystemRoot%\System32\shell32.dll""#;
        let value: Vec<_> = value.encode_utf16().chain([0]).collect();
        let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        assert!(init.is_ok());
        let _apartment = Apartment;
        let icon = referenced_icon(&link, &value, -4).unwrap();
        let bytes = icon.as_bytes(0).unwrap();
        assert!(bytes.len() <= (EDGE * EDGE * 4) as usize);
        assert!(bytes.as_chunks::<4>().0.iter().any(|p| p[3] == 0));
        assert!(bytes.as_chunks::<4>().0.iter().any(|p| p[3] != 0));
    }
}
