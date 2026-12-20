//! One interactive shell session. Blocking pipe IO, child management and prompt reports
//! live off the UI thread. Input and output are bounded independently.
#[path = "pty/shell.rs"]
mod shell;
#[path = "pty/windows.rs"]
mod win;
pub use shell::ShellKind;

use std::{
    env,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf, Prefix},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use win::{Console, Process};

#[derive(Debug)]
pub enum Event {
    Output(String),
    Directory(PathBuf),
    Exited(u32),
    Error(String),
}

pub struct Session {
    input: SyncSender<String>,
    events: Receiver<Event>,
    stopped: Arc<AtomicBool>,
    size: Arc<AtomicU32>,
}

fn local(path: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    if !path.is_absolute()
        || !path
            .to_str()
            .is_some_and(|s| !s.chars().any(char::is_control))
    {
        return false;
    }
    // Reject mapped network drives before checking for an executable or directory.
    let root = [u16::from(letter), b':' as u16, b'\\' as u16, 0];
    matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 6)
}

// The interactive UI never joins a worker. After all windows are gone, give
// the last session a bounded opportunity to clean up prompt files.
static WORKERS: AtomicUsize = AtomicUsize::new(0);
struct Worker;
impl Drop for Worker {
    fn drop(&mut self) {
        WORKERS.fetch_sub(1, Ordering::Release);
    }
}

pub fn wait_for_shutdown() -> bool {
    let deadline = std::time::Instant::now() + Duration::from_millis(1500);
    while WORKERS.load(Ordering::Acquire) != 0 {
        if std::time::Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(5));
    }
    true
}

