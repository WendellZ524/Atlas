use super::super::native;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::hash::{BuildHasher, RandomState};
use std::io;
use std::mem::{offset_of, size_of, size_of_val};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::ptr;
use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_LIST_DIRECTORY, FILE_RENAME_INFO, FILE_SHARE_READ, FILE_SHARE_WRITE, FileDispositionInfo,
    FileRenameInfo, SetFileInformationByHandle,
};

pub(super) struct OwnedStage {
    // Some only while the private object is eligible for discard.
    file: Option<File>,
    path: PathBuf,
    _directories: Vec<File>,
}

impl OwnedStage {
    pub(super) fn create(parent: &Path) -> io::Result<Self> {
        native::check_path(parent)?;
        let mut ancestors: Vec<_> = parent.ancestors().collect();
        ancestors.reverse();
        let mut directories = Vec::with_capacity(ancestors.len());
        for directory in ancestors {
            // Request a share-checked access right and omit delete sharing at every level.
            let handle = OpenOptions::new()
                .access_mode(FILE_LIST_DIRECTORY)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(directory)?;
            let metadata = handle.metadata()?;
            if !metadata.is_dir() || native::linked(&metadata) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "暂存路径含有重解析点或非目录",
                ));
            }
            directories.push(handle);
        }
        // Resolve while the entire directory chain is pinned. Both CREATE_NEW and
        // FileRenameInfo use this absolute parent until the operation finishes.
        let parent = fs::canonicalize(parent)?;
        let random = RandomState::new();
        for attempt in 0..128 {
            let id = random.hash_one(attempt);
            let path = parent.join(format!(".atlas-{id:016x}.partial"));
            match OpenOptions::new()
                .write(true)
                .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
                .share_mode(0)
                .create_new(true)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&path)
            {
                Ok(file) => {
                    return Ok(Self {
                        file: Some(file),
                        path,
                        _directories: directories,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    /// Only available between creation and a successful publish or discard.
    pub(super) fn file(&mut self) -> &mut File {
        self.file.as_mut().expect("stage has already finished")
    }

    pub(super) fn open_stream(&self, stream: &super::metadata::Stream) -> io::Result<File> {
        let owner = self.file.as_ref().ok_or(io::ErrorKind::InvalidInput)?;
        stream.create(&self.path, owner)
    }

    pub(super) fn publish(
        &mut self,
        leaf: &OsStr,
        streams: Vec<File>,
        basic: &windows_sys::Win32::Storage::FileSystem::FILE_BASIC_INFO,
    ) -> io::Result<()> {
        let file = self.file.as_ref().ok_or(io::ErrorKind::InvalidInput)?;
        if Path::new(leaf).file_name() != Some(leaf) || leaf.encode_wide().count() > 255 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let target = self.path.with_file_name(leaf);
        native::check_path(&target)?;
        let name: Vec<u16> = target.as_os_str().encode_wide().chain(Some(0)).collect();
        let name_bytes = size_of_val(name.as_slice());
        let bytes = (offset_of!(FILE_RENAME_INFO, FileName) + name_bytes)
            .max(size_of::<FILE_RENAME_INFO>());
        let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let info = storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        // The zeroed, handle-aligned allocation includes the UTF-16 tail and its terminator.
        let ok = unsafe {
            (*info).Anonymous.ReplaceIfExists = 0;
            (*info).RootDirectory = ptr::null_mut();
            (*info).FileNameLength = (name_bytes - size_of::<u16>()) as u32;
            ptr::copy_nonoverlapping(
                name.as_ptr(),
                ptr::addr_of_mut!((*info).FileName).cast::<u16>(),
                name.len(),
            );
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FileRenameInfo,
                info.cast(),
                bytes as u32,
            )
        };
        if ok == 0 {
            let error = io::Error::last_os_error();
            return Err(if error.kind() == io::ErrorKind::AlreadyExists {
                super::target_exists(error)
            } else {
                error
            });
        }
        self.path = target;
        // NTFS rename queues an Archive bit update on close. Reassert the
        // source values after the rename, with the owned base handle still
        // exclusive. Finalization errors go through by-handle discard.
        drop(streams);
        super::metadata::restore_basic(file, basic)?;
        self.file.take();
        Ok(())
    }

    pub(super) fn discard_after_error(&mut self, primary: io::Error) -> io::Error {
        match self.discard() {
            Ok(()) => primary,
            Err(cleanup) => io::Error::new(
                primary.kind(),
                super::StageError::Cleanup {
                    primary,
                    cleanup,
                    path: self.path.clone(),
                },
            ),
        }
    }

    pub(super) fn discard(&mut self) -> io::Result<()> {
        let Some(file) = self.file.as_ref() else {
            return Ok(());
        };
        if let Err(error) = mark_for_deletion(file) {
            let mut basic = super::metadata::basic(file)?;
            if basic.FileAttributes
                & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_READONLY
                == 0
            {
                return Err(error);
            }
            basic.FileAttributes &=
                !windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_READONLY;
            if basic.FileAttributes == 0 {
                basic.FileAttributes =
                    windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
            }
            super::metadata::set_basic(file, &basic)?;
            mark_for_deletion(file)?;
        }
        self.file.take();
        Ok(())
    }
}

pub(super) fn mark_for_deletion(file: &File) -> io::Result<()> {
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            ptr::from_ref(&disposition).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

impl Drop for OwnedStage {
    fn drop(&mut self) {
        let _ = self.discard();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::hash::{BuildHasher, RandomState};
    use std::io::Write;

    #[test]
    fn canceled_job_reports_failed_discard_and_its_path() -> io::Result<()> {
        use crate::transfer::{Job, Staging, Status, TransferOptions};
        use std::sync::{Mutex, atomic::AtomicBool};

        let id = RandomState::new().hash_one(std::process::id());
        let root = std::env::temp_dir().join(format!("atlas-discard-test-{id:016x}"));
        fs::create_dir(&root)?;
        let mut stage = OwnedStage::create(&root)?;
        let path = stage.path.clone();
        // Exercise a real failed FileDispositionInfo call on our fixture. A
        // read-only access handle lacks DELETE permission.
        stage.file.take();
        stage.file = Some(File::open(&path)?);
        let job = Job {
            options: &TransferOptions::default(),
            staging: Staging::Sibling(crate::storage::copy_medium),
            cancel: &AtomicBool::new(true),
            progress: &|_| {},
            status: Mutex::new(Status::default()),
        };
        let source = root.join("source.bin");
        job.problem(&source, io::ErrorKind::Interrupted.into());
        let primary = io::Error::new(io::ErrorKind::Interrupted, "已取消复制");
        let error = stage.discard_after_error(primary);
        assert!(super::super::is_cleanup_failure(&error));
        job.problem(&source, error);
        let status = job.status.into_inner().unwrap();
        assert_eq!((status.report.errors, status.report.skipped), (1, 0));
        assert_eq!(status.diagnostics.len(), 1);
        assert!(status.diagnostics[0].contains("已取消复制"));
        assert!(status.diagnostics[0].contains(path.to_str().unwrap()));

        let collision = super::super::target_exists(io::ErrorKind::AlreadyExists.into());
        assert!(super::super::is_target_conflict(&collision));
        assert!(!super::super::is_target_conflict(
            &stage.discard_after_error(collision)
        ));
        assert!(!super::super::is_target_conflict(
            &io::ErrorKind::AlreadyExists.into()
        ));
        drop(stage);
        fs::remove_file(path)?;
        fs::remove_dir(root)
    }

    #[test]
    fn failed_metadata_finalization_discards_the_renamed_object() -> io::Result<()> {
        let id = RandomState::new().hash_one(std::process::id());
        let root = std::env::temp_dir().join(format!("atlas-finalization-test-{id:016x}"));
        fs::create_dir(&root)?;
        let mut stage = OwnedStage::create(&root)?;
        stage.file().write_all(b"private")?;
        let initial_name = stage.path.clone();
        let mut basic = super::super::metadata::basic(stage.file())?;
        // Zero asks NTFS to keep the old timestamp, so the equality check
        // inside publish must fail after FileRenameInfo succeeds.
        basic.CreationTime = 0;
        let error = stage
            .publish(OsStr::new("final.bin"), Vec::new(), &basic)
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(stage.path, initial_name.with_file_name("final.bin"));
        assert!(root.join("final.bin").exists());
        fs::write(&initial_name, b"independent")?;
        stage.discard()?;
        drop(stage);
        assert!(!root.join("final.bin").exists());
        assert_eq!(fs::read(&initial_name)?, b"independent");
        fs::remove_file(initial_name)?;
        fs::remove_dir(root)
    }

    #[test]
    fn sibling_stage_terminal_operations_preserve_published_file() -> io::Result<()> {
        let id = RandomState::new().hash_one(std::process::id());
        let root = std::env::temp_dir().join(format!("atlas-owned-stage-test-{id:016x}"));
        fs::create_dir(&root)?;
        let leaf = OsStr::new("已发布.txt");
        let mut published = OwnedStage::create(&root)?;
        published.file().write_all(b"published")?;
        let basic = super::super::metadata::basic(published.file())?;
        published.publish(leaf, Vec::new(), &basic)?;
        published.discard()?;
        assert!(
            published
                .publish(OsStr::new("again.txt"), Vec::new(), &basic)
                .is_err()
        );
        drop(published);
        let mut discarded = OwnedStage::create(&root)?;
        discarded.discard()?;
        discarded.discard()?;
        assert!(
            discarded
                .publish(OsStr::new("again.txt"), Vec::new(), &basic)
                .is_err()
        );
        drop(discarded);
        assert_eq!(fs::read(root.join(leaf))?, b"published");
        assert_eq!(fs::read_dir(&root)?.count(), 1);
        fs::remove_file(root.join(leaf))?;
        fs::remove_dir(root)
    }
}
