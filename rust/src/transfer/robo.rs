use super::{Existing, Job, Root, existing, invalid, native};
use native::{Anchor, Stage};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::process::{Command, Stdio};
use std::time::Duration;

struct Batch {
    source: PathBuf,
    target: PathBuf,
    names: Vec<OsString>,
}
impl Batch {
    fn label(&self) -> PathBuf {
        if self.names.len() == 1 {
            self.source.join(&self.names[0])
        } else {
            self.source.clone()
        }
    }
}

fn wlen(s: &OsStr) -> usize {
    s.encode_wide().count()
}

// Rust returns verbatim paths from canonicalize. Robocopy handles long DOS/UNC names
// itself and interprets a verbatim drive prefix as a network host.
fn command_path(path: &Path) -> io::Result<OsString> {
    for piece in path.components() {
        if let Component::Normal(name) = piece {
            let name = name.to_string_lossy();
            let stem = name
                .split('.')
                .next()
                .unwrap_or_default()
                .trim_end_matches(' ')
                .to_ascii_uppercase();
            let numbered_device = stem
                .strip_prefix("COM")
                .or_else(|| stem.strip_prefix("LPT"))
                .is_some_and(|n| {
                    matches!(
                        n,
                        "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                    )
                });
            if name.ends_with([' ', '.'])
                || numbered_device
                || matches!(
                    stem.as_str(),
                    "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
                )
            {
                return Err(invalid(format!(
                    "Robocopy 无法明确识别 Windows 保留名称 {}",
                    path.display()
                )));
            }
        }
    }
    let mut wide: Vec<_> = path.as_os_str().encode_wide().collect();
    let prefix = path.components().next();
    match prefix {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::VerbatimDisk(_) => {
                wide.drain(..4);
            }
            Prefix::VerbatimUNC(_, _) => {
                wide.splice(..8, [92, 92]);
            }
            Prefix::Disk(_) | Prefix::UNC(_, _) => {}
            _ => return Err(invalid("Robocopy 需要磁盘或 UNC 共享路径")),
        },
        _ => return Err(invalid("Robocopy 需要完整路径")),
    }
    Ok(OsString::from_wide(&wide))
}
fn batches(job: &Job<'_>, roots: &[Root]) -> io::Result<Vec<Batch>> {
    // Index by exact source directory spelling and preserve first occurrence, including case-sensitive NTFS directories.
    let mut groups = Vec::<Batch>::new();
    let mut positions = HashMap::<&Path, usize>::new();
    for root in roots {
        job.check()?;
        if root.directory {
            groups.push(Batch {
                source: root.source.clone(),
                target: root.target.clone(),
                names: Vec::new(),
            });
        } else {
            let parent = root.source.parent().unwrap();
            let index = *positions.entry(parent).or_insert_with(|| {
                groups.push(Batch {
                    source: parent.into(),
                    target: root.target.parent().unwrap().into(),
                    names: Vec::new(),
                });
                groups.len() - 1
            });
            groups[index]
                .names
                .push(root.source.file_name().unwrap().to_owned());
        }
    }
    let mut out = Vec::new();
    for g in groups {
        let fixed = wlen(g.source.as_os_str())
            + wlen(g.target.as_os_str())
            + wlen(std::env::temp_dir().as_os_str())
            + 512;
        let budget = 24_000usize
            .checked_sub(fixed)
            .ok_or_else(|| invalid("目录超出单批命令行长度"))?;
        if g.names.is_empty() {
            out.push(g);
            continue;
        }
        let mut names = Vec::new();
        let mut len = 0;
        for name in g.names {
            let cost = wlen(&name) + 3;
            if cost > budget {
                return Err(invalid("文件名超出单批命令行长度"));
            }
            if names.len() == 256 || len + cost > budget {
                out.push(Batch {
                    source: g.source.clone(),
                    target: g.target.clone(),
                    names: std::mem::take(&mut names),
                });
                len = 0;
            }
            len += cost;
            names.push(name);
        }
        out.push(Batch {
            source: g.source,
            target: g.target,
            names,
        });
    }
    Ok(out)
}

fn check_target(job: &Job<'_>, path: &Path) -> io::Result<()> {
    let mut pending = vec![path.to_owned()];
    let mut parents = Anchor::default();
    while let Some(path) = pending.pop() {
        job.check()?;
        parents.hold(path.parent().unwrap())?;
        let Some(meta) = existing(&path)? else {
            continue;
        };
        if native::linked(&meta) {
            return Err(invalid(format!("目标含重解析点 {}", path.display())));
        }
        if meta.is_dir() {
            parents.hold(&path)?;
            for child in fs::read_dir(&path)? {
                job.check()?;
                pending.push(child?.path());
            }
        } else if job.options.existing != Existing::Skip
            && native::multiple_links(&native::entry_handle(&path, 7)?)?
        {
            return Err(invalid(format!(
                "原地更新会修改多个硬链接 {}",
                path.display()
            )));
        }
    }
    Ok(())
}

