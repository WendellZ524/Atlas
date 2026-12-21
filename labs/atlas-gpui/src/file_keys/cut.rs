//! One-shot moves only. Never feed a cut to the transfer engine or unlink a source.
use super::{Batch, CLIPBOARD, Stamp, pin_directory, pin_entry, sequence};
use atlas_rust::desktop;
use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
    thread,
    time::Duration,
};

const CHANGED: &str = "剪贴板或目标已改变，请重新剪切。";

pub(crate) struct PendingMove {
    batch: Arc<Batch>,
    owner: isize,
    sequence: u32,
    private: bool,
    target: PathBuf,
    destination: Stamp,
    claimed: Cell<bool>,
}

impl PendingMove {
    pub(super) fn from_clipboard(owner: isize, target: &Path) -> Result<Option<Self>, String> {
        CLIPBOARD.with_borrow(|clipboard| {
            let Some(selection) = clipboard.selected.as_ref().filter(|s| s.cut) else {
                return Ok(None);
            };
            // A newer external file copy supersedes an unclaimed Atlas cut.
            // Only a live, owned cut can reach the move confirmation.
            if sequence(selection.owner, clipboard.private).ok() != Some(selection.sequence) {
                return Ok(None);
            }
            if selection.owner != owner {
                return Err(CHANGED.into());
            }
            let (_, destination) = pin_directory(target)?;
            let batch = &selection.batch;
            // Reject a cross-volume Shell copy/delete, even across two local drives.
            if batch.paths[0].ancestors().last() != target.ancestors().last()
                || batch.stamps.iter().any(|s| s.id.0 != destination.id.0)
            {
                return Err("仅支持同一本地卷内移动，跨卷请使用复制。".into());
            }
            Ok(Some(Self {
                batch: batch.clone(),
                owner,
                sequence: selection.sequence,
                private: clipboard.private,
                target: target.to_owned(),
                destination,
                claimed: Cell::new(false),
            }))
        })
    }

    pub(crate) fn description(&self) -> String {
        let first = &self.batch.paths[0];
        let name = first.file_name().unwrap().to_string_lossy();
        let count = self.batch.paths.len();
        let label = if count == 1 {
            format!("「{name}」")
        } else {
            format!("「{name}」等 {count} 项")
        };
        format!("移动{label} 到 {}？", self.target.display())
    }

    // Called by the confirmation click on the window thread, never by Ctrl+V.
    pub(crate) fn claim(&self, owner: isize, target: &Path, probe: bool) -> Result<(), String> {
        if probe {
            let source = target.parent().ok_or(CHANGED)?.join("source");
            if !self.private
                || self.batch.paths[0].parent() != Some(source.as_path())
                || target.file_name() != Some("target".as_ref())
                || std::env::var_os("ATLAS_GPUI_FILE_OPS_ROOT").as_deref()
                    != Some(target.as_os_str())
            {
                return Err("测试窗口禁止此移动。".into());
            }
        }
        CLIPBOARD.with_borrow_mut(|c| {
            let selection = c.selected.as_ref().ok_or(CHANGED)?;
            if owner != self.owner
                || self.target != target
                || !selection.cut
                || c.private != self.private
                || selection.owner != owner
                || selection.sequence != self.sequence
                || !Arc::ptr_eq(&self.batch, &selection.batch)
                || sequence(owner, self.private)? != self.sequence
            {
                return Err(CHANGED.into());
            }
            // Consume before handing the move to a worker, so a second pane
            // cannot commit the same confirmation while the Shell is busy.
            c.selected = None;
            self.claimed.set(true);
            Ok(())
        })
    }

    pub(crate) fn run(self) -> Result<String, String> {
        if !self.claimed.get() {
            return Err("请先确认移动。".into());
        }
        thread::Builder::new()
            .name("atlas-move".into())
            .spawn(move || self.move_checked())
            .map_err(|e| e.to_string())?
            .join()
            .map_err(|_| "Windows 移动操作中断，请检查来源和目标。".to_owned())?
    }

