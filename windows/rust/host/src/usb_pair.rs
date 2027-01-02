//! The phone's side of pairing over the cable, asked through adb (`CompanionStateProvider`).
//!
//! Only the held form is used: the phone keeps the new pairing in memory and accepts nothing from
//! this PC until [`confirm`]. A phone app that cannot hold a pairing does not know the path, opens
//! no window, and is reported as [`UsbPairError::OldPhoneApp`].
//!
//! The answer to [`open`] carries the one-time token: it stays in wiped buffers, never in a log.

use crate::adb::{self, AdbError, COMPANION_PACKAGE};
use std::path::Path;
use std::time::Duration;
use zeroize::Zeroizing;

/// The phone may have to start the companion first.
const ASK: Duration = Duration::from_secs(15);

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum UsbPairError {
    #[error(transparent)]
    Adb(#[from] AdbError),
    #[error("Conduit is turned off on the phone")]
    Off,
    #[error("this PC was disconnected on the phone")]
    Paused,
    #[error("the phone is busy")]
    Busy,
    #[error("the Conduit app on the phone is too old")]
    OldPhoneApp,
    /// The phone no longer holds this pairing (time ran out, or its user said no).
    #[error("the phone ended this pairing")]
    Gone,
}

/// The value of `key=` in `content query` output (`Row: 0 key=value`).
fn field<'a>(output: &'a str, key: &str) -> Option<&'a str> {
    output.lines().filter_map(|l| l.trim().strip_prefix("Row: 0 ")).find_map(|row| {
        let value = row.strip_prefix(key)?.strip_prefix('=')?;
        value.split(|c: char| c.is_whitespace() || c == ',').next()
    })
}

fn refusal(output: &str) -> UsbPairError {
    match field(output, "error") {
        Some("off") => UsbPairError::Off,
        Some("paused") => UsbPairError::Paused,
        Some("busy") => UsbPairError::Busy,
        _ => UsbPairError::OldPhoneApp,
    }
}

fn parse_open(output: &str) -> Result<Zeroizing<String>, UsbPairError> {
    match field(output, "uri") {
        Some(uri) if uri.starts_with("conduit://pair?") => Ok(Zeroizing::new(uri.to_string())),
        _ => Err(refusal(output)),
    }
}

fn parse_confirm(output: &str) -> Result<(), UsbPairError> {
    match field(output, "held") {
        Some("saved") => Ok(()),
        Some(_) => Err(UsbPairError::Gone),
        None => Err(refusal(output)),
    }
}

/// As the protocol makes them; also keeps anything else out of the phone's shell.
fn is_peer_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

async fn ask(adb: &Path, serial: &str, path: &str) -> Result<Zeroizing<String>, UsbPairError> {
    let uri = format!("content://{COMPANION_PACKAGE}.state/{path}");
    let (_, out) = adb::run(adb, serial, &["shell", "content", "query", "--uri", &uri], ASK).await?;
    Ok(Zeroizing::new(out))
}

/// Opens the phone's one-shot pairing window; returns its `conduit://pair` link (a secret).
pub async fn open(adb: &Path, serial: &str) -> Result<Zeroizing<String>, UsbPairError> {
    parse_open(&ask(adb, serial, "usb_pair_held").await?)
}

/// The user compared the codes: the phone saves the pairing and accepts this PC from now on.
/// Asked twice, because the phone answers the same again when only the first answer got lost.
pub async fn confirm(adb: &Path, serial: &str, peer_id: &str) -> Result<(), UsbPairError> {
    if !is_peer_id(peer_id) {
        return Err(UsbPairError::Gone);
    }
    let path = format!("usb_pair_confirm/{peer_id}");
    match ask(adb, serial, &path).await {
        Ok(out) => parse_confirm(&out),
        Err(_) => parse_confirm(&ask(adb, serial, &path).await?),
    }
}

/// The user said no: the phone wipes its side. It does so by itself too, a little later.
pub async fn discard(adb: &Path, serial: &str, peer_id: &str) -> Result<(), UsbPairError> {
    if is_peer_id(peer_id) {
        ask(adb, serial, &format!("usb_pair_discard/{peer_id}")).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK: &str = "conduit://pair?v=1&host=127.0.0.1&port=40123&tok=00&fp=00&name=Phone";

    #[test]
    fn reads_the_window() {
        let got = parse_open(&format!("Row: 0 uri={LINK}\r\n")).expect("link");
        assert_eq!(&*got, LINK);
        for (out, want) in [
            ("Row: 0 error=off\n", UsbPairError::Off),
            ("Row: 0 error=paused\n", UsbPairError::Paused),
            ("Row: 0 error=busy\n", UsbPairError::Busy),
            // An app without the path answers with its state; one without the provider with an error.
            ("Row: 0 state=on\n", UsbPairError::OldPhoneApp),
            ("Error while accessing provider:com.conduit.companion.state\n", UsbPairError::OldPhoneApp),
            ("", UsbPairError::OldPhoneApp),
            ("Row: 0 uri=https://example.com/\n", UsbPairError::OldPhoneApp),
        ] {
            assert_eq!(parse_open(out).expect_err(out), want, "{out}");
        }
    }

    #[test]
    fn only_saved_counts_as_confirmed() {
        assert_eq!(parse_confirm("Row: 0 held=saved\n"), Ok(()));
        assert_eq!(parse_confirm("Row: 0 held=gone\n"), Err(UsbPairError::Gone));
        assert_eq!(parse_confirm("Row: 0 error=paused\n"), Err(UsbPairError::Paused));
        for odd in ["", "held=saved", "Row: 0 state=on", "Row: 0 notheld=saved"] {
            assert!(parse_confirm(odd).is_err(), "{odd}");
        }
    }

    #[test]
    fn peer_ids_cannot_carry_shell_text() {
        assert!(is_peer_id("0123456789abcdef0123456789abcdef"));
        for bad in ["", "0123", "0123456789abcdef0123456789abcde;", "0123456789ABCDEF0123456789ABCDEF"] {
            assert!(!is_peer_id(bad), "{bad}");
        }
    }
}