fn diagnostic(path: &Path) -> io::Result<String> {
    let mut bytes = Vec::new();
    File::open(path)?.take(16 * 1024).read_to_end(&mut bytes)?;
    let words: Vec<_> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let decoded = String::from_utf16_lossy(&words);
    Ok(decoded
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(12)
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .take(2000)
        .collect())
}

fn invoke(job: &Job<'_>, exe: &Path, batch: &Batch) -> io::Result<()> {
    job.check()?;
    let label = batch.label();
    let mut source_anchor = Anchor::default();
    let mut target_anchor = Anchor::default();
    source_anchor.hold(&batch.source)?;
    if batch.names.is_empty() {
        target_anchor.hold(batch.target.parent().unwrap())?;
        check_target(job, &batch.target)?;
        if existing(&batch.target)?.is_none() {
            fs::create_dir(&batch.target)?;
            job.status.lock().unwrap().report.changed = true;
        }
    } else {
        for name in &batch.names {
            let from = batch.source.join(name);
            if native::linked(&fs::symlink_metadata(&from)?) {
                return Err(invalid(format!("来源变为重解析点 {}", from.display())));
            }
            check_target(job, &batch.target.join(name))?;
        }
    }
    target_anchor.hold(&batch.target)?;
    let log = Stage::new(&std::env::temp_dir(), job)?;
    let mut command = Command::new(exe);
    command
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .arg(command_path(&batch.source)?)
        .arg(command_path(&batch.target)?);
    if batch.names.is_empty() {
        command.arg("/E");
    } else {
        command.args(&batch.names);
    }
    command
        .args([
            format!("/MT:{}", job.options.workers),
            format!("/R:{}", job.options.retries),
        ])
        .args([
            "/W:1",
            "/COPY:DAT",
            "/NODCOPY",
            "/XJ",
            "/NFL",
            "/NDL",
            "/NJH",
            "/NJS",
            "/NP",
            "/BYTES",
        ]);
    match job.options.existing {
        Existing::Skip => {
            command.args(["/XC", "/XN", "/XO"]);
        }
        Existing::Overwrite => {
            command.args(["/IS", "/IT"]);
        }
        Existing::Update => {}
    }
    if job.options.restartable {
        command.arg("/Z");
    }
    let mut log_arg = OsString::from("/UNILOG:");
    log_arg.push(command_path(&log.data)?);
    command.arg(log_arg);
    job.check()?;
    let mut child = command.spawn()?;
    job.pulse("Robocopy 运行中", &label, true);
    let code = loop {
        if let Some(status) = child.try_wait()? {
            break status.code().unwrap_or(-1);
        }
        if job.check().is_err() {
            let stopped = child.kill();
            let status = child.wait()?;
            job.status.lock().unwrap().report.changed = true;
            job.note(
                &label,
                format!("已取消，目标可能包含部分文件（退出码 {:?}）", status.code()),
                false,
                false,
            );
            if let Err(e) = stopped {
                if !status.success() {
                    return Err(e);
                }
            }
            return job.check();
        }
        std::thread::sleep(Duration::from_millis(30));
    };
    if !(0..8).contains(&code) {
        job.status.lock().unwrap().report.changed = true;
        let details = diagnostic(&log.data).unwrap_or_default();
        return Err(io::Error::other(format!(
            "Robocopy 退出码 {code}\n{details}"
        )));
    }
    {
        let mut s = job.status.lock().unwrap();
        s.report.completed_batches += 1;
        s.report.no_copy_batches += u64::from(code & 1 == 0);
        s.report.changed |= code & 1 != 0 || batch.names.is_empty();
    }
    let detail = if code & 1 != 0 {
        "已复制文件"
    } else {
        "本批未复制文件"
    };
    let extra = if code & 2 != 0 {
        "，保留目标额外项目"
    } else {
        ""
    };
    let mismatch = if code & 4 != 0 {
        "，发现不匹配项"
    } else {
        ""
    };
    job.note(
        &label,
        format!("退出码 {code}，{detail}{extra}{mismatch}"),
        false,
        false,
    );
    Ok(())
}

pub(super) fn run(job: &Job<'_>, roots: &[Root]) -> io::Result<()> {
    // Reject unsafe targets for all selected roots before invoking any external writer.
    for root in roots {
        command_path(&root.source)?;
        command_path(&root.target)?;
        check_target(job, &root.target)?;
    }
    let batches = batches(job, roots)?;
    job.status.lock().unwrap().report.total_batches = batches.len() as u64;
    let exe = native::robocopy_path()?;
    for batch in batches {
        job.check()?;
        if let Err(e) = invoke(job, &exe, &batch) {
            job.problem(&batch.label(), e);
        }
        job.pulse("已处理批次", &batch.label(), true);
    }
    Ok(())
}
