use super::*;
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt;

struct Fixture {
    base: PathBuf,
    source: PathBuf,
    target: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let temp = std::env::temp_dir();
        let id =
            std::hash::BuildHasher::hash_one(&std::hash::RandomState::new(), std::process::id());
        let base = temp.join(format!("atlas-rust-transfer-test-{id:016x}"));
        fs::create_dir(&base).unwrap();
        let source = base.join("来源 文件");
        let target = base.join("输出");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&target).unwrap();
        Self {
            base,
            source,
            target,
        }
    }
    fn copy(&self, sources: &[PathBuf], options: &TransferOptions) -> Report {
        run(
            sources,
            &self.target,
            options,
            &AtomicBool::new(false),
            |_| {},
        )
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        assert_eq!(
            self.base
                .parent()
                .and_then(|p| fs::canonicalize(p).ok())
                .as_deref(),
            fs::canonicalize(std::env::temp_dir()).ok().as_deref()
        );
        assert!(
            self.base
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("atlas-rust-transfer-test-")
        );
        fs::remove_dir_all(&self.base).unwrap();
    }
}
fn stream(path: &Path) -> PathBuf {
    let mut p = OsString::from(path);
    p.push(":atlas-test");
    p.into()
}

fn paste(paths: &[PathBuf], destination: &Path, keep_both: bool) -> Report {
    run_paste(
        paths,
        destination,
        &TransferOptions::default(),
        keep_both,
        &AtomicBool::new(false),
        |_| {},
    )
}

#[test]
fn paste_in_place_creates_numbered_siblings_without_modifying_sources() {
    let f = Fixture::new();
    let file = f.source.join("笔记.tar.gz");
    let folder = f.source.join("winget.v1");
    let hidden = f.source.join(".env");
    fs::write(&file, "file").unwrap();
    fs::write(&hidden, "hidden").unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("item"), "child").unwrap();
    fs::create_dir(folder.join("empty")).unwrap();
    let paths = [file.clone(), folder, hidden];
    let verbatim = fs::canonicalize(&f.source).unwrap();
    for (suffix, destination) in [(" - 副本", &f.source), (" - 副本 (2)", &verbatim)] {
        let report = paste(&paths, destination, false);
        assert_eq!((report.errors, report.files), (0, 3), "{report:?}");
        let text = |name: &str| fs::read_to_string(f.source.join(name)).unwrap();
        assert_eq!(text(&format!("笔记.tar{suffix}.gz")), "file");
        assert_eq!(text(&format!(".env{suffix}")), "hidden");
        assert_eq!(text(&format!("winget.v1{suffix}/item")), "child");
        assert!(f.source.join(format!("winget.v1{suffix}/empty")).is_dir());
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), "file");
    // Non-interactive transfer commands must still reject self-copies.
    let opt = TransferOptions::default();
    let report = run(&paths, &f.source, &opt, &AtomicBool::new(false), |_| {});
    assert_eq!((report.errors, report.changed), (1, false));
}

#[test]
fn keep_both_reserves_all_normal_names_before_choosing_alternates() {
    let f = Fixture::new();
    let paths = ["a.txt", "a - 副本.txt", "folder"].map(|name| f.source.join(name));
    fs::write(&paths[0], "new").unwrap();
    fs::write(&paths[1], "regular").unwrap();
    fs::create_dir(&paths[2]).unwrap();
    fs::write(paths[2].join("child"), "item").unwrap();
    fs::write(f.target.join("a.txt"), "old").unwrap();
    fs::create_dir(f.target.join("folder")).unwrap();
    let report = paste(&paths, &f.target, true);
    assert_eq!((report.errors, report.files), (0, 3), "{report:?}");
    let text = |name: &str| fs::read_to_string(f.target.join(name)).unwrap();
    assert_eq!(text("a.txt"), "old");
    assert_eq!(text("a - 副本.txt"), "regular");
    assert_eq!(text("a - 副本 (2).txt"), "new");
    assert_eq!(text("folder - 副本/child"), "item");
    assert!(!f.target.join("folder/child").exists());
}

