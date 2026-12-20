use gpui::{AppContext, Context, Task};
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf, ptr};
use windows::Win32::System::WindowsProgramming::{
    DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOTE, DRIVE_REMOVABLE,
};
use windows_sys::{
    Win32::{
        Storage::FileSystem::{
            GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
        },
        System::{
            Com::CoTaskMemFree,
            Diagnostics::Debug::{GetThreadErrorMode, SEM_FAILCRITICALERRORS, SetThreadErrorMode},
        },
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
    pub drive: Option<Drive>,
}

pub struct Drive {
    pub letter: char,
    pub caption: String,
    space: Option<(u64, u64)>,
    // Dropping a removed drive also cancels delivery of its outstanding result.
    job: Option<Task<()>>,
}

impl Drive {
    /// Available and total bytes for the current user, accounting for quotas.
    pub fn capacity(&self) -> Option<(u64, u64)> {
        self.space
    }

    pub fn used_fraction(&self) -> Option<f32> {
        self.capacity()
            .map(|(free, total)| ((total - free) as f64 / total as f64) as f32)
    }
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
        drive: None,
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
            drive: None,
        });
    }
    out
}

fn sync_letters(places: &mut Vec<Place>, mask: u32) {
    let mut missing = mask;
    places.retain(|place| {
        let Some(drive) = &place.drive else {
            return true;
        };
        let bit = 1 << (drive.letter as u8 - b'A');
        missing &= !bit;
        mask & bit != 0
    });
    for (bit, letter) in ('A'..='Z').enumerate() {
        if missing & (1 << bit) != 0 {
            places.push(Place {
                icon: "\u{eda2}",
                name: format!("{letter}:   驱动器"),
                path: PathBuf::from(format!(r"{letter}:\")),
                drive: Some(Drive {
                    letter,
                    space: None,
                    caption: "正在读取…".into(),
                    job: None,
                }),
            });
        }
    }
    // Stable sort keeps quick access items in their original order.
    places.sort_by_key(|p| p.drive.as_ref().map(|d| d.letter));
}

fn update_drive(places: &mut [Place], letter: char, label: &str, space: Space) {
    for place in places {
        if let Some(drive) = &mut place.drive
            && drive.letter == letter
        {
            place.name = format!("{letter}:   {label}");
            drive.space = space.ok();
            drive.caption = match space {
                Ok((free, total)) => format!("可用 {} / {}", bytes(free), bytes(total)),
                Err(reason) => reason.into(),
            };
            break;
        }
    }
}

impl crate::Browser {
    pub fn refresh_drives(&mut self, cx: &mut Context<Self>) {
        let mask = unsafe { GetLogicalDrives() };
        if mask == 0 {
            return;
        }
        sync_letters(&mut self.shortcuts, mask);
        // Each volume updates independently. A slow removable device cannot
        // delay the system disk, and repeated F5 never queues duplicate reads.
        for drive in self.shortcuts.iter_mut().filter_map(|p| p.drive.as_mut()) {
            if drive.job.as_ref().is_some_and(|job| !job.is_ready()) {
                continue;
            }
            let letter = drive.letter;
            let worker = cx.background_spawn(async move { measure(letter) });
            drive.job = Some(cx.spawn(async move |this, cx| {
                let (label, space) = worker.await;
                let _ = this.update(cx, |this, cx| {
                    update_drive(&mut this.shortcuts, letter, &label, space);
                    cx.notify();
                });
            }));
        }
    }
}

pub(super) fn bytes(count: u64) -> String {
    let mut n = count as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        if n < 1023.5 || unit == "EiB" {
            return if n < 10. && unit != "B" {
                format!("{n:.2} {unit}")
            } else {
                format!("{n:.0} {unit}")
            };
        }
        n /= 1024.;
    }
    unreachable!()
}

type Space = Result<(u64, u64), &'static str>;

fn space(free: u64, total: u64) -> Space {
    if total == 0 || free > total {
        return Err("容量不可用");
    }
    Ok((free, total))
}

// Avoid media-insertion dialogs without changing error handling on the UI
// thread or on the next unrelated task scheduled on this worker.
struct RestoreMode(u32);
impl Drop for RestoreMode {
    fn drop(&mut self) {
        unsafe { SetThreadErrorMode(self.0, ptr::null_mut()) };
    }
}

fn measure(letter: char) -> (String, Space) {
    let mode = unsafe { GetThreadErrorMode() };
    if unsafe { SetThreadErrorMode(mode | SEM_FAILCRITICALERRORS, ptr::null_mut()) } == 0 {
        return ("驱动器".into(), Err("容量不可用"));
    }
    let _restore = RestoreMode(mode);
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    let kind = match unsafe { GetDriveTypeW(root.as_ptr()) } {
        DRIVE_FIXED => "本地磁盘",
        DRIVE_RAMDISK => "内存盘",
        DRIVE_REMOVABLE => "可移动磁盘",
        DRIVE_CDROM => return ("光驱".into(), Err("光盘驱动器")),
        DRIVE_REMOTE => return ("网络驱动器".into(), Err("网络位置")),
        _ => return ("驱动器".into(), Err("未就绪")),
    };
    let (mut free, mut total) = (0, 0);
    if unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, ptr::null_mut()) } == 0 {
        return (kind.into(), Err("未就绪"));
    }
    let mut raw = [0; 261];
    let ok = unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
            raw.as_mut_ptr(),
            raw.len() as u32,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            0,
        )
    };
    let n = raw.iter().position(|c| *c == 0).unwrap_or(raw.len());
    let name = if ok == 0 || n == 0 {
        kind.into()
    } else {
        String::from_utf16_lossy(&raw[..n])
    };
    (name, space(free, total))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotplug_keeps_shortcuts_and_measured_volumes_in_order() {
        let mut rows = vec![Place {
            icon: "",
            name: "主目录".into(),
            path: PathBuf::from(r"C:\Users"),
            drive: None,
        }];
        sync_letters(&mut rows, (1 << 3) | (1 << 25));
        update_drive(&mut rows, 'D', "数据", space(1 << 39, 1 << 40));
        sync_letters(&mut rows, (1 << 2) | (1 << 3));
        update_drive(&mut rows, 'Z', "已拔出", space(0, 100));
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].name, "主目录");
        assert_eq!(rows[1].path, PathBuf::from(r"C:\"));
        assert_eq!(rows[2].path, PathBuf::from(r"D:\"));
        assert!(rows[2].name.contains("数据"));
        let d = rows[2].drive.as_ref().unwrap();
        assert_eq!(d.caption, "可用 512 GiB / 1.00 TiB");
        assert_eq!(d.used_fraction(), Some(0.5));
    }

    #[test]
    fn meter_distinguishes_an_empty_volume_a_full_volume_and_absent_media() {
        let mut rows = Vec::new();
        sync_letters(&mut rows, 1 << 4);
        for (reading, expected) in [
            (space(100, 100), Some(0.0)),
            (space(25, 100), Some(0.75)),
            (space(0, 100), Some(1.0)),
            (space(0, 0), None),
            (space(101, 100), None),
            (Err("未就绪"), None),
        ] {
            update_drive(&mut rows, 'E', "可移动磁盘", reading);
            let drive = rows[0].drive.as_ref().unwrap();
            assert_eq!(drive.used_fraction(), expected);
            assert_eq!(drive.capacity(), reading.ok());
            if let Err(reason) = reading {
                assert_eq!(drive.caption, reason);
            }
        }
    }

    #[test]
    fn sizes_use_binary_units_from_single_files_to_volume_totals() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(1023), "1023 B");
        assert_eq!(bytes(1048575), "1.00 MiB");
        assert_eq!(bytes(1536), "1.50 KiB");
        assert_eq!(bytes(u64::MAX), "16 EiB");
    }
}
