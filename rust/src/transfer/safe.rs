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
    shared_target: bool,
    create_only: bool,
}

fn plan(job: &Job<'_>, roots: &[Root]) -> io::Result<Vec<Entry>> {
    let mut pending: Vec<_> = roots
        .iter()
        .rev()
        .map(|r| {
            (
                r.source.clone(),
                r.target.clone(),
                r.shared_target,
                r.create_only,
            )
        })
        .collect();
    let mut entries = Vec::new();
    let mut anchor = Anchor::default();
    while let Some((source, target, shared_target, create_only)) = pending.pop() {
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
                shared_target,
                create_only,
            });
            job.status.lock().unwrap().total += length;
            job.pulse("枚举中", &source, false);
            if directory {
                anchor.hold(&source)?;
                for child in fs::read_dir(&source)? {
                    job.check()?;
                    match child {
                        Ok(child) => pending.push((
                            child.path(),
                            target.join(child.file_name()),
                            shared_target,
                            create_only,
                        )),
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

#[derive(Clone, Copy)]
enum FileRoute {
    Native,
    #[cfg(feature = "sibling-copy-lab")]
    Fallback(&'static str),
    #[cfg(feature = "sibling-copy-lab")]
    Sibling(&'static str),
}

#[cfg(feature = "sibling-copy-lab")]
fn volume_route(
    source: &Anchor,
    target: &Anchor,
    is_fixed: bool,
    job: &Job<'_>,
    lookup: super::MediaLookup,
) -> io::Result<FileRoute> {
    use crate::storage::CopyMedium;
    if !is_fixed || !target.local_ntfs() {
        return Ok(FileRoute::Fallback("非本地固定 NTFS 卷"));
    }
    let (Some(from), Some(to)) = (source.volume_guid(), target.volume_guid()) else {
        return Ok(FileRoute::Fallback("卷标识未知"));
    };
    if from != to {
        return Ok(FileRoute::Fallback("跨卷复制"));
    }
    Ok(match lookup(&to, job.cancel)? {
        CopyMedium::Ssd => FileRoute::Sibling("同卷 NTFS SSD 上的新文件"),
        CopyMedium::SsdSpaces => FileRoute::Sibling("同卷全 SSD 存储空间上的新文件"),
        CopyMedium::HardDisk => FileRoute::Fallback("机械硬盘或包含机械盘的存储空间"),
        CopyMedium::Unknown => FileRoute::Fallback("无法确认物理介质"),
        CopyMedium::UnsupportedBus => FileRoute::Fallback("磁盘接口不在已验证范围"),
    })
}

fn finish_file(
    job: &Job<'_>,
    entry: &Entry,
    length: u64,
    route: FileRoute,
    replace: bool,
    result: io::Result<()>,
) -> io::Result<()> {
    if let Err(e) = result {
        if !entry.create_only
            && job.options.existing == Existing::Skip
            && e.kind() == io::ErrorKind::AlreadyExists
        {
            job.note(
                &entry.source,
                format!("已跳过同名文件 → {}", entry.target.display()),
                false,
                true,
            );
            return Ok(());
        }
        return Err(e);
    }
    let mut s = job.status.lock().unwrap();
    match route {
        FileRoute::Native => s.report.native_files += 1,
        #[cfg(feature = "sibling-copy-lab")]
        FileRoute::Fallback(reason) | FileRoute::Sibling(reason) => {
            if matches!(route, FileRoute::Sibling(_)) {
                s.report.sibling_files += 1;
            } else {
                s.report.native_files += 1;
            }
            *s.report.routing_reasons.entry(reason.into()).or_default() += 1;
        }
    }
    s.report.files += 1;
    s.report.bytes += length;
    s.report.changed = true;
    drop(s);
    if entry.shared_target {
        let action = if replace { "已覆盖" } else { "已写入" };
        job.note(
            &entry.source,
            format!("{action} → {}", entry.target.display()),
            false,
            false,
        );
    }
    Ok(())
}

fn copy_file(
    job: &Job<'_>,
    entry: &Entry,
    progress: &mut FileProgress,
    route: FileRoute,
) -> io::Result<()> {
    job.check()?;
    let target = existing(&entry.target)?;
    if let Some(target) = &target {
        if entry.create_only {
            return Err(invalid(format!(
                "新目标已被占用，请重新粘贴：{}",
                entry.target.display()
            )));
        }
        if native::linked(target) {
            job.note(&entry.target, "已跳过目标重解析点", false, true);
            return Ok(());
        }
        if target.is_dir() {
            return Err(invalid("目标位置已有同名文件夹"));
        }
        if job.options.existing == Existing::Skip {
            job.note(
                &entry.source,
                format!("已跳过同名文件 → {}", entry.target.display()),
                false,
                true,
            );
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
            job.note(
                &entry.source,
                format!("大小和修改时间相同，已跳过 → {}", entry.target.display()),
                false,
                true,
            );
            return Ok(());
        }
    }
    #[cfg(feature = "sibling-copy-lab")]
    let mut route = if replace && matches!(route, FileRoute::Sibling(_)) {
        FileRoute::Fallback("替换已有目标")
    } else {
        route
    };
    #[cfg(feature = "sibling-copy-lab")]
    if matches!(route, FileRoute::Sibling(_)) {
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
                return finish_file(job, entry, bytes, route, replace, Ok(()));
            }
            Ok(None) => route = FileRoute::Fallback("文件属性或数据流需要原生复制"),
            Err(e) if super::sibling::is_target_conflict(&e) => {
                return finish_file(job, entry, length, route, replace, Err(e));
            }
            Err(e) => return Err(e),
        }
    }
    let stage = native::Stage::new(entry.target.parent().unwrap(), job)?;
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
        route,
        replace,
        native::publish(&stage.data, &entry.target, replace),
    )
}

fn directory(job: &Job<'_>, path: &Path, create_only: bool) -> io::Result<bool> {
    match existing(path)? {
        Some(_) if create_only => {
            return Err(invalid("新目标已被占用，未合并文件夹。请重新粘贴。"));
        }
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

fn copy_batch(job: &Job<'_>, batch: &[Entry], route: FileRoute) {
    let one = |entry: &Entry| {
        let mut progress = FileProgress {
            length: entry.length,
            sent: 0,
        };
        if let Err(e) = copy_file(job, entry, &mut progress, route) {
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
            i = match directory(job, &e.target, e.create_only) {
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
            Staging::Native => FileRoute::Native,
            #[cfg(feature = "sibling-copy-lab")]
            Staging::Sibling(lookup) => volume_route(
                &source_anchor,
                &target_anchor,
                fixed(source_parent) && fixed(target_parent),
                job,
                lookup,
            )?,
        };
        copy_batch(job, &entries[i..end], staging);
        i = end;
    }
    Ok(())
}