#[test]
fn paste_rejects_recursion_hard_links_cross_source_overlap_and_robocopy() {
    let f = Fixture::new();
    let file = f.source.join("a");
    let duplicate = f.target.join("a");
    let folder = f.source.join("folder");
    fs::write(&file, "data").unwrap();
    fs::create_dir(&folder).unwrap();
    let recursive = paste(&[file.clone(), f.source.clone()], &folder, true);
    assert_eq!((recursive.errors, recursive.changed), (1, false));
    assert!(recursive.notes[0].contains("子目录"));
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
    fs::write(&duplicate, "keep").unwrap();
    let crossed = paste(&[file.clone(), duplicate.clone()], &f.target, true);
    assert_eq!((crossed.errors, crossed.changed), (1, false));
    fs::remove_file(&duplicate).unwrap();
    fs::hard_link(&file, &duplicate).unwrap();
    let hard = paste(std::slice::from_ref(&file), &f.target, true);
    assert_eq!((hard.errors, hard.changed), (1, false));
    let robo = TransferOptions {
        engine: Engine::Robocopy,
        ..Default::default()
    };
    let refused = run_paste(
        &[file],
        &f.source,
        &robo,
        false,
        &AtomicBool::new(false),
        |_| {},
    );
    assert_eq!((refused.errors, refused.changed), (1, false));
}

#[test]
fn confirmation_cannot_authorize_an_unrelated_collision() {
    let f = Fixture::new();
    let paths = ["old", "new"].map(|name| f.source.join(name));
    let old = f.target.join("old");
    let new = f.target.join("new");
    fs::write(&paths[0], "replacement").unwrap();
    fs::write(&paths[1], "fresh").unwrap();
    fs::write(&old, "original").unwrap();
    let confirmed = |indices: &[usize]| {
        run_confirmed_paste(
            &paths,
            &f.target,
            &TransferOptions {
                existing: Existing::Overwrite,
                ..Default::default()
            },
            indices,
            &AtomicBool::new(false),
            |_| {},
        )
    };
    fs::write(&new, "unexpected").unwrap();
    for invalid in [&[0][..], &[], &[1, 0], &[0, 1, 2]] {
        let report = confirmed(invalid);
        assert_eq!((report.errors, report.changed), (1, false), "{report:?}");
    }
    assert_eq!(fs::read_to_string(&old).unwrap(), "original");
    assert_eq!(fs::read_to_string(&new).unwrap(), "unexpected");
    fs::remove_file(&new).unwrap();
    assert_eq!(confirmed(&[0, 1]).errors, 1);
    let result = confirmed(&[0]);
    assert_eq!((result.errors, result.files), (0, 2), "{result:?}");
    assert_eq!(fs::read_to_string(old).unwrap(), "replacement");
    assert_eq!(fs::read_to_string(new).unwrap(), "fresh");
}

#[test]
fn paste_never_replaces_or_merges_concurrently_created_siblings() {
    let f = Fixture::new();
    let folder = f.source.join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("child"), "inside").unwrap();
    let file = f.source.join("a");
    fs::write(&file, "data").unwrap();
    let other_folder = f.source.join("folder - 副本");
    let other_file = f.source.join("a - 副本");
    let options = TransferOptions {
        verify: true,
        existing: Existing::Overwrite,
        ..Default::default()
    };
    let result = run_paste(
        &[folder, file],
        &f.source,
        &options,
        false,
        &AtomicBool::new(false),
        |p| {
            if p.phase == "枚举中" && !other_folder.exists() {
                fs::create_dir(&other_folder).unwrap();
            }
            if p.phase == "校验中" && !other_file.exists() {
                fs::write(&other_file, "competitor").unwrap();
            }
        },
    );
    assert_eq!((result.errors, result.changed), (2, false), "{result:?}");
    assert_eq!(fs::read_to_string(&other_file).unwrap(), "competitor");
    assert_eq!(fs::read_dir(&other_folder).unwrap().count(), 0);
}

