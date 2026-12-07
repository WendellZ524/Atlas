//! Opt-in handle-owned same-directory staging on local NTFS.
mod check;
mod metadata;
#[cfg(test)]
mod metadata_tests;
mod stage;

use super::native;
pub use check::run_check;
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CopyPhase {
    Copying,
    Verifying,
    BeforePublish,
    Published,
}

#[derive(Debug)]
enum StageError {
    TargetExists(io::Error),
    Cleanup {
        primary: io::Error,
        cleanup: io::Error,
        path: PathBuf,
    },
}

impl fmt::Display for StageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TargetExists(error) => error.fmt(f),
            Self::Cleanup {
                primary,
                cleanup,
                path,
            } => write!(
                f,
                "{primary}。清理自有文件失败（{}）：{cleanup}",
                path.display()
            ),
        }
    }
}

impl std::error::Error for StageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::TargetExists(error) | Self::Cleanup { primary: error, .. } => Some(error),
        }
    }
}

fn target_exists(error: io::Error) -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        StageError::TargetExists(error),
    )
}

fn stage_error(error: &io::Error) -> Option<&StageError> {
    error.get_ref()?.downcast_ref()
}

pub(super) fn is_target_conflict(error: &io::Error) -> bool {
    matches!(stage_error(error), Some(StageError::TargetExists(_)))
}

pub(super) fn is_cleanup_failure(error: &io::Error) -> bool {
    matches!(stage_error(error), Some(StageError::Cleanup { .. }))
}

pub(super) fn copy_fixture_file(
    source: &Path,
    target: &Path,
    verify: bool,
    cancel: &AtomicBool,
    observe: impl FnMut(CopyPhase, u64),
) -> io::Result<u64> {
    let mut file = native::lock_source(source)?;
    try_copy_file(source, &mut file, target, verify, cancel, observe)?.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "fixture outside NTFS copy scope",
        )
    })
}

/// A fallback is returned only during preflight, before creating any stage or
/// consuming the locked default data stream. The job reports default data bytes.
pub(super) fn try_copy_file(
    source_path: &Path,
    source: &mut File,
    target: &Path,
    verify: bool,
    cancel: &AtomicBool,
    mut observe: impl FnMut(CopyPhase, u64),
) -> io::Result<Option<u64>> {
    check_cancel(cancel)?;
    native::check_path(source_path)?;
    native::check_path(target)?;
    let leaf = target.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let parent = target.parent().ok_or(io::ErrorKind::InvalidInput)?;
    match fs::symlink_metadata(target) {
        Ok(_) => return Err(target_exists(io::ErrorKind::AlreadyExists.into())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let basic = metadata::basic(source)?;
    if !metadata::eligible(source, &basic)? {
        return Ok(None);
    }
    let Some(streams) = metadata::streams(source)? else {
        return Ok(None);
    };
    let mut locked_streams = Vec::with_capacity(streams.len());
    for stream in &streams {
        check_cancel(cancel)?;
        let handle = stream.lock(source_path, source)?;
        if !metadata::stream_is_ordinary(&handle)? {
            return Ok(None);
        }
        locked_streams.push((stream, handle));
    }
    let mut stage = stage::OwnedStage::create(parent)?;
    let result = (|| {
        let suppress = windows_sys::Win32::Storage::FileSystem::FILE_BASIC_INFO {
            CreationTime: 0,
            LastAccessTime: -1,
            LastWriteTime: -1,
            ChangeTime: -1,
            FileAttributes: 0,
        };
        metadata::set_basic(stage.file(), &suppress)?;
        let mut output_streams = Vec::with_capacity(streams.len());
        let mut buffer = vec![0; 128 * 1024];
        let bytes = copy_stream(
            source,
            stage.file(),
            &mut buffer,
            verify,
            cancel,
            &mut observe,
        )?;
        for (stream, input) in &mut locked_streams {
            check_cancel(cancel)?;
            let mut output = stage.open_stream(stream)?;
            metadata::set_basic(&output, &suppress)?;
            // The transfer job's byte total is the default stream length. Named
            // streams have the same cancellation and digest checks.
            if copy_stream(
                input,
                &mut output,
                &mut buffer,
                verify,
                cancel,
                &mut |phase, _| observe(phase, bytes),
            )? != stream.len
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "命名流字节数不匹配",
                ));
            }
            output_streams.push(output);
        }
        if metadata::streams(source)?.as_ref() != Some(&streams)
            || metadata::streams(stage.file())?.as_ref() != Some(&streams)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "来源或暂存文件的数据流清单发生变化",
            ));
        }
        metadata::restore_basic(stage.file(), &basic)?;
        observe(CopyPhase::BeforePublish, bytes);
        check_cancel(cancel)?;
        stage.publish(leaf, output_streams, &basic)?;
        Ok(bytes)
    })();
    match result {
        Ok(bytes) => {
            observe(CopyPhase::Published, bytes);
            Ok(Some(bytes))
        }
        Err(primary) => Err(stage.discard_after_error(primary)),
    }
}

fn copy_stream(
    source: &mut File,
    destination: &mut File,
    buffer: &mut [u8],
    verify: bool,
    cancel: &AtomicBool,
    observe: &mut impl FnMut(CopyPhase, u64),
) -> io::Result<u64> {
    let mut expected = verify.then(Sha256::new);
    observe(CopyPhase::Copying, 0);
    let bytes = read_chunks(source, buffer, cancel, |chunk, copied| {
        destination.write_all(chunk)?;
        if let Some(hash) = &mut expected {
            hash.update(chunk);
        }
        observe(CopyPhase::Copying, copied);
        Ok(())
    })?;
    if let Some(expected) = expected {
        observe(CopyPhase::Verifying, 0);
        destination.rewind()?;
        let mut actual = Sha256::new();
        read_chunks(destination, buffer, cancel, |chunk, verified| {
            actual.update(chunk);
            observe(CopyPhase::Verifying, verified);
            Ok(())
        })?;
        if actual.finalize() != expected.finalize() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "SHA-256 校验失败",
            ));
        }
    }
    Ok(bytes)
}

fn check_cancel(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    Ok(())
}

fn read_chunks(
    file: &mut File,
    buffer: &mut [u8],
    cancel: &AtomicBool,
    mut consume: impl FnMut(&[u8], u64) -> io::Result<()>,
) -> io::Result<u64> {
    let mut bytes = 0;
    loop {
        check_cancel(cancel)?;
        let read = file.read(buffer)?;
        if read == 0 {
            return Ok(bytes);
        }
        bytes += read as u64;
        consume(&buffer[..read], bytes)?;
    }
}
