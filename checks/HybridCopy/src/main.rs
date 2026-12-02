use serde_json::{Value, json};
use std::{
    env,
    error::Error,
    io::{self, BufRead, Read, Write},
    process::{ChildStdin, ChildStdout, Command, Stdio},
    time::Instant,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const MAX: usize = 1024 * 1024;

fn copy(input: &mut ChildStdin, output: &mut ChildStdout, request: &[u8]) -> Result<Value> {
    if request.is_empty() || request.len() > MAX {
        return Err("invalid request length".into());
    }
    let started = Instant::now();
    input.write_all(&(request.len() as u32).to_le_bytes())?;
    input.write_all(request)?;
    input.flush()?;
    let mut header = [0; 4];
    output.read_exact(&mut header)?;
    let length = u32::from_le_bytes(header) as usize;
    if length == 0 || length > MAX {
        return Err("invalid worker response length".into());
    }
    let mut reply = vec![0; length];
    output.read_exact(&mut reply)?;
    let mut value: Value = serde_json::from_slice(&reply)?;
    value["requestMs"] = json!(started.elapsed().as_secs_f64() * 1000.);
    Ok(value)
}

fn serve(input: &mut ChildStdin, output: &mut ChildStdout) -> Result<()> {
    println!("{}", json!({"ready": true}));
    let stdin = io::stdin();
    let mut lines = stdin.lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        let size = (&mut lines)
            .take(MAX as u64 + 2)
            .read_until(b'\n', &mut line)?;
        if size == 0 {
            return Ok(());
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        }
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        println!("{}", copy(input, output, &line)?);
    }
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let request = match args.as_slice() {
        [mode] if mode == "serve" => None,
        [mode, source, destination, flags @ ..]
            if mode == "copy" && (flags.is_empty() || flags == ["--verify"]) =>
        {
            Some(serde_json::to_vec(&json!({
                "source": source, "destination": destination, "verify": !flags.is_empty()
            }))?)
        }
        _ => return Err("usage: atlas-hybrid copy SOURCE DESTINATION [--verify] | serve".into()),
    };
    let worker = env::current_exe()?.with_file_name("HybridCopyWorker.exe");
    let mut child = Command::new(worker)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let mut output = child.stdout.take().unwrap();
    let mut ready = [0];
    output.read_exact(&mut ready)?;
    if ready != [1] {
        return Err("unexpected worker protocol".into());
    }
    let status = if let Some(request) = request {
        let reply = copy(&mut input, &mut output, &request)?;
        println!("{reply}");
        if reply["errors"] != 0 || reply["skipped"] != 0 || reply["canceled"] != false {
            Err("copy incomplete".into())
        } else {
            Ok(())
        }
    } else {
        serve(&mut input, &mut output)
    };
    drop(input); // EOF ends a healthy idle worker.
    if !child.wait()?.success() {
        return Err("copy worker exited with an error".into());
    }
    status
}
