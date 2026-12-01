//! Handle-relative enumeration. A verified directory owns the handle used for both
//! enumeration and opening child names. Every remote ancestor remains pinned against renames.
use std::cmp::Ordering;
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, RawHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

pub(super) const DIRECTORY: u32 = 0x10;
pub(super) const REPARSE: u32 = 0x400;
pub(super) const REPARSE_ENCOUNTERED: u32 = 4395;
pub(super) const CANCELLED: u32 = 1223;
const INVALID_DATA: u32 = 13;
const BUFFER_BYTES: usize = 64 * 1024;
pub(super) type Buffer = [u64; BUFFER_BYTES / 8];

#[repr(C)]
#[derive(Default)]
struct IoStatus {
    status: usize,
    information: usize,
}
#[repr(C)]
struct UnicodeName {
    length: u16,
    capacity: u16,
    text: *const u16,
}
#[repr(C)]
struct ObjectAttributes {
    length: u32,
    root: RawHandle,
    name: *const UnicodeName,
    flags: u32,
    security: *mut c_void,
    qos: *mut c_void,
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtOpenFile(
        handle: *mut RawHandle,
        access: u32,
        attributes: *const ObjectAttributes,
        ios: *mut IoStatus,
        share: u32,
        options: u32,
    ) -> i32;
    fn NtQueryDirectoryFile(
        handle: RawHandle,
        event: RawHandle,
        apc: *const c_void,
        context: *const c_void,
        ios: *mut IoStatus,
        buffer: *mut c_void,
        length: u32,
        class: u32,
        single: u8,
        pattern: *const c_void,
        restart: u8,
    ) -> i32;
    fn NtQueryVolumeInformationFile(
        handle: RawHandle,
        ios: *mut IoStatus,
        output: *mut c_void,
        length: u32,
        class: u32,
    ) -> i32;
    fn RtlNtStatusToDosError(status: i32) -> u32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFileInformationByHandleEx(
        handle: RawHandle,
        class: u32,
        data: *mut c_void,
        length: u32,
    ) -> i32;
    fn GetFileInformationByHandle(handle: RawHandle, data: *mut u32) -> i32;
    fn GetVolumeInformationByHandleW(
        handle: RawHandle,
        label: *mut u16,
        label_len: u32,
        serial: *mut u32,
        component: *mut u32,
        flags: *mut u32,
        filesystem: *mut u16,
        length: u32,
    ) -> i32;
    fn CompareStringOrdinal(
        a: *const u16,
        a_length: i32,
        b: *const u16,
        b_length: i32,
        ignore_case: i32,
    ) -> i32;
    fn GetVolumePathNameW(path: *const u16, mount: *mut u16, length: u32) -> i32;
    fn GetVolumeNameForVolumeMountPointW(mount: *const u16, volume: *mut u16, length: u32) -> i32;
    fn DeviceIoControl(
        handle: RawHandle,
        code: u32,
        input: *const c_void,
        input_size: u32,
        output: *mut c_void,
        output_size: u32,
        returned: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
}

pub(super) fn compare_folded(a: &[u16], b: &[u16]) -> Ordering {
    let result =
        unsafe { CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1) };
    if result == 0 {
        a.cmp(b)
    } else {
        result.cmp(&2)
    }
}

pub(super) fn open_root(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(0x81)
        .share_mode(3)
        .custom_flags(0x02000000 | 0x00200000)
        .open(path)
}

pub(super) fn check_directory(file: &File) -> Result<(), u32> {
    let mut tag = [0u32; 2];
    let attributes = unsafe {
        if GetFileInformationByHandleEx(file.as_raw_handle(), 9, tag.as_mut_ptr().cast(), 8) != 0 {
            tag[0]
        } else {
            let mut info = [0u32; 13]; // BY_HANDLE_FILE_INFORMATION
            if GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) == 0 {
                return Err(io::Error::last_os_error().raw_os_error().unwrap_or(1) as u32);
            }
            info[0]
        }
    };
    if attributes & REPARSE != 0 {
        Err(REPARSE_ENCOUNTERED)
    } else if attributes & DIRECTORY == 0 {
        Err(267)
    } else {
        Ok(())
    }
}

