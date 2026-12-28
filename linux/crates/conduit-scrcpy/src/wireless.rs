//! Wireless scrcpy over the encrypted ADB bridge: pure helpers (port of
//! Helpers/WirelessScrcpyHelpers.swift) and the adb half of arming / disarming (from
//! WirelessScrcpyController.swift).
//!
//! Shizuku coexistence (CLAUDE.md rule 3): adbd listens on one TCP port, so both share 5555. Arming
//! reuses it when adbd already listens there (no restart) and otherwise moves adbd to it; disarming
//! leaves it open and only stops the phone's forwarding.
//! The phone-side bridge calls (`adb_bridge_arm` etc. on `ConduitClient`) are the app's job; it
//! calls them between these steps exactly as the macOS controller does:
//!
//! 1. [`prepare_arm`] over USB: reads `ro.serialno` and the current port, plans the port.
//! 2. app: `client.adb_bridge_arm(port)`.
//! 3. [`apply_arm`] over USB when the plan says re-arm: `adb tcpip <port>`, waits for the USB
//!    device, checks the port took.
//! 4. app: start the local bridge proxy; [`connect_bridge`] runs `adb connect 127.0.0.1:<local>`
//!    and verifies `ro.serialno`, disconnecting on mismatch.
//! 5. Disarm: [`release_port`] (`adb usb` only for a port an older build armed),
//!    [`disconnect_bridge`], then the phone call.
//!
//! Cable-free arming (Android 11+): when the phone's own Wireless debugging entry is in `adb devices`
//! ([`wifi_adb_candidate`]: same LAN address as the authenticated tunnel, or an mDNS name carrying the
//! armed `ro.serialno`), steps 1-3 run through it instead of USB ([`prepare_arm`], then
//! [`apply_arm_over_wifi`], which cannot wait for the device because `adb tcpip` drops that link). The
//! bridge's own `ro.serialno` check in step 4 then proves the port took.

use std::ops::RangeInclusive;
use std::time::Duration;

use conduit_adb::{Adb, DeviceEntry, Serial};

use crate::error::PhoneError;
use crate::phone;
use crate::shell;

pub mod auto;

/// adbd's usual TCP port, shared with Shizuku. The only one Conduit arms.
pub const SHARED_PORT: u16 = 5555;
/// The range older builds armed in; still recognised, so such a port is found and closed.
pub const OLD_PORT_RANGE: RangeInclusive<u16> = 49152..=65535;

/// What the phone may report as armed: never adb's server port or the emulator ports.
pub fn is_valid_armed_port(port: u16) -> bool {
    port == SHARED_PORT || OLD_PORT_RANGE.contains(&port)
}

/// Only an older build's port is Conduit's alone. Shizuku needs the shared one, and any other
/// belongs to whoever opened it.
pub fn disarm_closes_port(port: u16) -> bool {
    OLD_PORT_RANGE.contains(&port)
}

/// The adb serial of the bridge proxy: always loopback, never the phone's LAN address.
pub fn bridge_serial(local_port: u16) -> String {
    format!("127.0.0.1:{local_port}")
}

