use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};
fn find_rc() -> PathBuf {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return "rc.exe".into();
    }
    let kits = env::var_os("WindowsSdkDir")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(
                env::var_os("ProgramFiles(x86)").expect("Windows SDK requires Program Files"),
            )
            .join("Windows Kits/10")
        });
    let mut versions: Vec<_> = fs::read_dir(kits.join("bin"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    versions.sort_by_cached_key(|p| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .split('.')
            .filter_map(|s| s.parse::<u32>().ok())
            .collect::<Vec<_>>()
    });
    versions
        .into_iter()
        .rev()
        .map(|p| p.join("x64/rc.exe"))
        .find(|p| p.is_file())
        .expect("Install Windows SDK (x64 rc.exe)")
}
fn main() {
    if env::var("TARGET").as_deref() != Ok("x86_64-pc-windows-msvc") {
        panic!("Atlas Rust targets Windows x64 MSVC")
    }
    println!("cargo:rerun-if-changed=atlas.rc");
    println!("cargo:rerun-if-changed=../src/Atlas/Atlas.ico");
    println!("cargo:rerun-if-changed=desktop.manifest");
    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let resource = dir.join("atlas.res");
    let ok = Command::new(find_rc())
        .args(["/nologo", "/fo"])
        .arg(&resource)
        .arg("atlas.rc")
        .status()
        .expect("run Windows resource compiler");
    assert!(ok.success(), "resource compilation failed");
    println!("cargo:rustc-link-arg-bin=atlas-rust={}", resource.display());
    let manifest = Path::new("desktop.manifest")
        .canonicalize()
        .expect("desktop manifest");
    println!("cargo:rustc-link-arg-bin=atlas-rust=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bin=atlas-rust=/MANIFESTINPUT:{}",
        manifest.display()
    );
}
