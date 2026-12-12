use serde::{Deserialize, Serialize};
#[cfg(feature = "sibling-copy-lab")]
mod copy_media;
#[cfg(feature = "sibling-copy-lab")]
pub(crate) use copy_media::{CopyMedium, copy_medium, invalidate_copy_media, prepare_copy_media};
use std::{
    ffi::OsString,
    fs::OpenOptions,
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle, process::CommandExt},
    path::PathBuf,
    process::Command,
};

#[derive(Clone, Debug, Serialize)]
pub struct Volume {
    #[cfg(feature = "sibling-copy-lab")]
    #[serde(skip)]
    volume_path: String,
    #[cfg(feature = "sibling-copy-lab")]
    #[serde(skip)]
    copy_medium: CopyMedium,
    pub letter: String,
    pub label: String,
    pub file_system: String,
    pub model: String,
    pub bus: String,
    pub medium: String,
    pub size: u64,
    pub free: u64,
    pub details: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Input {
    #[cfg(feature = "sibling-copy-lab")]
    #[serde(default)]
    volume_path: String,
    letter: String,
    label: String,
    file_system: String,
    model: String,
    bus: String,
    size: u64,
    free: u64,
    members: Vec<Member>,
    disk_number: Option<u32>,
    partition: Option<u32>,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Member {
    model: String,
    bus: String,
    media: String,
    rpm: u64,
}

impl Member {
    fn rotates(&self) -> bool {
        // MSFT_PhysicalDisk uses UINT32_MAX for a rotating disk with unknown RPM.
        self.media == "HDD" || self.rpm > 0
    }
}

pub(crate) fn system_dir() -> Result<PathBuf, String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
    }
    let mut buf = [0; 32768];
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err("无法定位 Windows 系统目录".into());
    }
    Ok(PathBuf::from(OsString::from_wide(&buf[..n])))
}

