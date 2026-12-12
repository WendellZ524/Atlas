//! The elevated process emits metadata over a local, user-restricted pipe.
use super::{eligible, record::*, volume, wide};
use std::{
    ffi::{OsStr, OsString},
    fs::{File, OpenOptions},
    io::{BufReader, BufWriter, Read, Write},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::*,
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
    },
    System::{
        Com::CoCreateGuid, IO::CancelSynchronousIo, Pipes::*, RemoteDesktop::ProcessIdToSessionId,
        Threading::*,
    },
    UI::Shell::{SHELLEXECUTEINFOW, ShellExecuteExW},
};
fn os() -> String {
    std::io::Error::last_os_error().to_string()
}
fn token(h: HANDLE) -> R<OwnedHandle> {
    let mut t = null_mut();
    if unsafe { OpenProcessToken(h, TOKEN_QUERY, &mut t) } == 0 {
        return Err(os());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(t) })
}
fn info(t: &OwnedHandle, k: TOKEN_INFORMATION_CLASS) -> R<Vec<usize>> {
    let mut n = 0;
    unsafe { GetTokenInformation(t.as_raw_handle(), k, null_mut(), 0, &mut n) };
    if n == 0 || n > 65536 {
        return Err(os());
    }
    let mut v = vec![0usize; (n as usize).div_ceil(size_of::<usize>())];
    if unsafe { GetTokenInformation(t.as_raw_handle(), k, v.as_mut_ptr().cast(), n, &mut n) } == 0 {
        return Err(os());
    }
    Ok(v)
}
pub(super) fn elevated() -> R<bool> {
    Ok(info(&token(unsafe { GetCurrentProcess() })?, TokenElevation)?[0] != 0)
}
fn peer(pid: u32, require_elevated: bool) -> R<OwnedHandle> {
    let access = if require_elevated {
        PROCESS_QUERY_LIMITED_INFORMATION
    } else {
        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE
    };
    let h = unsafe { OpenProcess(access, 0, pid) };
    if h.is_null() {
        return Err(os());
    }
    let h = unsafe { OwnedHandle::from_raw_handle(h) };
    let mut sid = 0;
    let mut own = 0;
    if unsafe { ProcessIdToSessionId(pid, &mut sid) } == 0
        || unsafe { ProcessIdToSessionId(std::process::id(), &mut own) } == 0
        || sid != own
    {
        return Err("MFT 会话不一致".into());
    }
    fn image(h: HANDLE) -> R<Vec<u16>> {
        let mut b = vec![0u16; 32768];
        let mut n = b.len() as u32;
        if unsafe { QueryFullProcessImageNameW(h, 0, b.as_mut_ptr(), &mut n) } == 0 {
            return Err(os());
        }
        b.truncate(n as usize);
        Ok(b)
    }
    if image(h.as_raw_handle())? != image(unsafe { GetCurrentProcess() })? {
        return Err("MFT 对端程序不匹配".into());
    }
    let p = token(h.as_raw_handle()).map_err(|e| format!("查询进程令牌: {e}"))?;
    let theirs = info(&p, TokenUser)?;
    let ours = info(&token(unsafe { GetCurrentProcess() })?, TokenUser)?;
    if unsafe { EqualSid(theirs[0] as PSID, ours[0] as PSID) } == 0
        || require_elevated && info(&p, TokenElevation)?[0] == 0
    {
        return Err("MFT 对端身份不匹配".into());
    }
    Ok(h)
}
fn nonce() -> R<String> {
    let mut guid = unsafe { std::mem::zeroed() };
    if unsafe { CoCreateGuid(&mut guid) } != 0 {
        return Err("无法生成扫描通道".into());
    }
    Ok(format!(
        "{:08x}{:04x}{:04x}{}",
        guid.data1,
        guid.data2,
        guid.data3,
        guid.data4
            .iter()
            .map(|n| format!("{n:02x}"))
            .collect::<String>()
    ))
}
fn pipe_name(id: &str) -> String {
    format!(r"\\.\pipe\Atlas-Rust-MFT-{id}")
}
fn write_record(w: &mut impl Write, r: Record) -> std::io::Result<()> {
    w.write_all(&[1])?;
    w.write_all(&r.id.to_le_bytes())?;
    w.write_all(&r.base.to_le_bytes())?;
    w.write_all(&[(r.directory as u8) | ((r.reparse as u8) << 1) | ((r.has_dos_name as u8) << 2)])?;
    w.write_all(&r.size.unwrap_or(u64::MAX).to_le_bytes())?;
    w.write_all(&(r.names.len() as u32).to_le_bytes())?;
    for n in r.names {
        w.write_all(&n.parent.to_le_bytes())?;
        let data: Vec<u16> = n.text.encode_wide().collect();
        w.write_all(&(data.len() as u16).to_le_bytes())?;
        for c in data {
            w.write_all(&c.to_le_bytes())?
        }
    }
    Ok(())
}
fn read<const N: usize>(r: &mut impl Read) -> R<[u8; N]> {
    let mut a = [0; N];
    r.read_exact(&mut a).map_err(|e| e.to_string())?;
    Ok(a)
}
fn read_stream(r: &mut impl Read, c: &AtomicBool, mut emit: impl FnMut(Record) -> R<()>) -> R<()> {
    loop {
        volume::canceled(c)?;
        match read::<1>(r)?[0] {
            0 => return Ok(()),
            2 => {
                let len = u16::from_le_bytes(read(r)?) as usize;
                let mut b = vec![0; len];
                r.read_exact(&mut b).map_err(|e| e.to_string())?;
                return Err(String::from_utf8_lossy(&b).into_owned());
            }
            1 => {}
            _ => return Err("MFT 帧格式无效".into()),
        }
        let id = u64::from_le_bytes(read(r)?);
        let base = u64::from_le_bytes(read(r)?);
        let flags = read::<1>(r)?[0];
        let size = u64::from_le_bytes(read(r)?);
        let count = u32::from_le_bytes(read(r)?);
        if count > 1024 || flags > 7 {
            return Err("MFT 帧长度无效".into());
        }
        let mut names = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let parent = u64::from_le_bytes(read(r)?);
            let len = u16::from_le_bytes(read(r)?) as usize;
            if len == 0 || len > 255 {
                return Err("MFT 名称长度无效".into());
            }
            let mut data = [0u8; 510];
            r.read_exact(&mut data[..2 * len])
                .map_err(|e| e.to_string())?;
            let utf16: Vec<_> = data[..2 * len]
                .chunks_exact(2)
                .map(|x| u16::from_le_bytes([x[0], x[1]]))
                .collect();
            if utf16.iter().any(|unit| matches!(unit, 0 | 47 | 92)) {
                return Err("MFT 名称包含无效路径字符".into());
            }
            names.push(Name {
                parent,
                text: OsString::from_wide(&utf16),
            });
        }
        emit(Record {
            id,
            base,
            directory: flags & 1 != 0,
            reparse: flags & 2 != 0,
            has_dos_name: flags & 4 != 0,
            size: (size != u64::MAX).then_some(size),
            names,
        })?;
    }
}
fn server(id: &str) -> R<File> {
    let name = wide(OsStr::new(&pipe_name(id)));
    let user = info(&token(unsafe { GetCurrentProcess() })?, TokenUser)?;
    let sid = user[0] as PSID;
    let size = size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() - size_of::<u32>()
        + unsafe { GetLengthSid(sid) } as usize;
    let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
    let acl = storage.as_mut_ptr().cast::<ACL>();
    let mut descriptor: SECURITY_DESCRIPTOR = unsafe { std::mem::zeroed() };
    let descriptor = (&mut descriptor as *mut SECURITY_DESCRIPTOR).cast();
    if unsafe { InitializeAcl(acl, size as u32, ACL_REVISION) } == 0
        || unsafe { AddAccessAllowedAce(acl, ACL_REVISION, GENERIC_ALL, sid) } == 0
        || unsafe { InitializeSecurityDescriptor(descriptor, 1) } == 0
        || unsafe { SetSecurityDescriptorDacl(descriptor, 1, acl, 0) } == 0
    {
        return Err(format!("设置扫描通道用户权限失败 · {}", os()));
    }
    let attrs = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let raw = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            FILE_FLAG_FIRST_PIPE_INSTANCE | PIPE_ACCESS_DUPLEX,
            PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            262144,
            0,
            &attrs,
        )
    };
    if raw == INVALID_HANDLE_VALUE {
        return Err(format!("创建扫描通道失败 · {}", os()));
    }
    Ok(unsafe { File::from_raw_handle(raw) })
}

