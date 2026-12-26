//! Running one adb child with an argument vector and a hard deadline (port of the macOS `ProcessRunner`).
//! stdout and stderr are read to end of file concurrently with the wait, so every chunk is kept even when the
//! child exits before its pipes are drained. At the deadline the child is killed and reaped.
//! Output stays in memory only: it is never logged or written to disk.

use std::ffi::OsStr;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use crate::{AdbError, AdbOutput};

/// How long a killed child gets to be reaped before we give up waiting on it (tokio reaps it later anyway).
const REAP_GRACE: Duration = Duration::from_secs(2);

/// A `Command` for adb with the hygiene every spawn in this crate shares: argv only, stdin closed,
/// `ANDROID_SERIAL` removed (the serial is always explicit, so the environment can't retarget a host command),
/// and the child killed if its handle is dropped.
pub(crate) fn adb_command(program: &OsStr, argv: &[String]) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(argv).env_remove("ANDROID_SERIAL").stdin(Stdio::null()).kill_on_drop(true);
    cmd
}

/// Runs `program argv…` to completion or `timeout`, keeping all of stdout and stderr.
pub(crate) async fn run_captured(program: &OsStr, argv: &[String], timeout: Duration) -> Result<AdbOutput, AdbError> {
    let mut cmd = adb_command(program, argv);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => AdbError::NotFound,
        _ => AdbError::Spawn(e.to_string()),
    })?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let finished = tokio::time::timeout(timeout, async {
        let (out, err, status) = tokio::join!(read_all(stdout), read_all(stderr), child.wait());
        (out, err, status)
    })
    .await;

    match finished {
        Ok((out, err, status)) => {
            let status = status.map_err(|e| AdbError::Spawn(e.to_string()))?;
            Ok(AdbOutput {
                status: exit_code(status),
                stdout: out.map_err(|e| AdbError::Spawn(e.to_string()))?,
                stderr: err.map_err(|e| AdbError::Spawn(e.to_string()))?,
            })
        }
        Err(_) => {
            let _ = child.start_kill();
            let _ = tokio::time::timeout(REAP_GRACE, child.wait()).await;
            Err(AdbError::Timeout)
        }
    }
}

async fn read_all<R: AsyncRead + Unpin>(pipe: Option<R>) -> std::io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    if let Some(mut p) = pipe {
        p.read_to_end(&mut buf).await?;
    }
    Ok(buf)
}

/// The exit code, or `128 + signal` for a child killed by a signal (the shell convention).
pub(crate) fn exit_code(status: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status.code().or_else(|| status.signal().map(|s| 128 + s)).unwrap_or(-1)
}