#[cfg(feature = "sibling-copy-lab")]
#[test]
fn sibling_verified_copy_publishes_complete_contents() {
    let fixture = Fixture::new();
    let source = fixture.source.join("来源.bin");
    let target = fixture.target.join("已提交.bin");
    let bytes: Vec<u8> = (0..600_000).map(|i| (i % 251) as u8).collect();
    fs::write(&source, &bytes).unwrap();
    let copied =
        sibling::copy_fixture_file(&source, &target, true, &AtomicBool::new(false), |_, _| {})
            .unwrap();
    assert_eq!(copied, bytes.len() as u64);
    assert_eq!(fs::read(target).unwrap(), bytes);
    assert_eq!(fs::read_dir(fixture.target.as_path()).unwrap().count(), 1);
}

#[cfg(feature = "sibling-copy-lab")]
#[test]
fn sibling_cancel_after_publish_keeps_the_empty_file_and_its_count() {
    let fixture = Fixture::new();
    let source = fixture.source.join("empty.txt");
    let target = fixture.target.join("empty.txt");
    fs::File::create_new(&source).unwrap();
    let cancel = AtomicBool::new(false);
    let copied = sibling::copy_fixture_file(&source, &target, true, &cancel, |phase, _| {
        if phase == sibling::CopyPhase::Published {
            cancel.store(true, Ordering::Relaxed);
        }
    })
    .unwrap();
    assert!(cancel.load(Ordering::Relaxed));
    assert_eq!(copied, 0);
    assert_eq!(fs::read(&target).unwrap(), b"");
    assert_eq!(fs::read_dir(&fixture.target).unwrap().count(), 1);
}

#[test]
fn safe_verified_copy_streams_empty_dirs_and_conflicts() {
    let f = Fixture::new();
    let src = f.source.join("文 件.txt");
    let out = f.target.join("来源 文件").join("文 件.txt");
    fs::write(&src, "first").unwrap();
    let ads = fs::write(stream(&src), "stream data").is_ok();
    fs::create_dir(f.source.join("空目录")).unwrap();
    let mut opt = TransferOptions {
        verify: true,
        ..Default::default()
    };
    let first = f.copy(std::slice::from_ref(&f.source), &opt);
    assert_eq!(
        (first.files, first.errors, first.bytes, first.changed),
        (1, 0, 5, true),
        "{first:?}"
    );
    assert_eq!(fs::read_to_string(&out).unwrap(), "first");
    assert!(f.target.join("来源 文件/空目录").is_dir());
    if ads {
        assert_eq!(fs::read_to_string(stream(&out)).unwrap(), "stream data");
    }
    fs::write(&src, "second value").unwrap();
    let skip = f.copy(std::slice::from_ref(&f.source), &opt);
    assert_eq!(
        (skip.files, skip.skipped, skip.changed),
        (0, 1, false),
        "{skip:?}"
    );
    opt.existing = Existing::Overwrite;
    let replace = f.copy(std::slice::from_ref(&f.source), &opt);
    assert_eq!((replace.files, replace.errors), (1, 0), "{replace:?}");
    assert_eq!(fs::read_to_string(&out).unwrap(), "second value");
    opt.existing = Existing::Update;
    let same = f.copy(std::slice::from_ref(&f.source), &opt);
    assert_eq!((same.skipped, same.errors), (1, 0), "{same:?}");
    fs::write(&src, "updated").unwrap();
    let update = f.copy(std::slice::from_ref(&f.source), &opt);
    assert_eq!((update.files, update.errors), (1, 0), "{update:?}");
    assert_eq!(fs::read_to_string(&out).unwrap(), "updated");
}

#[cfg(feature = "sibling-copy-lab")]
fn confirmed_ssd(_: &str, _: &AtomicBool) -> io::Result<crate::storage::CopyMedium> {
    Ok(crate::storage::CopyMedium::Ssd)
}