// Disk reads and blocking pipe reads run on one worker. Recheck while canceled so a
// request that starts between a token check and CancelSynchronousIo is also interrupted.
fn watched<T>(
    cancel: &AtomicBool,
    peer_gone: impl Fn() -> bool + Send,
    action: impl FnOnce() -> R<T>,
) -> R<T> {
    let worker = unsafe { OpenThread(THREAD_TERMINATE, 0, GetCurrentThreadId()) };
    if worker.is_null() {
        return Err(os());
    }
    let worker = unsafe { OwnedHandle::from_raw_handle(worker) };
    let (done, finished) = mpsc::channel::<()>();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            while let Err(mpsc::RecvTimeoutError::Timeout) =
                finished.recv_timeout(Duration::from_millis(30))
            {
                if !cancel.load(Ordering::Relaxed) && peer_gone() {
                    cancel.store(true, Ordering::Relaxed);
                }
                if cancel.load(Ordering::Relaxed) {
                    unsafe {
                        CancelSynchronousIo(worker.as_raw_handle());
                    }
                }
            }
        });
        let _close_on_return = done;
        action()
    })
}

struct CancelRead<'a> {
    pipe: File,
    cancel: &'a AtomicBool,
}
impl Read for CancelRead<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("已取消"));
        }
        let result = self.pipe.read(bytes);
        if self.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("已取消"));
        }
        result
    }
}

