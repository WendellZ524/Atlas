use super::{Existing, Job, Root, Staging, existing, invalid, native};
use native::{Anchor, Key};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Entry {
    source: PathBuf,
    target: PathBuf,
    directory: bool,
    length: u64,
}

fn plan(job: &Job<'_>, roots: &[Root]) -> io::Result<Vec<Entry>> {
    let mut pending: Vec<_> = roots
        .iter()
        .rev()
        .map(|r| (r.source.clone(), r.target.clone()))
        .collect();
    let mut entries = Vec::new();
    let mut anchor = Anchor::default();
    while let Some((source, target)) = pending.pop() {
        job.check()?;
        let mut inspect = || -> io::Result<()> {
            anchor.hold(source.parent().ok_or_else(|| invalid("来源没有父目录"))?)?;
            let meta = fs::symlink_metadata(&source)?;
            if native::linked(&meta) {
                job.note(&source, "已跳过重解析点", false, true);
                return Ok(());
            }
            let directory = meta.is_dir();
            let length = if directory { 0 } else { meta.len() };
            entries.push(Entry {
                source: source.clone(),
                target: target.clone(),
                directory,
                length,
            });
            job.status.lock().unwrap().total += length;
            job.pulse("枚举中", &source, false);
            if directory {
                anchor.hold(&source)?;
                for child in fs::read_dir(&source)? {
                    job.check()?;
                    match child {
                        Ok(child) => pending.push((child.path(), target.join(child.file_name()))),
                        Err(e) => job.problem(&source, e),
                    }
                }
            }
            Ok(())
        };
        if let Err(e) = inspect() {
            job.problem(&source, e);
        }
    }
    Ok(entries)
}

fn hash(
    job: &Job<'_>,
    path: &Path,
    stream: &mut File,
    buffer: &mut [u8],
) -> io::Result<sha2::digest::Output<Sha256>> {
    let mut hash = Sha256::new();
    loop {
        job.check()?;
        let n = stream.read(buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
        job.pulse("校验中", path, false);
    }
    Ok(hash.finalize())
}

struct FileProgress {
    length: u64,
    sent: u64,
}
impl FileProgress {
    fn sent(&mut self, n: u64, job: &Job<'_>) {
        let current = n.clamp(self.sent, self.length);
        let mut s = job.status.lock().unwrap();
        s.sent += current - self.sent;
        s.accounted += current - self.sent;
        self.sent = current;
    }
}

fn finish_file(
    job: &Job<'_>,
    entry: &Entry,
    length: u64,
    staging: Staging,
    result: io::Result<()>,
) -> io::Result<()> {
    if let Err(e) = result {
        if job.options.existing == Existing::Skip && e.kind() == io::ErrorKind::AlreadyExists {
            job.note(&entry.target, "已跳过同名文件", false, true);
            return Ok(());
        }
        return Err(e);
    }
    let mut s = job.status.lock().unwrap();
    match staging {
        Staging::Native => s.report.native_files += 1,
        #[cfg(feature = "sibling-copy-lab")]
        Staging::Sibling => s.report.sibling_files += 1,
    }
    s.report.files += 1;
    s.report.bytes += length;
    s.report.changed = true;
    Ok(())
}

fn copy_file(
    job: &Job<'_>,
    entry: &Entry,
    progress: &mut FileProgress,
    _staging: Staging,
) -> io::Result<()> {
    job.check()?;
    let target = existing(&entry.target)?;
    if let Some(target) = &target {
        if native::linked(target) {
            job.note(&entry.target, "已跳过目标重解析点", false, true);
            return Ok(());
        }
        if target.is_dir() {
            return Err(invalid("目标位置已有同名文件夹"));
        }
        if job.options.existing == Existing::Skip {
            job.note(&entry.target, "已跳过同名文件", false, true);
            return Ok(());
        }
    }
    let mut source = native::lock_source(&entry.source)?;
    let meta = source.metadata()?;
    let length = meta.len();
    progress.length = length;
    {
        let mut s = job.status.lock().unwrap();
        s.total = s.total.saturating_sub(entry.length).saturating_add(length);
    }
    let replace = target.is_some();
    if let Some(target) = target {
        let handle = native::entry_handle(&entry.target, 7)?;
        if native::same(&source, &handle)? {
            return Err(invalid("来源与目标指向同一文件"));
        }
        if job.options.existing == Existing::Update
            && meta.len() == target.len()
            && meta.modified()? == target.modified()?
        {
            job.note(&entry.target, "大小和修改时间相同", false, true);
            return Ok(());
        }
    }
    #[cfg(feature = "sibling-copy-lab")]
    if matches!(_staging, Staging::Sibling) && !replace {
        use super::sibling::{CopyPhase, try_copy_file};
        let copied = try_copy_file(
            &entry.source,
            &mut source,
            &entry.target,
            job.options.verify,
            job.cancel,
            |phase, n| match phase {
                CopyPhase::Copying => {
                    progress.sent(n, job);
                    job.pulse("复制中", &entry.source, false);
                }
                CopyPhase::Verifying => job.pulse("校验中", &entry.source, false),
                _ => {}
            },
        );
        match copied {
            Ok(Some(bytes)) => {
                progress.sent(length, job);
                return finish_file(job, entry, bytes, Staging::Sibling, Ok(()));
            }
            Ok(None) => {} // No stage was created. Continue with native copying.
            Err(e) => return finish_file(job, entry, length, Staging::Sibling, Err(e)),
        }
    }
    let stage = native::Stage::new(entry.target.parent().unwrap())?;
    native::copy(&entry.source, &stage.data, |n| {
        progress.sent(n, job);
        job.pulse("复制中", &entry.source, false);
        job.check().is_ok()
    })?;
    progress.sent(length, job);
    job.check()?;
    if job.options.verify {
        job.pulse("校验中", &entry.source, false);
        let mut staged = native::lock_source(&stage.data)?;
        let mut buffer = vec![0; 256 * 1024];
        if hash(job, &entry.source, &mut source, &mut buffer)?
            != hash(job, &entry.source, &mut staged, &mut buffer)?
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "SHA-256 校验失败",
            ));
        }
    }
    job.check()?;
    // Never clobber a newly appeared destination after an absent-target check.
    finish_file(
        job,
        entry,
        length,
        Staging::Native,
        native::publish(&stage.data, &entry.target, replace),
    )
}

