//! Windows-only, standalone Git Bash ConPTY smoke test. No global input.
//! cargo run --release --locked --example conpty
//! Append -- --early-close to test teardown with a live foreground process.

use std::{
    env,
    fs::{self, File},
    io::{self, Read, Write},
    mem::{size_of, zeroed},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{Console::*, JobObjects::*, Pipes::*, Threading::*},
};

const BASH: &str = r"C:\Program Files\Git\usr\bin\bash.exe";
const INIT: &str = r#"
export PATH=/usr/bin
unset HISTFILE
PROMPT_ROOT="$PWD"
atlas_prompt() {
    printf '%s' "$(pwd -W)" > "$PROMPT_ROOT/report.tmp"
    mv -f "$PROMPT_ROOT/report.tmp" "$PROMPT_ROOT/prompt$((++seqnum))"
}
PROMPT_COMMAND=atlas_prompt
PS1='> '
"#;

struct Workspace(PathBuf);
impl Workspace {
    fn create() -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = env::temp_dir().join(format!("atlas-pty-{}-{id}", std::process::id()));
        assert!(root.is_absolute());
        fs::create_dir(&root).unwrap();
        let workspace = Self(root);
        fs::create_dir(workspace.0.join("中文 dir")).unwrap();
        fs::write(workspace.0.join("init"), INIT.replace('\r', "")).unwrap();
        workspace
    }

    fn check(&self, n: u8, dir: &Path) {
        let report = self.0.join(format!("prompt{n}"));
        wait_until(|| report.exists());
        assert_eq!(dir, PathBuf::from(fs::read_to_string(report).unwrap()));
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        for file in [
            "init",
            "report.tmp",
            "prompt1",
            "prompt2",
            "prompt3",
            "prompt4",
            "prompt5",
        ] {
            let _ = fs::remove_file(self.0.join(file));
        }
        let _ = fs::remove_dir(self.0.join("中文 dir"));
        if let Err(e) = fs::remove_dir(&self.0) {
            eprintln!("Scratch directory retained at {:?}: {e}", self.0);
        }
    }
}

fn ok(x: i32) {
    assert_ne!(x, 0, "{:?}", io::Error::last_os_error())
}
fn wide(x: &str) -> Vec<u16> {
    x.encode_utf16().chain([0]).collect()
}

fn wait_until(test: impl Fn() -> bool) {
    let start = Instant::now();
    while !test() {
        assert!(start.elapsed() < Duration::from_secs(4), "timeout");
        thread::sleep(Duration::from_millis(5));
    }
}

fn pipe() -> (File, File) {
    unsafe {
        let (mut r, mut w) = (null_mut(), null_mut());
        ok(CreatePipe(&mut r, &mut w, null(), 0));
        (File::from_raw_handle(r), File::from_raw_handle(w))
    }
}

struct Console(HPCON);
impl Console {
    fn open() -> (Self, File, File) {
        let (ir, iw) = pipe();
        let (or, ow) = pipe();
        let mut pc = 0;
        unsafe {
            assert_eq!(
                CreatePseudoConsole(
                    COORD { X: 96, Y: 25 },
                    ir.as_raw_handle(),
                    ow.as_raw_handle(),
                    0,
                    &mut pc
                ),
                0
            );
        }
        (Self(pc), iw, or)
    }
}
impl Drop for Console {
    fn drop(&mut self) {
        unsafe { ClosePseudoConsole(self.0) }
    }
}

