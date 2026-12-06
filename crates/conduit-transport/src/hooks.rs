//! Recovery hooks the state machine invokes before every connection attempt.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;
use crate::usb_watch::UsbPresence;
use thiserror::Error;
use tokio::process::Command;
use tokio::sync::watch;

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
    /// The phone's user turned Conduit off; it must not be started from the Mac.
    #[error("Conduit is turned off on the phone")]
    PhoneOff,
    /// The phone's user disconnected this Mac and has not tapped Reconnect yet.
    #[error("the phone paused connections")]
    PhonePaused,
}

/// What the companion reports through its shell-only `content://<package>.state/state` provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompanionState {
    On,
    Paused,
    Off,
}

/// Parses `adb shell content query` output (`Row: 0 state=off`). Anything else, including an
/// older companion without the provider, counts as [`CompanionState::On`].
pub fn parse_companion_state(output: &str) -> CompanionState {
    let state = output
        .lines()
        .filter_map(|l| l.split("state=").nth(1))
        .map(|v| v.split(|c: char| c == ',' || c.is_whitespace()).next().unwrap_or(""))
        .next();
    match state {
        Some("off") => CompanionState::Off,
        Some("paused") => CompanionState::Paused,
        _ => CompanionState::On,
    }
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

/// An `adb` command for a GUI app: on Windows it must not open a console window per spawn
/// (`CREATE_NO_WINDOW`); a no-op elsewhere. Every adb spawn in this crate goes through it.
pub(crate) fn adb_command(adb_path: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(adb_path);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

async fn adb_output(adb_path: &str, args: &[&str]) -> Option<std::process::Output> {
    let mut cmd = adb_command(adb_path);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    tokio::time::timeout(Duration::from_secs(5), cmd.output()).await.ok()?.ok()
}

/// Picks the USB phone that runs the companion: the one Android device whose
/// `pm path <package>` succeeds, checked even when it is the only candidate. `None` when no
/// phone, or more than one, qualifies (never guess between devices).
pub async fn resolve_phone_serial(adb_path: &str, package: &str) -> Option<String> {
    if !valid_package(package) {
        return None;
    }
    let out = adb_output(adb_path, &["devices", "-l"]).await?;
    let serials = android_usb_serials(&String::from_utf8_lossy(&out.stdout));
    let mut found: Option<String> = None;
    for serial in &serials {
        if let Some(o) = adb_output(adb_path, &["-s", serial, "shell", "pm", "path", package]).await {
            if o.status.success() && String::from_utf8_lossy(&o.stdout).contains("package:") {
                if found.is_some() {
                    return None;
                }
                found = Some(serial.clone());
            }
        }
    }
    found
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
    /// The USB watcher's verdict; its serial is used before falling back to a fresh lookup.
    presence: Option<watch::Receiver<UsbPresence>>,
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
            presence: None,
        })
    }

    /// Uses the USB watcher's phone serial (no `adb devices` / `pm path` per hook call). When the
    /// watcher says the phone is absent, hooks fail fast with [`HookError::NoPhone`].
    pub fn with_presence(mut self, presence: watch::Receiver<UsbPresence>) -> Self {
        self.presence = Some(presence);
        self
    }

    /// `-s <serial>` for the configured serial, or for the phone resolved from `adb devices -l`
    /// so other adb devices on the bus are never targeted.
    async fn base_args(&self) -> Result<Vec<String>, HookError> {
        let watched = self.presence.as_ref().map(|p| p.borrow().clone());
        let serial = match (&self.serial, watched) {
            (Some(s), _) => s.clone(),
            (None, Some(UsbPresence::Present(s))) => s,
            (None, Some(UsbPresence::Absent)) => return Err(HookError::NoPhone),
            (None, _) => resolve_phone_serial(&self.adb_path, &self.package).await.ok_or(HookError::NoPhone)?,
        };
        Ok(vec!["-s".into(), serial])
    }

    async fn run(&self, mut args: Vec<String>) -> Result<(), HookError> {
        let mut full = self.base_args().await?;
        full.append(&mut args);
        let mut cmd = adb_command(&self.adb_path);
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
        Box::pin(async move {
            // Respect the phone user's choice before starting anything: a turned-off companion
            // stays off, and a paused one is left alone (no service start, no notification).
            match self.companion_state().await {
                CompanionState::Off => return Err(HookError::PhoneOff),
                CompanionState::Paused => return Err(HookError::PhonePaused),
                CompanionState::On => {}
            }
            self.run(args).await
        })
    }
}

impl AdbCliHooks {
    async fn companion_state(&self) -> CompanionState {
        let Ok(mut args) = self.base_args().await else { return CompanionState::On };
        let uri = format!("content://{}.state/state", self.package);
        args.extend(["shell".to_string(), "content".into(), "query".into(), "--uri".into(), uri]);
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        match adb_output(&self.adb_path, &refs).await {
            Some(out) => parse_companion_state(&String::from_utf8_lossy(&out.stdout)),
            None => CompanionState::On,
        }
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
    fn parses_companion_state() {
        assert_eq!(parse_companion_state("Row: 0 state=off\n"), CompanionState::Off);
        assert_eq!(parse_companion_state("Row: 0 state=paused"), CompanionState::Paused);
        assert_eq!(parse_companion_state("Row: 0 state=on"), CompanionState::On);
        // Older companions have no provider: content prints an error and the phone counts as on.
        assert_eq!(parse_companion_state("Error while accessing provider:com.conduit.companion.state"), CompanionState::On);
        assert_eq!(parse_companion_state(""), CompanionState::On);
    }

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
        // The encrypted Wi-Fi bridge shows up as a loopback TCP device. It must never be taken
        // for the USB phone, or `adb forward` would route the control tunnel through the bridge.
        assert!(android_usb_serials(
            "List of devices attached\n127.0.0.1:51234 device product:V2437i model:V2437 device:V2437 transport_id:9\n"
        )
        .is_empty());
    }
}
