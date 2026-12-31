//! Child processes: no console windows, and nothing outlives the app.
//!
//! Only Conduit's own children go into the Job Object, not Conduit itself: otherwise a browser or
//! viewer that Windows starts for us would be closed together with Conduit.

use std::time::Duration;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ProcError {
    #[error("not a running program started by Conduit")]
    NotOurs,
    #[error("Windows refused: error {0}")]
    Os(i32),
    #[error("only available on Windows")]
    Unsupported,
}

/// How a program ended in [`graceful_stop`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// It closed by itself after its windows were asked to.
    Closed,
    /// It did not react in time and was ended.
    Ended,
}

/// A command without a console window, without input, ended when its handle is dropped.
pub fn command(program: &std::path::Path) -> tokio::process::Command {
    #[allow(unused_mut)]
    let mut cmd = tokio::process::Command::new(program);
    #[cfg(windows)]
    cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    cmd.stdin(std::process::Stdio::null()).kill_on_drop(true);
    cmd
}

/// Ties a child, and every program it starts from now on, to this app: Windows ends them when
/// this app ends, even after a crash. Does nothing outside Windows.
pub fn attach(child: &tokio::process::Child) -> Result<(), ProcError> {
    #[cfg(windows)]
    {
        let handle = child.raw_handle().ok_or(ProcError::NotOurs)?;
        imp::children_job()?.assign(handle)
    }
    #[cfg(not(windows))]
    {
        let _ = child;
        Ok(())
    }
}

/// Like [`attach`], for a child started outside Rust (scrcpy, started by the UI). Refuses any
/// program that this app did not start.
pub fn attach_pid(pid: u32) -> Result<(), ProcError> {
    #[cfg(windows)]
    {
        imp::children_job()?.assign(imp::open_child(pid)?.as_raw())
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        Err(ProcError::Unsupported)
    }
}

/// Asks the windows of a child to close (WM_CLOSE), waits up to `grace`, and only then ends it.
/// Only for programs this app started. Blocks; call it from a worker thread.
pub fn graceful_stop(pid: u32, grace: Duration) -> Result<Stopped, ProcError> {
    #[cfg(windows)]
    {
        // The open handle keeps the process id from being reused while we wait.
        let child = imp::open_child(pid)?;
        for w in crate::winmgmt::windows_of(&[pid]) {
            crate::winmgmt::close(w.hwnd);
        }
        if child.wait(grace) {
            return Ok(Stopped::Closed);
        }
        child.end()?;
        child.wait(Duration::from_secs(2));
        Ok(Stopped::Ended)
    }
    #[cfg(not(windows))]
    {
        let _ = (pid, grace);
        Err(ProcError::Unsupported)
    }
}

