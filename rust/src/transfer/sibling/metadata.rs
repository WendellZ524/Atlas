//! Metadata read from the locked source and restored through the owned staging handle.
use super::super::native;
use std::ffi::{OsStr, OsString, c_void};
use std::fs::{File, OpenOptions};
use std::io;
use std::mem::{MaybeUninit, size_of};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, HANDLE};
use windows_sys::Win32::Security::{
    ATTRIBUTE_SECURITY_INFORMATION, GetKernelObjectSecurity, GetSecurityDescriptorSacl,
};
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

const BASIC_FLAGS: u32 = FILE_ATTRIBUTE_READONLY
    | FILE_ATTRIBUTE_HIDDEN
    | FILE_ATTRIBUTE_SYSTEM
    | FILE_ATTRIBUTE_ARCHIVE
    | FILE_ATTRIBUTE_NORMAL
    | FILE_ATTRIBUTE_TEMPORARY
    | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationFile(
        handle: HANDLE,
        status: *mut IO_STATUS_BLOCK,
        info: *mut c_void,
        len: u32,
        class: i32,
    ) -> i32;
    fn RtlNtStatusToDosError(status: i32) -> u32;
}

fn has_eas(file: &File) -> io::Result<bool> {
    let mut status = MaybeUninit::uninit();
    let mut bytes = 0u32;
    // FileEaInformation returns one ULONG (EaSize).
    let result = unsafe {
        NtQueryInformationFile(
            file.as_raw_handle(),
            status.as_mut_ptr(),
            (&raw mut bytes).cast(),
            size_of::<u32>() as u32,
            7,
        )
    };
    if result < 0 {
        return Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(result) } as i32,
        ));
    }
    Ok(bytes != 0)
}

pub(super) fn basic(file: &File) -> io::Result<FILE_BASIC_INFO> {
    let mut result = MaybeUninit::<FILE_BASIC_INFO>::uninit();
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            result.as_mut_ptr().cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { result.assume_init() })
}

pub(super) fn set_basic(file: &File, value: &FILE_BASIC_INFO) -> io::Result<()> {
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileBasicInfo,
            (value as *const FILE_BASIC_INFO).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn restore_basic(file: &File, expected: &FILE_BASIC_INFO) -> io::Result<()> {
    set_basic(file, expected)?;
    let actual = basic(file)?;
    if (
        actual.FileAttributes,
        actual.CreationTime,
        actual.LastWriteTime,
        actual.LastAccessTime,
        actual.ChangeTime,
    ) != (
        expected.FileAttributes,
        expected.CreationTime,
        expected.LastWriteTime,
        expected.LastAccessTime,
        expected.ChangeTime,
    ) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "暂存文件的时间或属性不匹配",
        ));
    }
    Ok(())
}

pub(super) fn eligible(file: &File, info: &FILE_BASIC_INFO) -> io::Result<bool> {
    // Zero is a SetFileInformationByHandle sentinel. Compression, EFS, sparse,
    // reparse tags and EAs require an OS-assisted copy.
    Ok(info.FileAttributes & !BASIC_FLAGS == 0
        && [
            info.CreationTime,
            info.LastWriteTime,
            info.LastAccessTime,
            info.ChangeTime,
        ]
        .iter()
        .all(|stamp| *stamp > 0)
        && !has_eas(file)?
        && has_no_resource_attributes(file))
}

fn has_no_resource_attributes(file: &File) -> bool {
    // Request only the resource-attribute ACEs. A longer descriptor or any
    // unsuccessful query goes to CopyFileEx, which preserves resource attributes.
    let mut descriptor = [0usize; 32];
    let descriptor_ptr = descriptor.as_mut_ptr().cast();
    let mut required = 0;
    let mut acl = std::ptr::null_mut();
    let (mut present, mut defaulted) = (0, 0);
    unsafe {
        GetKernelObjectSecurity(
            file.as_raw_handle(),
            ATTRIBUTE_SECURITY_INFORMATION,
            descriptor_ptr,
            size_of_val(&descriptor) as u32,
            &mut required,
        ) != 0
            && GetSecurityDescriptorSacl(descriptor_ptr, &mut present, &mut acl, &mut defaulted)
                != 0
            && (present == 0 || acl.is_null() || (*acl).AceCount == 0)
    }
}

pub(super) fn stream_is_ordinary(file: &File) -> io::Result<bool> {
    Ok(basic(file)?.FileAttributes & !BASIC_FLAGS == 0)
}

#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Stream {
    suffix: OsString,
    pub(super) len: u64,
}

impl Stream {
    fn path(&self, base: &Path) -> PathBuf {
        let mut name = base.as_os_str().to_owned();
        name.push(&self.suffix);
        PathBuf::from(name)
    }

    pub(super) fn lock(&self, base: &Path, owner: &File) -> io::Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.path(base))?;
        if !native::same(owner, &file)? || file.metadata()?.len() != self.len {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "来源数据流标识或大小已变化",
            ));
        }
        Ok(file)
    }

    pub(super) fn create(&self, base: &Path, owner: &File) -> io::Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.path(base))?;
        if !native::same(owner, &file)? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "暂存数据流与自有文件标识不一致",
            ));
        }
        Ok(file)
    }
}

// None means the named streams exceed this path's bounded inventory or require
// native handling. Never build stream paths from an unchecked stream name.
pub(super) fn streams(file: &File) -> io::Result<Option<Vec<Stream>>> {
    let mut storage = vec![0u64; 64];
    loop {
        let bytes = storage.len() * size_of::<u64>();
        if unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileStreamInfo,
                storage.as_mut_ptr().cast(),
                bytes as u32,
            )
        } != 0
        {
            let data = unsafe { std::slice::from_raw_parts(storage.as_ptr().cast::<u8>(), bytes) };
            return parse_streams(data);
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_MORE_DATA as i32) {
            return Err(error);
        }
        if bytes >= 16 * 1024 * 1024 {
            return Ok(None);
        }
        storage.resize(storage.len() * 2, 0);
    }
}

fn parse_streams(mut data: &[u8]) -> io::Result<Option<Vec<Stream>>> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "无效的 NTFS 数据流清单");
    let mut streams = Vec::new();
    let stream_type = OsStr::new(":$DATA").encode_wide().collect::<Vec<_>>();
    let unnamed = OsStr::new("::$DATA").encode_wide().collect::<Vec<_>>();
    loop {
        let header = data.get(..24).ok_or_else(invalid)?;
        let next = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
        let name_bytes = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        let len = i64::from_le_bytes(header[8..16].try_into().unwrap());
        if len < 0 || name_bytes % 2 != 0 {
            return Err(invalid());
        }
        let end = 24usize.checked_add(name_bytes).ok_or_else(invalid)?;
        let name: Vec<u16> = data
            .get(24..end)
            .ok_or_else(invalid)?
            .chunks_exact(2)
            .map(|u| u16::from_le_bytes([u[0], u[1]]))
            .collect();
        if name != unnamed {
            let middle = name
                .strip_prefix(&[b':' as u16])
                .and_then(|rest| rest.strip_suffix(stream_type.as_slice()));
            if !middle
                .is_some_and(|s| !s.is_empty() && s.iter().all(|c| ![0, 47, 58, 92].contains(c)))
            {
                return Ok(None);
            }
            streams.push(Stream {
                suffix: OsString::from_wide(&name),
                len: len as u64,
            });
        }
        if next == 0 {
            break;
        }
        if next < end {
            return Err(invalid());
        }
        data = data.get(next..).ok_or_else(invalid)?;
    }
    streams.sort_unstable();
    Ok(Some(streams))
}
