//! The adb steps of Conduit's own mouse helper (`conduit-mirror/helper`): put its file on the phone, check
//! it, run it. Same rules as [`crate::mirror_server`]: every step carries `-s <serial>` for the cable or
//! Conduit's bridge, and the only paths touched are `/data/local/tmp/conduit-mouse-<scid>.jar`.
//!
//! The helper listens on nothing. Its standard input is the pipe of our own adb process.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Child;

use crate::adb::build_argv;
use crate::mirror_server::check_serial;
use crate::process::{adb_command, run_captured};
use crate::{Adb, AdbError, Scid, Serial, ShellLine};

const STEP: Duration = Duration::from_secs(10);

fn device_path(scid: Scid) -> String {
    format!("/data/local/tmp/conduit-mouse-{}.jar", scid.hex())
}

impl Adb {
    /// Removes what an earlier session may have left, pushes `jar` and makes sure that the phone has exactly
    /// the file with this SHA-256.
    pub async fn push_mouse_helper(&self, serial: &Serial, jar: &Path, sha256: &str, scid: Scid) -> Result<(), AdbError> {
        check_serial(serial)?;
        if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(AdbError::Refused("malformed checksum"));
        }
        let local = jar.to_str().filter(|_| jar.is_absolute()).ok_or(AdbError::Refused("the helper needs a full path"))?;
        self.shell(serial, &ShellLine::vetted("rm -f /data/local/tmp/conduit-mouse-*.jar".into()), STEP).await?;
        let argv = build_argv(Some(serial), &["push", local, &device_path(scid)])?;
        run_captured(self.path().as_ref(), &argv, STEP).await?.check()?;
        let line = ShellLine::vetted(format!("sha256sum {}", device_path(scid)));
        let out = self.shell(serial, &line, STEP).await?;
        let got = String::from_utf8_lossy(&out.stdout);
        if got.split_ascii_whitespace().next() != Some(sha256) {
            let _ = self.clean_mouse_helper(serial, scid).await;
            return Err(AdbError::Refused("the file on the phone is not the one that was sent"));
        }
        Ok(())
    }

    /// Runs it for one display; 0, the phone's own screen, has to be asked for with `phone_screen`. Its
    /// standard input and output are piped, and it ends when the input is closed or the child is dropped.
    pub fn spawn_mouse_helper(&self, serial: &Serial, scid: Scid, display: u32, phone_screen: bool) -> Result<Child, AdbError> {
        let mut cmd = adb_command(self.path().as_ref(), &helper_argv(serial, scid, display, phone_screen)?);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        cmd.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => AdbError::NotFound,
            _ => AdbError::Spawn(e.to_string()),
        })
    }

    /// For a helper that did not end by itself.
    pub async fn clean_mouse_helper(&self, serial: &Serial, scid: Scid) -> Result<(), AdbError> {
        check_serial(serial)?;
        let line = format!("rm -f {}; pkill -f 'conduit[.]mouse.Main scid={}'", device_path(scid), scid.hex());
        self.shell(serial, &ShellLine::vetted(line), STEP).await.map(drop)
    }
}

fn helper_argv(serial: &Serial, scid: Scid, display: u32, phone_screen: bool) -> Result<Vec<String>, AdbError> {
    check_serial(serial)?;
    if (display == 0) != phone_screen {
        return Err(AdbError::Refused("not the display that was asked for"));
    }
    let classpath = format!("CLASSPATH={}", device_path(scid));
    let (id, display) = (format!("scid={}", scid.hex()), format!("display={display}"));
    let mut args = vec!["shell", &classpath, "app_process", "/", "io.conduit.mouse.Main", &id, &display];
    if phone_screen {
        args.push("phone");
    }
    build_argv(Some(serial), &args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_display_that_was_asked_for() {
        let s = Serial::parse("10AD0B1C2D").unwrap();
        let id = Scid::from_random(0xabc);
        let argv = helper_argv(&s, id, 7, false).unwrap();
        assert_eq!(
            argv,
            [
                "-s",
                "10AD0B1C2D",
                "shell",
                "CLASSPATH=/data/local/tmp/conduit-mouse-00000abc.jar",
                "app_process",
                "/",
                "io.conduit.mouse.Main",
                "scid=00000abc",
                "display=7"
            ]
        );
        assert_eq!(helper_argv(&s, id, 0, true).unwrap()[8..], ["display=0", "phone"]);
        assert!(helper_argv(&s, id, 0, false).is_err() && helper_argv(&s, id, 7, true).is_err());
        assert!(helper_argv(&Serial::wifi_adb("192.168.1.20:41235").unwrap(), id, 7, false).is_err());
    }
}
