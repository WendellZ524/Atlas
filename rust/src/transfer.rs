//! Windows file transfer. Safe copies publish a staged file with a same-volume rename.
//! Robocopy reports native batch results and may leave resumable partial files.
mod native;
mod paste;
mod robo;
mod safe;
#[cfg(feature = "sibling-copy-lab")]
pub mod sibling;

use native::{Anchor, Key};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Engine {
    #[default]
    Safe,
    Robocopy,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Existing {
    #[default]
    Skip,
    Overwrite,
    Update,
}

#[derive(Clone, Debug)]
pub struct TransferOptions {
    pub engine: Engine,
    pub existing: Existing,
    pub verify: bool,
    pub workers: usize,
    pub retries: u32,
    pub restartable: bool,
}
impl Default for TransferOptions {
    fn default() -> Self {
        Self {
            engine: Engine::Safe,
            existing: Existing::Skip,
            verify: false,
            workers: 4,
            retries: 2,
            restartable: false,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub files: u64,
    pub sibling_files: u64,
    pub native_files: u64,
    pub routing_reasons: BTreeMap<String, u64>,
    pub skipped: u64,
    pub errors: u64,
    pub bytes: u64,
    pub changed: bool,
    pub canceled: bool,
    pub completed_batches: u64,
    pub total_batches: u64,
    pub no_copy_batches: u64,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Progress {
    pub phase: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub total_bytes: u64,
    pub accounted_bytes: u64,
    pub files: u64,
    pub skipped: u64,
    pub errors: u64,
    pub completed_batches: u64,
    pub total_batches: u64,
}

#[derive(Default)]
struct Status {
    report: Report,
    diagnostics: Vec<String>,
    omitted: u64,
    sent: u64,
    accounted: u64,
    total: u64,
    last: Option<Instant>,
    phase: String,
}

#[derive(Clone, Copy)]
enum Staging {
    Native,
    #[cfg(feature = "sibling-copy-lab")]
    Sibling(MediaLookup),
}

#[cfg(feature = "sibling-copy-lab")]
type MediaLookup = fn(&str, &AtomicBool) -> io::Result<crate::storage::CopyMedium>;

struct Job<'a> {
    options: &'a TransferOptions,
    staging: Staging,
    cancel: &'a AtomicBool,
    progress: &'a (dyn Fn(Progress) + Sync),
    status: Mutex<Status>,
}
impl Job<'_> {
    fn check(&self) -> io::Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(io::Error::new(io::ErrorKind::Interrupted, "已取消"))
        } else {
            Ok(())
        }
    }
    fn pulse(&self, phase: &str, path: &Path, force: bool) {
        let mut s = self.status.lock().unwrap();
        if !force
            && s.last
                .is_some_and(|t| t.elapsed() < Duration::from_millis(100))
            && s.phase == phase
        {
            return;
        }
        s.last = Some(Instant::now());
        s.phase.clear();
        s.phase.push_str(phase);
        (self.progress)(Progress {
            phase: phase.into(),
            path: path.into(),
            bytes: s.sent,
            total_bytes: s.total,
            accounted_bytes: s.accounted,
            files: s.report.files,
            skipped: s.report.skipped,
            errors: s.report.errors,
            completed_batches: s.report.completed_batches,
            total_batches: s.report.total_batches,
        });
    }
    fn note(&self, path: &Path, detail: impl std::fmt::Display, failed: bool, skipped: bool) {
        let mut s = self.status.lock().unwrap();
        if failed {
            s.report.errors += 1;
        }
        if skipped {
            s.report.skipped += 1;
        }
        let list = if failed {
            &mut s.diagnostics
        } else {
            &mut s.report.notes
        };
        if list.len() < 120 {
            list.push(format!("{} · {}", path.display(), detail));
        } else {
            s.omitted += 1;
        }
    }
    fn problem(&self, path: &Path, e: io::Error) {
        if self.cancel.load(Ordering::Relaxed) {
            #[cfg(not(feature = "sibling-copy-lab"))]
            return;
            #[cfg(feature = "sibling-copy-lab")]
            if !sibling::is_cleanup_failure(&e) {
                return;
            }
        }
        self.note(path, e, true, false);
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}
fn existing(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[derive(Clone)]
struct Root {
    source: PathBuf,
    target: PathBuf,
    directory: bool,
    shared_target: bool,
    create_only: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Naming<'a> {
    Original,
    Paste,
    KeepBoth,
    Confirmed(&'a [usize]),
}

fn roots(
    job: &Job<'_>,
    sources: &[PathBuf],
    destination: &Path,
    naming: Naming<'_>,
) -> io::Result<Vec<Root>> {
    if sources.is_empty() {
        return Err(invalid("请选择至少一个来源"));
    }
    let mut roots: Vec<(Root, PathBuf)> = Vec::new();
    let mut sources_seen = BTreeSet::new();
    let mut canonical_inputs = HashSet::new();
    let mut targets = BTreeMap::new();
    let mut parents = Anchor::default();
    for (index, input) in sources.iter().enumerate() {
        job.check()?;
        let mut prepare_source = || -> io::Result<_> {
            native::check_path(input)?;
            input
                .file_name()
                .ok_or_else(|| invalid("请选择驱动器内的文件或文件夹"))?;
            parents.hold(input.parent().ok_or_else(|| invalid("来源没有父目录"))?)?;
            let handle = native::entry_handle(input, 7)?;
            let meta = handle.metadata()?;
            if native::linked(&meta) {
                return Err(invalid("来源是重解析点"));
            }
            let real = fs::canonicalize(input)?;
            let name = real.file_name().ok_or_else(|| invalid("来源没有文件名"))?;
            if job.options.engine == Engine::Robocopy
                && !meta.is_dir()
                && name.to_string_lossy().starts_with('-')
            {
                return Err(invalid("请选择父目录以复制短横线开头的文件名"));
            }
            let target = destination.join(name);
            Ok((real, target, meta.is_dir()))
        };
        let (source, target, directory) = match prepare_source() {
            Ok(v) => v,
            Err(e) if job.options.engine == Engine::Safe => {
                job.problem(input, e);
                continue;
            }
            Err(e) => return Err(invalid(format!("{} · {e}", input.display()))),
        };
        if !canonical_inputs.insert(source.clone()) {
            continue;
        }
        sources_seen.insert(Key::new(source.as_os_str()));
        let target_meta = existing(&target)?;
        // The UI confirmed those exact top-level names. A new collision in
        // another row must never inherit the batch's replacement permission.
        if let Naming::Confirmed(indices) = naming
            && (indices.binary_search(&index).is_ok() != target_meta.is_some()
                || input.file_name() != target.file_name())
        {
            return Err(invalid("同名项目已变化，未替换任何文件。请重新粘贴。"));
        }
        let create_only = naming != Naming::Original && target_meta.is_none();
        let actual_target = match target_meta {
            Some(meta) => {
                if native::linked(&meta) {
                    return Err(invalid(format!("目标是重解析点 {}", target.display())));
                }
                if job.options.engine == Engine::Robocopy && directory != meta.is_dir() {
                    return Err(invalid(format!("来源与目标类型冲突 {}", target.display())));
                }
                fs::canonicalize(&target)?
            }
            None => target.clone(),
        };
        let first = *targets
            .entry(Key::new(actual_target.as_os_str()))
            .or_insert(roots.len());
        let shared = first != roots.len();
        if shared {
            let prior = &mut roots[first].0;
            if job.options.engine == Engine::Robocopy {
                return Err(invalid(format!(
                    "多个来源具有同一目标，均未写入：{}、{} → {}",
                    prior.source.display(),
                    source.display(),
                    target.display()
                )));
            }
            prior.shared_target = true;
        }
        roots.push((
            Root {
                source,
                target,
                directory,
                shared_target: shared,
                create_only,
            },
            actual_target,
        ));
    }
    // Check the original graph before assigning any alternate names. Only an
    // exact self-edge is allowed, and only paste will rename that edge.
    if let Some(parent) = destination
        .ancestors()
        .find(|p| sources_seen.contains(&Key::new(p.as_os_str())))
    {
        return Err(invalid(format!(
            "不能将文件夹复制到自身或其子目录：{}",
            parent.display()
        )));
    }
    for (root, target) in &roots {
        let same = naming != Naming::Original && root.source == *target;
        if target
            .ancestors()
            .skip(usize::from(same))
            .any(|p| sources_seen.contains(&Key::new(p.as_os_str())))
            || root
                .source
                .ancestors()
                .skip(usize::from(same))
                .any(|p| targets.contains_key(&Key::new(p.as_os_str())))
        {
            return Err(invalid(format!("复制目标与来源重叠 {}", target.display())));
        }
    }
    if naming != Naming::Original {
        paste::allocate(job, &mut roots, targets, naming == Naming::KeepBoth)?;
    }
    Ok(roots.into_iter().map(|(r, _)| r).collect())
}

pub fn run(
    sources: &[PathBuf],
    destination: &Path,
    options: &TransferOptions,
    cancel: &AtomicBool,
    progress: impl Fn(Progress) + Sync,
) -> Report {
    run_inner(
        sources,
        destination,
        options,
        cancel,
        progress,
        Staging::Native,
        Naming::Original,
    )
}

/// Interactive safe paste. Pasting into the original directory always creates
/// a new sibling. Keep-both applies that rule to other top-level conflicts too.
pub fn run_paste(
    sources: &[PathBuf],
    destination: &Path,
    options: &TransferOptions,
    keep_both: bool,
    cancel: &AtomicBool,
    progress: impl Fn(Progress) + Sync,
) -> Report {
    run_inner(
        sources,
        destination,
        options,
        cancel,
        progress,
        Staging::Native,
        if keep_both {
            Naming::KeepBoth
        } else {
            Naming::Paste
        },
    )
}

/// Apply one explicit replacement decision to the listed top-level conflicts.
/// Indices are zero-based, strictly increasing and refer to the supplied sources.
pub fn run_confirmed_paste(
    sources: &[PathBuf],
    destination: &Path,
    options: &TransferOptions,
    confirmed_indices: &[usize],
    cancel: &AtomicBool,
    progress: impl Fn(Progress) + Sync,
) -> Report {
    run_inner(
        sources,
        destination,
        options,
        cancel,
        progress,
        Staging::Native,
        Naming::Confirmed(confirmed_indices),
    )
}

/// Opt in to the experimental same-directory staging path for eligible new files.
#[cfg(feature = "sibling-copy-lab")]
pub fn run_with_sibling(
    sources: &[PathBuf],
    destination: &Path,
    options: &TransferOptions,
    cancel: &AtomicBool,
    progress: impl Fn(Progress) + Sync,
) -> Report {
    run_inner(
        sources,
        destination,
        options,
        cancel,
        progress,
        Staging::Sibling(crate::storage::copy_medium),
        Naming::Original,
    )
}

fn run_inner(
    sources: &[PathBuf],
    destination: &Path,
    options: &TransferOptions,
    cancel: &AtomicBool,
    progress: impl Fn(Progress) + Sync,
    staging: Staging,
    naming: Naming<'_>,
) -> Report {
    let job = Job {
        options,
        staging,
        cancel,
        progress: &progress,
        status: Mutex::new(Status::default()),
    };
    let perform = || -> io::Result<()> {
        job.check()?;
        if let Naming::Confirmed(indices) = naming
            && (options.existing != Existing::Overwrite
                || indices.last().is_none_or(|i| *i >= sources.len())
                || !indices.is_sorted_by(|a, b| a < b))
        {
            return Err(invalid("请选择需要替换的同名项目。"));
        }
        match options.engine {
            Engine::Robocopy if naming != Naming::Original => {
                return Err(invalid("创建副本需要使用安全复制"));
            }
            Engine::Robocopy if !(1..=128).contains(&options.workers) || options.retries > 5 => {
                return Err(invalid("Robocopy 允许 1–128 个线程和 0–5 次重试"));
            }
            Engine::Safe if !(1..=8).contains(&options.workers) => {
                return Err(invalid("安全复制允许 1–8 个线程"));
            }
            Engine::Robocopy if options.verify => {
                return Err(invalid("SHA-256 校验需要使用安全复制"));
            }
            _ => {}
        }
        if options.restartable
            && (options.engine != Engine::Robocopy || options.existing != Existing::Update)
        {
            return Err(invalid("续传需要选择 Robocopy 和差异更新"));
        }
        job.pulse("检查路径", destination, true);
        native::check_path(destination)?;
        let mut anchor = Anchor::default();
        anchor.hold(destination)?;
        let dest = fs::canonicalize(destination)?;
        let roots = roots(&job, sources, &dest, naming)?;
        match options.engine {
            Engine::Safe => safe::run(&job, &roots),
            Engine::Robocopy => robo::run(&job, &roots),
        }
    };
    if let Err(e) = perform() {
        job.problem(destination, e);
    }
    let canceled = cancel.load(Ordering::Relaxed);
    job.pulse(if canceled { "已取消" } else { "完成" }, destination, true);
    let mut s = job.status.into_inner().unwrap();
    s.report.canceled = canceled;
    s.diagnostics.append(&mut s.report.notes);
    if s.diagnostics.len() > 120 {
        s.omitted += (s.diagnostics.len() - 120) as u64;
        s.diagnostics.truncate(120);
    }
    if s.omitted > 0 {
        s.diagnostics
            .push(format!("另有 {} 条明细已省略", s.omitted));
    }
    s.report.notes = s.diagnostics;
    s.report
}

#[cfg(test)]
mod tests;
