//! `adb devices -l` parsing and the paired-phone selection rules (CLAUDE.md rules 2 and 3), kept pure so they
//! are tested without a device. Consistent with `conduit-transport`'s `hooks.rs` (`android_usb_serials`,
//! `valid_usb_serial`, `resolve_phone_serial`), and stricter in one way: a USB candidate must report both
//! `usb:` and `model:` (CLAUDE.md rule 2), which also keeps out boards such as an Arduino that report no model.

use crate::AdbError;

/// The Android package whose presence (`pm path`) marks the Conduit phone.
pub const COMPANION_PACKAGE: &str = "com.conduit.companion";

/// adbd's TCP port, shared with Shizuku (CLAUDE.md rule 3). Conduit arms it with `adb tcpip` and reaches it
/// only through its own bridge, never directly.
pub(crate) const SHIZUKU_PORT: u16 = 5555;

/// A validated adb serial: either a USB serial (letters, digits, `.`, `_`, `-`, at most 64 characters, no
/// `._tcp` mDNS name) or, only through [`Serial::bridge`], Conduit's own Wi-Fi bridge `127.0.0.1:<port>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Serial(String);

impl Serial {
    /// Accepts a USB serial only. `host:port`, `127.0.0.1:` bridge and `._adb-tls-connect._tcp` serials are
    /// refused here; use [`Serial::bridge`] for the bridge.
    pub fn parse(s: &str) -> Result<Serial, AdbError> {
        if valid_usb_serial(s) {
            Ok(Serial(s.to_owned()))
        } else {
            Err(AdbError::InvalidSerial)
        }
    }

    /// Conduit's encrypted Wi-Fi ADB bridge on loopback, `127.0.0.1:<port>`. Ports below 1024 and Shizuku's
    /// 5555 are refused.
    pub fn bridge(port: u16) -> Result<Serial, AdbError> {
        if port < 1024 || port == SHIZUKU_PORT {
            return Err(AdbError::InvalidSerial);
        }
        Ok(Serial(format!("127.0.0.1:{port}")))
    }

    /// Parses a `127.0.0.1:<port>` bridge serial (as handed back by `adb connect` bookkeeping).
    pub fn parse_bridge(s: &str) -> Result<Serial, AdbError> {
        let port = s.strip_prefix("127.0.0.1:").ok_or(AdbError::InvalidSerial)?;
        if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) || port.starts_with('0') {
            return Err(AdbError::InvalidSerial);
        }
        Serial::bridge(port.parse().map_err(|_| AdbError::InvalidSerial)?)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// True for a `127.0.0.1:<port>` bridge serial.
    pub fn is_bridge(&self) -> bool {
        self.0.starts_with("127.0.0.1:")
    }

    /// The phone's own Wi-Fi adb entry, used only to arm Wireless scrcpy without the cable: an Android 11+
    /// Wireless debugging device (`<ipv4>:<port>` or the mDNS name `adb-<serialno>-<id>._adb-tls-connect._tcp`).
    /// Loopback, ports below 1024 and Shizuku's 5555 are refused. The caller must still prove it is the paired
    /// phone (same LAN address as the authenticated tunnel, or the armed `ro.serialno`) before using it.
    pub fn wifi_adb(s: &str) -> Result<Serial, AdbError> {
        if valid_wifi_adb_serial(s) {
            Ok(Serial(s.to_owned()))
        } else {
            Err(AdbError::InvalidSerial)
        }
    }

    /// True for a [`Serial::wifi_adb`] serial.
    pub fn is_wifi_adb(&self) -> bool {
        valid_wifi_adb_serial(&self.0)
    }

    /// The IPv4 address of an `<ipv4>:<port>` Wi-Fi adb serial.
    pub fn wifi_adb_host(&self) -> Option<&str> {
        if !self.is_wifi_adb() {
            return None;
        }
        self.0.rsplit_once(':').map(|(h, _)| h)
    }

    /// The `ro.serialno` an mDNS Wireless debugging name advertises (`adb-<serialno>-<id>._adb-tls-connect._tcp`).
    /// A claim only: read `ro.serialno` before trusting it.
    pub fn mdns_serial_no(&self) -> Option<&str> {
        mdns_serial_no(&self.0)
    }
}

const MDNS_TLS_SUFFIX: &str = "._adb-tls-connect._tcp";

