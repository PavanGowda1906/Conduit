//! Recovery hooks the state machine invokes before every connection attempt.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;
use thiserror::Error;
use tokio::process::Command;

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum HookError {
    #[error("invalid argument: {0}")]
    InvalidArgument(&'static str),
    #[error("failed to run adb: {0}")]
    Spawn(String),
    #[error("adb exited with status {0}")]
    Status(i32),
    #[error("adb timed out")]
    Timeout,
    /// No USB-attached Android device with the Conduit companion installed.
    #[error("no Conduit phone attached over USB")]
    NoPhone,
}

/// Serials of USB-attached Android devices from `adb devices -l`. Entries without `model:`
/// (Linux boards such as an Arduino UNO Q that also speak adb), ADB-over-TCP serials and
/// devices that are offline / unauthorized are skipped.
pub fn android_usb_serials(devices_l_output: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in devices_l_output.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("List of devices") || line.starts_with('*') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let (Some(serial), Some(state)) = (fields.next(), fields.next()) else { continue };
        if state != "device" || serial.contains(':') || serial.contains("._tcp") || !valid_serial(serial) {
            continue;
        }
        if fields.any(|f| f.starts_with("model:")) {
            out.push(serial.to_owned());
        }
    }
    out
}

fn valid_serial(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
}

async fn adb_output(adb_path: &str, args: &[&str]) -> Option<std::process::Output> {
    let mut cmd = Command::new(adb_path);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    tokio::time::timeout(Duration::from_secs(5), cmd.output()).await.ok()?.ok()
}

/// Picks the USB phone that runs the companion: the only Android device, or the first one whose
/// `pm path <package>` succeeds when several are attached. `None` when no phone is attached.
pub async fn resolve_phone_serial(adb_path: &str, package: &str) -> Option<String> {
    if !valid_package(package) {
        return None;
    }
    let out = adb_output(adb_path, &["devices", "-l"]).await?;
    let serials = android_usb_serials(&String::from_utf8_lossy(&out.stdout));
    if serials.len() <= 1 {
        return serials.into_iter().next();
    }
    for serial in &serials {
        if let Some(o) = adb_output(adb_path, &["-s", serial, "shell", "pm", "path", package]).await {
            if o.status.success() && String::from_utf8_lossy(&o.stdout).contains("package:") {
                return Some(serial.clone());
            }
        }
    }
    None
}

pub type HookFuture<'a> = Pin<Box<dyn Future<Output = Result<(), HookError>> + Send + 'a>>;

pub trait AdbHooks: Send + Sync {
    /// Make sure `tcp:<port>` on the host forwards to the companion's port.
    fn ensure_forward(&self, port: u16) -> HookFuture<'_>;
    /// Make sure the companion foreground service is running.
    fn start_service(&self) -> HookFuture<'_>;
}

/// Hooks that do nothing (the tunnel is assumed to be provisioned elsewhere).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopHooks;

impl AdbHooks for NoopHooks {
    fn ensure_forward(&self, _port: u16) -> HookFuture<'_> {
        Box::pin(async { Ok(()) })
    }
    fn start_service(&self) -> HookFuture<'_> {
        Box::pin(async { Ok(()) })
    }
}

/// Drives the `adb` binary with argument arrays (never a shell string on the host).
#[derive(Debug, Clone)]
pub struct AdbCliHooks {
    adb_path: String,
    serial: Option<String>,
    device_port: u16,
    component: String,
    package: String,
}

impl AdbCliHooks {
    pub const DEFAULT_PACKAGE: &'static str = "com.conduit.companion";

    pub fn new(
        adb_path: impl Into<String>,
        serial: Option<String>,
        package: &str,
        device_port: u16,
    ) -> Result<Self, HookError> {
        if let Some(s) = &serial {
            let ok = !s.is_empty()
                && s.len() <= 64
                && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'));
            if !ok {
                return Err(HookError::InvalidArgument("adb serial"));
            }
        }
        if !valid_package(package) {
            return Err(HookError::InvalidArgument("package name"));
        }
        Ok(Self {
            adb_path: adb_path.into(),
            serial,
            device_port,
            component: format!("{package}/.CompanionService"),
            package: package.to_owned(),
        })
    }

    /// `-s <serial>` for the configured serial, or for the phone resolved from `adb devices -l`
    /// so other adb devices on the bus are never targeted.
    async fn base_args(&self) -> Result<Vec<String>, HookError> {
        let serial = match &self.serial {
            Some(s) => s.clone(),
            None => resolve_phone_serial(&self.adb_path, &self.package).await.ok_or(HookError::NoPhone)?,
        };
        Ok(vec!["-s".into(), serial])
    }

    async fn run(&self, mut args: Vec<String>) -> Result<(), HookError> {
        let mut full = self.base_args().await?;
        full.append(&mut args);
        let mut cmd = Command::new(&self.adb_path);
        cmd.args(&full)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        let status = tokio::time::timeout(Duration::from_secs(10), cmd.status())
            .await
            .map_err(|_| HookError::Timeout)?
            .map_err(|e| HookError::Spawn(e.kind().to_string()))?;
        if status.success() {
            Ok(())
        } else {
            Err(HookError::Status(status.code().unwrap_or(-1)))
        }
    }
}

impl AdbHooks for AdbCliHooks {
    fn ensure_forward(&self, port: u16) -> HookFuture<'_> {
        let args = vec![
            "forward".to_string(),
            format!("tcp:{port}"),
            format!("tcp:{}", self.device_port),
        ];
        Box::pin(async move { self.run(args).await })
    }

    fn start_service(&self) -> HookFuture<'_> {
        let args = vec![
            "shell".to_string(),
            "am".to_string(),
            "start-foreground-service".to_string(),
            "-n".to_string(),
            self.component.clone(),
        ];
        Box::pin(async move { self.run(args).await })
    }
}

pub(crate) fn valid_package(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 128
        && p.contains('.')
        && p.split('.').all(|seg| {
            let mut chars = seg.chars();
            matches!(chars.next(), Some(c) if c.is_ascii_alphabetic())
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_inputs() {
        assert!(AdbCliHooks::new("adb", Some("emulator-5554".into()), "com.conduit.companion", 27777).is_ok());
        assert!(AdbCliHooks::new("adb", Some("x; rm -rf /".into()), "com.conduit.companion", 27777).is_err());
        assert!(AdbCliHooks::new("adb", None, "com.x; reboot", 27777).is_err());
        assert!(AdbCliHooks::new("adb", None, "nodots", 27777).is_err());
    }

    #[test]
    fn picks_only_usb_android_devices() {
        let out = "List of devices attached\n\
            TESTSERIAL00001        device usb:1318912X product:V2437i model:V2437 device:V2437 transport_id:42\n\
            9876543210             device usb:17825792X transport_id:44\n\
            192.168.1.5:5555       device product:x model:Pixel transport_id:9\n\
            adb-ABC._adb-tls-connect._tcp device product:x model:Pixel transport_id:10\n\
            R5CT1234               unauthorized usb:1-1 transport_id:11\n\
            emulator-5554          offline\n";
        assert_eq!(android_usb_serials(out), vec!["TESTSERIAL00001".to_owned()]);
        assert!(android_usb_serials("List of devices attached\n\n").is_empty());
        assert!(android_usb_serials("* daemon started successfully\nbad;serial device model:x\n").is_empty());
    }
}