    fn move_checked(&self) -> Result<String, String> {
        let paths = &self.batch.paths;
        let (_source_guard, _) = pin_directory(paths[0].parent().unwrap())?;
        let (_target_guard, current) = pin_directory(&self.target)?;
        if current != self.destination {
            return Err("目标目录已更换，请重新确认。".into());
        }
        let entries = self.batch.lock(&AtomicBool::new(false))?.ok_or(CHANGED)?;
        for path in paths {
            let target = self.target.join(path.file_name().unwrap());
            match fs::symlink_metadata(&target) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.to_string()),
                Ok(_) => {
                    return Err(format!(
                        "目标已存在，未移动任何项目  ·  {}",
                        target.display()
                    ));
                }
            }
        }
        if sequence(self.owner, self.private)? != self.sequence {
            return Err(CHANGED.into());
        }
        // Pin both parent chains, but release the no-delete-sharing item
        // handles immediately before IFileOperation performs its own preflight.
        drop(entries);
        let result = desktop::move_files(self.owner as usize, paths, &self.target);
        // Windows may have completed a subset before a cancellation. Do not
        // erase a later copy, and never replay the original list automatically.
        let cleared = self.private
            || [0, 12, 36, 100, 200].into_iter().any(|ms| {
                thread::sleep(Duration::from_millis(ms));
                desktop::clear_completed_cut(self.owner as usize, self.sequence)
            });
        result?;
        for (source, expected) in paths.iter().zip(&self.batch.stamps) {
            let moved = self.target.join(source.file_name().unwrap());
            if !matches!(fs::symlink_metadata(source),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
                || !pin_entry(&moved, expected.directory).is_ok_and(|(_, stamp)| stamp == *expected)
            {
                return Err("无法确认所有项目的移动结果，请检查来源和目标。".into());
            }
        }
        let warning = if cleared {
            ""
        } else {
            "  ·  剪贴板正忙，未能清空剪切列表"
        };
        Ok(format!(
            "已移动 {} 项  ·  {}{warning}",
            paths.len(),
            self.target.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::PendingMove;
    use crate::file_keys::{begin_copy, paste, publish_entries, use_private_clipboard};
    use std::{fs, path::Path};

    fn cut(source: &Path, target: &Path) -> PendingMove {
        publish_entries(vec![(source.to_owned(), false)], 1, begin_copy(), true).unwrap();
        PendingMove::from_clipboard(1, target).unwrap().unwrap()
    }

    #[test]
    fn a_cut_is_not_a_copy_and_can_be_claimed_only_once_by_its_window() {
        use_private_clipboard();
        let root = crate::test_directory();
        let source = root.join("file");
        fs::write(&source, b"original").unwrap();
        let task = cut(&source, &root);
        assert!(paste(&root, 1).is_err());
        assert!(PendingMove::from_clipboard(2, &root).is_err());
        assert!(task.claim(2, &root, false).is_err());
        assert!(task.claim(1, root.parent().unwrap(), false).is_err());
        let next = cut(&source, &root);
        assert!(task.claim(1, &root, false).is_err());
        assert!(task.run().is_err());
        next.claim(1, &root, false).unwrap();
        assert!(next.claim(1, &root, false).is_err());
        assert!(paste(&root, 1).is_err());
        assert_eq!(fs::read(&source).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_superseded_cut_yields_to_the_copy_path_and_cannot_be_claimed() {
        use_private_clipboard();
        let root = crate::test_directory();
        let source = root.join("original");
        fs::write(&source, b"keep").unwrap();
        let task = cut(&source, &root);
        // Private clipboard revisions are always 1. Invalidate the old cut
        // as if Windows had published a new list in another application.
        super::CLIPBOARD.with_borrow_mut(|c| c.selected.as_mut().unwrap().sequence = 0);
        assert!(PendingMove::from_clipboard(1, &root).unwrap().is_none());
        assert!(task.claim(1, &root, false).is_err());
        assert!(paste(&root, 1).is_err());
        assert_eq!(fs::read(&source).unwrap(), b"keep");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn conflicts_and_changed_source_or_target_do_not_move_anything() {
        use_private_clipboard();
        let root = crate::test_directory();
        let source = root.join("note.txt");
        let target = root.join("dst");
        let conflict = target.join("note.txt");
        fs::create_dir(&target).unwrap();
        fs::write(&source, b"original").unwrap();
        let task = cut(&source, &target);
        fs::write(&conflict, b"existing").unwrap();
        task.claim(1, &target, false).unwrap();
        assert!(task.run().is_err());
        assert_eq!(fs::read(&conflict).unwrap(), b"existing");
        assert_eq!(fs::read(&source).unwrap(), b"original");

        let task = cut(&source, &target);
        fs::rename(&target, root.join("old-target")).unwrap();
        fs::create_dir(&target).unwrap();
        task.claim(1, &target, false).unwrap();
        assert!(task.run().is_err());
        assert!(!conflict.exists());
        let task = cut(&source, &target);
        fs::rename(&source, root.join("old-source")).unwrap();
        fs::write(&source, b"replacement").unwrap();
        task.claim(1, &target, false).unwrap();
        assert!(task.run().is_err());
        assert_eq!(fs::read(source).unwrap(), b"replacement");
        assert!(!conflict.exists());
        fs::remove_dir_all(root).unwrap();
    }
}