impl Session {
    pub fn start(path: &Path) -> Result<Self, String> {
        Self::start_with(path, ShellKind::preferred())
    }
    pub fn start_with(path: &Path, engine: ShellKind) -> Result<Self, String> {
        if !local(path) {
            return Err("终端需要本地绝对路径".into());
        }
        let (input, rx) = mpsc::sync_channel(128);
        let (tx, events) = mpsc::sync_channel(64);
        let stopped = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&stopped);
        let size = Arc::new(AtomicU32::new(0));
        let resize = Arc::clone(&size);
        let path = path.to_owned();
        WORKERS.fetch_add(1, Ordering::Relaxed);
        let worker = Worker;
        thread::Builder::new()
            .name("atlas-session".into())
            .spawn(move || {
                let _worker = worker;
                let result = run(engine, &path, rx, &tx, &cancel, resize);
                cancel.store(true, Ordering::Release);
                let _ = tx.send(match result {
                    Ok(code) => Event::Exited(code),
                    Err(error) => Event::Error(error.to_string()),
                });
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            input,
            events,
            stopped,
            size,
        })
    }
    pub fn write(&self, text: &str) -> Result<(), String> {
        if text.len() > 65536 {
            return Err("一次最多输入 64 KiB".into());
        }
        if self.stopped.load(Ordering::Acquire) {
            return Err("终端已结束".into());
        }
        self.input.try_send(text.to_owned()).map_err(|e| match e {
            mpsc::TrySendError::Full(_) => "终端忙，输入未发送".into(),
            mpsc::TrySendError::Disconnected(_) => "终端已结束".into(),
        })
    }
    pub fn resize(&self, cols: u16, rows: u16) {
        // Coalesce resize bursts. A full input queue already guarantees a wakeup.
        let size = (u32::from(cols.max(1)) << 16) | u32::from(rows.max(1));
        if self.size.swap(size, Ordering::AcqRel) == 0 {
            let _ = self.input.try_send(String::new());
        }
    }
    /// Requests asynchronous close. Keep draining events to observe the exit.
    pub fn close(&self) {
        self.stopped.store(true, Ordering::Release);
    }
    pub fn try_event(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

const INIT: &str = r#"
export PATH=/mingw64/bin:/usr/bin:$PATH
unset HISTFILE
readonly __atlas_root="${BASH_SOURCE[0]%/*}"
__atlas_seq=0
__atlas_prompt() {
    builtin printf '%s' "$(builtin pwd -W)" > "$__atlas_root/report.tmp"
    /usr/bin/mv -f "$__atlas_root/report.tmp" "$__atlas_root/prompt$((++__atlas_seq))"
}
PROMPT_COMMAND=__atlas_prompt
PS1='\w \$ '
"#;

struct Reports(PathBuf);
impl Reports {
    fn create(engine: ShellKind) -> io::Result<Self> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = env::temp_dir().join(format!("atlas-gpui-pty-{}-{nonce}", std::process::id()));
        fs::create_dir(&path)?;
        let reports = Self(path);
        if engine == ShellKind::Bash {
            fs::write(reports.0.join("init"), INIT.replace('\r', ""))?;
        }
        Ok(reports)
    }
    fn read(&self, index: u64) -> io::Result<Option<PathBuf>> {
        let report = self.0.join(format!("prompt{index}"));
        let mut path = String::new();
        match File::open(&report) {
            Ok(file) => {
                file.take(131072).read_to_string(&mut path)?;
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        }
        fs::remove_file(report)?;
        Ok(Some(PathBuf::from(path.replace('/', "\\"))))
    }
}
impl Drop for Reports {
    fn drop(&mut self) {
        if let Ok(files) = fs::read_dir(&self.0) {
            for file in files.flatten() {
                let name = file.file_name();
                let name = name.to_string_lossy();
                if matches!(&*name, "init" | "report.tmp" | "prompt.tmp")
                    || name
                        .strip_prefix("prompt")
                        .is_some_and(|s| s.parse::<u64>().is_ok())
                {
                    let _ = fs::remove_file(file.path());
                }
            }
        }
        let _ = fs::remove_dir(&self.0);
    }
}

fn run(
    engine: ShellKind,
    cwd: &Path,
    input: Receiver<String>,
    events: &SyncSender<Event>,
    cancel: &Arc<AtomicBool>,
    size: Arc<AtomicU32>,
) -> io::Result<u32> {
    let exe = engine.executable()?;
    let reports = Reports::create(engine)?;
    let (console, mut stdin, stdout) = Console::open()?;
    let tx = events.clone();
    let win32_input = Arc::new(AtomicBool::new(false));
    let advertised = Arc::clone(&win32_input);
    let reader = thread::Builder::new()
        .name("atlas-output".into())
        .spawn(move || read_output(stdout, &tx, &advertised))?;
    let process = Process::start(
        &console,
        cwd,
        exe,
        &engine.arguments(&reports.0)?,
        &engine.environment(&reports.0, cwd),
    )?;
    let console = Arc::new(console);
    let sizer = Arc::clone(&console);
    let stopped = Arc::clone(cancel);
    let errors = events.clone();
    let writer = thread::Builder::new()
        .name("atlas-input".into())
        .spawn(move || {
            while !stopped.load(Ordering::Acquire) {
                match input.recv_timeout(Duration::from_millis(30)) {
                    Ok(text) => {
                        let dimensions = size.swap(0, Ordering::AcqRel);
                        if dimensions != 0 {
                            let resized =
                                sizer.resize((dimensions >> 16) as u16, dimensions as u16);
                            if let Err(e) = resized {
                                let _ = errors.send(Event::Error(e.to_string()));
                                break;
                            }
                            // Git Bash can consume the first input record after a resize.
                            // Only on a host that advertised Win32 input, follow the resize
                            // with a key-up record with no virtual key, scan code or text.
                            // This goes down this session's pipe, never to the desktop.
                            if engine == ShellKind::Bash
                                && win32_input.load(Ordering::Acquire)
                                && let Err(e) = stdin.write_all(b"\x1b[0;0;0;0;0;1_")
                            {
                                let _ = errors.send(Event::Error(e.to_string()));
                                break;
                            }
                        }
                        if stdin.write_all(text.as_bytes()).is_err() {
                            break;
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                }
            }
        })?;
    let mut index = 1;
    while !cancel.load(Ordering::Acquire) && process.poll(25)?.is_none() {
        while let Some(dir) = reports.read(index)? {
            index += 1;
            if local(&dir) && dir.is_dir() && events.send(Event::Directory(dir)).is_err() {
                break;
            }
        }
    }
    let code = process.finish()?;
    cancel.store(true, Ordering::Release);
    drop(process);
    drop(console);
    let _ = writer.join();
    let _ = reader.join();
    Ok(code)
}

fn read_output(mut stream: impl Read, tx: &SyncSender<Event>, win32_input: &AtomicBool) {
    // Only the initial ConPTY greeting opts in. Ignore later child output.
    let mut greeting = b"\x1b[?9001h".as_slice();
    let mut buf = [0; 8192];
    let mut pending = 0;
    loop {
        let n = match stream.read(&mut buf[pending..]) {
            Ok(0) => break,
            Ok(n) => n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        if !greeting.is_empty() {
            let count = greeting.len().min(n);
            if buf[pending..pending + count] == greeting[..count] {
                greeting = &greeting[count..];
                if greeting.is_empty() {
                    win32_input.store(true, Ordering::Release);
                }
            } else {
                greeting = &[];
            }
        }
        let len = pending + n;
        let mut bytes = &buf[..len];
        let mut text = String::with_capacity(len);
        // A short read can split one scalar. Preserve only the incomplete tail
        // (at most three bytes) and replace malformed sequences as they arrive.
        while !bytes.is_empty() {
            match std::str::from_utf8(bytes) {
                Ok(s) => {
                    text.push_str(s);
                    bytes = &[];
                }
                Err(err) => {
                    let (valid, rest) = bytes.split_at(err.valid_up_to());
                    text.push_str(std::str::from_utf8(valid).unwrap());
                    bytes = rest;
                    let Some(bad) = err.error_len() else { break };
                    text.push(char::REPLACEMENT_CHARACTER);
                    bytes = &bytes[bad..];
                }
            }
        }
        pending = bytes.len();
        buf.copy_within(len - pending..len, 0);
        if !text.is_empty() {
            // After drop, continue draining until ClosePseudoConsole releases the pipe.
            let _ = tx.send(Event::Output(text));
        }
    }
    if pending != 0 {
        let _ = tx.send(Event::Output(char::REPLACEMENT_CHARACTER.into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shell_paths_must_be_absolute_local_filesystem_paths() {
        for path in [
            r"relative",
            r"C:relative",
            r"\\server\share",
            r"\\?\C:\dir",
            "C:\\a\nb",
            "HKCU:\\",
        ] {
            assert!(!local(Path::new(path)));
        }
    }

    #[test]
    fn only_the_conpty_greeting_enables_win32_input_even_across_reads() {
        for (output, expected) in [
            ("\x1b[?9001h\x1b[?1004h", true),
            ("\x1b[?9001l", false),
            ("\x1b[?9001", false),
            ("text\x1b[?9001h", false),
        ] {
            for i in 1..output.len() {
                let (tx, _rx) = mpsc::sync_channel(8);
                let mode = AtomicBool::new(false);
                let bytes = output.as_bytes();
                read_output(bytes[..i].chain(&bytes[i..]), &tx, &mode);
                assert_eq!(mode.load(Ordering::Acquire), expected, "split at {i}");
            }
        }
    }

    #[test]
    fn terminal_output_keeps_utf8_across_pipe_reads() {
        let bytes = "目录📁".as_bytes();
        for i in 1..bytes.len() {
            let (tx, rx) = mpsc::sync_channel(8);
            read_output(bytes[..i].chain(&bytes[i..]), &tx, &AtomicBool::new(false));
            drop(tx);
            let text: String = rx
                .into_iter()
                .map(|event| match event {
                    Event::Output(text) => text,
                    other => panic!("{other:?}"),
                })
                .collect();
            assert_eq!(text, "目录📁", "split at {i}");
        }
    }
}
