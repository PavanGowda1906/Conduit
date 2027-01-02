//! The adb steps of the call helper (`conduit-mirror/call-helper`): put its file on the phone, check it, ask it
//! what the phone allows, run it. Same rules as [`crate::mouse_helper`]; the only paths touched are
//! `/data/local/tmp/conduit-call-<id>.jar`, and the helper removes its own file when it ends.
//!
//! The helper listens on nothing. Its standard input is the pipe of our own adb process.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Child;

use crate::adb::build_argv;
use crate::mirror_server::check_serial;
use crate::process::adb_command;
use crate::{Adb, AdbError, Scid, Serial, ShellLine};

/// A phone that has just woken up takes its time to start a program.
const ASK: Duration = Duration::from_secs(15);

fn device_path(id: Scid) -> String {
    format!("/data/local/tmp/conduit-call-{}.jar", id.hex())
}

impl Adb {
    /// Pushes `jar` and makes sure that the phone has exactly the file with this SHA-256.
    pub async fn push_call_helper(&self, serial: &Serial, jar: &Path, sha256: &str, id: Scid) -> Result<(), AdbError> {
        self.push_checked(serial, jar, sha256, &device_path(id)).await
    }

    /// What this phone allows, in the helper's own words. It also turns the microphone on again if an earlier run
    /// was killed.
    pub async fn ask_call_helper(&self, serial: &Serial, id: Scid) -> Result<String, AdbError> {
        check_serial(serial)?;
        let line = ShellLine::vetted(format!("CLASSPATH={} app_process / io.conduit.call.Main can", device_path(id)));
        let out = self.shell(serial, &line, ASK).await?;
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// Runs it. Its standard input and output are piped, and it ends when the input is closed or the child is
    /// dropped.
    pub fn spawn_call_helper(&self, serial: &Serial, id: Scid) -> Result<Child, AdbError> {
        let mut cmd = adb_command(self.path().as_ref(), &helper_argv(serial, id)?);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        cmd.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => AdbError::NotFound,
            _ => AdbError::Spawn(e.to_string()),
        })
    }
}

/// When the connection breaks the phone hangs up on its programs; this one first turns the microphone on again.
fn helper_argv(serial: &Serial, id: Scid) -> Result<Vec<String>, AdbError> {
    check_serial(serial)?;
    let line = format!("trap '' HUP; CLASSPATH={} exec app_process / io.conduit.call.Main run id={}", device_path(id), id.hex());
    let mut argv = build_argv(Some(serial), &["shell", "-T"])?;
    argv.push(ShellLine::vetted(line).as_str().to_owned());
    Ok(argv)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_on_that_phone_only_and_without_a_terminal() {
        let s = Serial::parse("10AD0B1C2D").unwrap();
        let id = Scid::from_random(0xabc);
        assert_eq!(
            helper_argv(&s, id).unwrap(),
            [
                "-s",
                "10AD0B1C2D",
                "shell",
                "-T",
                "trap '' HUP; CLASSPATH=/data/local/tmp/conduit-call-00000abc.jar exec app_process / io.conduit.call.Main run id=00000abc"
            ]
        );
        assert!(helper_argv(&Serial::wifi_adb("192.168.1.20:41235").unwrap(), id).is_err());
    }
}