/// True for serials this app creates for the bridge, so tuning and cleanup never touch an
/// unrelated adb device such as an emulator.
pub fn is_bridge_serial(serial: &str) -> bool {
    let Some(port) = serial
        .strip_prefix("127.0.0.1:")
        .and_then(|p| p.parse::<u16>().ok())
    else {
        return false;
    };
    // adb owns 5037 and probes 5554-5585 for emulators; the bridge never binds those.
    port != 0 && port != 5037 && !(5554..=5585).contains(&port)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectResult {
    Connected,
    AlreadyConnected,
    Failed(String),
}

/// `adb connect` output. adb exits 0 even on failure, so the text decides.
pub fn parse_connect(output: &str) -> ConnectResult {
    let text = output.trim();
    let lower = text.to_lowercase();
    if lower.starts_with("already connected to") {
        return ConnectResult::AlreadyConnected;
    }
    if lower.starts_with("connected to") {
        return ConnectResult::Connected;
    }
    ConnectResult::Failed(
        text.lines()
            .next()
            .unwrap_or("")
            .chars()
            .take(160)
            .collect(),
    )
}

/// `getprop service.adb.tcp.port`: the armed port, or `None` for unset, `0`, or junk.
pub fn parse_tcp_port(output: &str) -> Option<u16> {
    output.trim().parse::<u16>().ok().filter(|p| *p != 0)
}

/// `getprop ro.serialno`, validated.
pub fn parse_serial_no(output: &str) -> Option<String> {
    let t = output.trim();
    crate::names::is_valid_serial_no(t).then(|| t.to_string())
}

/// `adb get-state` output: `device`, `offline`, `unauthorized`, ...
pub fn parse_state(output: &str) -> Option<String> {
    let t = output.trim();
    if t.is_empty() || t.to_lowercase().starts_with("error") {
        return None;
    }
    t.lines().next().map(str::to_string)
}

/// `adb usb` succeeded when adbd said it is restarting in USB mode.
pub fn did_restart_in_usb_mode(output: &str) -> bool {
    output.to_lowercase().contains("restarting in usb mode")
}

/// What to do about the adbd TCP port when arming.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArmPlan {
    /// adbd already listens on the shared port: reuse it and skip the adbd restart, which would
    /// also end a Shizuku start in progress.
    Reuse(u16),
    /// Nothing armed, or another port: move adbd to the shared one.
    Rearm(u16),
}

impl ArmPlan {
    /// Restarting adbd closes every window of the phone, also the one its PIN is being typed in: what
    /// Conduit does by itself waits until none is open.
    pub fn waits(self, by_itself: bool, window_open: bool) -> bool {
        matches!(self, ArmPlan::Rearm(_)) && by_itself && window_open
    }

    pub fn port(self) -> u16 {
        match self {
            ArmPlan::Reuse(p) | ArmPlan::Rearm(p) => p,
        }
    }
}

pub fn arm_plan(current_tcp_port: Option<u16>) -> ArmPlan {
    if current_tcp_port == Some(SHARED_PORT) {
        ArmPlan::Reuse(SHARED_PORT)
    } else {
        ArmPlan::Rearm(SHARED_PORT)
    }
}

/// Opt-in automatic disarm after a quiet period. Off by default: re-arming needs the cable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum IdleAutoDisarm {
    #[default]
    Off,
    ThirtyMinutes,
    TwoHours,
}

impl IdleAutoDisarm {
    pub fn interval(self) -> Option<Duration> {
        match self {
            IdleAutoDisarm::Off => None,
            IdleAutoDisarm::ThirtyMinutes => Some(Duration::from_secs(30 * 60)),
            IdleAutoDisarm::TwoHours => Some(Duration::from_secs(2 * 60 * 60)),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            IdleAutoDisarm::Off => "Off",
            IdleAutoDisarm::ThirtyMinutes => "30 min",
            IdleAutoDisarm::TwoHours => "2 h",
        }
    }

    pub fn is_due(self, idle_for: Duration) -> bool {
        self.interval().is_some_and(|i| idle_for >= i)
    }
}

// MARK: cable-free arming

/// The paired phone's Wi-Fi adb entry for cable-free arming, or `None`. Only entries in state
/// `device` qualify, and only when they identify the paired phone: an `<ipv4>:<port>` entry whose
/// address is `phone_host` (the LAN address of the authenticated tunnel), else an mDNS Wireless
/// debugging name that advertises `armed_serial_no`. Several matches of the same kind mean "none".
/// `ro.serialno` is still read through it before anything is changed.
pub fn wifi_adb_candidate(
    entries: &[DeviceEntry],
    phone_host: &str,
    armed_serial_no: Option<&str>,
) -> Option<Serial> {
    let usable: Vec<Serial> = entries
        .iter()
        .filter(|e| e.state == "device")
        .filter_map(|e| Serial::wifi_adb(&e.serial).ok())
        .collect();
    let by_host: Vec<&Serial> = usable
        .iter()
        .filter(|s| s.wifi_adb_host() == Some(phone_host))
        .collect();
    if let [one] = by_host.as_slice() {
        return Some((*one).clone());
    }
    if !by_host.is_empty() {
        return None;
    }
    let want = armed_serial_no?;
    let by_name: Vec<&Serial> = usable
        .iter()
        .filter(|s| s.mdns_serial_no() == Some(want))
        .collect();
    match by_name.as_slice() {
        [one] => Some((*one).clone()),
        _ => None,
    }
}

