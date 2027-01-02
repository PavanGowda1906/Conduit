//! Zero-click pairing over USB ("trust this computer").
//!
//! The phone's user already authorized this Mac's adb key, and the adb shell can do everything a
//! pairing grants (it reads the companion's state provider and starts its service), so pairing
//! over the verified USB serial adds no new trust. It only replaces a QR scan with the cable:
//!
//! 1. `adb -s <serial> shell content query --uri content://<package>.state/usb_pair` asks the
//!    companion's shell-only provider (UID check plus the manifest's `DUMP` read permission) to
//!    open a one-shot loopback pairing window and answer with its `conduit://pair` URI. A phone
//!    whose user turned Conduit off or paused this Mac answers `error=off|paused` instead.
//! 2. `adb -s <serial> forward tcp:0 tcp:<port>` gives a free Mac-side port for that window.
//! 3. The normal pinned P-256 pairing runs over it ([`crate::pairing::pair_at`]); the forward is
//!    removed whatever the outcome.
//!
//! The URI carries the one-time token: it stays in wiped buffers and is never logged.

use crate::error::TransportError;
use crate::hooks::{adb_command, valid_package, valid_usb_serial, HookError, ASK_COMPANION};
use crate::pairing::pair_at;
use conduit_protocol::{PairedCredentials, PairingUri};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;
use zeroize::Zeroizing;

/// Path of the companion's USB pairing query, below `content://<package>.state/`.
pub const USB_PAIR_PATH: &str = "usb_pair";

const ADB_TIMEOUT: Duration = Duration::from_secs(10);

/// What the companion answered to the USB pairing query.
#[derive(PartialEq, Eq)]
pub enum UsbPairOffer {
    /// A pairing window is open; the `conduit://pair` URI (secret: carries the token).
    Uri(Zeroizing<String>),
    /// The phone's user turned Conduit off: never pair or start it from the Mac.
    Off,
    /// The phone's user disconnected this Mac and has not tapped Reconnect.
    Paused,
    /// The phone could not open a window right now; try again later.
    Busy,
    /// No answer this build understands (an older companion without the query, or an error).
    Unsupported,
}

impl std::fmt::Debug for UsbPairOffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Uri(_) => f.write_str("Uri(<redacted>)"),
            Self::Off => f.write_str("Off"),
            Self::Paused => f.write_str("Paused"),
            Self::Busy => f.write_str("Busy"),
            Self::Unsupported => f.write_str("Unsupported"),
        }
    }
}

/// Parses `content query` output: `Row: 0 uri=conduit://pair?...` or `Row: 0 error=off`.
pub fn parse_usb_pair_output(output: &str) -> UsbPairOffer {
    for line in output.lines() {
        if let Some((_, rest)) = line.split_once("uri=") {
            let uri = rest.split(|c: char| c.is_whitespace() || c == ',').next().unwrap_or("");
            if uri.starts_with("conduit://pair?") {
                return UsbPairOffer::Uri(Zeroizing::new(uri.to_owned()));
            }
        }
        if let Some((_, rest)) = line.split_once("error=") {
            return match rest.split(|c: char| c.is_whitespace() || c == ',').next() {
                Some("off") => UsbPairOffer::Off,
                Some("paused") => UsbPairOffer::Paused,
                Some("busy") => UsbPairOffer::Busy,
                _ => UsbPairOffer::Unsupported,
            };
        }
    }
    UsbPairOffer::Unsupported
}

/// The local port `adb forward tcp:0 ...` printed, if any.
pub fn parse_forward_port(output: &str) -> Option<u16> {
    output.lines().map(str::trim).find(|l| !l.is_empty())?.parse::<u16>().ok().filter(|p| *p != 0)
}

/// Runs adb with `args`; stdout is returned in a buffer that is wiped on drop.
async fn adb_stdout(limit: Duration, adb_path: &str, args: &[&str]) -> Result<Zeroizing<Vec<u8>>, HookError> {
    let mut cmd = adb_command(adb_path);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(limit, cmd.output())
        .await
        .map_err(|_| HookError::Timeout)?
        .map_err(|e| HookError::Spawn(e.kind()))?;
    let stdout = Zeroizing::new(out.stdout);
    if out.status.success() {
        Ok(stdout)
    } else {
        Err(HookError::Status(out.status.code().unwrap_or(-1)))
    }
}

/// Asks the companion on `serial` for a USB pairing window.
pub async fn request_usb_pair_offer(adb_path: &str, serial: &str, package: &str) -> Result<UsbPairOffer, HookError> {
    if !valid_usb_serial(serial) {
        return Err(HookError::InvalidArgument("serial"));
    }
    if !valid_package(package) {
        return Err(HookError::InvalidArgument("package"));
    }
    let uri = format!("content://{package}.state/{USB_PAIR_PATH}");
    let out = adb_stdout(ASK_COMPANION, adb_path, &["-s", serial, "shell", "content", "query", "--uri", &uri]).await?;
    Ok(match std::str::from_utf8(&out) {
        Ok(text) => parse_usb_pair_output(text),
        Err(_) => UsbPairOffer::Unsupported,
    })
}

