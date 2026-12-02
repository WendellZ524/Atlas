//! A filesystem check with generated inputs. On failure, leave the fixture for inspection.
use super::{CopyPhase, copy_fixture_file};
use crate::transfer::native::{self, Anchor};
use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::GENERIC_READ;
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_LIST_DIRECTORY, FILE_SHARE_READ, FILE_SHARE_WRITE, FileDispositionInfo, GetDriveTypeW,
    GetVolumeInformationW, GetVolumePathNameW, SetFileInformationByHandle,
};
use windows_sys::Win32::System::Com::CoCreateGuid;
use windows_sys::core::GUID;

const SENTINEL: &[u8] = b"created by the scenario";

fn require(ok: bool, message: &str) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::Error::other(message))
    }
}

fn require_local_ntfs(parent: &Path) -> io::Result<()> {
    let path: Vec<u16> = parent.as_os_str().encode_wide().chain([0]).collect();
    let mut mount = vec![0u16; path.len().max(260) + 1];
    if unsafe { GetVolumePathNameW(path.as_ptr(), mount.as_mut_ptr(), mount.len() as u32) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // DRIVE_REMOVABLE and DRIVE_FIXED are the supported local disk types.
    require(
        matches!(unsafe { GetDriveTypeW(mount.as_ptr()) }, 2 | 3),
        "fixture parent must be on a local disk",
    )?;
    let mut name = [0u16; 32];
    if unsafe {
        GetVolumeInformationW(
            mount.as_ptr(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            name.as_mut_ptr(),
            name.len() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    require(
        name.starts_with(&[78, 84, 70, 83, 0]),
        "fixture parent must be on NTFS",
    )
}

fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    File::create_new(path)?.write_all(bytes)
}

// Verify and remove through the same exclusive handle. An unexpected entry is left intact.
fn check_and_remove(path: &Path, expected: &[u8]) -> io::Result<()> {
    let file = OpenOptions::new()
        .access_mode(GENERIC_READ | DELETE)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = file.metadata()?;
    require(
        meta.is_file()
            && !native::linked(&meta)
            && !native::multiple_links(&file)?
            && meta.len() == expected.len() as u64,
        "unexpected fixture file type, links or length",
    )?;
    let mut bytes = Vec::with_capacity(expected.len());
    (&file).read_to_end(&mut bytes)?;
    require(bytes == expected, "unexpected fixture file contents")?;
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            std::ptr::from_ref(&disposition).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

struct Fixture {
    dir: PathBuf,
    source: PathBuf,
    target: PathBuf,
    payload: Vec<u8>,
}

impl Fixture {
    fn entries(&self) -> io::Result<BTreeSet<PathBuf>> {
        fs::read_dir(&self.dir)?
            .map(|entry| entry.map(|e| e.path()))
            .collect()
    }

    fn expect_entries(&self, others: &[&Path]) -> io::Result<()> {
        let expected = std::iter::once(self.source.clone())
            .chain(others.iter().map(|p| p.to_path_buf()))
            .collect();
        let actual = self.entries()?;
        if actual != expected {
            return Err(io::Error::other(format!(
                "expected {expected:?}, found {actual:?}"
            )));
        }
        Ok(())
    }

    fn success(&self, verify: bool) -> io::Result<()> {
        let mut verified = false;
        let bytes = copy_fixture_file(
            &self.source,
            &self.target,
            verify,
            &AtomicBool::new(false),
            |phase| verified |= phase == CopyPhase::Verifying,
        )?;
        self.expect_entries(&[&self.target])?;
        require(
            bytes == self.payload.len() as u64,
            "returned length differed from fixture",
        )?;
        require(
            verified == verify,
            "verification phase did not match request",
        )?;
        check_and_remove(&self.target, &self.payload)
    }

    fn cancellation(&self, at: CopyPhase) -> io::Result<()> {
        let cancel = AtomicBool::new(false);
        let result = copy_fixture_file(&self.source, &self.target, true, &cancel, |phase| {
            if phase == at {
                cancel.store(true, Ordering::Relaxed);
            }
        });
        require(
            matches!(result, Err(ref e) if e.kind() == io::ErrorKind::Interrupted),
            &format!("cancellation at {at:?} returned {result:?}"),
        )?;
        self.expect_entries(&[])
    }

    fn late_target(&self) -> io::Result<()> {
        let mut created = None;
        let result = copy_fixture_file(
            &self.source,
            &self.target,
            false,
            &AtomicBool::new(false),
            |phase| {
                if phase == CopyPhase::BeforePublish {
                    created = Some(write_new(&self.target, SENTINEL));
                }
            },
        );
        created.ok_or_else(|| io::Error::other("missing BeforePublish phase"))??;
        require(
            matches!(result, Err(ref e) if e.kind() == io::ErrorKind::AlreadyExists),
            &format!("late target returned {result:?}"),
        )?;
        self.expect_entries(&[&self.target])?;
        check_and_remove(&self.target, SENTINEL)
    }

    fn staged_name(&self) -> io::Result<PathBuf> {
        let mut entries = self.entries()?;
        require(
            entries.remove(&self.source) && entries.len() == 1 && !entries.contains(&self.target),
            "expected only source and one sibling staging entry before publish",
        )?;
        Ok(entries.pop_first().unwrap())
    }

    fn reuse_name(&self) -> io::Result<()> {
        let mut stage = None;
        let mut recreated = None;
        let bytes = copy_fixture_file(
            &self.source,
            &self.target,
            true,
            &AtomicBool::new(false),
            |phase| match phase {
                CopyPhase::BeforePublish => stage = Some(self.staged_name()),
                CopyPhase::Published => {
                    if let Some(Ok(path)) = &stage {
                        recreated = Some(write_new(path, SENTINEL));
                    }
                }
                _ => (),
            },
        )?;
        let old_name = stage.ok_or_else(|| io::Error::other("missing BeforePublish phase"))??;
        recreated.ok_or_else(|| io::Error::other("missing Published phase"))??;
        self.expect_entries(&[&self.target, &old_name])?;
        require(
            bytes == self.payload.len() as u64,
            "returned length differed after old name reuse",
        )?;
        check_and_remove(&old_name, SENTINEL)?;
        check_and_remove(&self.target, &self.payload)
    }

    fn run(&self) -> io::Result<()> {
        write_new(&self.source, &self.payload)?;
        for verify in [false, true] {
            self.success(verify)?;
            println!("PASS copy (verify={verify})");
        }
        for phase in [
            CopyPhase::Copying,
            CopyPhase::Verifying,
            CopyPhase::BeforePublish,
        ] {
            self.cancellation(phase)?;
            println!("PASS cancel at {phase:?}");
        }
        self.late_target()?;
        println!("PASS late target survives collision");
        self.reuse_name()?;
        println!("PASS old staging name reused after publication");
        self.expect_entries(&[])?;
        check_and_remove(&self.source, &self.payload)
    }
}

/// Runs the sibling-copy scenarios in a fresh directory on a local NTFS volume.
pub fn run_check(parent: &Path) -> io::Result<()> {
    let parent = fs::canonicalize(parent)?;
    let mut anchor = Anchor::default();
    anchor.hold(&parent)?;
    require_local_ntfs(&parent)?;
    let mut id = GUID::from_u128(0);
    require(
        unsafe { CoCreateGuid(&mut id) } == 0,
        "could not generate fixture identifier",
    )?;
    let dir = parent.join(format!(
        "atlas-sibling-check-{:08x}{:04x}{:04x}{:016x}",
        id.data1,
        id.data2,
        id.data3,
        u64::from_be_bytes(id.data4)
    ));
    fs::create_dir(&dir)?;
    let fixture = Fixture {
        source: dir.join("generated-source.bin"),
        target: dir.join("published.bin"),
        dir,
        payload: (0..1_048_593).map(|n| (n % 251) as u8).collect(),
    };
    let result = (|| {
        let guard = OpenOptions::new()
            .access_mode(FILE_LIST_DIRECTORY)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&fixture.dir)?;
        let meta = guard.metadata()?;
        require(
            meta.is_dir() && !native::linked(&meta),
            "unexpected fixture directory",
        )?;
        fixture.run()?;
        drop(guard);
        fs::remove_dir(&fixture.dir)
    })();
    result.map_err(|e| io::Error::new(e.kind(), format!("fixture {}: {e}", fixture.dir.display())))
}

#[cfg(test)]
#[test]
fn sibling_file_scenarios_on_local_ntfs() {
    run_check(&std::env::temp_dir()).unwrap();
}
