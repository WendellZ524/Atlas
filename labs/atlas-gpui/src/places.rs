use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf, ptr};
use windows_sys::{
    Win32::{
        Storage::FileSystem::GetLogicalDrives,
        System::Com::CoTaskMemFree,
        UI::Shell::{
            FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Pictures,
            KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath,
        },
    },
    core::GUID,
};

pub struct Place {
    pub icon: &'static str,
    pub name: String,
    pub path: PathBuf,
}

fn known(id: &GUID) -> Option<PathBuf> {
    let mut raw = ptr::null_mut();
    // The shell owns the lookup, including OneDrive and redirected user folders.
    // It returns a CoTaskMem-allocated, NUL-terminated string on success.
    unsafe {
        let hr = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY as u32, ptr::null_mut(), &mut raw);
        let value = if hr >= 0 && !raw.is_null() {
            let mut len = 0;
            while *raw.add(len) != 0 {
                len += 1;
            }
            Some(PathBuf::from(OsString::from_wide(
                std::slice::from_raw_parts(raw, len),
            )))
        } else {
            None
        };
        CoTaskMemFree(raw.cast());
        value
    }
}

pub fn places() -> Vec<Place> {
    let home = super::profile();
    let mut out = vec![Place {
        icon: "\u{e80f}",
        name: "主目录".into(),
        path: home.clone(),
    }];
    for (icon, name, id, fallback) in [
        ("\u{e7f4}", "桌面", FOLDERID_Desktop, "Desktop"),
        ("\u{e896}", "下载", FOLDERID_Downloads, "Downloads"),
        ("\u{e8a5}", "文档", FOLDERID_Documents, "Documents"),
        ("\u{eb9f}", "图片", FOLDERID_Pictures, "Pictures"),
    ] {
        out.push(Place {
            icon,
            name: name.into(),
            path: known(&id).unwrap_or_else(|| home.join(fallback)),
        });
    }
    // Don't stat removable or network roots just to populate the rail.
    let mask = unsafe { GetLogicalDrives() };
    for (bit, letter) in ('A'..='Z').enumerate() {
        if mask & (1 << bit) != 0 {
            out.push(Place {
                icon: "\u{eda2}",
                name: format!("驱动器  ({letter}:)"),
                path: PathBuf::from(format!(r"{letter}:\")),
            });
        }
    }
    out
}