#[cfg(feature = "sibling-copy-lab")]
#[test]
fn hdd_and_unknown_media_fall_back_with_a_reason() {
    let f = Fixture::new();
    let one = f.source.join("a");
    fs::write(&one, b"hello").unwrap();
    for (lookup, reason) in [
        (
            (|_, _| Ok(crate::storage::CopyMedium::HardDisk)) as MediaLookup,
            "机械硬盘或包含机械盘的存储空间",
        ),
        (
            (|_, _| Ok(crate::storage::CopyMedium::Unknown)) as MediaLookup,
            "无法确认物理介质",
        ),
    ] {
        let report = run_inner(
            std::slice::from_ref(&one),
            &f.target,
            &TransferOptions::default(),
            &AtomicBool::new(false),
            |_| {},
            Staging::Sibling(lookup),
            Naming::Original,
        );
        assert_eq!(
            (report.native_files, report.sibling_files, report.errors),
            (1, 0, 0),
            "{report:?}"
        );
        assert_eq!(report.routing_reasons.get(reason), Some(&1), "{report:?}");
        assert_eq!(fs::read(f.target.join("a")).unwrap(), b"hello");
        fs::remove_file(f.target.join("a")).unwrap();
    }
}

#[cfg(feature = "sibling-copy-lab")]
#[test]
fn sibling_job_counts_only_published_files_and_uses_native_for_replacement() {
    let f = Fixture::new();
    let new_file = f.source.join("new.txt");
    let replaced = f.source.join("already-here.txt");
    fs::write(&new_file, "new").unwrap();
    fs::write(&replaced, "replacement").unwrap();
    fs::write(f.target.join("already-here.txt"), "old").unwrap();
    let sources = [new_file, replaced];
    let mut options = TransferOptions {
        verify: true,
        existing: Existing::Overwrite,
        ..Default::default()
    };
    let copy = |options: &TransferOptions| {
        run_inner(
            &sources,
            &f.target,
            options,
            &AtomicBool::new(false),
            |_| {},
            Staging::Sibling(confirmed_ssd),
            Naming::Original,
        )
    };
    let report = copy(&options);
    assert_eq!(report.routing_reasons.get("替换已有目标"), Some(&1));
    assert_eq!(
        report.routing_reasons.get("同卷 NTFS SSD 上的新文件"),
        Some(&1)
    );
    assert_eq!(
        (
            report.sibling_files,
            report.native_files,
            report.files,
            report.errors,
            report.bytes
        ),
        (1, 1, 2, 0, 14),
        "{report:?}"
    );
    assert_eq!(
        fs::read(f.target.join("already-here.txt")).unwrap(),
        b"replacement"
    );
    options.existing = Existing::Skip;
    let skipped = copy(&options);
    assert_eq!(
        (
            skipped.skipped,
            skipped.sibling_files,
            skipped.native_files,
            skipped.errors
        ),
        (2, 0, 0, 0),
        "{skipped:?}"
    );
}

#[cfg(feature = "sibling-copy-lab")]
#[test]
fn sibling_job_cancellation_during_verify_cleans_staged_file() {
    let f = Fixture::new();
    let source = f.source.join("data.bin");
    fs::write(&source, vec![17; 512 * 1024]).unwrap();
    let stop = AtomicBool::new(false);
    let options = TransferOptions {
        verify: true,
        ..Default::default()
    };
    let report = run_inner(
        &[source],
        &f.target,
        &options,
        &stop,
        |p| {
            if p.phase == "校验中" {
                stop.store(true, Ordering::Relaxed);
            }
        },
        Staging::Sibling(confirmed_ssd),
        Naming::Original,
    );
    assert!(report.canceled, "{report:?}");
    assert_eq!(
        (
            report.files,
            report.sibling_files,
            report.native_files,
            report.bytes,
            report.errors
        ),
        (0, 0, 0, 0, 0)
    );
    assert!(!report.changed);
    assert_eq!(fs::read_dir(&f.target).unwrap().count(), 0);
}