/// UTF-16 with a closing NUL, for Win32.
#[cfg(windows)]
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
mod imp {
    use super::ProcError;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
    use std::sync::OnceLock;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SET_QUOTA, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    };

    fn last_error() -> ProcError {
        ProcError::Os(std::io::Error::last_os_error().raw_os_error().unwrap_or(0))
    }

    /// A job whose programs end when its last handle closes.
    pub struct Job(OwnedHandle);

    impl Job {
        pub fn new() -> Result<Self, ProcError> {
            // SAFETY: no name and default security (so the handle is not inherited); a non-null
            // result is a new handle that we own.
            let job = unsafe {
                let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if h.is_null() {
                    return Err(last_error());
                }
                Job(OwnedHandle::from_raw_handle(h))
            };
            // SAFETY: an all-zero limit structure is valid; the size passed is its own size.
            let ok = unsafe {
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    job.0.as_raw_handle(),
                    JobObjectExtendedLimitInformation,
                    (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            if ok == 0 { Err(last_error()) } else { Ok(job) }
        }

        pub fn assign(&self, process: RawHandle) -> Result<(), ProcError> {
            // SAFETY: both handles are open for the duration of the call.
            if unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), process as HANDLE) } == 0 {
                return Err(last_error());
            }
            Ok(())
        }
    }

    /// The job of this app's children. Never closed by us: Windows closes it when the app ends.
    pub fn children_job() -> Result<&'static Job, ProcError> {
        static JOB: OnceLock<Result<Job, ProcError>> = OnceLock::new();
        match JOB.get_or_init(Job::new) {
            Ok(job) => Ok(job),
            Err(ProcError::Os(code)) => Err(ProcError::Os(*code)),
            Err(_) => Err(ProcError::Unsupported),
        }
    }

    pub struct Child(OwnedHandle);

    impl Child {
        pub fn as_raw(&self) -> RawHandle {
            self.0.as_raw_handle()
        }

        /// Whether the program ended within `time`.
        pub fn wait(&self, time: Duration) -> bool {
            let ms = u32::try_from(time.as_millis()).unwrap_or(u32::MAX - 1).min(u32::MAX - 1);
            // SAFETY: an open process handle with SYNCHRONIZE access.
            unsafe { WaitForSingleObject(self.as_raw(), ms) == WAIT_OBJECT_0 }
        }

        pub fn end(&self) -> Result<(), ProcError> {
            // SAFETY: an open process handle with TERMINATE access.
            if unsafe { TerminateProcess(self.as_raw(), 1) } == 0 && !self.wait(Duration::ZERO) {
                return Err(last_error());
            }
            Ok(())
        }
    }

    /// Opens `pid` only when this process started it.
    pub fn open_child(pid: u32) -> Result<Child, ProcError> {
        // SAFETY: a non-null result is a new handle that we own.
        let child = unsafe {
            let h = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid);
            if h.is_null() {
                return Err(ProcError::NotOurs);
            }
            Child(OwnedHandle::from_raw_handle(h))
        };
        // Checked after opening, so the id can't change hands in between.
        if parent_of(pid) != Some(std::process::id()) || child.wait(Duration::ZERO) {
            return Err(ProcError::NotOurs);
        }
        Ok(child)
    }

    fn parent_of(pid: u32) -> Option<u32> {
        // SAFETY: the snapshot handle is checked and owned; the entry has its size set as required.
        unsafe {
            let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if h == INVALID_HANDLE_VALUE {
                return None;
            }
            let snapshot = OwnedHandle::from_raw_handle(h);
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snapshot.as_raw_handle(), &mut entry);
            while more != 0 {
                if entry.th32ProcessID == pid {
                    return Some(entry.th32ParentProcessID);
                }
                more = Process32NextW(snapshot.as_raw_handle(), &mut entry);
            }
        }
        None
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::proc::{attach, attach_pid, command, graceful_stop, Stopped};
        use std::time::Instant;

        /// A harmless program that runs for about 30 seconds and has no window.
        fn sleeper() -> tokio::process::Child {
            let root = std::env::var_os("SystemRoot").expect("SystemRoot");
            let ping = std::path::Path::new(&root).join("System32").join("ping.exe");
            command(&ping).args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().expect("spawn")
        }

        #[tokio::test]
        async fn closing_the_job_ends_its_programs() {
            let job = Job::new().expect("job");
            let mut child = sleeper();
            job.assign(child.raw_handle().expect("handle")).expect("assign");
            assert!(child.try_wait().expect("running").is_none());
            drop(job);
            tokio::time::timeout(Duration::from_secs(5), child.wait()).await.expect("ended with the job").expect("status");
        }

        #[tokio::test]
        async fn a_program_without_windows_is_ended_after_the_grace_time() {
            let mut child = sleeper();
            attach(&child).expect("attach");
            let pid = child.id().expect("pid");
            attach_pid(pid).expect("attaching twice is fine");
            let start = Instant::now();
            let stop = tokio::task::spawn_blocking(move || graceful_stop(pid, Duration::from_millis(200)));
            assert_eq!(stop.await.expect("join"), Ok(Stopped::Ended));
            assert!(start.elapsed() >= Duration::from_millis(200));
            child.wait().await.expect("reaped");
        }

        #[test]
        fn refuses_programs_we_did_not_start() {
            for pid in [0, 4, std::process::id()] {
                assert_eq!(graceful_stop(pid, Duration::ZERO), Err(ProcError::NotOurs), "{pid}");
                assert_eq!(attach_pid(pid), Err(ProcError::NotOurs), "{pid}");
            }
        }
    }
}
