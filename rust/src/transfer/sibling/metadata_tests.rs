use super::*;
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::hash::{BuildHasher, RandomState};
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use windows_sys::Win32::Storage::FileSystem::*;

struct Fixture {
    root: PathBuf,
    src: PathBuf,
    out: PathBuf,
}

fn stream(base: &Path, name: &str) -> PathBuf {
    let mut path = OsString::from(base);
    path.push(format!(":{name}"));
    PathBuf::from(path)
}

impl Fixture {
    fn create() -> io::Result<Self> {
        let root = std::env::temp_dir().join(format!(
            "atlas-meta-{:016x}",
            RandomState::new().hash_one(std::process::id())
        ));
        fs::create_dir(&root)?;
        let f = Self {
            src: root.join("source.bin"),
            out: root.join("output.bin"),
            root,
        };
        fs::write(&f.src, b"main")?;
        fs::write(
            stream(&f.src, "Zone.Identifier"),
            b"[ZoneTransfer]\r\nZoneId=3",
        )?;
        fs::write(stream(&f.src, "记录"), [0u8, 255, 128, 18])?;
        fs::write(stream(&f.src, "empty"), [])?;
        let handle = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES)
            .open(&f.src)?;
        let mut info = metadata::basic(&handle)?;
        info.CreationTime = 132000000000000001;
        info.LastWriteTime = 132000000000000002;
        info.LastAccessTime = 132000000000000003;
        info.ChangeTime = 132000000000000004;
        info.FileAttributes = FILE_ATTRIBUTE_ARCHIVE
            | FILE_ATTRIBUTE_HIDDEN
            | FILE_ATTRIBUTE_SYSTEM
            | FILE_ATTRIBUTE_READONLY
            | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED;
        metadata::set_basic(&handle, &info)?;
        Ok(f)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for entry in fs::read_dir(&self.root).unwrap().flatten() {
            let path = entry.path();
            if let Ok(handle) = OpenOptions::new()
                .access_mode(FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES)
                .open(&path)
            {
                let mut info = metadata::basic(&handle).unwrap();
                info.FileAttributes = FILE_ATTRIBUTE_NORMAL;
                metadata::set_basic(&handle, &info).unwrap();
            }
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir(&self.root).unwrap();
    }
}

#[test]
fn restores_named_streams_and_basic_information_on_disk() -> io::Result<()> {
    let fixture = Fixture::create()?;
    let before = metadata::basic(&File::open(&fixture.src)?)?;
    assert_eq!(
        copy_fixture_file(
            &fixture.src,
            &fixture.out,
            true,
            &AtomicBool::new(false),
            |_, _| {}
        )?,
        4
    );
    let after = metadata::basic(&File::open(&fixture.out)?)?;
    assert_eq!(before.CreationTime, after.CreationTime);
    assert_eq!(before.LastWriteTime, after.LastWriteTime);
    assert_eq!(before.LastAccessTime, after.LastAccessTime);
    assert_eq!(before.ChangeTime, after.ChangeTime);
    assert_eq!(before.FileAttributes, after.FileAttributes);
    for name in ["Zone.Identifier", "记录", "empty"] {
        assert_eq!(
            fs::read(stream(&fixture.src, name))?,
            fs::read(stream(&fixture.out, name))?
        );
    }
    Ok(())
}

#[test]
fn restore_without_archive_after_rename_and_handle_close() -> io::Result<()> {
    let fixture = Fixture::create()?;
    let handle = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES)
        .open(&fixture.src)?;
    let mut info = metadata::basic(&handle)?;
    info.FileAttributes = FILE_ATTRIBUTE_NORMAL;
    metadata::set_basic(&handle, &info)?;
    drop(handle);
    let src_file = File::options().write(true).open(&fixture.src)?;
    src_file.set_len(0)?;
    drop(src_file);
    let handle = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES)
        .open(&fixture.src)?;
    metadata::set_basic(&handle, &info)?;
    drop(handle);
    copy_fixture_file(
        &fixture.src,
        &fixture.out,
        true,
        &AtomicBool::new(false),
        |_, _| {},
    )?;
    let after = metadata::basic(&File::open(&fixture.out)?)?;
    assert_eq!(after.FileAttributes, FILE_ATTRIBUTE_NORMAL);
    assert_eq!(after.LastAccessTime, info.LastAccessTime);
    Ok(())
}

#[test]
fn cancellation_after_restoring_readonly_removes_stage() -> io::Result<()> {
    let fixture = Fixture::create()?;
    let cancel = AtomicBool::new(false);
    let result = copy_fixture_file(&fixture.src, &fixture.out, true, &cancel, |phase, _| {
        if phase == CopyPhase::BeforePublish {
            cancel.store(true, Ordering::Relaxed);
        }
    });
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
    assert_eq!(fs::read_dir(&fixture.root)?.count(), 1);
    Ok(())
}
