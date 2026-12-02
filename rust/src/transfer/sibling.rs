//! Experimental checks for same-directory staging on generated NTFS fixtures.
mod check;
mod stage;

use super::native;
pub use check::run_check;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CopyPhase {
    Copying,
    Verifying,
    BeforePublish,
    Published,
}

pub(super) fn copy_fixture_file(
    source: &Path,
    target: &Path,
    verify: bool,
    cancel: &AtomicBool,
    mut observe: impl FnMut(CopyPhase, u64),
) -> io::Result<u64> {
    check_cancel(cancel)?;
    native::check_path(source)?;
    native::check_path(target)?;
    let leaf = target.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let parent = target.parent().ok_or(io::ErrorKind::InvalidInput)?;
    match fs::symlink_metadata(target) {
        Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut source = native::lock_source(source)?;
    let mut stage = stage::OwnedStage::create(parent)?;
    let result = (|| {
        let mut digest = verify.then(Sha256::new);
        let mut buffer = vec![0; 128 * 1024];
        observe(CopyPhase::Copying, 0);
        let bytes = read_chunks(&mut source, &mut buffer, cancel, |chunk, copied| {
            stage.file().write_all(chunk)?;
            if let Some(hash) = &mut digest {
                hash.update(chunk);
            }
            observe(CopyPhase::Copying, copied);
            Ok(())
        })?;
        if let Some(expected) = digest {
            observe(CopyPhase::Verifying, 0);
            let staged = stage.file();
            staged.rewind()?;
            let mut actual = Sha256::new();
            read_chunks(staged, &mut buffer, cancel, |chunk, verified| {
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
        observe(CopyPhase::BeforePublish, bytes);
        check_cancel(cancel)?;
        stage.publish(leaf)?;
        Ok(bytes)
    })();
    match result {
        Ok(bytes) => {
            observe(CopyPhase::Published, bytes);
            Ok(bytes)
        }
        Err(primary) => match stage.discard() {
            Ok(()) => Err(primary),
            Err(cleanup) => Err(io::Error::new(
                primary.kind(),
                format!("{primary}。清理自有暂存文件失败：{cleanup}"),
            )),
        },
    }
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