/// `adb -s <wifi> tcpip <port>` for a [`ArmPlan::Rearm`] over the phone's Wi-Fi adb entry. adbd
/// restarts and drops that entry, so nothing waits for it; the bridge verifies the port instead.
/// `Reuse` does nothing.
pub async fn apply_arm_over_wifi(adb: &Adb, wifi: &Serial, plan: ArmPlan) -> Result<u16, PhoneError> {
    let port = match plan {
        ArmPlan::Reuse(p) => return Ok(p),
        ArmPlan::Rearm(p) => p,
    };
    if port != SHARED_PORT || !wifi.is_wifi_adb() {
        return Err(PhoneError::Failed(format!(
            "Refusing to arm adb on port {port}."
        )));
    }
    let port_arg = port.to_string();
    let out = adb
        .run(
            Some(wifi),
            &["tcpip", port_arg.as_str()],
            Duration::from_secs(15),
        )
        .await?;
    if out.status != 0 {
        return Err(PhoneError::Failed(format!(
            "adb couldn't move the phone to port {port} over Wireless debugging."
        )));
    }
    Ok(port)
}

// MARK: adb steps

/// Result of [`prepare_arm`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArmPreparation {
    /// `ro.serialno` read over USB; the bridge must answer with the same.
    pub serial_no: String,
    pub plan: ArmPlan,
}

/// Over USB (or the phone's Wi-Fi adb entry): the phone's hardware serial and the port plan.
pub async fn prepare_arm(adb: &Adb, usb: &Serial) -> Result<ArmPreparation, PhoneError> {
    let serial_no = phone::serial_no(adb, usb).await.map_err(|_| {
        PhoneError::Failed("Couldn't read the phone's serial number through adb.".into())
    })?;
    let current = phone::exec(adb, usb, &shell::tcp_port())
        .await
        .ok()
        .and_then(|o| parse_tcp_port(&o));
    Ok(ArmPreparation {
        serial_no,
        plan: arm_plan(current),
    })
}

/// Applies a [`ArmPlan::Rearm`]: `adb -s <usb> tcpip <port>`, then waits for the USB device to
/// come back and checks that adbd listens on the port. `Reuse` does nothing.
pub async fn apply_arm(adb: &Adb, usb: &Serial, plan: ArmPlan) -> Result<u16, PhoneError> {
    let port = match plan {
        ArmPlan::Reuse(p) => return Ok(p),
        ArmPlan::Rearm(p) => p,
    };
    // Defence in depth: the plan only ever holds the shared port.
    if port != SHARED_PORT {
        return Err(PhoneError::Failed(format!(
            "Refusing to arm adb on port {port}."
        )));
    }
    let port_arg = port.to_string();
    let out = adb
        .run(
            Some(usb),
            &["tcpip", port_arg.as_str()],
            Duration::from_secs(15),
        )
        .await?;
    if out.status != 0 {
        return Err(PhoneError::Failed(format!(
            "adb couldn't move the phone to port {port}."
        )));
    }
    wait_for_usb_device(adb, usb).await?;
    let now = phone::exec(adb, usb, &shell::tcp_port())
        .await
        .ok()
        .and_then(|o| parse_tcp_port(&o));
    if now != Some(port) {
        return Err(PhoneError::Failed(format!(
            "The phone's adb didn't switch to port {port}."
        )));
    }
    Ok(port)
}