#[cfg(feature = "sibling-copy-lab")]
#[test]
fn sibling_job_routes_a_sparse_named_stream_to_native_copy() {
    let f = Fixture::new();
    let path = f.source.join("with-sparse-stream");
    fs::write(&path, b"ordinary default stream").unwrap();
    let named = stream(&path);
    fs::write(&named, b"payload").unwrap();
    let status = std::process::Command::new(
        native::robocopy_path()
            .unwrap()
            .with_file_name("fsutil.exe"),
    )
    .args(["sparse", "setflag"])
    .arg(&named)
    .output()
    .unwrap();
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stdout)
    );
    let options = TransferOptions {
        verify: true,
        ..Default::default()
    };
    let r = run_inner(
        &[path],
        &f.target,
        &options,
        &AtomicBool::new(false),
        |_| {},
        Staging::Sibling(confirmed_ssd),
        Naming::Original,
    );
    assert_eq!(
        r.routing_reasons.get("文件属性或数据流需要原生复制"),
        Some(&1)
    );
    assert_eq!(
        (r.files, r.native_files, r.sibling_files, r.errors),
        (1, 1, 0, 0),
        "{r:?}"
    );
    assert_eq!(
        fs::read(stream(&f.target.join("with-sparse-stream"))).unwrap(),
        b"payload"
    );
}

#[test]
fn safe_cancellation_at_verification_keeps_previous_target() {
    let f = Fixture::new();
    let src = f.source.join("payload.bin");
    let out = f.target.join("payload.bin");
    fs::write(&src, vec![42; 512 * 1024]).unwrap();
    fs::write(&out, "original").unwrap();
    let options = TransferOptions {
        verify: true,
        existing: Existing::Overwrite,
        ..Default::default()
    };
    let stop = AtomicBool::new(false);
    let result = run(&[src], &f.target, &options, &stop, |p| {
        if p.phase == "校验中" {
            stop.store(true, Ordering::Relaxed);
        }
    });
    assert!(result.canceled, "{result:?}");
    assert_eq!((result.files, result.errors), (0, 0));
    assert_eq!(fs::read_to_string(out).unwrap(), "original");
    assert_eq!(fs::read_dir(&f.target).unwrap().count(), 1);
}

#[test]
fn safe_collisions_preserve_input_order_and_errors_are_isolated() {
    let f = Fixture::new();
    let second = f.base.join("source-b");
    fs::create_dir(&second).unwrap();
    let mut inputs = Vec::new();
    for parent in [&f.source, &second] {
        for n in 0..16 {
            let path = parent.join(format!("{n}.txt"));
            fs::write(
                &path,
                parent.file_name().unwrap().to_string_lossy().as_bytes(),
            )
            .unwrap();
            inputs.push(path);
        }
    }
    inputs.push(f.base.join("missing"));
    let mut options = TransferOptions {
        verify: true,
        ..Default::default()
    };
    let skip = f.copy(&inputs, &options);
    assert_eq!(
        (skip.files, skip.skipped, skip.errors),
        (16, 16, 1),
        "{skip:?}"
    );
    assert_eq!(
        fs::read_to_string(f.target.join("15.txt")).unwrap(),
        "来源 文件"
    );
    assert!(
        skip.notes
            .iter()
            .any(|n| n.contains("来源 文件") && n.contains("已写入"))
    );
    assert!(
        skip.notes
            .iter()
            .any(|n| n.contains("source-b") && n.contains("跳过"))
    );
    options.existing = Existing::Overwrite;
    let _locked = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&inputs[3])
        .unwrap();
    let replace = f.copy(&inputs, &options);
    assert!(
        replace
            .notes
            .iter()
            .any(|n| n.contains("来源 文件") && n.contains("已覆盖"))
    );
    assert!(
        replace
            .notes
            .iter()
            .any(|n| n.contains("source-b") && n.contains("已覆盖"))
    );
    assert_eq!(
        (replace.files, replace.skipped, replace.errors),
        (31, 0, 2),
        "{replace:?}"
    );
    for n in 0..16 {
        assert_eq!(
            fs::read_to_string(f.target.join(format!("{n}.txt"))).unwrap(),
            "source-b"
        );
    }
}

