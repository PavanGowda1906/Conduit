//! Runs a vetted [`ShellCommand`] on the paired phone (port of `PhoneShell` in PhoneTaskClient.swift).
//!
//! Every call goes through [`conduit_adb::Adb`] with an explicit validated [`Serial`] (`-s`), so
//! nothing here can address another adb device. The output is returned to the caller and never
//! logged; only the exit status and the phone's refusal line (truncated) can surface in errors.

use std::time::Duration;

use conduit_adb::{Adb, AdbError, AdbOutput, Serial};

use crate::error::PhoneError;
use crate::shell::{self, ShellCommand};

/// Default timeout for one phone shell round trip.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(4);

/// Whether to treat `Error...` / `Exception` / `Unknown command` lines as a failure. Turn it off
/// for listings, where such words can be part of an app name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefusalCheck {
    On,
    Off,
}

/// `adb -s <serial> shell <command>`: stdout as text when adb exits 0 and (with the check on)
/// no refusal line appears.
pub async fn run(
    adb: &Adb,
    serial: &Serial,
    cmd: &ShellCommand,
    timeout: Duration,
    check: RefusalCheck,
) -> Result<String, PhoneError> {
    let out = match adb.shell(serial, &cmd.to_shell_line(), timeout).await {
        Ok(out) => out,
        Err(AdbError::Failed { status, stderr }) => {
            let text = stderr;
            return Err(match shell::refusal(&text) {
                Some(line) => PhoneError::Refused(line.chars().take(160).collect()),
                None => PhoneError::Status(status),
            });
        }
        Err(e) => return Err(e.into()),
    };
    check_output(out, check)
}

/// [`run`] with the default timeout and the refusal check on.
pub async fn exec(adb: &Adb, serial: &Serial, cmd: &ShellCommand) -> Result<String, PhoneError> {
    run(adb, serial, cmd, DEFAULT_TIMEOUT, RefusalCheck::On).await
}

fn check_output(out: AdbOutput, check: RefusalCheck) -> Result<String, PhoneError> {
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if check == RefusalCheck::On {
        let err = String::from_utf8_lossy(&out.stderr);
        if let Some(line) = shell::refusal(&text).or_else(|| shell::refusal(&err)) {
            return Err(PhoneError::Refused(line.chars().take(160).collect()));
        }
    }
    if out.status != 0 {
        return Err(PhoneError::Status(out.status));
    }
    Ok(text)
}

/// `adb -s <serial> <args...>` for full adb arguments (`exec-out`, `install`, `uninstall`), raw bytes.
pub async fn exec_raw(
    adb: &Adb,
    serial: &Serial,
    args: &[String],
    timeout: Duration,
) -> Result<AdbOutput, PhoneError> {
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = adb.run(Some(serial), &argv, timeout).await?;
    if out.status != 0 {
        return Err(PhoneError::Status(out.status));
    }
    Ok(out)
}

/// `ro.serialno`, validated.
pub async fn serial_no(adb: &Adb, serial: &Serial) -> Result<String, PhoneError> {
    let out = exec(adb, serial, &shell::serial_number()).await?;
    let value = out.trim();
    if !crate::names::is_valid_serial_no(value) {
        return Err(PhoneError::UnknownPhone);
    }
    Ok(value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(status: i32, stdout: &str, stderr: &str) -> AdbOutput {
        AdbOutput {
            status,
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
        }
    }

    #[test]
    fn output_checks() {
        assert_eq!(
            check_output(out(0, "ok\n", ""), RefusalCheck::On)
                .ok()
                .as_deref(),
            Some("ok\n")
        );
        assert!(matches!(
            check_output(out(0, "Error: no display\n", ""), RefusalCheck::On),
            Err(PhoneError::Refused(_))
        ));
        assert!(check_output(out(0, "Error in app name\n", ""), RefusalCheck::Off).is_ok());
        assert!(matches!(
            check_output(
                out(0, "", "java.lang.SecurityException: x"),
                RefusalCheck::On
            ),
            Err(PhoneError::Refused(_))
        ));
        assert!(matches!(
            check_output(out(1, "", ""), RefusalCheck::On),
            Err(PhoneError::Status(1))
        ));
    }
}