/// The `ro.serialno` in a Wireless debugging name as the network announces it. A phone that announces itself again
/// while its old entry is still known gets ` (2)` added; the old name then keeps a port nobody listens on. Such a
/// name is for looking up an address only, it is no [`Serial`]. A claim only, as in [`Serial::mdns_serial_no`].
pub fn announced_serial_no(name: &str) -> Option<&str> {
    let instance = name.strip_suffix('.').unwrap_or(name).strip_suffix(MDNS_TLS_SUFFIX)?;
    let number = |n: &str| (1..=3).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit());
    let plain = instance.strip_suffix(')').and_then(|i| i.rsplit_once(" (")).filter(|(_, n)| number(n));
    instance_serial_no(plain.map_or(instance, |(name, _)| name))
}

fn mdns_serial_no(s: &str) -> Option<&str> {
    instance_serial_no(s.strip_suffix('.').unwrap_or(s).strip_suffix(MDNS_TLS_SUFFIX)?)
}

fn instance_serial_no(instance: &str) -> Option<&str> {
    let (serial_no, id) = instance.strip_prefix("adb-")?.rsplit_once('-')?;
    let word = |w: &str| !w.is_empty() && w.len() <= 64 && w.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    (word(serial_no) && word(id) && !serial_no.starts_with('-')).then_some(serial_no)
}

/// `<ipv4>:<port>` (not loopback, unspecified or broadcast; port 1024-65535 and never 5555) or an mDNS
/// Wireless debugging name.
pub(crate) fn valid_wifi_adb_serial(s: &str) -> bool {
    if mdns_serial_no(s).is_some() {
        return true;
    }
    let Some((host, port)) = s.rsplit_once(':') else { return false };
    let Ok(ip) = host.parse::<std::net::Ipv4Addr>() else { return false };
    if ip.is_loopback() || ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast() {
        return false;
    }
    if port.is_empty() || port.starts_with('0') || !port.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    matches!(port.parse::<u16>(), Ok(p) if p >= 1024 && p != SHIZUKU_PORT)
}

impl AsRef<str> for Serial {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// The one syntax check for a USB adb serial (mirrors `hooks.rs::valid_usb_serial`, and also refuses a leading
/// `-` so a serial can never read as an adb option).
pub(crate) fn valid_usb_serial(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.starts_with('-')
        && !s.contains("._tcp")
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// One line of `adb devices -l`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeviceEntry {
    pub serial: String,
    /// `device`, `unauthorized`, `offline`, `recovery`, `no permissions (…)`, …
    pub state: String,
    pub usb: Option<String>,
    pub model: Option<String>,
    pub product: Option<String>,
    pub device: Option<String>,
    pub transport_id: Option<u64>,
}

const KEYS: [&str; 5] = ["usb:", "product:", "model:", "device:", "transport_id:"];

fn is_key_field(token: &str) -> bool {
    KEYS.iter().any(|k| token.starts_with(k))
}

/// Parses `adb devices -l`. Header, blank and `* daemon …` lines are skipped. The state may be several words
/// (`no permissions (…); see [http://…]`): it runs up to the first `key:value` field adb appends.
pub fn parse_devices_l(output: &str) -> Vec<DeviceEntry> {
    let mut out = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("List of devices") || line.starts_with('*') || line.starts_with("adb ")
        {
            continue;
        }
        let mut tokens = line.split_whitespace().peekable();
        let Some(serial) = tokens.next() else { continue };
        let mut state_words = Vec::new();
        while let Some(t) = tokens.next_if(|t| !is_key_field(t)) {
            state_words.push(t);
        }
        if state_words.is_empty() {
            continue;
        }
        let mut e = DeviceEntry { serial: serial.to_owned(), state: state_words.join(" "), ..Default::default() };
        for t in tokens {
            let Some((key, value)) = t.split_once(':') else { continue };
            let value = Some(value.to_owned()).filter(|v| !v.is_empty());
            match key {
                "usb" => e.usb = value,
                "model" => e.model = value,
                "product" => e.product = value,
                "device" => e.device = value,
                "transport_id" => e.transport_id = value.and_then(|v| v.parse().ok()),
                _ => {}
            }
        }
        out.push(e);
    }
    out
}