/// `adb tcpip` / `adb usb` restart adbd: waits up to 15 s for `get-state` to say `device`.
pub async fn wait_for_usb_device(adb: &Adb, usb: &Serial) -> Result<(), PhoneError> {
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if let Ok(out) = adb
            .run(Some(usb), &["get-state"], Duration::from_secs(3))
            .await
        {
            if parse_state(&String::from_utf8_lossy(&out.stdout)).as_deref() == Some("device") {
                return Ok(());
            }
        }
    }
    Err(PhoneError::Failed(
        "The phone didn't come back on USB after adb restarted.".into(),
    ))
}

/// What disarming left behind on the phone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortAfterDisarm {
    /// adbd keeps listening on a port that is not Conduit's alone.
    Shared,
    /// adbd listens on no TCP port.
    Closed,
    /// Unknown, or an older build's port that didn't close.
    StillOpen,
}

/// The adb half of disarming: closes adbd's TCP port only when an older build of Conduit opened it.
/// The phone is asked which port that is; without an answer nothing is changed.
pub async fn release_port(adb: &Adb, target: &Serial) -> PortAfterDisarm {
    let Ok(answer) = phone::exec(adb, target, &shell::tcp_port()).await else {
        return PortAfterDisarm::StillOpen;
    };
    match parse_tcp_port(&answer) {
        None => PortAfterDisarm::Closed,
        Some(p) if !disarm_closes_port(p) => PortAfterDisarm::Shared,
        Some(_) if restore_usb_mode(adb, target).await => PortAfterDisarm::Closed,
        Some(_) => PortAfterDisarm::StillOpen,
    }
}

/// `adb -s <target> usb`: closes adbd's TCP port. `true` when adbd confirmed the restart.
async fn restore_usb_mode(adb: &Adb, target: &Serial) -> bool {
    match adb
        .run(Some(target), &["usb"], Duration::from_secs(10))
        .await
    {
        Ok(out) => {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            did_restart_in_usb_mode(&text)
        }
        Err(_) => false,
    }
}

/// Asks adbd to listen on the shared port again after every restart of the phone, or not to. Best
/// effort: some phones refuse the property, so the answer is what the phone says afterwards.
pub async fn keep_port(adb: &Adb, target: &Serial, keep: bool) -> bool {
    let _ = phone::exec(adb, target, &shell::set_kept_tcp_port(keep)).await;
    if !keep {
        return false;
    }
    let answer = phone::exec(adb, target, &shell::kept_tcp_port()).await;
    answer.ok().and_then(|o| parse_tcp_port(&o)) == Some(SHARED_PORT)
}

