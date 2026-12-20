//! Windows-only interactive Git Bash smoke test. Sends input to its own ConPTY.
//! cargo run --release --locked --example conpty
//! Append -- --early-close to stop during a foreground sleep, or -- --drop
//! to simulate window close while output queues are saturated.
#[path = "../src/pty.rs"]
mod pty;

use pty::{Event, Session};
use std::{
    env, fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Workspace(PathBuf);
impl Workspace {
    fn create() -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = env::temp_dir().join(format!("atlas-pty-check-{}-{id}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let workspace = Self(root);
        fs::create_dir(workspace.0.join("中文 dir")).unwrap();
        workspace
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir(self.0.join("中文 dir"));
        let _ = fs::remove_dir(&self.0);
    }
}

struct Probe {
    session: Session,
    output: String,
}

impl Probe {
    fn next(&mut self, until: Instant) -> Event {
        loop {
            assert!(
                Instant::now() < until,
                "terminal timeout, output {:?}",
                self.output
            );
            match self.session.try_event() {
                Some(Event::Error(reason)) => panic!("terminal error: {reason}"),
                Some(Event::Output(text)) => {
                    self.output.push_str(&text);
                    return Event::Output(text);
                }
                Some(event) => return event,
                None => thread::sleep(Duration::from_millis(5)),
            }
        }
    }
    fn prompt(&mut self, dir: &Path) {
        let until = Instant::now() + Duration::from_secs(6);
        loop {
            match self.next(until) {
                Event::Output(_) => continue,
                Event::Directory(path) => {
                    assert_eq!(path, dir);
                    return;
                }
                event => panic!("unexpected event: {event:?}"),
            }
        }
    }
    fn wait_output(&mut self, text: &str) {
        let until = Instant::now() + Duration::from_secs(5);
        while !self.output.contains(text) {
            if let event @ (Event::Directory(_) | Event::Exited(_)) = self.next(until) {
                panic!("expected {text:?} before {event:?}");
            }
        }
    }
    fn expect_exit(&mut self, expected: u32) {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            match self.next(until) {
                Event::Exited(code) => {
                    assert_eq!(code, expected);
                    return;
                }
                Event::Output(_) => continue,
                event => panic!("unexpected event: {event:?}"),
            }
        }
    }
    fn send(&self, text: &str) {
        self.session.write(text).unwrap();
    }
}

// Compare the same command with and without a resize. This deliberately skips
// window messages, input methods and GPUI. No user input or startup scripts.
fn check_resize_input(probe: &mut Probe, root: &Path) {
    // Split markers in the input so that echoed commands cannot satisfy the check.
    // If the first 'e' disappears, "cho" is a local function with a distinct result.
    probe.send("function cho { echo ATLAS_\"MISSING_$2\"; }; echo ATLAS_\"READY\"\r");
    probe.wait_output("ATLAS_READY");
    probe.prompt(root);
    const ROUNDS: usize = 16;
    let mut failures = 0;
    for resize in [false, true] {
        let mut missing = 0;
        let mut other = 0;
        for round in 0..ROUNDS {
            thread::sleep(Duration::from_millis(200));
            if resize {
                probe
                    .session
                    .resize(122, if round % 2 == 0 { 20 } else { 12 });
            }
            thread::sleep(Duration::from_millis(225));
            probe.output.clear();
            // ConPTY may redraw the entire scrollback after a resize.
            // Old markers must never count as results for this round.
            let id = round + usize::from(resize) * ROUNDS;
            probe.send(&format!(
                "echo ATLAS_\"FIRST_{id:02}\" {id:02}; echo ATLAS_\"END_{id:02}\"\r"
            ));
            probe.wait_output(&format!("ATLAS_END_{id:02}"));
            probe.prompt(root);
            if probe.output.contains(&format!("ATLAS_MISSING_{id:02}")) {
                missing += 1;
            } else if !probe.output.contains(&format!("ATLAS_FIRST_{id:02}")) {
                other += 1;
            }
        }
        println!("resize={resize} rounds={ROUNDS} missing_first={missing} other={other}");
        failures += missing + other;
    }
    // Neither a pending input line nor a running reader should see extra text.
    probe.send("echo ATLAS_\"PEND");
    probe.wait_output("PEND");
    probe.session.resize(110, 16);
    thread::sleep(Duration::from_millis(100));
    probe.send("ING\"\r");
    probe.wait_output("ATLAS_PENDING");
    probe.prompt(root);
    probe.send(
        "echo ATLAS_\"READ\"; IFS= read -r v && [[ $v == '中文 ok' ]] && echo ATLAS_\"EXACT\"\r",
    );
    probe.wait_output("ATLAS_READ");
    probe.session.resize(120, 18);
    thread::sleep(Duration::from_millis(100));
    probe.send("中文 ok\r");
    probe.wait_output("ATLAS_EXACT");
    probe.prompt(root);
    println!("PASS resize preserves a pending command and exact Unicode input");
    probe.send("exit 0\r");
    probe.expect_exit(0);
    assert_eq!(failures, 0, "Git Bash input changed");
}

fn main() {
    let workspace = Workspace::create();
    let root = &workspace.0;
    let child = root.join("中文 dir");
    let mut probe = Probe {
        session: Session::start(root).unwrap(),
        output: String::new(),
    };
    if env::args().nth(1).as_deref() == Some("--resize-input") {
        probe.session.resize(122, 12);
        probe.prompt(root);
        check_resize_input(&mut probe, root);
        return;
    }
    probe.prompt(root);
    probe.send("cd '中文 dir'\r");
    probe.prompt(&child);
    println!("PASS cd Unicode directory with space, exact prompt report");
    probe.session.resize(120, 32);
    probe.send("stty size\r");
    probe.prompt(&child);
    assert!(probe.output.contains("32 120"), "{:?}", probe.output);
    println!("PASS resize 96x25 -> 120x32 confirmed by stty");

    if env::args().nth(1).is_some_and(|arg| arg == "--drop") {
        probe.send("printf 'READY%s\\n' YES; yes\r");
        probe.wait_output("READYYES");
        thread::sleep(Duration::from_millis(400));
        drop(probe);
        assert!(pty::wait_for_shutdown());
        println!("PASS closed with unread output and reaped worker");
        return;
    }
    probe.send("printf 'START%s\\n' ED; sleep 20\r");
    probe.wait_output("STARTED");
    thread::sleep(Duration::from_millis(300));
    if env::args().nth(1).is_some_and(|arg| arg == "--early-close") {
        probe.session.close();
        probe.expect_exit(35);
        println!("PASS requested teardown during foreground command");
    } else {
        probe.send("\x03");
        probe.prompt(&child);
        println!("PASS Ctrl+C interrupted sleep 20");
        probe.send("cd ..");
        probe.wait_output("cd ..");
        probe.send("\x03");
        probe.prompt(&child);
        probe.send("printf '\\033]7;file://localhost/C:/spoof\\007'\r");
        probe.prompt(&child);
        println!("PASS pending command cancelled, OSC output cannot redirect browser");
        probe.send("cd ..\r");
        probe.prompt(root);
        probe.send("printf '新%.0s' {1..8192}\r");
        probe.prompt(root);
        assert!(
            !probe.output.contains('\u{fffd}'),
            "UTF-8 output was damaged between pipe reads"
        );
        assert!(probe.output.matches('新').count() > 1024);
        println!("PASS multi-buffer UTF-8 output");
        probe.send("exit 17\r");
        probe.expect_exit(17);
        println!("PASS same session after interrupt, normal exit");
    }
    println!("PASS verified exit status, zero active job processes, output drained");
}