#[test]
fn unsafe_paths_are_rejected_before_writes() {
    let f = Fixture::new();
    let src = f.source.join("keep.txt");
    let other = f.base.join("separate.txt");
    fs::write(&src, "sentinel").unwrap();
    fs::write(&other, "no writes").unwrap();
    let nested = f.source.join("nested");
    fs::create_dir(&nested).unwrap();
    for engine in [Engine::Safe, Engine::Robocopy] {
        let opt = TransferOptions {
            engine,
            existing: Existing::Overwrite,
            ..Default::default()
        };
        let result = run(
            &[other.clone(), f.source.clone()],
            &nested,
            &opt,
            &AtomicBool::new(false),
            |_| {},
        );
        assert_eq!((result.errors, result.changed), (1, false), "{result:?}");
        assert_eq!(fs::read_dir(&nested).unwrap().count(), 0);
        let self_copy = run(
            std::slice::from_ref(&src),
            &f.source,
            &opt,
            &AtomicBool::new(false),
            |_| {},
        );
        assert_eq!((self_copy.errors, self_copy.changed), (1, false));
        assert_eq!(f.copy(&[stream(&src)], &opt).errors, 1);
        let hard = f.target.join("keep.txt");
        fs::hard_link(&src, &hard).unwrap();
        let identity = f.copy(std::slice::from_ref(&src), &opt);
        assert_eq!(
            (identity.errors, identity.changed),
            (1, false),
            "{identity:?}"
        );
        fs::remove_file(hard).unwrap();
        assert_eq!(fs::read_to_string(&src).unwrap(), "sentinel");
    }
}

#[test]
fn robocopy_copies_only_selection_groups_and_honors_policy() {
    let f = Fixture::new();
    fs::write(f.source.join("not selected.txt"), "x").unwrap();
    let mut selected = Vec::new();
    for i in 0..257 {
        let path = f.source.join(format!("a & ({i}).txt"));
        fs::write(&path, i.to_string()).unwrap();
        selected.push(path);
    }
    let mut opt = TransferOptions {
        engine: Engine::Robocopy,
        retries: 0,
        ..Default::default()
    };
    let first = f.copy(&selected, &opt);
    assert_eq!(
        (first.errors, first.completed_batches, first.total_batches),
        (0, 2, 2),
        "{first:?}"
    );
    assert!(!f.target.join("not selected.txt").exists());
    assert_eq!(fs::read_dir(&f.target).unwrap().count(), 257);
    fs::write(&selected[0], "difference").unwrap();
    let out = f.target.join(selected[0].file_name().unwrap());
    let skip = f.copy(&selected[..1], &opt);
    assert_eq!((skip.errors, skip.completed_batches), (0, 1), "{skip:?}");
    assert_eq!(fs::read_to_string(&out).unwrap(), "0");
    opt.restartable = true;
    assert_eq!(f.copy(&selected[..1], &opt).errors, 1);
    opt.existing = Existing::Update;
    let update = f.copy(&selected[..1], &opt);
    assert_eq!(update.errors, 0, "{update:?}");
    assert_eq!(fs::read_to_string(&out).unwrap(), "difference");
}

#[test]
fn robocopy_reports_native_read_failures_and_can_stop_a_retry() {
    let f = Fixture::new();
    let src = f.source.join("locked.bin");
    fs::write(&src, "data").unwrap();
    let _lock = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&src)
        .unwrap();
    let mut opt = TransferOptions {
        engine: Engine::Robocopy,
        retries: 0,
        ..Default::default()
    };
    let result = f.copy(std::slice::from_ref(&src), &opt);
    assert_eq!(result.errors, 1, "{result:?}");
    assert!(
        result
            .notes
            .iter()
            .any(|n| n.contains("退出码") && n.contains("0x") && n.contains("locked.bin")),
        "{result:?}"
    );
    opt.retries = 5;
    let stop = AtomicBool::new(false);
    let canceled = run(&[src], &f.target, &opt, &stop, |p| {
        if p.phase == "Robocopy 运行中" {
            stop.store(true, Ordering::Relaxed);
        }
    });
    assert!(
        canceled.canceled && canceled.errors == 0 && canceled.completed_batches == 0,
        "{canceled:?}"
    );
    assert!(!f.target.join("locked.bin").exists());
}

