//! The owner lives on the session worker. No GUI thread waits for Windows handles.
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io,
    mem::{size_of, zeroed},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{Console::*, JobObjects::*, Pipes::*, Threading::*},
};

fn ok(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub(super) fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

fn pipe() -> io::Result<(File, File)> {
    let (mut r, mut w) = (null_mut(), null_mut());
    // Both handles are unique and non-inheritable.
    unsafe {
        ok(CreatePipe(&mut r, &mut w, null(), 0))?;
        Ok((File::from_raw_handle(r), File::from_raw_handle(w)))
    }
}

pub(super) struct Console(HPCON);
impl Console {
    pub fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        let size = COORD {
            X: cols.clamp(1, 1000) as i16,
            Y: rows.clamp(1, 1000) as i16,
        };
        let hr = unsafe { ResizePseudoConsole(self.0, size) };
        if hr < 0 {
            return Err(io::Error::other(format!("ResizePseudoConsole: {hr:#x}")));
        }
        Ok(())
    }
    pub fn open() -> io::Result<(Self, File, File)> {
        let (ir, iw) = pipe()?;
        let (or, ow) = pipe()?;
        let mut pc = 0;
        let hr = unsafe {
            CreatePseudoConsole(
                COORD { X: 96, Y: 25 },
                ir.as_raw_handle(),
                ow.as_raw_handle(),
                0,
                &mut pc,
            )
        };
        if hr < 0 {
            return Err(io::Error::other(format!("CreatePseudoConsole: {hr:#x}")));
        }
        Ok((Self(pc), iw, or))
    }
}
impl Drop for Console {
    fn drop(&mut self) {
        unsafe { ClosePseudoConsole(self.0) }
    }
}

// KILL_ON_JOB_CLOSE also covers an abrupt host exit. Bind atomically so no
// suspended or detached shell escapes if launch fails.
pub(super) struct Process {
    job: OwnedHandle,
    shell: OwnedHandle,
}

impl Process {
    pub fn start(
        console: &Console,
        cwd: &Path,
        bash: &Path,
        init: &Path,
        environment: &[u16],
    ) -> io::Result<Self> {
        let mut args = OsString::from("\"");
        args.push(bash);
        args.push("\" --noprofile --rcfile \"");
        args.push(
            init.to_str()
                .ok_or_else(|| io::Error::other("无法转换启动脚本路径"))?
                .replace('\\', "/"),
        );
        args.push("\" -i");
        let exe = wide(bash.as_os_str());
        let mut command = wide(&args);
        let dir = wide(cwd.as_os_str());
        unsafe {
            let handle = CreateJobObjectW(null(), null());
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let job = OwnedHandle::from_raw_handle(handle);
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            ok(SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as _,
            ))?;
            let mut need = 0;
            InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut need);
            if need == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut attrs = vec![0usize; need.div_ceil(size_of::<usize>())];
            let a = attrs.as_mut_ptr().cast();
            ok(InitializeProcThreadAttributeList(a, 2, 0, &mut need))?;
            let mut s: STARTUPINFOEXW = zeroed();
            s.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as _;
            s.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            s.lpAttributeList = a;
            let mut pi: PROCESS_INFORMATION = zeroed();
            let started = UpdateProcThreadAttribute(
                a,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as _,
                console.0 as _,
                size_of::<HPCON>(),
                null_mut(),
                null(),
            ) != 0
                && UpdateProcThreadAttribute(
                    a,
                    0,
                    PROC_THREAD_ATTRIBUTE_JOB_LIST as _,
                    (&raw const handle).cast(),
                    size_of::<HANDLE>(),
                    null_mut(),
                    null(),
                ) != 0
                && CreateProcessW(
                    exe.as_ptr(),
                    command.as_mut_ptr(),
                    null(),
                    null(),
                    0,
                    EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                    environment.as_ptr().cast(),
                    dir.as_ptr(),
                    &s.StartupInfo,
                    &mut pi,
                ) != 0;
            let error = io::Error::last_os_error();
            DeleteProcThreadAttributeList(a);
            if !started {
                return Err(error);
            }
            CloseHandle(pi.hThread);
            Ok(Self {
                job,
                shell: OwnedHandle::from_raw_handle(pi.hProcess),
            })
        }
    }

    pub fn poll(&self, ms: u32) -> io::Result<Option<u32>> {
        unsafe {
            let handle = self.shell.as_raw_handle();
            match WaitForSingleObject(handle, ms) {
                WAIT_TIMEOUT => Ok(None),
                WAIT_OBJECT_0 => {
                    let mut code = 0;
                    ok(GetExitCodeProcess(handle, &mut code))?;
                    Ok(Some(code))
                }
                _ => Err(io::Error::last_os_error()),
            }
        }
    }
    fn active(&self) -> io::Result<u32> {
        unsafe {
            let mut stats: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = zeroed();
            ok(QueryInformationJobObject(
                self.job.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&raw mut stats).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as _,
                null_mut(),
            ))?;
            Ok(stats.ActiveProcesses)
        }
    }
    // Reap even background children left behind after a normal shell exit.
    pub fn finish(&self) -> io::Result<u32> {
        if self.active()? != 0 {
            unsafe {
                ok(TerminateJobObject(self.job.as_raw_handle(), 35))?;
            }
        }
        let Some(code) = self.poll(3000)? else {
            return Err(io::ErrorKind::TimedOut.into());
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while self.active()? != 0 {
            if std::time::Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Ok(code)
    }
}