fn directory(job: &Job<'_>, path: &Path) -> io::Result<bool> {
    match existing(path)? {
        Some(m) if native::linked(&m) => {
            job.note(path, "已跳过目标重解析点", false, true);
            return Ok(false);
        }
        Some(m) if !m.is_dir() => return Err(invalid("已有同名文件，无法创建文件夹")),
        Some(_) => {}
        None => {
            fs::create_dir(path)?;
            job.status.lock().unwrap().report.changed = true;
        }
    }
    Ok(true)
}

fn after_subtree(job: &Job<'_>, entries: &[Entry], i: usize) -> usize {
    let root = &entries[i];
    let mut end = i + 1;
    let mut bytes = root.length;
    if root.directory {
        while let Some(e) = entries.get(end) {
            if e.target == root.target
                || !e.target.starts_with(&root.target)
                || !e.source.starts_with(&root.source)
            {
                break;
            }
            bytes += e.length;
            end += 1;
        }
    }
    job.status.lock().unwrap().accounted += bytes;
    end
}

fn small(e: &Entry) -> bool {
    !e.directory
        && e.length <= 1024 * 1024
        && !e
            .target
            .file_name()
            .unwrap()
            .to_string_lossy()
            .contains('~')
}

fn copy_batch(job: &Job<'_>, batch: &[Entry], staging: Staging) {
    let one = |entry: &Entry| {
        let mut progress = FileProgress {
            length: entry.length,
            sent: 0,
        };
        if let Err(e) = copy_file(job, entry, &mut progress, staging) {
            job.problem(&entry.source, e);
        }
        if job.check().is_ok() {
            job.status.lock().unwrap().accounted += progress.length - progress.sent;
        }
    };
    if batch.len() < 8 || job.options.workers == 1 {
        for e in batch {
            if job.check().is_err() {
                break;
            }
            one(e);
        }
        return;
    }
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..job.options.workers.min(batch.len()) {
            scope.spawn(|| {
                while job.check().is_ok() {
                    let Some(entry) = batch.get(next.fetch_add(1, Ordering::Relaxed)) else {
                        break;
                    };
                    one(entry);
                }
            });
        }
    });
}

pub(super) fn run(job: &Job<'_>, roots: &[Root]) -> io::Result<()> {
    let entries = plan(job, roots)?;
    let mut source_anchor = Anchor::default();
    let mut target_anchor = Anchor::default();
    let mut drives = HashMap::new();
    let mut fixed = |path: &Path| {
        let root = path.ancestors().last().unwrap();
        *drives
            .entry(root.to_owned())
            .or_insert_with(|| native::local_fixed(path))
    };
    let mut i = 0;
    while i < entries.len() {
        job.check()?;
        let e = &entries[i];
        let target_parent = e.target.parent().unwrap();
        let source_parent = e.source.parent().unwrap();
        if let Err(err) = target_anchor
            .hold(target_parent)
            .and_then(|_| source_anchor.hold(source_parent))
        {
            job.problem(&e.target, err);
            i = after_subtree(job, &entries, i);
            continue;
        }
        if e.directory {
            i = match directory(job, &e.target) {
                Ok(true) => i + 1,
                Ok(false) => after_subtree(job, &entries, i),
                Err(err) => {
                    job.problem(&e.target, err);
                    after_subtree(job, &entries, i)
                }
            };
            continue;
        }
        let mut end = i + 1;
        if job.options.workers > 1 && small(e) && fixed(source_parent) && fixed(target_parent) {
            let mut names = BTreeSet::from([Key::new(e.target.file_name().unwrap())]);
            while let Some(next) = entries.get(end) {
                if !small(next)
                    || next.source.parent() != Some(source_parent)
                    || next.target.parent() != Some(target_parent)
                    || !names.insert(Key::new(next.target.file_name().unwrap()))
                {
                    break;
                }
                end += 1;
            }
        }
        let staging = match job.staging {
            Staging::Native => Staging::Native,
            #[cfg(feature = "sibling-copy-lab")]
            Staging::Sibling => {
                // All parent chains were checked for mount points/reparse points above.
                let same_root =
                    source_parent.ancestors().last() == target_parent.ancestors().last();
                if same_root && fixed(source_parent) && target_anchor.local_ntfs() {
                    Staging::Sibling
                } else {
                    Staging::Native
                }
            }
        };
        copy_batch(job, &entries[i..end], staging);
        i = end;
    }
    Ok(())
}
