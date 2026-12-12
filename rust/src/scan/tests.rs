use super::*;
use std::os::windows::{fs::OpenOptionsExt, process::CommandExt};
use std::sync::atomic::AtomicUsize;
use std::{fs, io, process::Command};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "atlas-rust-dir-test-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQUENCE.fetch_add(1, AtomicOrdering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn junction(path: &Path, target: &Path) {
    let status = Command::new("powershell.exe").creation_flags(0x08000000)
        .args(["-NoProfile","-NonInteractive","-Command",
        "$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:ATLAS_SCAN_TEST_LINK -Target $env:ATLAS_SCAN_TEST_TARGET | Out-Null"])
        .env("ATLAS_SCAN_TEST_LINK",path).env("ATLAS_SCAN_TEST_TARGET",target).status().unwrap();
    assert!(status.success());
}
fn run(path: &Path) -> ScanResult {
    scan(path, &AtomicBool::new(false)).unwrap()
}

#[test]
fn counts_subtotals_ranking_and_full_paths() {
    let temp = Fixture::new();
    let root = &temp.0;
    fs::create_dir(root.join("wide")).unwrap();
    fs::create_dir(root.join("空")).unwrap();
    fs::create_dir(root.join("branch")).unwrap();
    fs::create_dir(root.join("branch").join("deep")).unwrap();
    for i in 0..130 {
        fs::write(root.join("wide").join(format!("{i:03}.bin")), vec![1; i]).unwrap();
    }
    fs::write(root.join("branch").join("deep").join("129.bin"), [2; 129]).unwrap();
    fs::write(root.join("wide").join("Ω"), [0]).unwrap();
    let r = run(root);
    let sum = 129 * 130 / 2 + 129 + 1;
    assert_eq!(
        (r.files, r.directories, r.bytes, r.errors, r.skipped),
        (132, 4, sum, 0, 0)
    );
    let top = &r.largest;
    assert_eq!(top.len(), 100);
    assert_eq!(
        r.full_path(top[0]),
        root.join("branch").join("deep").join("129.bin")
    );
    assert_eq!(r.full_path(top[1]), root.join("wide").join("129.bin"));
    for i in 2..100 {
        assert_eq!(r.nodes[top[i]].bytes, 130 - i as u64);
    }
    let rows = r.children(0);
    assert_eq!(rows.len(), 3);
    assert_eq!(r.nodes[rows[0]].bytes, 129 * 130 / 2 + 1);
    assert_eq!(r.nodes[rows[1]].bytes, 129);
    assert_eq!(r.nodes[rows[2]].bytes, 0);
    assert_eq!(r.children(rows[0]).len(), 131);
}

#[test]
fn junction_at_root_and_below_is_skipped() {
    let temp = Fixture::new();
    let root = temp.0.join("selected");
    fs::create_dir(&root).unwrap();
    let outside = temp.0.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("sentinel"), [1; 8191]).unwrap();
    fs::write(root.join("inside"), [0; 17]).unwrap();
    let link = root.join("link");
    junction(&link, &outside);
    let r = run(&root);
    assert_eq!(
        (r.files, r.directories, r.bytes, r.skipped, r.errors),
        (1, 1, 17, 1, 0)
    );
    assert_eq!(r.largest.len(), 1);
    let r = run(&link);
    assert_eq!(
        (r.files, r.directories, r.bytes, r.skipped, r.errors),
        (0, 0, 0, 1, 0)
    );
    assert!(r.nodes[0].skipped);
}

#[test]
fn replacement_between_enumeration_and_open_cannot_escape() {
    let temp = Fixture::new();
    let selected = temp.0.join("selected");
    let child = selected.join("victim");
    fs::create_dir_all(&child).unwrap();
    let outside = temp.0.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("sentinel"), [1; 8191]).unwrap();
    let anchor = native::open_root(&selected).unwrap();
    let mut names = vec![];
    native::enumerate(
        &anchor,
        &mut [0; 8192],
        &AtomicBool::new(false),
        |name, _, _| names.push(name.to_vec()),
    )
    .unwrap();
    assert_eq!(names.len(), 1);
    fs::rename(&child, selected.join("moved")).unwrap();
    junction(&child, &outside);
    // Exercise both the NTFS and provider-neutral safe-open paths.
    for local in [native::local_ntfs(&anchor), false] {
        let error = native::open_child(&anchor, &names[0], local).unwrap_err();
        assert!(
            matches!(error, native::REPARSE_ENCOUNTERED | 681),
            "unexpected error {error}"
        );
    }
}

#[test]
fn inaccessible_directory_is_counted_and_flagged() {
    let temp = Fixture::new();
    let child = temp.0.join("blocked");
    fs::create_dir(&child).unwrap();
    fs::write(child.join("hidden"), [1; 17]).unwrap();
    let _exclusive = fs::OpenOptions::new()
        .access_mode(0x81)
        .share_mode(0)
        .custom_flags(0x02000000)
        .open(&child)
        .unwrap();
    let result = run(&temp.0);
    assert_eq!(
        (
            result.files,
            result.directories,
            result.bytes,
            result.errors
        ),
        (0, 1, 0, 1)
    );
    assert!(result.nodes[result.children(0)[0]].read_error);
    assert!(result.first_error.as_deref().unwrap().contains("blocked"));
}

#[test]
fn cancellation_and_file_selection() -> io::Result<()> {
    let temp = Fixture::new();
    let file = temp.0.join("file");
    fs::write(&file, [])?;
    assert!(scan(&file, &AtomicBool::new(false)).is_err());
    assert_eq!(
        scan(&temp.0, &AtomicBool::new(true)).unwrap_err(),
        "扫描已取消"
    );
    Ok(())
}

#[test]
fn directory_scan_counts_each_hard_link_and_the_unnamed_stream_only() {
    let temp = Fixture::new();
    let file = temp.0.join("original");
    fs::write(&file, [0; 17]).unwrap();
    // An exFAT temporary volume may support neither hard links nor named streams.
    let linked = match fs::hard_link(&file, temp.0.join("alias")) {
        Ok(()) => true,
        Err(e) if matches!(e.raw_os_error(), Some(1 | 50)) => false,
        Err(e) => panic!("{e}"),
    };
    let stream = temp.0.join("original:metadata");
    let _ = fs::write(stream, [1; 8191]);
    let result = run(&temp.0);
    let aliases = if linked { 2 } else { 1 };
    assert_eq!(
        (result.files, result.bytes, result.errors),
        (aliases, 17 * aliases, 0)
    );
}