/// Pairs this Mac with the companion on USB `serial` without any click (see the module docs).
pub async fn pair_over_usb(
    adb_path: &str,
    serial: &str,
    package: &str,
    host_name: &str,
) -> Result<PairedCredentials, TransportError> {
    let uri = match request_usb_pair_offer(adb_path, serial, package).await.map_err(TransportError::Hook)? {
        UsbPairOffer::Uri(uri) => uri,
        UsbPairOffer::Off => return Err(TransportError::PhoneOff),
        UsbPairOffer::Paused => return Err(TransportError::PhonePaused),
        UsbPairOffer::Unsupported => return Err(TransportError::Hook(HookError::Unsupported)),
        // Transient (the window could not bind): the caller backs off and retries.
        UsbPairOffer::Busy => return Err(TransportError::Remote(503)),
    };
    let parsed = PairingUri::parse(&uri)?;
    drop(uri);
    if !parsed.host.is_loopback() {
        // The window is only ever opened on the phone's loopback; anything else is not ours.
        return Err(TransportError::Hook(HookError::InvalidArgument("pairing host")));
    }
    let remote = format!("tcp:{}", parsed.port);
    let out = adb_stdout(ADB_TIMEOUT, adb_path, &["-s", serial, "forward", "tcp:0", &remote])
        .await
        .map_err(TransportError::Hook)?;
    let local = std::str::from_utf8(&out)
        .ok()
        .and_then(parse_forward_port)
        .ok_or(TransportError::Hook(HookError::Status(-1)))?;
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), local);
    let result = pair_at(&parsed, addr, host_name).await;
    let local_spec = format!("tcp:{local}");
    let _ = adb_stdout(ADB_TIMEOUT, adb_path, &["-s", serial, "forward", "--remove", &local_spec]).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const URI: &str = "conduit://pair?v=1&host=127.0.0.1&port=40123&tok=00&fp=00&name=V2437";

    #[test]
    fn parses_offer_uri() {
        let out = format!("Row: 0 uri={URI}\n");
        assert_eq!(parse_usb_pair_output(&out), UsbPairOffer::Uri(Zeroizing::new(URI.to_owned())));
    }

    #[test]
    fn parses_refusals() {
        assert_eq!(parse_usb_pair_output("Row: 0 error=off\n"), UsbPairOffer::Off);
        assert_eq!(parse_usb_pair_output("Row: 0 error=paused"), UsbPairOffer::Paused);
        assert_eq!(parse_usb_pair_output("Row: 0 error=busy"), UsbPairOffer::Busy);
        assert_eq!(parse_usb_pair_output("Row: 0 error=denied"), UsbPairOffer::Unsupported);
    }

    #[test]
    fn older_companions_and_noise_are_unsupported() {
        // An older companion answers the state row (or nothing) for an unknown path.
        assert_eq!(parse_usb_pair_output("Row: 0 state=on\n"), UsbPairOffer::Unsupported);
        assert_eq!(parse_usb_pair_output("No result found.\n"), UsbPairOffer::Unsupported);
        assert_eq!(parse_usb_pair_output(""), UsbPairOffer::Unsupported);
        assert_eq!(parse_usb_pair_output("Row: 0 uri=https://example.invalid/\n"), UsbPairOffer::Unsupported);
    }

    #[test]
    fn debug_never_prints_the_uri() {
        let offer = UsbPairOffer::Uri(Zeroizing::new(URI.to_owned()));
        assert_eq!(format!("{offer:?}"), "Uri(<redacted>)");
    }

    #[test]
    fn parses_forward_port() {
        assert_eq!(parse_forward_port("54321\n"), Some(54321));
        assert_eq!(parse_forward_port("\n 1234 \n"), Some(1234));
        assert_eq!(parse_forward_port("0\n"), None);
        assert_eq!(parse_forward_port("error: no devices\n"), None);
        assert_eq!(parse_forward_port(""), None);
    }

    #[tokio::test]
    async fn rejects_unsafe_serials_and_packages_before_running_adb() {
        // `false` would fail with Status if it were ever spawned; validation comes first.
        for serial in ["", "192.168.1.5:5555", "127.0.0.1:5000", "adb-x._adb-tls-connect._tcp", "a;b"] {
            assert_eq!(
                request_usb_pair_offer("false", serial, "com.conduit.companion").await,
                Err(HookError::InvalidArgument("serial")),
                "{serial}"
            );
        }
        assert_eq!(
            request_usb_pair_offer("false", "TESTSERIAL00001", "com.x; reboot").await,
            Err(HookError::InvalidArgument("package"))
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn failing_adb_is_a_hook_error() {
        assert_eq!(
            request_usb_pair_offer("false", "TESTSERIAL00001", "com.conduit.companion").await,
            Err(HookError::Status(1))
        );
        assert_eq!(
            pair_over_usb("false", "TESTSERIAL00001", "com.conduit.companion", "Mac").await.err(),
            Some(TransportError::Hook(HookError::Status(1)))
        );
    }
}
