use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn resource_compiler() -> PathBuf {
    if let Some(rc) = env::var_os("RC") {
        return rc.into();
    }
    if let Some(root) = env::var_os("ProgramFiles(x86)") {
        let kits = Path::new(&root).join("Windows Kits/10/bin");
        if let Ok(entries) = kits.read_dir()
            && let Some(rc) = entries
                .flatten()
                .map(|entry| entry.path().join("x64/rc.exe"))
                .filter(|file| file.is_file())
                .max()
        {
            return rc;
        }
    }
    "rc.exe".into()
}

fn main() {
    println!("cargo:rerun-if-changed=../../src/Atlas/Atlas.ico");
    println!("cargo:rerun-if-env-changed=RC");
    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let version = env!("CARGO_PKG_VERSION");
    let fields = version.replace('.', ",");
    let source = dir.join("Atlas.rc");
    let object = dir.join("Atlas.res");
    std::fs::write(
        &source,
        format!(
            r#"
1 ICON "../../src/Atlas/Atlas.ico"
1 VERSIONINFO
 FILEVERSION {fields},0
 PRODUCTVERSION {fields},0
 FILEOS 0x40004
 FILETYPE 1
BEGIN
 BLOCK "StringFileInfo"
 BEGIN
  BLOCK "040904B0"
  BEGIN
   VALUE "ProductName", "Atlas\0"
   VALUE "ProductVersion", "{version}\0"
   VALUE "FileVersion", "{version}.0\0"
   VALUE "FileDescription", "Atlas File Manager\0"
   VALUE "OriginalFilename", "Atlas.exe\0"
  END
 END
 BLOCK "VarFileInfo"
 BEGIN
  VALUE "Translation", 0x0409, 1200
 END
END
"#
        ),
    )
    .expect("write Atlas resources");
    let status = Command::new(resource_compiler())
        .arg("/nologo")
        .arg("/fo")
        .arg(&object)
        .arg(&source)
        .status()
        .expect("install the Windows SDK or set RC to rc.exe");
    assert!(status.success(), "Windows resource compiler failed");
    println!("cargo:rustc-link-arg-bin=atlas-gpui={}", object.display());
}
