use crate::{desktop, mft, scan, storage, transfer};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    ffi::{OsStr, OsString},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Instant,
};

fn peak() -> usize {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        size: u32,
        faults: u32,
        peak: usize,
        working: usize,
        pool_peak: usize,
        pool: usize,
        nonpaged_peak: usize,
        nonpaged: usize,
        pagefile: usize,
        pagefile_peak: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn K32GetProcessMemoryInfo(h: *mut std::ffi::c_void, c: *mut Counters, len: u32) -> i32;
    }
    let mut c = Counters {
        size: size_of::<Counters>() as u32,
        ..Default::default()
    };
    if unsafe {
        K32GetProcessMemoryInfo(
            windows_sys::Win32::System::Threading::GetCurrentProcess(),
            &mut c,
            c.size,
        )
    } == 0
    {
        0
    } else {
        c.peak
    }
}
fn tree_digest(r: &scan::ScanResult) -> String {
    let mut rows: Vec<Vec<u16>> = Vec::with_capacity(r.nodes.len());
    let tf = |v| if v { "True" } else { "False" };
    for i in 1..r.nodes.len() {
        let node = &r.nodes[i];
        let full = r.full_path(i);
        let mut row: Vec<u16> = full
            .strip_prefix(&r.root)
            .expect("scan node under root")
            .as_os_str()
            .encode_wide()
            .collect();
        row.extend(
            format!(
                "\0{}\0{}\0{}\0{}\n",
                tf(node.is_dir),
                node.bytes,
                tf(node.skipped),
                tf(node.read_error)
            )
            .encode_utf16(),
        );
        rows.push(row);
    }
    rows.sort_unstable();
    let mut h = Sha256::new();
    for s in rows {
        h.update(String::from_utf16_lossy(&s).as_bytes())
    }
    format!("{:X}", h.finalize())
}
fn ranking_digest(result: &scan::ScanResult) -> String {
    let mut digest = Sha256::new();
    for &id in &result.largest {
        let full = result.full_path(id);
        let relative = full
            .strip_prefix(&result.root)
            .expect("scan node under root");
        digest.update(relative.as_os_str().to_string_lossy().as_bytes());
        digest.update(format!("\0{}\n", result.nodes[id].bytes));
    }
    format!("{:X}", digest.finalize())
}
pub fn show_error(e: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    let msg: Vec<_> = OsStr::new(e).encode_wide().chain(Some(0)).collect();
    let title: Vec<_> = "Atlas Rust".encode_utf16().chain(Some(0)).collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            msg.as_ptr(),
            title.as_ptr(),
            MB_ICONERROR,
        );
    }
}
pub fn run(args: Vec<OsString>, gui: bool) -> Result<(), String> {
    let cmd = args.first().and_then(|s| s.to_str()).unwrap_or("");
    if cmd == "--mft-helper" {
        return mft::helper(&args[1..]);
    }
    if cmd == "--disk-info" {
        println!(
            "{}",
            serde_json::to_string(&storage::volumes()?).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    if gui {
        return match args.as_slice() {
            [] => desktop::run(None),
            [p] => desktop::run(Some(PathBuf::from(p))),
            _ => Err("Atlas-Rust.exe [路径] | --disk-info".into()),
        };
    }
    let usage = if cfg!(feature = "sibling-copy-lab") {
        "atlas-bench browse PATH | scan PATH [--digest] | mft DRIVE | copy SOURCE DEST [--verify] [--sibling] | --disk-info"
    } else {
        "atlas-bench browse PATH | scan PATH [--digest] | mft DRIVE | copy SOURCE DEST [--verify] | --disk-info"
    };
    let path = args.get(1).map(Path::new).ok_or(usage)?;
    let cancel = AtomicBool::new(false);
    let start = Instant::now();
    let ms = || start.elapsed().as_secs_f64() * 1000.;
    let out = match cmd {
        "scan" | "mft" if args.len() == 2 || (args.len() == 3 && args[2] == "--digest") => {
            let r = if cmd == "mft" {
                mft::scan(path, &cancel)?
            } else {
                scan::scan(path, &cancel)?
            };
            let at_root = r.children(0).len();
            let elapsed = ms();
            let memory = peak();
            let digest = if args.len() == 3 {
                Value::String(tree_digest(&r))
            } else {
                Value::Null
            };
            let ranking = if args.len() == 3 {
                Some(ranking_digest(&r))
            } else {
                None
            };
            json!({"ms":elapsed,"peak":memory,"files":r.files,"directories":r.directories,"bytes":r.bytes,"skipped":r.skipped,"errors":r.errors,"topEntries":r.largest.len(),"rootEntries":at_root,"digest":digest,"rankingDigest":ranking})
        }
        "browse" if args.len() == 2 => {
            let (f, d, b) = desktop::browse_metrics(path)?;
            json!({"ms":ms(),"peak":peak(),"files":f,"directories":d,"bytes":b})
        }
        "copy" if args.len() >= 3 => {
            let mut verify = false;
            let mut sibling = false;
            for flag in &args[3..] {
                match flag.to_str() {
                    Some("--verify") if !verify => verify = true,
                    Some("--sibling") if !sibling && cfg!(feature = "sibling-copy-lab") => {
                        sibling = true
                    }
                    Some("--sibling") if !cfg!(feature = "sibling-copy-lab") => {
                        return Err("--sibling requires the sibling-copy-lab build feature".into());
                    }
                    _ => return Err(usage.into()),
                }
            }
            let options = transfer::TransferOptions {
                verify,
                ..Default::default()
            };
            let runner = transfer::run;
            #[cfg(feature = "sibling-copy-lab")]
            let runner: fn(_, _, _, _, fn(transfer::Progress)) -> _ = if sibling {
                transfer::run_with_sibling
            } else {
                runner
            };
            let r = runner(
                &[path.to_owned()],
                Path::new(&args[2]),
                &options,
                &cancel,
                |_| {},
            );
            json!({"ms":ms(),"peak":peak(),"files":r.files,"bytes":r.bytes,"errors":r.errors,"skipped":r.skipped,
                "nativeFiles":r.native_files,"siblingFiles":r.sibling_files,"routingReasons":r.routing_reasons,"notes":r.notes})
        }
        _ => return Err(usage.into()),
    };
    println!("{out}");
    Ok(())
}