/// A USB Android phone that may be the Conduit phone: state `device`, `usb:` and `model:` present, and a
/// serial that is not `host:port` (so never `:5555`), not a `127.0.0.1:` bridge and not an mDNS name.
pub fn is_usb_candidate(e: &DeviceEntry) -> bool {
    e.state == "device" && e.usb.is_some() && e.model.is_some() && valid_usb_serial(&e.serial)
}

/// The serials to probe for the companion. An override (`CONDUIT_PHONE_SERIAL`, then `ANDROID_SERIAL`) must
/// itself be a listed USB candidate; a set but unusable override is an error, never a silent fallback to
/// auto-selection.
pub(crate) fn candidate_serials(entries: &[DeviceEntry], override_serial: Option<&str>) -> Result<Vec<Serial>, AdbError> {
    let candidates = entries.iter().filter(|e| is_usb_candidate(e));
    match override_serial {
        Some(wanted) => {
            let wanted = Serial::parse(wanted)?;
            if candidates.into_iter().any(|e| e.serial == wanted.as_str()) {
                Ok(vec![wanted])
            } else {
                Err(AdbError::InvalidSerial)
            }
        }
        None => {
            let mut v: Vec<Serial> = Vec::new();
            for e in candidates {
                if let Ok(s) = Serial::parse(&e.serial) {
                    if !v.contains(&s) {
                        v.push(s);
                    }
                }
            }
            Ok(v)
        }
    }
}

/// The phone among the candidates whose companion check passed: exactly one, else no phone / ambiguous.
pub(crate) fn pick(mut with_companion: Vec<Serial>, overridden: bool) -> Result<Serial, AdbError> {
    match with_companion.len() {
        0 if overridden => Err(AdbError::InvalidSerial),
        0 => Err(AdbError::NoPhone),
        1 => with_companion.pop().ok_or(AdbError::NoPhone),
        n => Err(AdbError::AmbiguousPhone(n)),
    }
}

/// The override serial from the environment values: `CONDUIT_PHONE_SERIAL` first, then `ANDROID_SERIAL`; empty
/// or whitespace-only values count as unset.
pub(crate) fn override_from(conduit: Option<String>, android: Option<String>) -> Option<String> {
    [conduit, android].into_iter().flatten().map(|s| s.trim().to_owned()).find(|s| !s.is_empty())
}