// Attach the process atomically at creation. No unowned or suspended child
// can escape if the probe fails or its process is forcibly closed.
struct Job(OwnedHandle);
impl Job {
    fn new() -> Self {
        unsafe {
            let handle = CreateJobObjectW(null(), null());
            assert!(!handle.is_null(), "{}", io::Error::last_os_error());
            let job = Self(OwnedHandle::from_raw_handle(handle));
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            ok(SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as _,
            ));
            job
        }
    }

    fn active(&self) -> u32 {
        unsafe {
            let mut stats: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = zeroed();
            ok(QueryInformationJobObject(
                self.0.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&raw mut stats).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as _,
                null_mut(),
            ));
            stats.ActiveProcesses
        }
    }

    fn spawn(&self, pc: HPCON, directory: &Path) -> OwnedHandle {
        // Do not inherit parent shell functions, startup hooks or history paths.
        let dir = directory.to_str().unwrap();
        let windows = env::var("SystemRoot").unwrap();
        let environment = wide(&format!(
            "BASH_ENV=/dev/null\0HISTFILE=/dev/null\0HOME={dir}\0INPUTRC=/dev/null\0LANG=C.UTF-8\0LC_ALL=C.UTF-8\0PATH=C:\\Program Files\\Git\\usr\\bin;{windows}\\System32\0SystemRoot={windows}\0TEMP={dir}\0TERM=xterm-256color\0TMP={dir}\0USERPROFILE={dir}\0"
        ));
        let args = format!(r#""{BASH}" --noprofile --rcfile ./init -i"#);
        unsafe {
            let mut need = 0;
            InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut need);
            let mut attrs = vec![0usize; need.div_ceil(size_of::<usize>())];
            let a = attrs.as_mut_ptr().cast();
            ok(InitializeProcThreadAttributeList(a, 2, 0, &mut need));
            let job = self.0.as_raw_handle();
            let mut s: STARTUPINFOEXW = zeroed();
            s.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as _;
            s.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            s.lpAttributeList = a;
            let mut pi: PROCESS_INFORMATION = zeroed();
            let started = UpdateProcThreadAttribute(
                a,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as _,
                pc as _,
                size_of::<HPCON>(),
                null_mut(),
                null(),
            ) != 0
                && UpdateProcThreadAttribute(
                    a,
                    0,
                    PROC_THREAD_ATTRIBUTE_JOB_LIST as _,
                    (&raw const job).cast(),
                    size_of::<HANDLE>(),
                    null_mut(),
                    null(),
                ) != 0
                && CreateProcessW(
                    wide(BASH).as_ptr(),
                    wide(&args).as_mut_ptr(),
                    null(),
                    null(),
                    0,
                    EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                    environment.as_ptr().cast(),
                    wide(dir).as_ptr(),
                    &s.StartupInfo,
                    &mut pi,
                ) != 0;
            let error = io::Error::last_os_error();
            DeleteProcThreadAttributeList(a);
            assert!(started, "{error}");
            CloseHandle(pi.hThread);
            OwnedHandle::from_raw_handle(pi.hProcess)
        }
    }
}

fn main() {
    let early = env::args_os().nth(1).is_some_and(|s| s == "--early-close");
    let workspace = Workspace::create();
    let root = &workspace.0;
    let sub = root.join("中文 dir");
    let (console, mut input, mut output) = Console::open();
    let data = Arc::new(Mutex::new(Vec::new()));
    let buf = data.clone();
    let reader = thread::spawn(move || {
        let mut tmp = [0; 2048];
        while let Ok(n) = output.read(&mut tmp) {
            if n == 0 {
                break;
            }
            let mut output = buf.lock().unwrap();
            if output.len() < 65536 {
                output.extend_from_slice(&tmp[..n]);
            }
        }
    });
    let job = Job::new();
    let child = job.spawn(console.0, root);
    workspace.check(1, root);
    println!("PASS Rust ConPTY -> Git Bash: interactive prompt + separate cwd report");
    unsafe { assert_eq!(ResizePseudoConsole(console.0, COORD { X: 120, Y: 32 }), 0) }
    input.write_all("cd '中文 dir'\r".as_bytes()).unwrap();
    workspace.check(2, &sub);
    println!("PASS cd Unicode directory with space, exact cwd report");
    input.write_all(b"stty size\r").unwrap();
    workspace.check(3, &sub);
    let contains = |q: &str| String::from_utf8_lossy(&data.lock().unwrap()).contains(q);
    wait_until(|| contains("32 120"));
    println!("PASS resize 96x25 -> 120x32 confirmed by stty");
    input
        .write_all(b"printf 'START%s\\n' ED; sleep 20\r")
        .unwrap();
    wait_until(|| contains("STARTED") && job.active() >= 2);
    thread::sleep(Duration::from_millis(300));
    assert!(job.active() >= 2 && !root.join("prompt4").exists());
    if early {
        unsafe {
            ok(TerminateJobObject(job.0.as_raw_handle(), 35));
        }
        println!("PASS requested teardown while sleep 20 running");
    } else {
        let t = Instant::now();
        input.write_all(b"\x03").unwrap();
        workspace.check(4, &sub);
        println!(
            "PASS Ctrl+C interrupted sleep 20; new prompt in {} ms",
            t.elapsed().as_millis()
        );
        input.write_all(b"cd ..\r").unwrap();
        workspace.check(5, root);
        println!("PASS same session responsive after interrupt");
        input.write_all(b"exit 17\r").unwrap();
    }
    unsafe {
        assert_eq!(
            WaitForSingleObject(child.as_raw_handle(), 4000),
            WAIT_OBJECT_0
        );
        let mut code = 0;
        ok(GetExitCodeProcess(child.as_raw_handle(), &mut code));
        assert_eq!(code, if early { 35 } else { 17 });
    }
    wait_until(|| job.active() == 0);
    drop(input);
    drop(console);
    reader.join().unwrap();
    println!("PASS verified exit status, zero active job processes, output drained");
}