pub(super) fn local_ntfs(file: &File) -> bool {
    let mut ios = IoStatus::default();
    let mut device = [0u32; 2];
    let mut fs_name = [0u16; 32];
    unsafe {
        NtQueryVolumeInformationFile(
            file.as_raw_handle(),
            &mut ios,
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

pub(super) fn worker_count(path: &Path) -> usize {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    let count = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(4);
    let fallback = count.clamp(1, 4);
    let input: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut mount = vec![0u16; input.len().max(260) + 1];
    let mut volume = [0u16; 64];
    unsafe {
        if GetVolumePathNameW(input.as_ptr(), mount.as_mut_ptr(), mount.len() as u32) == 0
            || GetVolumeNameForVolumeMountPointW(mount.as_ptr(), volume.as_mut_ptr(), 64) == 0
        {
            return fallback;
        }
    }
    let Some(end) = volume.iter().position(|x| *x == 0) else {
        return fallback;
    };
    let name = volume[..end].strip_suffix(&[92]).unwrap_or(&volume[..end]);
    let Ok(handle) = OpenOptions::new()
        .access_mode(0)
        .share_mode(7)
        .open(OsString::from_wide(name))
    else {
        return fallback;
    };
    let query = [7u32, 0, 0]; // StorageDeviceSeekPenaltyProperty, PropertyStandardQuery
    let mut result = [0u32; 3];
    let mut returned = 0;
    unsafe {
        if DeviceIoControl(
            handle.as_raw_handle(),
            0x002d1400,
            query.as_ptr().cast(),
            12,
            result.as_mut_ptr().cast(),
            12,
            &mut returned,
            null_mut(),
        ) == 0
            || returned < 9
            || result[0] < 9
            || result[1] < 9
        {
            return fallback;
        }
    }
    match result[2] & 255 {
        0 => count.clamp(1, 8),
        1 => 1,
        _ => fallback,
    }
}

fn unsupported(error: u32) -> bool {
    matches!(error, 1 | 50 | 87 | 120 | 124)
}

pub(super) fn open_child(parent: &File, name: &[u16], local: bool) -> Result<File, u32> {
    if !valid_name(name) {
        return Err(123);
    }
    let bytes = (name.len() * 2) as u16;
    let text = UnicodeName {
        length: bytes,
        capacity: bytes,
        text: name.as_ptr(),
    };
    // Names came from exact enumeration, including case-sensitive NTFS/SMB directories.
    let mut attributes = ObjectAttributes {
        length: size_of::<ObjectAttributes>() as u32,
        root: parent.as_raw_handle(),
        name: &text,
        flags: 0x1000,
        security: null_mut(),
        qos: null_mut(),
    };
    loop {
        let strict_local = local && attributes.flags != 0;
        // OBJ_DONT_REPARSE checks the final entry atomically on local NTFS. Other
        // providers get a single component opened as the reparse point itself, then
        // checked through that handle. Share read/write pins this name until closed.
        let (access, options) = if strict_local {
            (0x100001, 0x4021)
        } else {
            (0x100081, 0x204020)
        };
        let mut child = null_mut();
        let mut ios = IoStatus::default();
        let status = unsafe { NtOpenFile(&mut child, access, &attributes, &mut ios, 3, options) };
        if status >= 0 {
            let child = unsafe { File::from_raw_handle(child) };
            if !strict_local {
                check_directory(&child)?;
            }
            return Ok(child);
        }
        let error = unsafe { RtlNtStatusToDosError(status) };
        if attributes.flags == 0 || !unsupported(error) {
            return Err(error);
        }
        attributes.flags = 0;
    }
}

fn valid_name(name: &[u16]) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name != [46]
        && name != [46, 46]
        && !name.iter().any(|c| matches!(*c, 0 | 47 | 58 | 92))
}

pub(super) fn enumerate(
    file: &File,
    buffer: &mut Buffer,
    cancel: &AtomicBool,
    mut visit: impl FnMut(&[u16], u32, u64),
) -> Result<(), u32> {
    let mut class = 1;
    let mut restart = 0;
    let mut requested = 4096;
    let mut received = false;
    loop {
        if cancel.load(AtomicOrdering::Relaxed) {
            return Err(CANCELLED);
        }
        let mut ios = IoStatus::default();
        let status = unsafe {
            NtQueryDirectoryFile(
                file.as_raw_handle(),
                null_mut(),
                null(),
                null(),
                &mut ios,
                buffer.as_mut_ptr().cast(),
                requested as u32,
                class,
                0,
                null(),
                restart,
            )
        } as u32;
        restart = 0;
        if status == 0x80000006 {
            return Ok(());
        }
        if requested < BUFFER_BYTES
            && ((status == 0x80000005 && !received) || (status == 0 && ios.information == 0))
        {
            requested = BUFFER_BYTES;
            restart = u8::from(!received);
            continue;
        }
        if status != 0 {
            let error = unsafe { RtlNtStatusToDosError(status as i32) };
            if !received && class < 3 && (status == 0xc0000003 || unsupported(error)) {
                class += 1;
                restart = 1;
                continue;
            }
            return if error == 18 || (!received && error == 2) {
                Ok(())
            } else {
                Err(error)
            };
        }
        let name_offset = match class {
            1 => 64,
            2 => 68,
            _ => 94,
        };
        let returned = ios.information;
        if !(name_offset..=requested).contains(&returned) {
            return Err(INVALID_DATA);
        }
        let data = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), returned) };
        parse_page(data, name_offset, &mut visit)?;
        received = true;
        if returned >= requested / 2 {
            requested = BUFFER_BYTES;
        }
    }
}

fn parse_page(
    data: &[u8],
    name_offset: usize,
    visit: &mut impl FnMut(&[u16], u32, u64),
) -> Result<(), u32> {
    if !(data.as_ptr() as usize).is_multiple_of(2) {
        return Err(INVALID_DATA);
    }
    let mut entry = data;
    loop {
        if entry.len() < name_offset {
            return Err(INVALID_DATA);
        }
        let u32_at = |at: usize| u32::from_le_bytes(entry[at..at + 4].try_into().unwrap());
        let next = u32_at(0) as usize;
        let name_len = u32_at(60) as usize;
        if name_len == 0
            || name_len % 2 != 0
            || name_len > entry.len() - name_offset
            || (next != 0
                && (next % 2 != 0
                    || next < name_offset + name_len
                    || next > entry.len() - name_offset))
        {
            return Err(INVALID_DATA);
        }
        // The query buffer is u64-aligned. Directory offsets and name offsets above
        // are even. Windows stores these UTF-16 code units in native endian order.
        let name = unsafe {
            std::slice::from_raw_parts(entry.as_ptr().add(name_offset).cast::<u16>(), name_len / 2)
        };
        if name != [46] && name != [46, 46] {
            if !valid_name(name) {
                return Err(INVALID_DATA);
            }
            let attributes = u32_at(56);
            let bytes = i64::from_le_bytes(entry[40..48].try_into().unwrap());
            if attributes & (DIRECTORY | REPARSE) == 0 && bytes < 0 {
                return Err(INVALID_DATA);
            }
            visit(name, attributes, bytes.max(0) as u64);
        }
        if next == 0 {
            return Ok(());
        }
        entry = &entry[next..];
    }
}