/// Connects adb to the phone's Wireless debugging at `<ipv4>:<port>`, for arming only. The caller
/// checks `ro.serialno` and disconnects again ([`disconnect_wireless_debugging`]).
pub async fn connect_wireless_debugging(adb: &Adb, target: &Serial) -> Result<(), PhoneError> {
    let out = adb.wireless_debugging(target, true).await?;
    if let ConnectResult::Failed(why) = parse_connect(&String::from_utf8_lossy(&out.stdout)) {
        return Err(PhoneError::Failed(format!(
            "Couldn't reach the phone's Wireless debugging: {why}"
        )));
    }
    for _ in 0..15 {
        let state = adb
            .run(Some(target), &["get-state"], Duration::from_secs(3))
            .await
            .ok()
            .and_then(|o| parse_state(&String::from_utf8_lossy(&o.stdout)));
        if state.as_deref() == Some("device") {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    Err(PhoneError::Failed(
        "The phone doesn't know this computer for Wireless debugging yet. Plug it in once and allow it."
            .into(),
    ))
}

pub async fn disconnect_wireless_debugging(adb: &Adb, target: &Serial) {
    let _ = adb.wireless_debugging(target, false).await;
}

/// `adb connect 127.0.0.1:<local_port>` through the bridge proxy, then checks that the phone
/// answering is the armed one (`ro.serialno`); a different device is disconnected at once.
pub async fn connect_bridge(
    adb: &Adb,
    local_port: u16,
    expected_serial_no: &str,
) -> Result<Serial, PhoneError> {
    let target = bridge_serial(local_port);
    if !is_bridge_serial(&target) {
        return Err(PhoneError::Failed(format!(
            "Port {local_port} can't be used for the bridge."
        )));
    }
    let serial = Serial::bridge(local_port)?;
    let out = adb
        .run(None, &["connect", target.as_str()], Duration::from_secs(10))
        .await?;
    if let ConnectResult::Failed(why) = parse_connect(&String::from_utf8_lossy(&out.stdout)) {
        return Err(PhoneError::Failed(format!(
            "adb couldn't connect through the bridge: {why}"
        )));
    }
    let answered = phone::exec(adb, &serial, &shell::serial_number())
        .await
        .ok()
        .and_then(|o| parse_serial_no(&o));
    if answered.as_deref() != Some(expected_serial_no) {
        disconnect_bridge(adb, &serial).await;
        return Err(PhoneError::Failed(
            "A different device answered through the bridge, so Conduit disconnected it.".into(),
        ));
    }
    Ok(serial)
}

/// `adb disconnect 127.0.0.1:<port>`; only ever for bridge serials.
pub async fn disconnect_bridge(adb: &Adb, serial: &Serial) {
    if is_bridge_serial(serial.as_str()) {
        let _ = adb
            .run(
                None,
                &["disconnect", serial.as_str()],
                Duration::from_secs(5),
            )
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports() {
        assert!(is_valid_armed_port(49152));
        assert!(is_valid_armed_port(65535));
        assert!(is_valid_armed_port(5555));
        for bad in [0, 5037, 5554, 5556, 27777, 49151] {
            assert!(!is_valid_armed_port(bad), "{bad}");
        }
    }

    #[test]
    fn arming_always_ends_on_the_shared_port() {
        assert_eq!(arm_plan(Some(5555)), ArmPlan::Reuse(5555), "Shizuku's adbd is not restarted");
        assert_eq!(arm_plan(None), ArmPlan::Rearm(5555));
        assert!(arm_plan(None).waits(true, true) && !arm_plan(None).waits(true, false));
        assert!(!arm_plan(None).waits(false, true), "the user's own click");
        assert!(!arm_plan(Some(5555)).waits(true, true), "nothing restarts");
        // An older build's random port, or somebody's own: back to the one everybody shares.
        assert_eq!(arm_plan(Some(51234)), ArmPlan::Rearm(5555));
        assert_eq!(arm_plan(Some(5556)), ArmPlan::Rearm(5555));
    }

    #[test]
    fn disarming_closes_only_a_port_of_our_own() {
        assert!(!disarm_closes_port(5555));
        assert!(!disarm_closes_port(5556));
        assert!(disarm_closes_port(49152));
        assert!(disarm_closes_port(51234));
    }

    /// A fake adb: answers `getprop service.adb.tcp.port` from a file, `tcpip` changes it, `usb`
    /// clears it, and every command line is recorded.
    struct FakePhone(std::path::PathBuf);

    impl FakePhone {
        fn new(name: &str, port: &str) -> FakePhone {
            use std::os::unix::fs::PermissionsExt;
            let dir = std::env::temp_dir().join(format!("conduit-arm-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("port"), port).unwrap();
            let script = format!(
                r#"#!/bin/sh
D='{}'
printf '%s\n' "$*" >> "$D/log"
case "$1" in connect) echo "connected to $2"; exit 0;; esac
case "$3 $4" in
  "get-state "*) echo device;;
  "shell setprop"*) [ -e "$D/keeps" ] && printf '%s' "${{4##* }}" > "$D/kept";;
  "tcpip "*) printf '%s' "$4" > "$D/port"; echo "restarting in TCP mode port: $4";;
  "usb "*) : > "$D/port"; echo "restarting in USB mode";;
  "shell getprop"*)
    [ -e "$D/unreadable" ] && {{ echo "error: closed" >&2; exit 1; }}
    case "$*" in *persist.adb.tcp.port*) cat "$D/kept" 2>/dev/null; echo;; *service.adb.tcp.port*) cat "$D/port"; echo;; *ro.serialno*) echo 10AD0B1C2D;; esac;;
