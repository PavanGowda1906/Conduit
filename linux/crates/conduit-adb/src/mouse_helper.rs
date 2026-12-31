//! The adb steps of Conduit's own mouse helper (`conduit-mirror/helper`) and of the one for "Continue here" in the same
//! file: put it on the phone, check it, run it. Same rules as [`crate::mirror_server`]: every step carries `-s <serial>` for the cable or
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

/// What the file can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelperProgram {
    /// True mouse events on one display.
    Mouse,
    /// Gives a window's screen the touch panel of the phone's own.
    Twin,
}

impl HelperProgram {
    fn class(self) -> &'static str {
        match self {
            HelperProgram::Mouse => "Main",
            HelperProgram::Twin => "Twin",
        }
    }
}

fn device_path(scid: Scid) -> String {
    format!("/data/local/tmp/conduit-mouse-{}.jar", scid.hex())
}

impl Adb {
    /// Removes what an earlier session may have left, but not what another window is just starting, pushes `jar` and makes sure that the phone has exactly
    /// the file with this SHA-256.
    pub async fn push_mouse_helper(&self, serial: &Serial, jar: &Path, sha256: &str, scid: Scid) -> Result<(), AdbError> {
        check_serial(serial)?;
        self.shell(serial, &ShellLine::vetted("find /data/local/tmp -maxdepth 1 -name 'conduit-mouse-*.jar' -cmin +5 -delete".into()), STEP).await?;
        self.push_checked(serial, jar, sha256, &device_path(scid)).await
    }

    /// Puts one of our own files at `path`, a name built here, and takes it away again if it arrived as another.
    pub(crate) async fn push_checked(&self, serial: &Serial, file: &Path, sha256: &str, path: &str) -> Result<(), AdbError> {
        check_serial(serial)?;
        if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(AdbError::Refused("malformed checksum"));
        }
        let local = file.to_str().filter(|_| file.is_absolute()).ok_or(AdbError::Refused("the helper needs a full path"))?;
        run_captured(self.path().as_ref(), &build_argv(Some(serial), &["push", local, path])?, STEP).await?.check()?;
        let out = self.shell(serial, &ShellLine::vetted(format!("sha256sum {path}")), STEP).await?;
        if String::from_utf8_lossy(&out.stdout).split_ascii_whitespace().next() != Some(sha256) {
            let _ = self.shell(serial, &ShellLine::vetted(format!("rm -f {path}")), STEP).await;
            return Err(AdbError::Refused("the file on the phone is not the one that was sent"));
        }
        Ok(())
    }

    /// Runs it for one display; 0, the phone's own screen, has to be asked for with `phone_screen`. Its
    /// standard input and output are piped, and it ends when the input is closed or the child is dropped.
    pub fn spawn_mouse_helper(&self, serial: &Serial, scid: Scid, display: u32, phone_screen: bool) -> Result<Child, AdbError> {
        self.spawn_helper(helper_argv(serial, scid, HelperProgram::Mouse, display, phone_screen)?)
    }

    /// Makes the window's screen `display` offer what the phone's own does. Also ends when its input is closed, but only once
    /// that screen is gone.
    pub fn spawn_twin_helper(&self, serial: &Serial, scid: Scid, display: u32) -> Result<Child, AdbError> {
        self.spawn_helper(helper_argv(serial, scid, HelperProgram::Twin, display, false)?)
    }

    fn spawn_helper(&self, argv: Vec<String>) -> Result<Child, AdbError> {
        let mut cmd = adb_command(self.path().as_ref(), &argv);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        cmd.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => AdbError::NotFound,
            _ => AdbError::Spawn(e.to_string()),
        })
    }

    /// For a helper that did not end by itself.
    pub async fn clean_mouse_helper(&self, serial: &Serial, scid: Scid, program: HelperProgram) -> Result<(), AdbError> {
        check_serial(serial)?;
        let line = format!("rm -f {}; pkill -f 'conduit[.]mouse.{} scid={}'", device_path(scid), program.class(), scid.hex());
        self.shell(serial, &ShellLine::vetted(line), STEP).await.map(drop)
    }
}

fn helper_argv(serial: &Serial, scid: Scid, program: HelperProgram, display: u32, phone_screen: bool) -> Result<Vec<String>, AdbError> {
    check_serial(serial)?;
    if (display == 0) != phone_screen {
        return Err(AdbError::Refused("not the display that was asked for"));
    }
    let classpath = format!("CLASSPATH={}", device_path(scid));
    let (id, display) = (format!("scid={}", scid.hex()), format!("display={display}"));
    let class = format!("io.conduit.mouse.{}", program.class());
    let mut args = vec!["shell", &classpath, "app_process", "/", &class, &id, &display];
    if program == HelperProgram::Twin {
        // It has to outlive a cable that is pulled, until its screen is gone.
        args.insert(2, "nohup");
    }
    if phone_screen {
        args.push("phone");
    }
    build_argv(Some(serial), &args)
}

#[cfg(test)]
mod tests {
    use super::{HelperProgram::*, *};

    #[test]
    fn only_the_display_that_was_asked_for() {
        let s = Serial::parse("10AD0B1C2D").unwrap();
        let id = Scid::from_random(0xabc);
        let argv = helper_argv(&s, id, Mouse, 7, false).unwrap();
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
        assert_eq!(helper_argv(&s, id, Mouse, 0, true).unwrap()[8..], ["display=0", "phone"]);
        assert!(helper_argv(&s, id, Mouse, 0, false).is_err() && helper_argv(&s, id, Mouse, 7, true).is_err());
        assert!(helper_argv(&Serial::wifi_adb("192.168.1.20:41235").unwrap(), id, Mouse, 7, false).is_err());
        assert_eq!(helper_argv(&s, id, Twin, 7, false).unwrap()[4..], ["nohup", "app_process", "/", "io.conduit.mouse.Twin", "scid=00000abc", "display=7"]);
        assert!(helper_argv(&s, id, Twin, 0, false).is_err());
    }
}