pub(crate) fn local_ntfs(file: &std::fs::File) -> bool {
    use std::{ffi::c_void, mem::MaybeUninit, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::HANDLE, Storage::FileSystem::GetVolumeInformationByHandleW,
        System::IO::IO_STATUS_BLOCK,
    };
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryVolumeInformationFile(
            handle: HANDLE,
            ios: *mut IO_STATUS_BLOCK,
            output: *mut c_void,
            length: u32,
            class: u32,
        ) -> i32;
    }
    let mut ios = MaybeUninit::uninit();
    let mut device = [0u32; 2];
    let mut fs_name = [0u16; 32];
    unsafe {
        NtQueryVolumeInformationFile(
            file.as_raw_handle(),
            ios.as_mut_ptr(),
            device.as_mut_ptr().cast(),
            8,
            4,
        ) == 0
            && matches!(device[0], 7 | 8)
            && device[1] & 0x10 == 0
            && GetVolumeInformationByHandleW(
                file.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                fs_name.as_mut_ptr(),
                32,
            ) != 0
            && fs_name.starts_with(&[78, 84, 70, 83, 0])
    }
}
fn identify(letter: char, number: u32) -> Option<(String, String)> {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn DeviceIoControl(
            h: *mut c_void,
            code: u32,
            input: *const c_void,
            ilen: u32,
            output: *mut c_void,
            olen: u32,
            n: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
    }
    let handle = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(3)
        .open(format!(r"\\.\{letter}:"))
        .ok()?;
    let ioctl = |code: u32, req: &[u8], out: &mut [u8]| -> Option<usize> {
        let mut n = 0;
        let ok = unsafe {
            DeviceIoControl(
                handle.as_raw_handle(),
                code,
                req.as_ptr().cast(),
                req.len() as _,
                out.as_mut_ptr().cast(),
                out.len() as _,
                &mut n,
                std::ptr::null_mut(),
            )
        };
        (ok != 0).then_some(n as usize)
    };
    let mut id = [0u8; 12];
    if ioctl(0x2d1080, &[], &mut id)? < 12
        || u32::from_le_bytes(id[..4].try_into().ok()?) != 7
        || u32::from_le_bytes(id[4..8].try_into().ok()?) != number
    {
        return None;
    }
    let mut desc = [0u8; 1024];
    if ioctl(0x2d1400, &[0u8; 12], &mut desc)? < 32
        || u32::from_le_bytes(desc[28..32].try_into().ok()?) != 7
    {
        return None;
    }
    // SCSI_PASS_THROUGH, x64. The only allowed command is ATA IDENTIFY DEVICE, data in.
    let mut req = [0u8; 608];
    req[..2].copy_from_slice(&56u16.to_le_bytes());
    req[6] = 16;
    req[7] = 32;
    req[8] = 1;
    req[12..16].copy_from_slice(&512u32.to_le_bytes());
    req[16..20].copy_from_slice(&3u32.to_le_bytes());
    req[24..32].copy_from_slice(&96u64.to_le_bytes());
    req[32..36].copy_from_slice(&56u32.to_le_bytes());
    req[36] = 0x85;
    req[37] = 8;
    req[38] = 0x0e;
    req[42] = 1;
    req[50] = 0xec;
    let mut out = [0u8; 608];
    if ioctl(0x4d004, &req, &mut out)? != 608
        || out[2] != 0
        || out[12..16] != req[12..16]
        || out[24..32] != req[24..32]
    {
        return None;
    }
    let words = &out[96..];
    let config = u16::from_le_bytes([words[0], words[1]]);
    if config == 0
        || config & 0x8000 != 0
        || (words[510] == 0xa5 && words.iter().fold(0u8, |a, b| a.wrapping_add(*b)) != 0)
    {
        return None;
    }
    let name: Vec<_> = (0..40).map(|i| words[54 + (i ^ 1)]).collect();
    let name = std::str::from_utf8(&name)
        .ok()?
        .trim_end_matches('\0')
        .trim();
    if name.is_empty() || !name.bytes().all(|b| (32..=126).contains(&b)) {
        return None;
    }
    let medium = match u16::from_le_bytes([words[434], words[435]]) {
        1 => "SSD",
        0x401..=0xfffe => "HDD",
        _ => "未知",
    };
    Some((name.into(), medium.into()))
}
fn storage_volumes() -> Result<Vec<Volume>, String> {
    let ps = system_dir()?.join(r"WindowsPowerShell\v1.0\powershell.exe");
    let script = include_str!("../../src/Atlas/Storage/ReadVolumes.ps1");
    let mut child = Command::new(ps)
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            script,
        ])
        .creation_flags(0x08000000)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    fn read(
        mut input: impl std::io::Read + Send + 'static,
    ) -> std::thread::JoinHandle<std::io::Result<Vec<u8>>> {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            input.read_to_end(&mut b)?;
            Ok(b)
        })
    }
    let output = read(child.stdout.take().unwrap());
    let error = read(child.stderr.take().unwrap());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(25);
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Windows 存储查询超时".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let stderr = error
        .join()
        .map_err(|_| "存储错误输出读取失败")?
        .map_err(|e| e.to_string())?;
    let stdout = output
        .join()
        .map_err(|_| "存储输出读取失败")?
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(String::from_utf8_lossy(&stderr).trim().to_owned());
    }
    let rows: Vec<Input> = serde_json::from_slice(&stdout).map_err(|e| e.to_string())?;
    let mut volumes = Vec::new();
    for r in rows {
        #[cfg(feature = "sibling-copy-lab")]
        let copy_medium = CopyMedium::from_members(&r.bus, &r.members);
        let mut medium = match (r.size, r.bus.as_str(), r.members.as_slice()) {
            (0, _, _) => "无可用卷",
            (_, "Spaces", _) => "存储空间",
            (_, _, [m]) if m.rotates() => "HDD",
            (_, _, [m]) => match m.media.as_str() {
                "SSD" => "SSD",
                "SCM" => "SCM",
                _ => "未知",
            },
            _ => "未知",
        }
        .to_string();
        let mut model = r.model;
        let mut details = format!(
            "磁盘 {} · 分区 {}",
            r.disk_number
                .map(|x| x.to_string())
                .unwrap_or_else(|| "—".into()),
            r.partition
                .map(|x| x.to_string())
                .unwrap_or_else(|| "—".into())
        );
        for m in &r.members {
            details.push_str(&format!("\n{} · {} · {}", m.model, m.bus, m.media))
        }
        if r.bus == "USB" && medium == "未知" {
            if let (Some(d), Some(n)) = (
                r.letter.chars().next().filter(char::is_ascii_alphabetic),
                r.disk_number,
            ) {
                if let Some((m, kind)) = identify(d, n) {
                    details.push_str(&format!("\nATA IDENTIFY · USB 转接器 {model}"));
                    model = m;
                    medium = kind
                }
            }
        }
        volumes.push(Volume {
            #[cfg(feature = "sibling-copy-lab")]
            volume_path: r.volume_path,
            #[cfg(feature = "sibling-copy-lab")]
            copy_medium,
            letter: r.letter,
            label: r.label,
            file_system: r.file_system,
            model,
            bus: r.bus,
            medium,
            size: r.size,
            free: r.free,
            details,
        });
    }
    volumes.sort_by(|a, b| a.letter.cmp(&b.letter));
    Ok(volumes)
}
/// Retain basic volume navigation if the Windows Storage provider is unavailable.
pub fn volumes() -> Result<Vec<Volume>, String> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };
    let reason = match storage_volumes() {
        Ok(v) => return Ok(v),
        Err(e) => e,
    };
    let mask = unsafe { GetLogicalDrives() };
    if mask == 0 {
        return Err(reason);
    }
    let mut rows = Vec::new();
    for (i, d) in ('A'..='Z').enumerate() {
        if mask & (1 << i) == 0 {
            continue;
        }
        let root: Vec<u16> = format!("{d}:\\")
            .trim_end_matches('\\')
            .encode_utf16()
            .chain([92, 0])
            .collect();
        let mut fs = [0u16; 64];
        let mut label = [0u16; 261];
        let mut size = 0;
        let mut free = 0;
        if unsafe { GetDriveTypeW(root.as_ptr()) } != 4 {
            unsafe {
                GetVolumeInformationW(
                    root.as_ptr(),
                    label.as_mut_ptr(),
                    label.len() as _,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    fs.as_mut_ptr(),
                    fs.len() as _,
                );
                GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut size, std::ptr::null_mut());
            }
        }
        let decode = |s: &[u16]| {
            String::from_utf16_lossy(&s[..s.iter().position(|x| *x == 0).unwrap_or(s.len())])
        };
        rows.push(Volume {
            #[cfg(feature = "sibling-copy-lab")]
            volume_path: String::new(),
            #[cfg(feature = "sibling-copy-lab")]
            copy_medium: CopyMedium::Unknown,
            letter: d.to_string(),
            label: decode(&label),
            file_system: decode(&fs),
            model: String::new(),
            bus: String::new(),
            medium: "未知".into(),
            size,
            free,
            details: format!("仅显示基本卷信息 · {reason}"),
        });
    }
    Ok(rows)
}