/// `pm path <pkg>` output that proves the package is installed.
pub(crate) fn pm_path_found(status: i32, stdout: &[u8]) -> bool {
    status == 0 && String::from_utf8_lossy(stdout).lines().any(|l| l.trim_start().starts_with("package:"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTING: &str = "\
* daemon not running; starting now at tcp:5037
* daemon started successfully
List of devices attached
10AD0B1C2D             device usb:1-2 product:V2437 model:V2437 device:V2437 transport_id:7
192.168.1.20:5555      device product:V2437 model:V2437 device:V2437 transport_id:8
192.168.1.20:41235     device product:V2437 model:V2437 device:V2437 transport_id:9
127.0.0.1:51234        device product:V2437 model:V2437 device:V2437 transport_id:10
adb-10AD0B1C2D-AbCdEf._adb-tls-connect._tcp device product:V2437 model:V2437 device:V2437 transport_id:11
UNAUTH01               unauthorized usb:1-3 transport_id:12
OFFLINE01              offline usb:1-4 transport_id:13
ARDUINO01              device usb:1-5 product:unoq device:unoq transport_id:14
NOUSB01                device product:x model:Pixel device:x transport_id:15
NOPERM01               no permissions (missing udev rules? user is in the plugdev group); see [http://developer.android.com/tools/device.html] usb:1-6 transport_id:16
emulator-5554          device product:sdk model:sdk_gphone device:emu transport_id:17

";

    #[test]
    fn parses_every_device_line() {
        let e = parse_devices_l(LISTING);
        assert_eq!(e.len(), 11);
        assert_eq!(
            e[0],
            DeviceEntry {
                serial: "10AD0B1C2D".into(),
                state: "device".into(),
                usb: Some("1-2".into()),
                model: Some("V2437".into()),
                product: Some("V2437".into()),
                device: Some("V2437".into()),
                transport_id: Some(7),
            }
        );
        assert_eq!(e[5].state, "unauthorized");
        assert_eq!(e[5].model, None);
        let noperm = e.iter().find(|d| d.serial == "NOPERM01").unwrap();
        assert!(noperm.state.starts_with("no permissions"));
        assert_eq!(noperm.usb.as_deref(), Some("1-6"));
        assert_eq!(noperm.transport_id, Some(16));
    }

    #[test]
    fn only_the_usb_phone_is_a_candidate() {
        let c: Vec<_> = parse_devices_l(LISTING).into_iter().filter(is_usb_candidate).map(|e| e.serial).collect();
        assert_eq!(c, vec!["10AD0B1C2D"]);
    }

    #[test]
    fn each_excluded_kind_is_rejected_alone() {
        let one = |line: &str| parse_devices_l(line).iter().any(is_usb_candidate);
        assert!(one("ABC123 device usb:1-1 model:M"));
        assert!(!one("10.0.0.2:5555 device usb:1-1 model:M"), "Shizuku :5555");
        assert!(!one("host:41000 device usb:1-1 model:M"), "host:port");
        assert!(!one("127.0.0.1:51234 device usb:1-1 model:M"), "bridge");
        assert!(!one("adb-X-y._adb-tls-connect._tcp device usb:1-1 model:M"), "mDNS");
        assert!(!one("adb-X-y._adb-tls-pairing._tcp. device usb:1-1 model:M"), "mDNS pairing");
        assert!(!one("ABC123 unauthorized usb:1-1 model:M"));
        assert!(!one("ABC123 offline usb:1-1 model:M"));
        assert!(!one("ABC123 device model:M"), "missing usb");
        assert!(!one("ABC123 device usb:1-1"), "missing model");
        assert!(!one("ABC123 device usb: model:M"), "empty usb");
        assert!(!one("ABC123 device usb:1-1 model:"), "empty model");
        assert!(!one(&format!("{} device usb:1-1 model:M", "A".repeat(65))), "too long");
        assert!(!one("AB$C device usb:1-1 model:M"), "shell metacharacter");
        assert!(!one("ABC123"), "no state");
    }

    #[test]
    fn serial_parse_and_bridge() {
        assert_eq!(Serial::parse("10AD0B1C2D").unwrap().as_str(), "10AD0B1C2D");
        for bad in ["", "a:b", "127.0.0.1:5555", "x._tcp", "a b", "-s", "a;b", "a'b"] {
            assert_eq!(Serial::parse(bad), Err(AdbError::InvalidSerial), "{bad}");
        }
        let b = Serial::bridge(51234).unwrap();
        assert_eq!(b.as_str(), "127.0.0.1:51234");
        assert!(b.is_bridge());
        assert_eq!(Serial::bridge(5555), Err(AdbError::InvalidSerial));
        assert_eq!(Serial::bridge(80), Err(AdbError::InvalidSerial));
        assert_eq!(Serial::parse_bridge("127.0.0.1:51234"), Ok(b.clone()));
        assert!(!b.is_wifi_adb());
        assert!(!Serial::parse("10AD0B1C2D").unwrap().is_bridge());
        for bad in ["127.0.0.1:5555", "127.0.0.1:", "127.0.0.1:051234", "10.0.0.1:51234", "127.0.0.1:99999", "127.0.0.1:+1"] {
            assert_eq!(Serial::parse_bridge(bad), Err(AdbError::InvalidSerial), "{bad}");
        }
    }

    #[test]
    fn wifi_adb_serials() {
        let ip = Serial::wifi_adb("192.168.1.20:41235").unwrap();
        assert!(ip.is_wifi_adb() && !ip.is_bridge());
        assert_eq!(ip.wifi_adb_host(), Some("192.168.1.20"));
        assert_eq!(ip.mdns_serial_no(), None);
        let m = Serial::wifi_adb("adb-10BF000000EXAMPLE-a1B2c3._adb-tls-connect._tcp").unwrap();
        assert_eq!(m.mdns_serial_no(), Some("10BF000000EXAMPLE"));
        assert_eq!(m.wifi_adb_host(), None);
        assert!(Serial::wifi_adb("adb-ABC-xyz._adb-tls-connect._tcp.").is_ok());
        for bad in [
            "192.168.1.20:5555",
            "127.0.0.1:51234",
            "0.0.0.0:41235",
            "255.255.255.255:41235",
            "192.168.1.20:80",
            "192.168.1.20:041235",
            "192.168.1.20:",
            "192.168.1.20:99999",
            "host:41235",
            "10AD0B1C2D",
            "adb-ABC._adb-tls-connect._tcp",
            "adb-A B-x._adb-tls-connect._tcp",
            "adb-ABC-xyz._adb._tcp",
            "192.168.1.20:41235;reboot",
        ] {
            assert_eq!(Serial::wifi_adb(bad), Err(AdbError::InvalidSerial), "{bad}");
        }
        // Never a USB candidate.
        assert_eq!(Serial::parse("192.168.1.20:41235"), Err(AdbError::InvalidSerial));
    }

    #[test]
    fn a_phone_that_announces_itself_again_is_recognised() {
        let name = |instance: &str| format!("{instance}._adb-tls-connect._tcp");
        for (instance, want) in [
            ("adb-10BF000000EXAMPLE-a1B2c3", Some("10BF000000EXAMPLE")),
            ("adb-10BF000000EXAMPLE-a1B2c3 (2)", Some("10BF000000EXAMPLE")),
            ("adb-R5CT-12AB-a1b2c3 (11)", Some("R5CT-12AB")),
            ("adb-ABC-xyz (2) x", None),
            ("adb-ABC-xyz (x)", None),
            ("adb-ABC-xyz ()", None),
            ("adb-ABC-xyz(2)", None),
            ("adb-ABC-xyz (2222)", None),
            ("adb-A;B-xyz (2)", None),
            ("adb-ABC (2)", None),
        ] {
            assert_eq!(announced_serial_no(&name(instance)), want, "{instance}");
        }
        assert_eq!(announced_serial_no("adb-ABC-xyz (2)._adb-tls-connect._tcp."), Some("ABC"));
        assert_eq!(announced_serial_no("adb-ABC-xyz (2)._adb._tcp"), None);
        // Never handed to adb as a serial.
        assert_eq!(Serial::wifi_adb(&name("adb-ABC-xyz (2)")), Err(AdbError::InvalidSerial));
    }

    #[test]
    fn candidates_without_override() {
        let entries = parse_devices_l(
            "A1 device usb:1 model:M\nB2 device usb:2 model:N\nA1 device usb:3 model:M\nC3 unauthorized usb:4\n",
        );
        let c = candidate_serials(&entries, None).unwrap();
        assert_eq!(c.iter().map(Serial::as_str).collect::<Vec<_>>(), vec!["A1", "B2"]);
    }

    #[test]
    fn override_must_be_a_listed_usb_candidate() {
        let entries = parse_devices_l("A1 device usb:1 model:M\nB2 unauthorized usb:2\n127.0.0.1:51234 device model:M\n");
        assert_eq!(candidate_serials(&entries, Some("A1")).unwrap(), vec![Serial::parse("A1").unwrap()]);
        assert_eq!(candidate_serials(&entries, Some("B2")), Err(AdbError::InvalidSerial));
        assert_eq!(candidate_serials(&entries, Some("Z9")), Err(AdbError::InvalidSerial));
        assert_eq!(candidate_serials(&entries, Some("127.0.0.1:51234")), Err(AdbError::InvalidSerial));
        assert_eq!(candidate_serials(&entries, Some("10.0.0.2:5555")), Err(AdbError::InvalidSerial));
    }

    #[test]
    fn pick_needs_exactly_one() {
        let a = Serial::parse("A1").unwrap();
        let b = Serial::parse("B2").unwrap();
        assert_eq!(pick(vec![], false), Err(AdbError::NoPhone));
        assert_eq!(pick(vec![], true), Err(AdbError::InvalidSerial));
        assert_eq!(pick(vec![a.clone()], false), Ok(a.clone()));
        assert_eq!(pick(vec![a, b], false), Err(AdbError::AmbiguousPhone(2)));
    }

    #[test]
    fn override_precedence() {
        assert_eq!(override_from(Some("A".into()), Some("B".into())), Some("A".into()));
        assert_eq!(override_from(Some("  ".into()), Some("B".into())), Some("B".into()));
        assert_eq!(override_from(None, Some(" B ".into())), Some("B".into()));
        assert_eq!(override_from(Some(String::new()), None), None);
    }

    #[test]
    fn pm_path_detection() {
        assert!(pm_path_found(0, b"package:/data/app/~~x==/com.conduit.companion-1/base.apk\n"));
        assert!(!pm_path_found(1, b"package:/data/app/base.apk\n"));
        assert!(!pm_path_found(0, b""));
        assert!(!pm_path_found(0, b"Error: no package\n"));
    }
}
