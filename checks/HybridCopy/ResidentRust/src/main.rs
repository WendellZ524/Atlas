use atlas_rust::transfer::{self, TransferOptions};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env,
    error::Error,
    io::{self, BufRead, Read},
    path::PathBuf,
    sync::atomic::AtomicBool,
    time::Instant,
};

#[derive(Deserialize)]
struct Request {
    source: PathBuf,
    destination: PathBuf,
    #[serde(default)]
    verify: bool,
    #[serde(default)]
    sibling: bool,
}

fn copy(line: &[u8]) -> Result<Value, Box<dyn Error>> {
    let request_start = Instant::now();
    let job: Request = serde_json::from_slice(line)?;
    let sources = [std::path::absolute(job.source)?];
    let destination = std::path::absolute(job.destination)?;
    let options = TransferOptions {
        verify: job.verify,
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);
    let start = Instant::now();
    let report = if job.sibling {
        #[cfg(not(feature = "protected-bench"))]
        return Err("rebuild the worker with --features protected-bench".into());
        #[cfg(feature = "protected-bench")]
        transfer::run_with_sibling(&sources, &destination, &options, &cancel, |_| {})
    } else {
        transfer::run(&sources, &destination, &options, &cancel, |_| {})
    };
    let ms = start.elapsed().as_secs_f64() * 1000.;
    Ok(json!({
        "ms": ms, "requestMs": request_start.elapsed().as_secs_f64() * 1000.,
        "files": report.files, "bytes": report.bytes, "errors": report.errors,
        "skipped": report.skipped, "canceled": report.canceled, "notes": report.notes,
        "siblingFiles": report.sibling_files, "nativeFiles": report.native_files,
        "routingReasons": report.routing_reasons
    }))
}

fn main() -> Result<(), Box<dyn Error>> {
    if !env::args().skip(1).eq(["serve"]) {
        return Err("usage: atlas-warm-rust serve".into());
    }
    const MAX: usize = 1024 * 1024;
    let mut input = io::stdin().lock();
    let mut line = Vec::new();
    println!("{}", json!({"ready": true}));
    loop {
        line.clear();
        if (&mut input)
            .take(MAX as u64 + 2)
            .read_until(b'\n', &mut line)?
            == 0
        {
            return Ok(());
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        }
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        if line.len() > MAX {
            return Err("request exceeds 1 MiB".into());
        }
        println!("{}", copy(&line)?);
    }
}
