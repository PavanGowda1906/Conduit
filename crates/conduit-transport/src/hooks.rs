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
        })
    }

    fn base_args(&self) -> Vec<String> {
        match &self.serial {
            Some(s) => vec!["-s".into(), s.clone()],
            None => Vec::new(),
        }
    }

    async fn run(&self, mut args: Vec<String>) -> Result<(), HookError> {
        let mut full = self.base_args();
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
}
