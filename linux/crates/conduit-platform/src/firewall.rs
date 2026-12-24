//! Host firewall detection for the pairing listener.
//!
//! QR pairing makes the phone connect *into* this computer. Desktop distributions often enable
//! ufw (CachyOS, Ubuntu with the GUI on) or firewalld (Fedora, openSUSE) with an inbound
//! DROP/REJECT policy, which silently swallows that connection: the QR code just expires. The
//! rules themselves are root-only, so this module can only say a firewall that blocks inbound
//! traffic by default is on, and give the exact command that opens the pairing port.
//!
//! Read-only: it reads `/etc` config files and asks `systemctl is-active`. It never changes a rule.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

/// A host firewall that blocks inbound connections by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Firewall {
    Ufw,
    Firewalld,
}

impl Firewall {
    pub fn name(self) -> &'static str {
        match self {
            Firewall::Ufw => "ufw",
            Firewall::Firewalld => "firewalld",
        }
    }

    /// The command that admits TCP `port` (run once, with sudo).
    pub fn allow_command(self, port: u16) -> String {
        match self {
            Firewall::Ufw => format!("sudo ufw allow {port}/tcp comment 'Conduit pairing'"),
            Firewall::Firewalld => format!(
                "sudo firewall-cmd --permanent --add-port={port}/tcp && sudo firewall-cmd --reload"
            ),
        }
    }
}

/// `ENABLED=yes` in `/etc/ufw/ufw.conf`.
pub fn ufw_conf_enabled(conf: &str) -> bool {
    shell_var(conf, "ENABLED").is_some_and(|v| v.eq_ignore_ascii_case("yes"))
}

/// `DEFAULT_INPUT_POLICY` in `/etc/default/ufw` is DROP or REJECT (ufw's own default is DROP
/// when the key is missing).
pub fn ufw_input_blocks(defaults: &str) -> bool {
    match shell_var(defaults, "DEFAULT_INPUT_POLICY") {
        Some(v) => !v.eq_ignore_ascii_case("ACCEPT"),
        None => true,
    }
}

/// Value of `KEY=value` / `KEY="value"` in a shell-style config, ignoring comments.
fn shell_var<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| k.trim() == key)
        .map(|(_, v)| v.trim().trim_matches(|c| c == '"' || c == '\''))
        .next_back()
}

async fn unit_active(unit: &str) -> bool {
    let child = tokio::process::Command::new("systemctl")
        .args(["is-active", "--quiet", unit])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status();
    matches!(tokio::time::timeout(Duration::from_secs(2), child).await, Ok(Ok(s)) if s.success())
}

/// The active firewall that blocks inbound traffic by default, if any.
pub async fn detect() -> Option<Firewall> {
    let ufw_conf = std::fs::read_to_string(Path::new("/etc/ufw/ufw.conf")).unwrap_or_default();
    if ufw_conf_enabled(&ufw_conf) && unit_active("ufw.service").await {
        let defaults = std::fs::read_to_string(Path::new("/etc/default/ufw")).unwrap_or_default();
        if ufw_input_blocks(&defaults) {
            return Some(Firewall::Ufw);
        }
    }
    // firewalld's default zones reject everything not listed.
    if unit_active("firewalld.service").await {
        return Some(Firewall::Firewalld);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ufw_enabled() {
        assert!(ufw_conf_enabled("# comment\nENABLED=yes\nLOGLEVEL=low\n"));
        assert!(ufw_conf_enabled("ENABLED=\"yes\""));
        assert!(!ufw_conf_enabled("ENABLED=no"));
        assert!(!ufw_conf_enabled("#ENABLED=yes"));
        assert!(!ufw_conf_enabled(""));
    }

    #[test]
    fn parses_ufw_input_policy() {
        assert!(ufw_input_blocks("DEFAULT_INPUT_POLICY=\"DROP\""));
        assert!(ufw_input_blocks("DEFAULT_INPUT_POLICY=\"REJECT\""));
        assert!(!ufw_input_blocks("DEFAULT_INPUT_POLICY=\"ACCEPT\""));
        assert!(ufw_input_blocks("# nothing set"));
    }

    #[test]
    fn allow_commands_name_the_port() {
        assert_eq!(Firewall::Ufw.allow_command(27778), "sudo ufw allow 27778/tcp comment 'Conduit pairing'");
        assert!(Firewall::Firewalld.allow_command(27778).contains("--add-port=27778/tcp"));
    }
}
