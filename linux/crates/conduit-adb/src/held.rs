//! A phone command that runs until its input is closed. adbd closes it too when the link or this computer
//! is gone, so a script on the phone can always clean up after itself.

use std::process::Stdio;

use tokio::process::Child;

use crate::mirror_server::check_serial;
use crate::process::adb_command;
use crate::{Adb, AdbError, Serial, ShellLine};

impl Adb {
    /// Its standard input and output are piped, stderr is dropped. Only for the cable or Conduit's bridge.
    pub fn spawn_held(&self, serial: &Serial, line: &ShellLine) -> Result<Child, AdbError> {
        let mut cmd = adb_command(self.path().as_ref(), &held_argv(serial, line)?);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        cmd.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => AdbError::NotFound,
            _ => AdbError::Spawn(e.to_string()),
        })
    }
}

fn held_argv(serial: &Serial, line: &ShellLine) -> Result<Vec<String>, AdbError> {
    check_serial(serial)?;
    Ok(vec!["-s".to_owned(), serial.as_str().to_owned(), "shell".to_owned(), line.as_str().to_owned()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_goes_to_one_phone_as_one_argument() {
        let line = ShellLine::vetted("read x; exit 0".into());
        let argv = held_argv(&Serial::parse("10AD0B1C2D").unwrap(), &line).unwrap();
        assert_eq!(argv, ["-s", "10AD0B1C2D", "shell", "read x; exit 0"]);
        assert!(held_argv(&Serial::wifi_adb("192.168.1.20:41235").unwrap(), &line).is_err());
    }
}