fn receive(pipe: File, c: &AtomicBool, emit: impl FnMut(Record) -> R<()>) -> R<()> {
    let mode = PIPE_WAIT;
    if unsafe { SetNamedPipeHandleState(pipe.as_raw_handle(), &mode, null(), null()) } == 0 {
        return Err(format!("设置读取模式失败 · {}", os()));
    }
    watched(
        c,
        || false,
        || {
            read_stream(
                &mut BufReader::with_capacity(262144, CancelRead { pipe, cancel: c }),
                c,
                emit,
            )
        },
    )
}

pub(super) fn collect(drive: char, c: &AtomicBool, emit: impl FnMut(Record) -> R<()>) -> R<()> {
    volume::canceled(c)?;
    if info(&token(unsafe { GetCurrentProcess() })?, TokenElevationType)?[0]
        != TokenElevationTypeLimited as usize
    {
        return Err("当前账户缺少同一用户的管理员令牌，无法授权本次 MFT 读取".into());
    }
    let id = nonce()?;
    let pipe = server(&id)?;
    let raw = pipe.as_raw_handle();
    let path = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = wide(path.as_os_str());
    let dir = wide(path.parent().ok_or("无法定位程序目录")?.as_os_str());
    let verb = wide(OsStr::new("runas"));
    let args = wide(OsStr::new(&format!(
        "--mft-helper {drive} {} {id}",
        std::process::id()
    )));
    let mut exec: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    exec.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    exec.fMask = 0x40 | 0x400 | 0x100;
    exec.lpVerb = verb.as_ptr();
    exec.lpFile = exe.as_ptr();
    exec.lpDirectory = dir.as_ptr();
    exec.lpParameters = args.as_ptr();
    exec.nShow = 0;
    if unsafe { ShellExecuteExW(&mut exec) } == 0 {
        return Err(format!("管理员授权未完成 · {}", os()));
    }
    if exec.hProcess.is_null() {
        return Err("无 MFT 辅助进程句柄".into());
    }
    let child = unsafe { OwnedHandle::from_raw_handle(exec.hProcess) };
    let wanted = unsafe { GetProcessId(child.as_raw_handle()) };
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        volume::canceled(c)?;
        if Instant::now() >= deadline {
            return Err("MFT 辅助进程连接超时".into());
        }
        let connected = unsafe { ConnectNamedPipe(raw, null_mut()) } != 0;
        let err = unsafe { GetLastError() };
        if connected || err == ERROR_PIPE_CONNECTED {
            let mut got = 0;
            if unsafe { GetNamedPipeClientProcessId(raw, &mut got) } != 0 && got == wanted {
                break;
            }
            unsafe { DisconnectNamedPipe(raw) };
            continue;
        }
        if err != ERROR_PIPE_LISTENING {
            return Err(format!("MFT 管道连接失败 ({err})"));
        }
        if unsafe { WaitForSingleObject(child.as_raw_handle(), 0) } == WAIT_OBJECT_0 {
            return Err("MFT 辅助进程提前退出".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let _trusted = peer(wanted, true).map_err(|e| format!("验证已授权扫描进程: {e}"))?;
    receive(pipe, c, emit)
}

fn parent_gone(parent: &impl AsRawHandle, pipe: &File) -> bool {
    unsafe {
        WaitForSingleObject(parent.as_raw_handle(), 0) != WAIT_TIMEOUT
            || PeekNamedPipe(
                pipe.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                null_mut(),
            ) == 0
    }
}
pub(super) fn helper(args: &[OsString]) -> R<()> {
    let [drive, pid, id] = args else {
        return Err("无效 MFT 请求".into());
    };
    let drive = drive
        .to_str()
        .filter(|s| s.len() == 1)
        .and_then(|s| s.chars().next())
        .filter(char::is_ascii_alphabetic)
        .ok_or("需要盘符")?
        .to_ascii_uppercase();
    let pid = pid
        .to_str()
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|p| *p != 0 && *p != std::process::id())
        .ok_or("无效父进程")?;
    let id = id
        .to_str()
        .filter(|s| s.len() == 32 && s.bytes().all(|x| x.is_ascii_hexdigit()))
        .ok_or("无效通道")?;
    if !elevated()? || !eligible(Path::new(&format!("{drive}:\\"))) {
        return Err("需要管理员和本地 NTFS 整卷".into());
    }
    let parent = peer(pid, false)?;
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(pipe_name(id))
        .map_err(|e| e.to_string())?;
    let mut server = 0;
    if unsafe { GetNamedPipeServerProcessId(f.as_raw_handle(), &mut server) } == 0 || pid != server
    {
        return Err("MFT 管道服务端不匹配".into());
    }
    let cancel = AtomicBool::new(false);
    let mut w = BufWriter::with_capacity(262144, &f);
    let scan = watched(
        &cancel,
        || parent_gone(&parent, &f),
        || {
            volume::records(drive, &cancel, |r| {
                write_record(&mut w, r).map_err(|e| e.to_string())
            })
        },
    );
    if cancel.load(Ordering::Relaxed) {
        return Err("已取消".into());
    }
    match scan {
        Ok(()) => w.write_all(&[0]).map_err(|e| e.to_string())?,
        Err(e) => {
            let b = e.as_bytes();
            let n = b.len().min(u16::MAX as usize);
            w.write_all(&[2])
                .and_then(|_| w.write_all(&(n as u16).to_le_bytes()))
                .and_then(|_| w.write_all(&b[..n]))
                .map_err(|e| e.to_string())?
        }
    }
    w.flush().map_err(|e| e.to_string())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_truncated_metadata() {
        let mut b = vec![];
        write_record(
            &mut b,
            Record {
                id: 99,
                base: 0,
                has_dos_name: true,
                directory: false,
                reparse: false,
                size: Some(9),
                names: vec![Name {
                    parent: 5,
                    text: "测试".into(),
                }],
            },
        )
        .unwrap();
        let c = AtomicBool::new(false);
        assert!(read_stream(&mut &b[..], &c, |_| Ok(())).is_err());
        b.push(0);
        let mut seen = 0;
        read_stream(&mut &b[..], &c, |r| {
            assert!(r.has_dos_name);
            assert_eq!(r.names[0].text, "测试");
            seen += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, 1)
    }
}

#[cfg(test)]
mod pipe_tests {
    use super::*;
    use std::process::{Command, Stdio};

    fn pair() -> (File, File) {
        let id = nonce().unwrap();
        let pipe = server(&id).unwrap();
        let client = OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(pipe_name(&id))
            .unwrap();
        let connected = unsafe { ConnectNamedPipe(pipe.as_raw_handle(), null_mut()) };
        assert!(connected != 0 || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED);
        (pipe, client)
    }

    #[test]
    fn idle_authenticated_connection_can_cancel_during_partial_frame() {
        let (server, mut client) = pair();
        client.write_all(&[1, 0, 1]).unwrap();
        let cancel = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let (send, recv) = mpsc::channel();
            let token = &cancel;
            scope.spawn(move || {
                let result = receive(server, token, |_| panic!("unexpected complete record"));
                send.send(result).unwrap();
            });
            std::thread::sleep(Duration::from_millis(80));
            cancel.store(true, Ordering::Relaxed);
            let answer = recv.recv_timeout(Duration::from_secs(2));
            drop(client); // Even a failing test releases the blocked reader.
            assert_eq!(answer.unwrap().unwrap_err(), "已取消");
        });
    }

    #[test]
    fn helper_observes_parent_exit_and_pipe_disconnect() {
        let (server, client) = pair();
        let raw = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, std::process::id()) };
        assert!(!raw.is_null());
        let me = unsafe { OwnedHandle::from_raw_handle(raw) };
        assert!(!parent_gone(&me, &client));
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("--list")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        assert!(child.wait().unwrap().success());
        assert!(parent_gone(&child, &client));
        drop(server);
        let cancel = AtomicBool::new(false);
        let result = watched(
            &cancel,
            || parent_gone(&me, &client),
            || {
                let deadline = Instant::now() + Duration::from_secs(2);
                while !cancel.load(Ordering::Relaxed) && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(5));
                }
                volume::canceled(&cancel)
            },
        );
        assert_eq!(result.unwrap_err(), "已取消");
    }

    #[test]
    fn pipe_dacl_allows_only_the_current_user() {
        let pipe = server(&nonce().unwrap()).unwrap();
        let mut needed = 0;
        unsafe {
            GetKernelObjectSecurity(
                pipe.as_raw_handle(),
                DACL_SECURITY_INFORMATION,
                null_mut(),
                0,
                &mut needed,
            )
        };
        assert!(needed > 0);
        let mut storage = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
        let sd = storage.as_mut_ptr().cast();
        assert_ne!(
            unsafe {
                GetKernelObjectSecurity(
                    pipe.as_raw_handle(),
                    DACL_SECURITY_INFORMATION,
                    sd,
                    needed,
                    &mut needed,
                )
            },
            0
        );
        let (mut present, mut acl, mut defaulted) = (0, null_mut(), 0);
        assert_ne!(
            unsafe { GetSecurityDescriptorDacl(sd, &mut present, &mut acl, &mut defaulted) },
            0
        );
        assert!(present != 0 && !acl.is_null() && unsafe { (*acl).AceCount } == 1);
        let mut ace = null_mut();
        assert_ne!(unsafe { GetAce(acl, 0, &mut ace) }, 0);
        let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
        assert_eq!(unsafe { (*ace).Header.AceType }, 0); // ACCESS_ALLOWED_ACE_TYPE
        let user = info(&token(unsafe { GetCurrentProcess() }).unwrap(), TokenUser).unwrap();
        assert_ne!(
            unsafe {
                EqualSid(
                    std::ptr::addr_of_mut!((*ace).SidStart).cast(),
                    user[0] as PSID,
                )
            },
            0
        );
    }

    #[test]
    fn malformed_frames_do_not_reach_tree_builder() {
        let cancel = AtomicBool::new(false);
        let mut base = vec![];
        write_record(
            &mut base,
            Record {
                id: 20,
                base: 0,
                has_dos_name: false,
                directory: false,
                reparse: false,
                size: Some(1),
                names: vec![Name {
                    parent: 5,
                    text: "x".into(),
                }],
            },
        )
        .unwrap();
        let mut flags = base.clone();
        flags[17] = 8;
        let mut count = base.clone();
        count[26..30].copy_from_slice(&1025u32.to_le_bytes());
        let mut length = base.clone();
        length[38..40].copy_from_slice(&256u16.to_le_bytes());
        let mut separator = base;
        separator[40] = 92;
        for frame in [vec![9], flags, count, length, separator] {
            assert!(
                read_stream(&mut &frame[..], &cancel, |_| panic!(
                    "invalid record emitted"
                ))
                .is_err()
            );
        }
    }
}
