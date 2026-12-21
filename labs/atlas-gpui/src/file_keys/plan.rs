//! A paste either starts immediately or returns a whole-batch decision before any write.
use super::{
    Engine, Existing, PendingCopy, Progress, Report, Stamp, TransferOptions, pin_directory,
    pin_entry, transfer,
};
use std::{
    fs, io,
    os::windows::fs::MetadataExt,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Conflict {
    pub index: usize,
    target: Stamp,
    modified: u64,
    size: u64,
}

pub(super) enum Decision {
    Advanced(PendingCopy),
    Conflicts(PendingCopy, Vec<Conflict>),
    Confirm(PendingCopy, Option<Vec<Conflict>>),
}

pub(super) enum Policy {
    Ask,
    KeepBoth,
    Skip(Vec<Conflict>),
    Replace(Vec<Conflict>),
    Advanced,
}

pub(super) enum Outcome {
    Choose(PendingCopy, Vec<Conflict>),
    Finished(Report),
}

impl Conflict {
    pub fn compatible(&self, task: &PendingCopy) -> bool {
        self.target.directory == task.batch.stamps[self.index].directory
    }
}

fn canceled() -> Outcome {
    Outcome::Finished(Report {
        canceled: true,
        ..Default::default()
    })
}

impl PendingCopy {
    // A top-level folder conflict covers the entire folder. Only an explicit
    // replacement can merge trees and replace their matching child files.
    fn conflicts(&self, cancel: &AtomicBool) -> Result<Vec<Conflict>, String> {
        let mut found = Vec::new();
        if self.batch.parent == self.destination {
            return Ok(found);
        }
        let mut ancestors = self.directory.ancestors();
        if self.batch.stamps.iter().any(|s| s.directory) {
            // Compare directory identities even when the paths use different drive aliases.
            ancestors.next();
            for stamp in std::iter::once(Ok(self.destination))
                .chain(ancestors.map(|p| pin_entry(p, true).map(|(_, s)| s)))
            {
                if self.batch.stamps.contains(&stamp?) {
                    return Err("不能把文件夹复制到自身或其子文件夹中。请选择其他位置。".into());
                }
            }
        }
        for (index, path) in self.batch.paths.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let target = self.directory.join(path.file_name().unwrap());
            let meta = match fs::symlink_metadata(&target) {
                Ok(m) => m,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(format!("无法检查 {} · {e}", target.display())),
            };
            let (handle, stamp) = pin_entry(&target, meta.is_dir())?;
            let meta = handle.metadata().map_err(|e| e.to_string())?;
            found.push(Conflict {
                index,
                target: stamp,
                modified: meta.last_write_time(),
                size: meta.file_size(),
            });
        }
        Ok(found)
    }

    pub(super) fn execute(
        self,
        options: &TransferOptions,
        policy: Policy,
        cancel: &AtomicBool,
        update: impl Fn(Progress) + Sync,
    ) -> Result<Outcome, String> {
        let (_destination_guard, current) = pin_directory(&self.directory)?;
        if current != self.destination {
            return Err("目标目录已更换，请重新粘贴。".into());
        }
        let Some(_source_guard) = self.batch.lock(cancel)? else {
            return Ok(canceled());
        };
        let mut opts = options.clone();
        let mut skipped = Vec::new();
        let mut confirmed = None;
        let mut keep = false;
        match policy {
            Policy::Advanced => {
                if self.batch.parent == self.destination
                    && (opts.engine == Engine::Robocopy || opts.existing != Existing::Skip)
                {
                    return Err("原位置无法更新或覆盖。请按 Ctrl+V 创建副本。".into());
                }
            }
            Policy::Ask => {
                let conflicts = self.conflicts(cancel)?;
                if cancel.load(Ordering::Relaxed) {
                    return Ok(canceled());
                }
                if !conflicts.is_empty() {
                    return Ok(Outcome::Choose(self, conflicts));
                }
                opts.existing = Existing::Skip;
            }
            Policy::KeepBoth => {
                opts.existing = Existing::Skip;
                keep = true;
            }
            Policy::Skip(conflicts) => {
                opts.existing = Existing::Skip;
                skipped = conflicts;
            }
            Policy::Replace(expected) => {
                let actual = self.conflicts(cancel)?;
                if cancel.load(Ordering::Relaxed) {
                    return Ok(canceled());
                }
                if actual.is_empty()
                    || actual != expected
                    || actual.iter().any(|c| !c.compatible(&self))
                {
                    return Err("同名项目已变化，未替换任何文件。请重新粘贴。".into());
                }
                opts.existing = Existing::Overwrite;
                confirmed = Some(expected.iter().map(|c| c.index).collect::<Vec<_>>());
            }
        }
        let paths = &self.batch.paths;
        let filtered;
        let sources = if skipped.is_empty() {
            paths.as_slice()
        } else {
            let mut omit = skipped.iter().map(|item| item.index).peekable();
            filtered = paths
                .iter()
                .enumerate()
                .filter_map(|(i, path)| {
                    if omit.next_if_eq(&i).is_some() {
                        None
                    } else {
                        Some(path.clone())
                    }
                })
                .collect::<Vec<_>>();
            filtered.as_slice()
        };
        let mut report = if sources.is_empty() {
            Report::default()
        } else if let Some(indices) = confirmed {
            transfer::run_confirmed_paste(sources, &self.directory, &opts, &indices, cancel, update)
        } else if opts.engine == Engine::Safe {
            let directory = if self.destination == self.batch.parent {
                sources[0].parent().unwrap()
            } else {
                &self.directory
            };
            transfer::run_paste(sources, directory, &opts, keep, cancel, update)
        } else {
            transfer::run(sources, &self.directory, &opts, cancel, update)
        };
        report.skipped += skipped.len() as u64;
        for item in skipped
            .iter()
            .take(120usize.saturating_sub(report.notes.len()))
        {
            report
                .notes
                .push(format!("已跳过同名项 · {}", paths[item.index].display()));
        }
        Ok(Outcome::Finished(report))
    }
}