#[test]
fn junctions_are_excluded_and_never_redirect_writes() {
    use std::process::Command;
    let f = Fixture::new();
    let outside = f.base.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("outside.txt"), "sentinel").unwrap();
    let make_junction = |link: &Path| {
        let shell = native::robocopy_path()
            .unwrap()
            .with_file_name("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        let status = Command::new(shell).args(["-NoProfile","-NonInteractive","-Command",
            "$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:ATLAS_TEST_LINK -Target $env:ATLAS_TEST_OUTSIDE | Out-Null"])
            .env("ATLAS_TEST_LINK",link).env("ATLAS_TEST_OUTSIDE",&outside).output().unwrap();
        assert!(
            status.status.success(),
            "{}",
            String::from_utf8_lossy(&status.stderr)
        );
    };
    let link = f.source.join("source-junction");
    make_junction(&link);
    let nested = f.source.join("nested");
    fs::create_dir(&nested).unwrap();
    fs::create_dir(f.source.join("empty")).unwrap();
    fs::write(nested.join("outside.txt"), "new data").unwrap();
    for engine in [Engine::Safe, Engine::Robocopy] {
        let opt = TransferOptions {
            engine,
            existing: Existing::Update,
            retries: 0,
            ..Default::default()
        };
        let result = f.copy(std::slice::from_ref(&f.source), &opt);
        assert_eq!(result.errors, 0, "{result:?}");
        let output = f.target.join("来源 文件");
        assert!(output.join("empty").is_dir());
        assert!(!output.join("source-junction").exists());
        let explicit = f.copy(&[link.join("outside.txt")], &opt);
        assert_eq!(
            (explicit.errors, explicit.changed),
            (1, false),
            "{explicit:?}"
        );
        let dest = output.join("nested");
        fs::remove_file(dest.join("outside.txt")).unwrap();
        fs::remove_dir(&dest).unwrap();
        make_junction(&dest);
        let blocked = f.copy(std::slice::from_ref(&f.source), &opt);
        if engine == Engine::Robocopy {
            assert_eq!(
                (blocked.errors, blocked.completed_batches, blocked.changed),
                (1, 0, false),
                "{blocked:?}"
            );
        } else {
            assert!(blocked.errors == 0 && blocked.skipped >= 2, "{blocked:?}");
        }
        assert_eq!(
            fs::read_to_string(outside.join("outside.txt")).unwrap(),
            "sentinel"
        );
        fs::remove_dir(dest).unwrap();
    }
    fs::remove_dir(link).unwrap();
}

#[test]
fn safe_cancel_reports_blocked_stage() {
    let f = Fixture::new();
    let src = f.source.join("payload");
    fs::write(&src, vec![42; 512 * 1024]).unwrap();
    let stop = AtomicBool::new(false);
    let held = Mutex::new(None);
    let options = TransferOptions {
        verify: true,
        ..Default::default()
    };
    let report = run(&[src], &f.target, &options, &stop, |p| {
        if p.phase == "校验中" && !stop.swap(true, Ordering::Relaxed) {
            let path = fs::read_dir(&f.target)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            let lock = OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(path.join("data"))
                .unwrap();
            *held.lock().unwrap() = Some((path, lock));
        }
    });
    let (path, _lock) = held.into_inner().unwrap().unwrap();
    // Windows TEMP may use a different case or short names than the resolved destination.
    let path = fs::canonicalize(path).unwrap();
    assert!(report.canceled && report.errors == 1, "{report:?}");
    assert!(
        report
            .notes
            .iter()
            .any(|s| s.contains(&*path.to_string_lossy()) && s.contains("清理")),
        "{report:?}"
    );
}