esac
"#,
                dir.display()
            );
            std::fs::write(dir.join("adb"), script).unwrap();
            std::fs::set_permissions(dir.join("adb"), std::fs::Permissions::from_mode(0o755)).unwrap();
            FakePhone(dir)
        }

        fn adb(&self) -> Adb {
            Adb::new(conduit_adb::AdbPath::from_path(self.0.join("adb")).unwrap())
        }

        fn port(&self) -> String {
            std::fs::read_to_string(self.0.join("port")).unwrap()
        }

        fn ran(&self, word: &str) -> usize {
            let log = std::fs::read_to_string(self.0.join("log")).unwrap_or_default();
            log.lines().filter(|l| l.split(' ').nth(2) == Some(word)).count()
        }
    }

    impl Drop for FakePhone {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn a_phone_that_runs_shizuku_is_armed_and_disarmed_without_touching_adbd() {
        let phone = FakePhone::new("shizuku", "5555");
        let (adb, usb) = (phone.adb(), Serial::parse("10AD0B1C2D").unwrap());
        let prep = prepare_arm(&adb, &usb).await.unwrap();
        assert_eq!(prep.serial_no, "10AD0B1C2D");
        assert_eq!(apply_arm(&adb, &usb, prep.plan).await.unwrap(), 5555);
        assert_eq!(release_port(&adb, &usb).await, PortAfterDisarm::Shared);
        assert_eq!(phone.port(), "5555");
        assert_eq!((phone.ran("tcpip"), phone.ran("usb")), (0, 0));
    }

    #[tokio::test]
    async fn an_unarmed_phone_gets_the_shared_port() {
        let phone = FakePhone::new("fresh", "");
        let (adb, usb) = (phone.adb(), Serial::parse("10AD0B1C2D").unwrap());
        let prep = prepare_arm(&adb, &usb).await.unwrap();
        assert_eq!(apply_arm(&adb, &usb, prep.plan).await.unwrap(), 5555);
        assert_eq!((phone.port().as_str(), phone.ran("tcpip")), ("5555", 1));
    }

    #[tokio::test]
    async fn an_older_builds_port_is_closed_and_an_unreadable_one_is_left_alone() {
        let phone = FakePhone::new("older", "51234");
        let (adb, usb) = (phone.adb(), Serial::parse("10AD0B1C2D").unwrap());
        assert_eq!(release_port(&adb, &usb).await, PortAfterDisarm::Closed);
        assert_eq!(phone.ran("usb"), 1);
        // Nothing listens any more: nothing to restart.
        assert_eq!(release_port(&adb, &usb).await, PortAfterDisarm::Closed);
        assert_eq!(phone.ran("usb"), 1);
        std::fs::write(phone.0.join("unreadable"), "").unwrap();
        assert_eq!(release_port(&adb, &usb).await, PortAfterDisarm::StillOpen);
        assert_eq!(phone.ran("usb"), 1, "it may be Shizuku's");
    }

    #[tokio::test]
    async fn the_port_is_kept_only_when_the_phone_says_so() {
        let phone = FakePhone::new("kept", "5555");
        let (adb, usb) = (phone.adb(), Serial::parse("10AD0B1C2D").unwrap());
        assert!(!keep_port(&adb, &usb, true).await, "the phone refused the property");
        std::fs::write(phone.0.join("keeps"), "").unwrap();
        assert!(keep_port(&adb, &usb, true).await);
        assert!(!keep_port(&adb, &usb, false).await);
        assert_eq!(std::fs::read_to_string(phone.0.join("kept")).unwrap(), "0");
    }

    #[tokio::test]
    async fn wireless_debugging_is_connected_until_the_phone_answers() {
        let phone = FakePhone::new("tls", "");
        let target = Serial::wifi_adb("192.168.1.20:41235").unwrap();
        assert!(connect_wireless_debugging(&phone.adb(), &target).await.is_ok());
        disconnect_wireless_debugging(&phone.adb(), &target).await;
        let log = std::fs::read_to_string(phone.0.join("log")).unwrap();
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(lines.first(), Some(&"connect 192.168.1.20:41235"));
        assert_eq!(lines.last(), Some(&"disconnect 192.168.1.20:41235"));
    }

    #[test]
    fn bridge_serials() {
        assert_eq!(bridge_serial(50123), "127.0.0.1:50123");
        assert!(is_bridge_serial("127.0.0.1:50123"));
        assert!(!is_bridge_serial("127.0.0.1:5037"));
        assert!(!is_bridge_serial("127.0.0.1:5555"));
        assert!(!is_bridge_serial("127.0.0.1:0"));
        assert!(!is_bridge_serial("192.168.1.5:50123"));
        assert!(!is_bridge_serial("127.0.0.1:x"));
        assert!(!is_bridge_serial("ABC123"));
    }

    #[test]
    fn wifi_adb_candidates_must_be_the_paired_phone() {
        let list = conduit_adb::parse_devices_l(
            "10AD0B1C2D device usb:1-1 model:V2503\n\
             127.0.0.1:44619 device model:V2503\n\
             192.168.1.20:41235 device model:V2503\n\
             192.168.1.30:41000 device model:Other\n\
             192.168.1.20:5555 device model:V2503\n\
             adb-SERIALA-xYz123._adb-tls-connect._tcp device model:V2503\n\
             192.168.1.40:42000 offline\n",
        );
        let pick = |host: &str, no: Option<&str>| {
            wifi_adb_candidate(&list, host, no).map(|s| s.as_str().to_owned())
        };
        assert_eq!(pick("192.168.1.20", None).as_deref(), Some("192.168.1.20:41235"));
        // Not on the tunnel's address and no armed serial: nothing.
        assert_eq!(pick("192.168.1.99", None), None);
        // The mDNS name must carry the armed serial.
        assert_eq!(
            pick("192.168.1.99", Some("SERIALA")).as_deref(),
            Some("adb-SERIALA-xYz123._adb-tls-connect._tcp")
        );
        assert_eq!(pick("192.168.1.99", Some("OTHER")), None);
        // Offline entries and Shizuku's 5555 never qualify.
        assert_eq!(pick("192.168.1.40", None), None);
        let only_5555 = conduit_adb::parse_devices_l("192.168.1.20:5555 device\n");
        assert_eq!(wifi_adb_candidate(&only_5555, "192.168.1.20", None), None);
        // Two entries on the same address: ambiguous.
        let two = conduit_adb::parse_devices_l(
            "192.168.1.20:41235 device\n192.168.1.20:41236 device\n",
        );
        assert_eq!(wifi_adb_candidate(&two, "192.168.1.20", None), None);
    }

    #[test]
    fn parsers() {
        assert_eq!(
            parse_connect("connected to 127.0.0.1:5"),
            ConnectResult::Connected
        );
        assert_eq!(
            parse_connect("already connected to 127.0.0.1:5\n"),
            ConnectResult::AlreadyConnected
        );
        assert_eq!(
            parse_connect("failed to connect to x\nmore"),
            ConnectResult::Failed("failed to connect to x".into())
        );
        assert_eq!(parse_tcp_port("51000\n"), Some(51000));
        assert_eq!(parse_tcp_port("0"), None);
        assert_eq!(parse_tcp_port(""), None);
        assert_eq!(parse_serial_no(" V2437ab \n").as_deref(), Some("V2437ab"));
        assert_eq!(parse_serial_no("a b"), None);
        assert_eq!(parse_state("device\n").as_deref(), Some("device"));
        assert_eq!(parse_state("error: no devices"), None);
        assert!(did_restart_in_usb_mode("restarting in USB mode\n"));
        assert!(IdleAutoDisarm::ThirtyMinutes.is_due(Duration::from_secs(1800)));
        assert!(!IdleAutoDisarm::Off.is_due(Duration::from_secs(100_000)));
    }
}
