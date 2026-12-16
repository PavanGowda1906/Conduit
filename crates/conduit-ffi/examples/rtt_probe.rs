//! Phase 0 transport baseline probe: PING round-trip time idle and under a VFS transfer on each
//! route, plus unplug -> Wi-Fi failover and replug timing, with failure diagnostics.
//!
//! Quit Conduit.app first: the phone keeps one control session, so this client would replace
//! the app's (and the app would take it back). `scripts/probes/perf-baseline.sh` does that.
//!
//! The session secret is read from the login Keychain by spawning `/usr/bin/security` with an
//! argument array. It stays in memory, is never printed or written, and the intermediate
//! buffers are wiped. Output is RTT/throughput/timing/error-kind lines only: no notification,
//! clipboard or file content.
//!
//! Diagnostics (all local; adb is USB only):
//! - `ERROR` lines: `connection_problem()` on every transition to Reconnecting.
//! - `TCPPROBE` lines: a plain TCP connect to each LAN endpoint after a failed reconnect during
//!   failover, with the exact errno (ECONNREFUSED / EHOSTUNREACH / EPERM / timeout).
//!   The phone's LanAccessGuard counts an accepted-then-closed connection as a failed login
//!   (5 -> 30 s lockout; a successful Wi-Fi login resets it), so accepted probes are capped at
//!   3 between successful Wi-Fi sessions. Refused or unanswered probes never reach the app.
//! - `PHONE` lines: companion pid, screen wakefulness, Doze state, `ss` listener, freezer state,
//!   and recent `am_*` process events, captured over adb while the cable is in.
//!
//! ```text
//! rtt_probe [--bench usb,wifi] [--idle-secs 60] [--size-mib 1024]
//!           [--failover-cycles 5] [--screen-plan on,on,on,off,off] [--failover-wait-secs 45]
//!           [--replug-cycles 3] [--replug-observe-secs 60]
//! ```
//! Result lines start with `RESULT ` and are `key=value` pairs.

use std::collections::HashSet;
use std::io::{IsTerminal, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream as StdTcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Stdio};
use std::sync::atomic::{compiler_fence, AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use conduit_ffi::{
    ActiveRoute, ConduitClient, ConnState, LanEndpoint, SessionListener, SessionSnapshot, TransportMode,
};
use tokio::sync::watch;

const ADB_CANDIDATES: [&str; 2] = ["/opt/homebrew/bin/adb", "/usr/local/bin/adb"];
const KEYCHAIN_SERVICE: &str = "com.conduit.mac.session";
const KEYCHAIN_ACCOUNT: &str = "paired-device";
const PAYLOAD_MAGIC: u32 = 0x434E_4454; // "CNDT", SessionSecretStore.swift
const COMPANION_PORT: u16 = 27777;
const PACKAGE: &str = "com.conduit.companion";
const REMOTE_DIR: &str = "/sdcard/Download/conduit-perf";
const REMOTE_FILE: &str = "/sdcard/Download/conduit-perf/probe.bin";
/// Accepted raw TCP probes allowed between successful Wi-Fi logins (LanAccessGuard locks at 5).
const MAX_ACCEPTED_PROBES: u32 = 3;

type Res<T> = Result<T, String>;

// ---------------------------------------------------------------- secret handling

fn wipe(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        // SAFETY: `b` is a valid, exclusive reference into `buf`.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// `security -w` prints binary items as hex and printable ones verbatim.
fn decode_security_output(raw: &[u8]) -> Vec<u8> {
    let is_hex = !raw.is_empty() && raw.len() % 2 == 0 && raw.iter().all(|c| hex_val(*c).is_some());
    if !is_hex {
        return raw.to_vec();
    }
    raw.chunks(2)
        .map(|p| (hex_val(p[0]).unwrap_or(0) << 4) | hex_val(p[1]).unwrap_or(0))
        .collect()
}

struct Stored {
    key: Vec<u8>,
    peer_id: String,
    last_lan_host: Option<String>,
}

/// SessionSecretStore payload: magic u32 LE, version u8 (1|2), then u16-LE-length-prefixed
/// key, peer id, device name and (v2) last LAN host.
fn parse_payload(p: &[u8]) -> Res<Stored> {
    fn field<'a>(p: &'a [u8], at: &mut usize) -> Option<&'a [u8]> {
        let len = usize::from(u16::from_le_bytes([*p.get(*at)?, *p.get(*at + 1)?]));
        let start = *at + 2;
        let out = p.get(start..start + len)?;
        *at = start + len;
        Some(out)
    }
    if p.len() < 7 {
        return Err("Keychain payload too short".into());
    }
    let magic = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
    let version = p[4];
    if magic != PAYLOAD_MAGIC || !(version == 1 || version == 2) {
        return Err("Keychain payload has an unknown format".into());
    }
    let mut at = 5;
    let key = field(p, &mut at).ok_or("Keychain payload key truncated")?;
    if key.len() < 16 {
        return Err("Keychain payload key length invalid".into());
    }
    let key = key.to_vec();
    let peer_id = field(p, &mut at).map(|v| String::from_utf8_lossy(v).into_owned()).unwrap_or_default();
    let _name = field(p, &mut at);
    let last_lan_host = if version == 2 {
        field(p, &mut at)
            .map(|h| String::from_utf8_lossy(h).trim().to_owned())
            .filter(|h| !h.is_empty())
    } else {
        None
    };
    // SessionSecretStore.decodePayload rejects trailing bytes; so does this parser.
    if at != p.len() {
        return Err("Keychain payload has trailing bytes".into());
    }
    Ok(Stored { key, peer_id, last_lan_host })
}

/// F-22: "Always Allow" would add `/usr/bin/security` to the item's access list for good, and
/// any local process could then print the key with no prompt. The app's pairing save resets the
/// list, but only on the next pairing.
const KEYCHAIN_PROMPT_WARNING: &str = "macOS will ask whether /usr/bin/security may read the Conduit pairing key. \
Click \"Allow\" (this read only), NOT \"Always Allow\": that would let any local program read the key \
without asking until the phone is paired again.";

fn read_stored_credentials() -> Res<Stored> {
    eprintln!("{KEYCHAIN_PROMPT_WARNING}");
    let out = StdCommand::new("/usr/bin/security")
        .args(["find-generic-password", "-s", KEYCHAIN_SERVICE, "-a", KEYCHAIN_ACCOUNT, "-w"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("could not run security: {e}"))?;
    let mut raw = out.stdout;
    if !out.status.success() {
        wipe(&mut raw);
        return Err(format!(
            "Keychain item {KEYCHAIN_SERVICE} not readable (security exit {:?}); was access denied?",
            out.status.code()
        ));
    }
    let mut end = raw.len();
    while end > 0 && (raw[end - 1] == b'\n' || raw[end - 1] == b'\r') {
        end -= 1;
    }
    let mut payload = decode_security_output(&raw[..end]);
    wipe(&mut raw);
    let stored = parse_payload(&payload);
    wipe(&mut payload);
    stored
}

// ---------------------------------------------------------------- prompts & small utils

fn prompt(message: &str) {
    if std::io::stdin().is_terminal() {
        print!("\n>>> {message}\n    Press Return to continue... ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        return;
    }
    // Non-interactive run: a local dialog on the Mac. The text is ours (no untrusted input);
    // quotes and backslashes are still escaped for AppleScript.
    let escaped = message.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!(
        "display dialog \"{escaped}\" with title \"Conduit perf baseline\" buttons {{\"OK\"}} default button \"OK\" giving up after 600"
    );
    println!("PROMPT {message}");
    let _ = StdCommand::new("/usr/bin/osascript")
        .args(["-e", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn wall_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

fn locate_adb() -> Option<String> {
    // Probe-only override (e.g. a logging wrapper used to audit which device each call hits).
    if let Some(p) = std::env::var("CONDUIT_ADB").ok().filter(|p| Path::new(p).is_file()) {
        return Some(p);
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let sdk = format!("{home}/Library/Android/sdk/platform-tools/adb");
    ADB_CANDIDATES
        .iter()
        .map(|s| (*s).to_owned())
        .chain(std::iter::once(sdk))
        .find(|p| Path::new(p).is_file())
}

/// USB Android phones only: `device` state, a `usb:` field, a `model:` field (non-Android ADB
/// gadgets such as an Arduino report none), and no TCP / mDNS / bridge serial. Same rule as
/// `conduit_transport::hooks::android_usb_serials`.
fn usb_serials(devices_l: &str) -> Vec<String> {
    devices_l
        .lines()
        .filter_map(|line| {
            let mut it = line.split_whitespace();
            let serial = it.next()?;
            let state = it.next()?;
            let mut rest = it;
            let usb = line.contains(" usb:");
            let android = rest.any(|f| f.starts_with("model:"));
            let tcp = serial.contains(':') || serial.contains("._");
            (state == "device" && usb && android && !tcp && valid_serial(serial)).then(|| serial.to_owned())
        })
        .collect()
}

fn valid_serial(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The one phone this probe may touch. `CONDUIT_PHONE_SERIAL` / `ANDROID_SERIAL` when set
/// (it must be an attached USB Android device with the companion installed); otherwise the
/// single USB Android device whose `pm path com.conduit.companion` succeeds. Never guesses:
/// zero or several matches is an error. Devices without `model:` are never queried at all.
fn resolve_phone_serial(adb: &str) -> Res<String> {
    let devices = run_out(adb, &["devices", "-l"]).ok_or("adb devices -l failed")?;
    let mut candidates = usb_serials(&devices);
    let pinned = std::env::var("CONDUIT_PHONE_SERIAL")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("ANDROID_SERIAL").ok().filter(|s| !s.is_empty()));
    if let Some(want) = &pinned {
        if !valid_serial(want) {
            return Err("CONDUIT_PHONE_SERIAL / ANDROID_SERIAL is not a valid USB serial".into());
        }
        if !candidates.iter().any(|c| c == want) {
            return Err(format!("{want} is not an attached USB Android device in `adb devices -l`"));
        }
        candidates = vec![want.clone()];
    }
    let with_companion: Vec<String> = candidates
        .into_iter()
        .filter(|s| {
            run_out(adb, &["-s", s, "shell", "pm", "path", PACKAGE])
                .is_some_and(|o| o.lines().any(|l| l.trim_start().starts_with("package:")))
        })
        .collect();
    match with_companion.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(format!("no USB Android device has {PACKAGE} installed; plug the phone in (or set CONDUIT_PHONE_SERIAL)")),
        many => Err(format!("several USB phones have {PACKAGE} ({}); set CONDUIT_PHONE_SERIAL", many.join(", "))),
    }
}

fn run_out(program: &str, args: &[&str]) -> Option<String> {
    let out = StdCommand::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn percentile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let rank = (q * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

fn summary(samples_ms: &[f64]) -> String {
    let mut v = samples_ms.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    format!(
        "n={} p50_ms={:.2} p95_ms={:.2} max_ms={:.2}",
        v.len(),
        percentile(&v, 0.50),
        percentile(&v, 0.95),
        v.last().copied().unwrap_or(f64::NAN)
    )
}

// ---------------------------------------------------------------- LAN endpoints (as Conduit.app)

/// Same address rule as the transport: private / link-local IPv4, ULA / link-local IPv6.
fn allowed_lan_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            let s = v6.segments()[0];
            (s & 0xfe00) == 0xfc00 || (s & 0xffc0) == 0xfe80
        }
    }
}

/// The Mac's Wi-Fi default gateway (the phone, when this Mac is on its Mobile Hotspot).
fn wifi_gateway() -> Option<String> {
    let ports = run_out("/usr/sbin/networksetup", &["-listallhardwareports"])?;
    let mut lines = ports.lines();
    let mut device = None;
    while let Some(l) = lines.next() {
        if l.trim() == "Hardware Port: Wi-Fi" {
            device = lines.next().and_then(|d| d.trim().strip_prefix("Device: ").map(str::to_owned));
            break;
        }
    }
    let device = device.filter(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_alphanumeric()))?;
    let router = run_out("/usr/sbin/ipconfig", &["getoption", &device, "router"])?;
    let router = router.trim().to_owned();
    router.parse::<IpAddr>().ok().filter(|ip| allowed_lan_ip(*ip)).map(|_| router)
}

/// Conduit.app's order (LanDiscoveryController.pushCurrentCandidates): Bonjour, the phone's
/// `sys.lan` hosts, the last known host, then the Wi-Fi gateway. Bonjour is not replicated here.
fn build_endpoints(sys_lan: &[String], port: u16, last_known: Option<&str>, gateway: Option<&str>) -> Vec<LanEndpoint> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let candidates = sys_lan
        .iter()
        .map(|h| (h.as_str(), port))
        .chain(last_known.map(|h| (h, COMPANION_PORT)))
        .chain(gateway.map(|h| (h, COMPANION_PORT)));
    for (host, p) in candidates {
        let Ok(ip) = host.parse::<IpAddr>() else { continue };
        if p == 0 || !allowed_lan_ip(ip) || !seen.insert((ip, p)) {
            continue;
        }
        out.push(LanEndpoint { host: ip.to_string(), port: p });
    }
    out
}

fn endpoint_list(eps: &[LanEndpoint]) -> String {
    eps.iter().map(|e| format!("{}:{}", e.host, e.port)).collect::<Vec<_>>().join(",")
}

// ---------------------------------------------------------------- event tap

#[derive(Debug, Clone)]
#[allow(dead_code)] // `State` is printed through `Debug` only.
enum Ev {
    State(ConnState),
    Route(ActiveRoute),
    Usb(bool),
}

struct Tap {
    t0: Instant,
    log: Arc<Mutex<Vec<(Duration, Ev)>>>,
    state_tx: watch::Sender<ConnState>,
    route_tx: watch::Sender<ActiveRoute>,
}

impl Tap {
    fn record(&self, ev: Ev) {
        let at = self.t0.elapsed();
        println!("EVENT t=+{:.3}s wall_ms={} {:?}", at.as_secs_f64(), wall_ms(), ev);
        if let Ok(mut log) = self.log.lock() {
            log.push((at, ev));
        }
    }
}

/// One session snapshot carries state and route together; the log keeps one event per actual
/// change of each, as the separate state and route subscriptions used to produce.
impl SessionListener for Tap {
    fn on_session(&self, snapshot: SessionSnapshot) {
        let state = snapshot.state;
        let route = snapshot.route;
        // The route first: a new session's route is in place when `Active` is logged.
        if self.route_tx.send_if_modified(|r| if *r != route { *r = route.clone(); true } else { false }) {
            self.record(Ev::Route(route));
        }
        if self.state_tx.send_if_modified(|s| if *s != state { *s = state; true } else { false }) {
            self.record(Ev::State(state));
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Want {
    Usb,
    Wifi,
    Any,
}

fn route_matches(r: &ActiveRoute, want: Want) -> bool {
    match (r, want) {
        (ActiveRoute::Disconnected, _) => false,
        (_, Want::Any) => true,
        (ActiveRoute::Usb, Want::Usb) => true,
        (ActiveRoute::Wifi { .. }, Want::Wifi) => true,
        _ => false,
    }
}

async fn wait_active(
    state: &mut watch::Receiver<ConnState>,
    route: &mut watch::Receiver<ActiveRoute>,
    want: Want,
    limit: Duration,
) -> bool {
    tokio::time::timeout(limit, async {
        loop {
            let ok = *state.borrow_and_update() == ConnState::Active
                && route_matches(&route.borrow_and_update(), want);
            if ok {
                return;
            }
            tokio::select! {
                _ = state.changed() => {}
                _ = route.changed() => {}
            }
        }
    })
    .await
    .is_ok()
}

// ---------------------------------------------------------------- failure diagnostics

fn errno_name(code: i32) -> &'static str {
    match code {
        1 => "EPERM",
        13 => "EACCES",
        49 => "EADDRNOTAVAIL",
        50 => "ENETDOWN",
        51 => "ENETUNREACH",
        54 => "ECONNRESET",
        60 => "ETIMEDOUT",
        61 => "ECONNREFUSED",
        64 => "EHOSTDOWN",
        65 => "EHOSTUNREACH",
        _ => "other",
    }
}

/// Watches every transition to Reconnecting: logs why, and (while armed during a failover
/// window) TCP-probes each LAN endpoint once per cycle within the LanAccessGuard budget.
struct Diag {
    t0: Instant,
    endpoints: Mutex<Vec<SocketAddr>>,
    armed: AtomicBool,
    accepted_since_wifi_ok: AtomicU32,
    answered: Mutex<HashSet<SocketAddr>>,
    last_probe: Mutex<Vec<(SocketAddr, String)>>,
}

impl Diag {
    fn set_endpoints(&self, eps: &[LanEndpoint]) {
        let addrs = eps.iter().filter_map(|e| Some(SocketAddr::new(e.host.parse().ok()?, e.port))).collect();
        if let Ok(mut g) = self.endpoints.lock() {
            *g = addrs;
        }
    }

    fn arm(&self, on: bool) {
        if let Ok(mut a) = self.answered.lock() {
            a.clear();
        }
        if let Ok(mut l) = self.last_probe.lock() {
            l.clear();
        }
        self.armed.store(on, Ordering::SeqCst);
    }

    fn probe_summary(&self) -> String {
        let l = self.last_probe.lock().map(|l| l.clone()).unwrap_or_default();
        if l.is_empty() {
            return "none".into();
        }
        l.iter().map(|(a, r)| format!("{a}={r}")).collect::<Vec<_>>().join(",")
    }

    fn probe_one(&self, addr: SocketAddr, why: &str) {
        let t = Instant::now();
        let r = StdTcpStream::connect_timeout(&addr, Duration::from_millis(1500));
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let result = match r {
            Ok(s) => {
                drop(s);
                self.accepted_since_wifi_ok.fetch_add(1, Ordering::SeqCst);
                if let Ok(mut a) = self.answered.lock() {
                    a.insert(addr);
                }
                "connected".to_owned()
            }
            Err(e) => match e.raw_os_error() {
                Some(code) => format!("{}(errno={code})", errno_name(code)),
                None if e.kind() == std::io::ErrorKind::TimedOut => "timeout".to_owned(),
                None => format!("{:?}", e.kind()),
            },
        };
        println!(
            "TCPPROBE t=+{:.3}s ep={addr} why={why} result={result} ms={ms:.0} accepted_budget_used={}/{}",
            self.t0.elapsed().as_secs_f64(),
            self.accepted_since_wifi_ok.load(Ordering::SeqCst),
            MAX_ACCEPTED_PROBES
        );
        if let Ok(mut l) = self.last_probe.lock() {
            l.retain(|(a, _)| *a != addr);
            l.push((addr, result));
        }
    }

    fn probe_endpoints(self: &Arc<Self>, why: &'static str) {
        let eps = self.endpoints.lock().map(|e| e.clone()).unwrap_or_default();
        for addr in eps {
            let answered = self.answered.lock().map(|a| a.contains(&addr)).unwrap_or(true);
            if answered || self.accepted_since_wifi_ok.load(Ordering::SeqCst) >= MAX_ACCEPTED_PROBES {
                continue;
            }
            let me = Arc::clone(self);
            tokio::task::spawn_blocking(move || me.probe_one(addr, why));
        }
    }
}

async fn run_diag(
    client: Arc<ConduitClient>,
    diag: Arc<Diag>,
    mut state: watch::Receiver<ConnState>,
    mut route: watch::Receiver<ActiveRoute>,
) {
    let mut last_problem = String::new();
    loop {
        tokio::select! {
            r = state.changed() => {
                if r.is_err() { return; }
                if *state.borrow_and_update() != ConnState::Reconnecting { continue; }
                let problem = format!("{:?}", client.connection_problem());
                println!(
                    "ERROR t=+{:.3}s state=Reconnecting connection_problem={problem}{}",
                    diag.t0.elapsed().as_secs_f64(),
                    if problem == last_problem { " (repeat)" } else { "" }
                );
                last_problem = problem;
                if diag.armed.load(Ordering::SeqCst) {
                    diag.probe_endpoints("reconnect_failed");
                }
            }
            r = route.changed() => {
                if r.is_err() { return; }
                if matches!(*route.borrow_and_update(), ActiveRoute::Wifi { .. }) {
                    // A successful Wi-Fi login clears the phone's LanAccessGuard record.
                    diag.accepted_since_wifi_ok.store(0, Ordering::SeqCst);
                }
            }
        }
    }
}

// ---------------------------------------------------------------- phone state over adb (USB)

fn token_after<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let i = text.find(key)?;
    text[i + key.len()..].split(|c: char| c.is_whitespace() || c == ',').next()
}

/// `LISTEN` sockets on `port` from `/proc/net/tcp` and `/proc/net/tcp6` text, as `ss` would print
/// them: `127.0.0.1:27777`, `*:27777`, `[::1]:27777`. IPv4-mapped IPv6 addresses print as IPv4.
fn proc_net_listeners(text: &str, port: u16) -> Vec<String> {
    let want = format!("{port:04X}");
    let mut out = Vec::new();
    for line in text.lines() {
        let mut f = line.split_whitespace();
        let (Some(_sl), Some(local), Some(_rem), Some(st)) = (f.next(), f.next(), f.next(), f.next()) else { continue };
        if st != "0A" {
            continue;
        }
        let Some((addr, p)) = local.split_once(':') else { continue };
        if !p.eq_ignore_ascii_case(&want) {
            continue;
        }
        // Each 32-bit word is in host (little-endian) byte order.
        let mut bytes = Vec::with_capacity(16);
        for w in addr.as_bytes().chunks(8) {
            let Ok(word) = u32::from_str_radix(std::str::from_utf8(w).unwrap_or(""), 16) else { break };
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        let ip: Option<IpAddr> = match bytes.len() {
            4 => Some(IpAddr::from([bytes[0], bytes[1], bytes[2], bytes[3]])),
            16 => {
                let mut b = [0u8; 16];
                b.copy_from_slice(&bytes);
                let v6 = std::net::Ipv6Addr::from(b);
                Some(v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)))
            }
            _ => None,
        };
        let entry = match ip {
            Some(ip) if ip.is_unspecified() => format!("*:{port}"),
            Some(IpAddr::V6(v6)) => format!("[{v6}]:{port}"),
            Some(ip) => format!("{ip}:{port}"),
            None => continue,
        };
        if !out.contains(&entry) {
            out.push(entry);
        }
    }
    out
}

/// One-line phone snapshot. Only process/power/listener metadata; no notification content.
fn phone_state(adb: &str, serial: &str) -> String {
    let sh = |args: &[&str]| -> String {
        let mut full = vec!["-s", serial, "shell"];
        full.extend_from_slice(args);
        run_out(adb, &full).unwrap_or_default()
    };
    let pid = sh(&["pidof", PACKAGE]).trim().to_owned();
    let power = sh(&["dumpsys", "power"]);
    let idle = sh(&["dumpsys", "deviceidle"]);
    let ss = sh(&["ss", "-ltn"]);
    let procs = sh(&["dumpsys", "activity", "processes", PACKAGE]);
    let mut listen: Vec<String> = ss
        .lines()
        .filter(|l| l.contains(":27777"))
        .filter_map(|l| l.split_whitespace().nth(3).map(str::to_owned))
        .collect();
    // Android 17 denies `ss` the netlink query for some socket families (it prints "Cannot open
    // netlink socket" and drops IPv6 sockets, including the unpaired `::ffff:127.0.0.1` listener).
    // /proc/net/tcp{,6} is still readable by the shell user, so fill the gaps from there.
    for l in proc_net_listeners(&sh(&["cat", "/proc/net/tcp", "/proc/net/tcp6"]), COMPANION_PORT) {
        if !listen.contains(&l) {
            listen.push(l);
        }
    }
    let events = sh(&["logcat", "-b", "events", "-d", "-t", "600"]);
    let ev: Vec<String> = events
        .lines()
        .filter(|l| l.contains(PACKAGE))
        .filter_map(|l| {
            let tag = l.split_whitespace().find(|w| w.starts_with("am_"))?;
            let tag = tag.trim_end_matches(':');
            matches!(tag, "am_kill" | "am_proc_died" | "am_proc_start" | "am_freeze" | "am_unfreeze" | "am_anr")
                .then(|| format!("{}@{}", tag, l.split_whitespace().nth(1).unwrap_or("?")))
        })
        .collect();
    let recent = ev.iter().rev().take(3).cloned().collect::<Vec<_>>().join(",");
    format!(
        "pid={} wake={} deep={} light={} listen=[{}] frozen={} recent_am=[{}]",
        if pid.is_empty() { "none" } else { &pid },
        token_after(&power, "mWakefulness=").unwrap_or("?"),
        token_after(&idle, "mState=").unwrap_or("?"),
        token_after(&idle, "mLightState=").unwrap_or("?"),
        listen.join(","),
        token_after(&procs, "isFrozen=").unwrap_or("?"),
        recent
    )
}

async fn print_phone_state(adb: &str, serial: &str, label: &str) -> String {
    let (a, s) = (adb.to_owned(), serial.to_owned());
    let line = tokio::task::spawn_blocking(move || phone_state(&a, &s)).await.unwrap_or_default();
    println!("PHONE label={label} {line}");
    line
}

// ---------------------------------------------------------------- adb presence watcher

/// Records USB presence edges for `serial` only, with serial-targeted
/// `adb -s <serial> wait-for-usb-disconnect` / `wait-for-usb-device`. No other device is
/// addressed. Runs until the task is dropped (children are killed on drop).
async fn watch_usb(adb: String, serial: String, tap: Arc<Tap>, present_tx: watch::Sender<bool>) {
    let wait = |what: &'static str| {
        tokio::process::Command::new(&adb)
            .args(["-s", serial.as_str(), what])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .status()
    };
    // We start attached (the serial was just resolved over USB).
    tap.record(Ev::Usb(true));
    loop {
        match wait("wait-for-usb-disconnect").await {
            Ok(s) if s.success() => {
                present_tx.send_replace(false);
                tap.record(Ev::Usb(false));
            }
            _ => {
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue;
            }
        }
        loop {
            match wait("wait-for-usb-device").await {
                Ok(s) if s.success() => break,
                _ => tokio::time::sleep(Duration::from_millis(500)).await,
            }
        }
        present_tx.send_replace(true);
        tap.record(Ev::Usb(true));
    }
}

// ---------------------------------------------------------------- RTT sampling

struct PingStats {
    ok_ms: Vec<f64>,
    errors: usize,
}

/// Pings every `every` until `stop` flips. Each sample is the wall time of one `send_ping`.
async fn ping_loop(client: Arc<ConduitClient>, every: Duration, mut stop: watch::Receiver<bool>) -> PingStats {
    let mut stats = PingStats { ok_ms: Vec::new(), errors: 0 };
    loop {
        if *stop.borrow_and_update() {
            return stats;
        }
        let t = Instant::now();
        match tokio::time::timeout(Duration::from_secs(15), client.send_ping()).await {
            Ok(Ok(_)) => stats.ok_ms.push(t.elapsed().as_secs_f64() * 1000.0),
            _ => stats.errors += 1,
        }
        tokio::select! {
            _ = tokio::time::sleep(every) => {}
            _ = stop.changed() => {}
        }
    }
}

async fn measure_idle(client: &Arc<ConduitClient>, route: &str, secs: u64) {
    let (stop_tx, stop_rx) = watch::channel(false);
    let task = tokio::spawn(ping_loop(Arc::clone(client), Duration::from_secs(1), stop_rx));
    tokio::time::sleep(Duration::from_secs(secs)).await;
    stop_tx.send_replace(true);
    if let Ok(s) = task.await {
        println!("RESULT route={route} phase=idle interval_ms=1000 {} errors={}", summary(&s.ok_ms), s.errors);
    }
}

fn make_scratch(path: &Path, size: u64) -> Res<()> {
    let mut f = std::fs::File::create(path).map_err(|e| format!("create scratch: {e}"))?;
    let mut block = vec![0u8; 1 << 20];
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut left = size;
    while left > 0 {
        for b in block.iter_mut() {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *b = x as u8;
        }
        let n = usize::try_from(left.min(block.len() as u64)).unwrap_or(block.len());
        f.write_all(&block[..n]).map_err(|e| format!("write scratch: {e}"))?;
        left -= n as u64;
    }
    f.sync_all().map_err(|e| format!("sync scratch: {e}"))
}

fn files_equal(a: &Path, b: &Path) -> Res<bool> {
    let mut fa = std::fs::File::open(a).map_err(|e| e.to_string())?;
    let mut fb = std::fs::File::open(b).map_err(|e| e.to_string())?;
    let (mut ba, mut bb) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        let na = read_full(&mut fa, &mut ba)?;
        let nb = read_full(&mut fb, &mut bb)?;
        if na != nb || ba[..na] != bb[..nb] {
            return Ok(false);
        }
        if na == 0 {
            return Ok(true);
        }
    }
}

fn read_full(f: &mut std::fs::File, buf: &mut [u8]) -> Res<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]).map_err(|e| e.to_string())? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

/// How far a transfer has got, sampled from outside the transfer code.
#[derive(Clone)]
enum Progress {
    /// Upload: this process's read offset in the local source file (`lsof -o`). The bytes the
    /// phone has acknowledged trail it by at most one 256 KiB chunk.
    UploadReadOffset(PathBuf),
    /// Download: size of the hidden `.<name>.<tag>.conduit-part` beside this final path, the
    /// staged file conduit-vfs writes into (its tag is unique per download).
    DownloadPartSize(PathBuf),
}

/// Staged download files for `local`: `.<name>.<tag>.conduit-part` in the same folder.
fn part_files(local: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(name)) = (local.parent(), local.file_name()) else { return Vec::new() };
    let prefix = format!(".{}.", name.to_string_lossy());
    std::fs::read_dir(dir)
        .map(|it| {
            it.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name().map(|n| n.to_string_lossy().into_owned()).is_some_and(|n| {
                        n.starts_with(&prefix) && n.ends_with(conduit_vfs::PART_SUFFIX)
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn sample_progress(p: &Progress) -> Option<u64> {
    match p {
        Progress::DownloadPartSize(local) => {
            part_files(local).iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).max()
        }
        Progress::UploadReadOffset(file) => {
            let pid = std::process::id().to_string();
            let path = file.to_string_lossy().into_owned();
            let out = run_out("/usr/sbin/lsof", &["-nP", "-o0", "-o", "-a", "-p", &pid, "-Fo", &path])?;
            out.lines().filter_map(|l| l.strip_prefix("o0t")).filter_map(|n| n.parse::<u64>().ok()).max()
        }
    }
}

/// Runs `op` while pinging every 250 ms and sampling progress every 2 s; prints throughput and
/// RTT under load, or the error with the last progress sample.
async fn measured_transfer<F>(
    client: &Arc<ConduitClient>,
    route: &str,
    phase: &str,
    bytes: u64,
    progress: Progress,
    op: F,
) -> Res<()>
where
    F: std::future::Future<Output = Result<(), String>>,
{
    let (stop_tx, stop_rx) = watch::channel(false);
    let pings = tokio::spawn(ping_loop(Arc::clone(client), Duration::from_millis(250), stop_rx));
    let done = Arc::new(AtomicU64::new(0));
    let sampling = Arc::new(AtomicBool::new(true));
    let sampler = {
        let (done, sampling) = (Arc::clone(&done), Arc::clone(&sampling));
        tokio::task::spawn_blocking(move || {
            while sampling.load(Ordering::SeqCst) {
                if let Some(n) = sample_progress(&progress) {
                    done.fetch_max(n, Ordering::SeqCst);
                }
                for _ in 0..20 {
                    if !sampling.load(Ordering::SeqCst) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        })
    };
    let t = Instant::now();
    let r = op.await;
    let secs = t.elapsed().as_secs_f64();
    sampling.store(false, Ordering::SeqCst);
    stop_tx.send_replace(true);
    let _ = sampler.await;
    let stats = pings.await.map_err(|e| e.to_string())?;
    match r {
        Ok(()) => {
            let mib_s = bytes as f64 / (1024.0 * 1024.0) / secs;
            let mb_s = bytes as f64 / 1_000_000.0 / secs;
            println!(
                "RESULT route={route} phase={phase} bytes={bytes} secs={secs:.2} mib_s={mib_s:.2} mb_s={mb_s:.2} interval_ms=250 {} errors={}",
                summary(&stats.ok_ms),
                stats.errors
            );
            Ok(())
        }
        Err(e) => {
            let got = done.load(Ordering::SeqCst);
            println!(
                "RESULT route={route} phase={phase} error={e:?} problem={:?} secs_until_error={secs:.2} bytes_at_last_sample={got} of={bytes} pct={:.1} interval_ms=250 {} ping_errors={}",
                client.connection_problem(),
                got as f64 * 100.0 / bytes.max(1) as f64,
                summary(&stats.ok_ms),
                stats.errors
            );
            Err(e)
        }
    }
}

async fn bench_route(client: &Arc<ConduitClient>, route: &str, idle_secs: u64, size: u64, scratch: &Path) -> Res<()> {
    measure_idle(client, route, idle_secs).await;
    if size == 0 {
        return Ok(());
    }
    let storage = client.vfs_storage_summary().await.map_err(|e| format!("storage summary: {e}"))?;
    if !storage.all_files_access {
        return Err("phone has no All files access; transfer bench skipped".into());
    }
    if storage.free_bytes < size + (512 << 20) {
        return Err(format!("phone has only {} MiB free; transfer bench skipped", storage.free_bytes >> 20));
    }
    let created_dir = client.vfs_mkdir(REMOTE_DIR.to_owned()).await.is_ok();
    let up_local = scratch.join("probe.bin");
    let down_local = scratch.join("probe-down.bin");
    let up = up_local.to_string_lossy().into_owned();
    let down = down_local.to_string_lossy().into_owned();

    let result = async {
        measured_transfer(client, route, "upload", size, Progress::UploadReadOffset(up_local.clone()), async {
            client.vfs_upload_file(up.clone(), REMOTE_FILE.to_owned(), true).await.map(|_| ()).map_err(|e| format!("upload: {e}"))
        })
        .await?;
        measured_transfer(client, route, "download", size, Progress::DownloadPartSize(down_local.clone()), async {
            client.vfs_download_file(REMOTE_FILE.to_owned(), down.clone()).await.map(|_| ()).map_err(|e| format!("download: {e}"))
        })
        .await?;
        let (a, b) = (up_local.clone(), down_local.clone());
        let same = tokio::task::spawn_blocking(move || files_equal(&a, &b)).await.map_err(|e| e.to_string())??;
        println!("RESULT route={route} phase=verify identical={same}");
        Ok::<(), String>(())
    }
    .await;

    // Only the probe's own file (and its folder, if we created it and it is empty) is removed.
    let _ = client.vfs_delete(REMOTE_FILE.to_owned(), false).await;
    if created_dir {
        let _ = client.vfs_delete(REMOTE_DIR.to_owned(), false).await;
    }
    let _ = std::fs::remove_file(&down_local);
    for part in part_files(&down_local) {
        let _ = std::fs::remove_file(part);
    }
    result
}

// ---------------------------------------------------------------- failover / replug

fn first_event_after<F: Fn(&Ev) -> bool>(log: &[(Duration, Ev)], from: Duration, f: F) -> Option<Duration> {
    log.iter().find(|(t, e)| *t >= from && f(e)).map(|(t, _)| *t)
}

fn log_snapshot(log: &Arc<Mutex<Vec<(Duration, Ev)>>>) -> Vec<(Duration, Ev)> {
    log.lock().map(|l| l.clone()).unwrap_or_default()
}

fn ms_between(a: Option<Duration>, b: Option<Duration>) -> String {
    match (a, b) {
        (Some(a), Some(b)) => format!("{:.0}", (b.as_secs_f64() - a.as_secs_f64()) * 1000.0),
        _ => "na".to_owned(),
    }
}

struct Ctx {
    client: Arc<ConduitClient>,
    tap: Arc<Tap>,
    diag: Arc<Diag>,
    adb: String,
    serial: String,
    last_known: Option<String>,
}

impl Ctx {
    /// Re-reads `sys.lan` (must be Active) and pushes Conduit.app's candidate list.
    async fn refresh_endpoints(&self, label: &str) -> bool {
        let lan = match self.client.get_lan_status().await {
            Ok(l) => l,
            Err(e) => {
                println!("WARN sys.lan failed: {e}");
                return false;
            }
        };
        let reported: Vec<String> = if lan.wireless_enabled && lan.listening && lan.port > 0 { lan.hosts.clone() } else { Vec::new() };
        let gateway = tokio::task::spawn_blocking(wifi_gateway).await.unwrap_or(None);
        let eps = build_endpoints(&reported, lan.port, self.last_known.as_deref(), gateway.as_deref());
        println!(
            "ENDPOINTS label={label} wireless_enabled={} listening={} sys_lan=[{}] last_known={} wifi_gateway={} ordered=[{}] (Bonjour not replicated)",
            lan.wireless_enabled,
            lan.listening,
            reported.join(","),
            self.last_known.as_deref().unwrap_or("none"),
            gateway.as_deref().unwrap_or("none"),
            endpoint_list(&eps)
        );
        self.diag.set_endpoints(&eps);
        if eps.is_empty() {
            return false;
        }
        if let Err(e) = self.client.set_lan_endpoints(eps) {
            println!("WARN set_lan_endpoints: {e}");
            return false;
        }
        lan.wireless_enabled && lan.listening
    }
}

#[allow(clippy::too_many_arguments)]
async fn failover_cycles(
    ctx: &Ctx,
    state: &mut watch::Receiver<ConnState>,
    route: &mut watch::Receiver<ActiveRoute>,
    usb_present: &mut watch::Receiver<bool>,
    screen_plan: &[String],
    replug_cycles: u32,
    wait: Duration,
    observe: Duration,
) {
    let mut by_screen: Vec<(String, f64)> = Vec::new();
    let cycles = screen_plan.len();
    for (idx, screen) in screen_plan.iter().enumerate() {
        let i = idx + 1;
        if !wait_active(state, route, Want::Usb, Duration::from_secs(5)).await {
            // A previous cycle left the tunnel on Wi-Fi: force it back to USB, then Auto again.
            ctx.client.set_transport_mode(TransportMode::UsbOnly);
            let back = wait_active(state, route, Want::Usb, Duration::from_secs(30)).await;
            ctx.client.set_transport_mode(TransportMode::Auto);
            if !back {
                println!("RESULT phase=failover cycle={i} screen={screen} error=could_not_return_to_usb");
                continue;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        let wifi_listed = ctx.refresh_endpoints(&format!("cycle{i}")).await;
        let setup = if screen == "off" {
            "Press the phone's power button so the screen is OFF, and wait about 10 s. Keep the cable plugged in."
        } else {
            "Make sure the phone screen is ON and unlocked. Keep the cable plugged in."
        };
        prompt(&format!("Failover cycle {i}/{cycles} (screen {}): {setup}", screen.to_uppercase()));
        let pre = print_phone_state(&ctx.adb, &ctx.serial, &format!("cycle{i}_before_unplug")).await;

        ctx.diag.arm(true);
        let mark = ctx.tap.t0.elapsed();
        prompt(&format!("Cycle {i}/{cycles}: unplug the USB cable NOW (screen stays {}).", screen.to_uppercase()));
        let got_wifi = wait_active(state, route, Want::Wifi, wait).await;
        if !got_wifi {
            // One last probe so a cycle that never retried still reports the listener's answer.
            ctx.diag.probe_endpoints("failover_timeout");
            tokio::time::sleep(Duration::from_millis(1700)).await;
        }
        let log = log_snapshot(&ctx.tap.log);
        let unplug_adb = first_event_after(&log, mark, |e| matches!(e, Ev::Usb(false)));
        let session_end = first_event_after(&log, mark, |e| matches!(e, Ev::Route(ActiveRoute::Disconnected)));
        let wifi_active = if got_wifi {
            first_event_after(&log, mark, |e| matches!(e, Ev::Route(ActiveRoute::Wifi { .. })))
        } else {
            None
        };
        let start = match (unplug_adb, session_end) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if let (Some(s), Some(w)) = (start, wifi_active) {
            by_screen.push((screen.clone(), (w - s).as_secs_f64() * 1000.0));
        }
        let wifi_route = route.borrow().clone();
        println!(
            "RESULT phase=failover cycle={i} screen={screen} unplug_to_wifi_ms={} adb_gone_to_session_end_ms={} session_end_to_wifi_ms={} reached_wifi={got_wifi} route={wifi_route:?} endpoints_listed={wifi_listed} last_problem={:?} tcp_probes=[{}] phone_before=\"{pre}\"",
            ms_between(start, wifi_active),
            ms_between(unplug_adb, session_end),
            ms_between(session_end, wifi_active),
            ctx.client.connection_problem(),
            ctx.diag.probe_summary(),
        );
        if got_wifi {
            // Steady-state check of the Wi-Fi session that failover produced.
            let t = Instant::now();
            let rtt = ctx.client.send_ping().await.map(|_| t.elapsed().as_secs_f64() * 1000.0);
            println!("RESULT phase=failover_ping cycle={i} screen={screen} rtt_ms={rtt:?}");
        }
        ctx.diag.arm(false);

        let mark = ctx.tap.t0.elapsed();
        prompt(&format!("Cycle {i}/{cycles}: plug the USB cable back in NOW."));
        let _ = tokio::time::timeout(Duration::from_secs(15), usb_present.wait_for(|p| *p)).await;
        let post = print_phone_state(&ctx.adb, &ctx.serial, &format!("cycle{i}_after_replug")).await;
        let pid_of = |s: &str| token_after(s, "pid=").map(str::to_owned);
        let restarted = pid_of(&pre) != pid_of(&post);
        println!("RESULT phase=phone cycle={i} screen={screen} companion_pid_changed={restarted}");
        let obs = if i <= usize::try_from(replug_cycles).unwrap_or(0) && got_wifi { observe } else { Duration::from_secs(3) };
        let promoted = wait_active(state, route, Want::Usb, obs).await;
        let log = log_snapshot(&ctx.tap.log);
        let usb_back = first_event_after(&log, mark, |e| matches!(e, Ev::Usb(true)));
        let usb_route = first_event_after(&log, mark, |e| matches!(e, Ev::Route(ActiveRoute::Usb)));
        println!(
            "RESULT phase=replug cycle={i} screen={screen} observe_s={} was_on_wifi={got_wifi} usb_seen_by_adb={} promoted_to_usb={promoted} replug_to_usb_ms={} route_after={:?}{}",
            obs.as_secs(),
            usb_back.is_some(),
            ms_between(usb_back, usb_route),
            route.borrow().clone(),
            if got_wifi { "" } else { " (not an upgrade: Wi-Fi was never live)" }
        );
    }
    for which in ["on", "off"] {
        let v: Vec<f64> = by_screen.iter().filter(|(s, _)| s == which).map(|(_, ms)| *ms).collect();
        println!("RESULT phase=failover_summary screen={which} {}", summary(&v));
    }
}

// ---------------------------------------------------------------- main

struct Args {
    bench: Vec<String>,
    idle_secs: u64,
    size_mib: u64,
    screen_plan: Vec<String>,
    wait_secs: u64,
    replug_cycles: u32,
    observe_secs: u64,
}

fn parse_args() -> Res<Args> {
    let mut a = Args {
        bench: vec!["usb".into(), "wifi".into()],
        idle_secs: 60,
        size_mib: 1024,
        screen_plan: vec!["on".into(); 5],
        wait_secs: 45,
        replug_cycles: 3,
        observe_secs: 60,
    };
    let mut cycles: Option<usize> = None;
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut val = || it.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--bench" => {
                let v = val()?;
                a.bench = v.split(',').filter(|s| !s.is_empty() && *s != "none").map(str::to_owned).collect();
                if a.bench.iter().any(|r| r != "usb" && r != "wifi") {
                    return Err("--bench takes usb,wifi or none".into());
                }
            }
            "--idle-secs" => a.idle_secs = val()?.parse().map_err(|_| "bad --idle-secs")?,
            "--size-mib" => a.size_mib = val()?.parse().map_err(|_| "bad --size-mib")?,
            "--failover-cycles" => cycles = Some(val()?.parse().map_err(|_| "bad --failover-cycles")?),
            "--screen-plan" => {
                a.screen_plan = val()?.split(',').filter(|s| !s.is_empty()).map(str::to_owned).collect();
                if a.screen_plan.iter().any(|s| s != "on" && s != "off") {
                    return Err("--screen-plan takes a comma list of on/off".into());
                }
            }
            "--failover-wait-secs" => a.wait_secs = val()?.parse().map_err(|_| "bad --failover-wait-secs")?,
            "--replug-cycles" => a.replug_cycles = val()?.parse().map_err(|_| "bad --replug-cycles")?,
            "--replug-observe-secs" => a.observe_secs = val()?.parse().map_err(|_| "bad --replug-observe-secs")?,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if let Some(n) = cycles {
        a.screen_plan.resize(n, "on".into());
    }
    Ok(a)
}

async fn run(args: Args) -> Res<()> {
    let adb = locate_adb().ok_or("adb not found")?;
    let serial = resolve_phone_serial(&adb)?;
    println!("INFO phone_serial={serial} (every device-level adb command uses -s {serial})");

    println!("INFO reading the session key from the login Keychain (macOS may ask to allow `security`)");
    let stored = read_stored_credentials()?;
    let last_known = stored.last_lan_host.clone();
    // Pinning the serial keeps the transport's own hooks (`adb forward`, `am start`, the
    // clipboard agent) on this phone too, whatever else is attached.
    let client = ConduitClient::new(stored.key, COMPANION_PORT, Some(adb.clone()), Some(serial.clone()))
        .map_err(|e| format!("client: {e}"))?;

    let (state_tx, mut state) = watch::channel(ConnState::Disconnected);
    let (route_tx, mut route) = watch::channel(ActiveRoute::Disconnected);
    let (present_tx, mut usb_present) = watch::channel(true);
    let tap = Arc::new(Tap { t0: Instant::now(), log: Arc::new(Mutex::new(Vec::new())), state_tx, route_tx });
    let diag = Arc::new(Diag {
        t0: tap.t0,
        endpoints: Mutex::new(Vec::new()),
        armed: AtomicBool::new(false),
        accepted_since_wifi_ok: AtomicU32::new(0),
        answered: Mutex::new(HashSet::new()),
        last_probe: Mutex::new(Vec::new()),
    });
    let _session_sub = client.subscribe_session(Arc::clone(&tap) as Arc<dyn SessionListener>);
    let usb_watch = tokio::spawn(watch_usb(adb.clone(), serial.clone(), Arc::clone(&tap), present_tx));
    let diag_task = tokio::spawn(run_diag(Arc::clone(&client), Arc::clone(&diag), state.clone(), route.clone()));

    print_phone_state(&adb, &serial, "start").await;
    client.set_transport_mode(TransportMode::Auto);
    let t_connect = Instant::now();
    client.connect();
    // Fail fast on a key mismatch instead of retrying for 30 s: it never heals by itself.
    let connected = tokio::time::timeout(Duration::from_secs(30), async {
        let mut rejected = 0;
        loop {
            if wait_active(&mut state, &mut route, Want::Any, Duration::from_millis(500)).await {
                return Ok(());
            }
            if matches!(client.connection_problem(), Some(conduit_ffi::ConnectionProblem::AuthRejected)) {
                rejected += 1;
                if rejected >= 3 {
                    return Err(());
                }
            }
        }
    })
    .await;
    match connected {
        Ok(Ok(())) => {}
        Ok(Err(())) => {
            return Err(
                "the phone rejected this Mac's session key (AuthRejected): the Keychain key and the phone's key differ. Re-pair in Conduit.app, then rerun."
                    .into(),
            )
        }
        Err(_) => {
            return Err(format!("tunnel did not become Active in 30 s (problem: {:?})", client.connection_problem()));
        }
    }
    println!("RESULT phase=cold_connect route={:?} ms={:.0}", route.borrow().clone(), t_connect.elapsed().as_secs_f64() * 1000.0);

    let ctx = Ctx { client: Arc::clone(&client), tap: Arc::clone(&tap), diag: Arc::clone(&diag), adb: adb.clone(), serial: serial.clone(), last_known };
    let wifi_ok = ctx.refresh_endpoints("start").await;

    let scratch = std::env::temp_dir().join(format!("conduit-perf-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).map_err(|e| e.to_string())?;
    let size = args.size_mib << 20;
    if size > 0 && !args.bench.is_empty() {
        let p = scratch.join("probe.bin");
        tokio::task::spawn_blocking(move || make_scratch(&p, size)).await.map_err(|e| e.to_string())??;
    }

    for r in &args.bench {
        let (mode, want) = if r == "usb" { (TransportMode::UsbOnly, Want::Usb) } else { (TransportMode::WifiOnly, Want::Wifi) };
        if want == Want::Wifi && !wifi_ok {
            println!("RESULT route=wifi phase=skipped reason=wireless_off_on_phone");
            continue;
        }
        client.set_transport_mode(mode);
        if !wait_active(&mut state, &mut route, want, Duration::from_secs(30)).await {
            println!("RESULT route={r} phase=skipped reason=route_not_active problem={:?}", client.connection_problem());
            continue;
        }
        println!("INFO bench route={r} active={:?}", route.borrow().clone());
        print_phone_state(&adb, &serial, &format!("bench_{r}_start")).await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        if let Err(e) = bench_route(&client, r, args.idle_secs, size, &scratch).await {
            println!("RESULT route={r} phase=bench_error error={e:?}");
        }
        print_phone_state(&adb, &serial, &format!("bench_{r}_end")).await;
    }
    let _ = std::fs::remove_dir_all(&scratch);

    client.set_transport_mode(TransportMode::Auto);
    if !args.screen_plan.is_empty() {
        if wifi_ok {
            failover_cycles(
                &ctx,
                &mut state,
                &mut route,
                &mut usb_present,
                &args.screen_plan,
                args.replug_cycles,
                Duration::from_secs(args.wait_secs),
                Duration::from_secs(args.observe_secs),
            )
            .await;
        } else {
            println!("RESULT phase=failover skipped reason=wireless_off_on_phone");
        }
    }

    usb_watch.abort();
    diag_task.abort();
    client.disconnect();
    tokio::time::sleep(Duration::from_millis(300)).await;
    Ok(())
}

fn selftest() -> i32 {
    let Some(adb) = locate_adb() else {
        println!("SELFTEST adb=missing");
        return 1;
    };
    let serial = match resolve_phone_serial(&adb) {
        Ok(s) => Some(s),
        Err(e) => {
            println!("SELFTEST phone_serial_error={e}");
            None
        }
    };
    println!("SELFTEST adb={adb} phone_serial={}", serial.as_deref().unwrap_or("none"));
    println!("SELFTEST wifi_gateway={}", wifi_gateway().as_deref().unwrap_or("none"));
    if let Some(s) = &serial {
        println!("SELFTEST phone {}", phone_state(&adb, s));
    }
    // errno formatting against a closed loopback port (never the phone: that would count
    // against LanAccessGuard).
    let closed = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(1);
    let diag = Diag {
        t0: Instant::now(),
        endpoints: Mutex::new(Vec::new()),
        armed: AtomicBool::new(false),
        accepted_since_wifi_ok: AtomicU32::new(0),
        answered: Mutex::new(HashSet::new()),
        last_probe: Mutex::new(Vec::new()),
    };
    diag.probe_one(SocketAddr::from(([127, 0, 0, 1], closed)), "selftest_closed_port");
    let scratch = std::env::temp_dir().join(format!("conduit-perf-selftest-{}", std::process::id()));
    let mut ok = true;
    if make_scratch(&scratch, 3 << 20).is_ok() {
        let mut f = std::fs::File::open(&scratch).ok();
        let mut buf = vec![0u8; 1 << 20];
        if let Some(f) = f.as_mut() {
            let _ = f.read_exact(&mut buf);
        }
        let off = sample_progress(&Progress::UploadReadOffset(scratch.clone()));
        println!("SELFTEST upload_read_offset={off:?} (expect Some(1048576))");
        ok &= off == Some(1 << 20);
        drop(f);
        let _ = std::fs::remove_file(&scratch);
    }
    i32::from(!ok)
}

/// `--pairing-check`: compares the Mac's paired identity with what the phone advertises, without
/// connecting (so it cannot trip LanAccessGuard). The phone advertises `Conduit-<tag>`, a tag
/// that rotates every 15 minutes from the pairing key (older phones: `Conduit-<peer id prefix>`);
/// this derives the expected tags for the current slot and its neighbours and accepts either.
/// Prints the 8-hex peer-id prefix, the key length and counts, never key bytes or tags.
fn pairing_check() -> i32 {
    let stored = match read_stored_credentials() {
        Ok(s) => s,
        Err(e) => {
            println!("PAIRING mac=unreadable error={e:?}");
            return 1;
        }
    };
    let prefix: String = stored.peer_id.chars().take(8).collect();
    let key_len = stored.key.len();
    // Degeneracy check only (a zeroed or constant key means a broken save); never the bytes.
    let distinct = stored.key.iter().collect::<HashSet<_>>().len();
    let all_zero = stored.key.iter().all(|b| *b == 0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let tags: Vec<String> = match conduit_protocol::ble::BleKeys::derive(&stored.key) {
        Ok(keys) => {
            let slot = conduit_protocol::ble::ble_slot(now);
            [slot.saturating_sub(1), slot, slot + 1].iter().map(|s| keys.mdns_tag(*s)).collect()
        }
        Err(_) => Vec::new(),
    };
    let mut key = stored.key;
    wipe(&mut key);
    // Local mDNS browse only (dns-sd -B).
    let advertised = (|| {
        let mut child = StdCommand::new("/usr/bin/dns-sd")
            .args(["-B", "_conduit._tcp", "local."])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        std::thread::sleep(Duration::from_secs(3));
        let _ = child.kill();
        let mut out = String::new();
        child.stdout.take()?.read_to_string(&mut out).ok()?;
        let _ = child.wait();
        let names: Vec<String> = out
            .lines()
            .filter(|l| l.contains(" Add "))
            .filter_map(|l| l.split_whitespace().last().map(str::to_owned))
            .filter_map(|n| n.strip_prefix("Conduit-").map(str::to_owned))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        Some(names)
    })()
    .unwrap_or_default();
    let verdict = if advertised.is_empty() {
        "unknown (no Bonjour advert: phone Wireless off, or not on this network)"
    } else if advertised
        .iter()
        .any(|a| a.eq_ignore_ascii_case(&prefix) || tags.iter().any(|t| t.eq_ignore_ascii_case(a)))
    {
        "match"
    } else {
        "MISMATCH (the phone is paired with a different key: re-pair)"
    };
    println!(
        "PAIRING mac_peer_id_prefix={prefix} key_len={key_len} key_all_zero={all_zero} key_distinct_bytes={distinct} last_lan_host={} phone_adverts={} verdict={verdict}",
        stored.last_lan_host.as_deref().unwrap_or("none"),
        advertised.len()
    );
    i32::from(verdict.starts_with("MISMATCH"))
}

/// `--auth-check`: one raw v3 handshake with the Keychain key over the phone's own `adb -s
/// <serial> forward` (loopback, so the phone's LanAccessGuard never counts it). Reports where
/// it stops and the exact AuthErr code: 2 = BadProof (the phone's key differs), 3 = Malformed,
/// 4 = Paused; a close with no reply means the phone has no stored credentials. Prints no key
/// material. A success makes the phone swap to this socket, which is then dropped at once.
fn auth_check() -> i32 {
    use conduit_protocol::{new_nonce, ClientHandshake, Frame, Header, HEADER_LEN};
    fn read_plain(s: &mut StdTcpStream) -> Result<Frame, String> {
        let mut head = [0u8; HEADER_LEN];
        s.read_exact(&mut head).map_err(|e| format!("read header: {:?}", e.kind()))?;
        let h = Header::parse(&head).map_err(|e| format!("header: {e:?}"))?;
        let len = h.payload_len as usize;
        if len > 256 {
            return Err(format!("handshake frame too large ({len})"));
        }
        let mut buf = head.to_vec();
        buf.resize(HEADER_LEN + len, 0);
        s.read_exact(&mut buf[HEADER_LEN..]).map_err(|e| format!("read payload: {:?}", e.kind()))?;
        match Frame::decode(&buf) {
            Ok(Some((f, _))) => Ok(f),
            other => Err(format!("decode: {other:?}")),
        }
    }
    let Some(adb) = locate_adb() else {
        println!("AUTHCHECK error=adb_missing");
        return 1;
    };
    let serial = match resolve_phone_serial(&adb) {
        Ok(s) => s,
        Err(e) => {
            println!("AUTHCHECK error={e:?}");
            return 1;
        }
    };
    let port = COMPANION_PORT.to_string();
    if run_out(&adb, &["-s", &serial, "forward", &format!("tcp:{port}"), &format!("tcp:{port}")]).is_none() {
        println!("AUTHCHECK serial={serial} error=adb_forward_failed");
        return 1;
    }
    let stored = match read_stored_credentials() {
        Ok(s) => s,
        Err(e) => {
            println!("AUTHCHECK serial={serial} error={e:?}");
            return 1;
        }
    };
    let mut key = stored.key;
    let outcome = (|| -> Result<String, String> {
        let addr = SocketAddr::from(([127, 0, 0, 1], COMPANION_PORT));
        let mut s = StdTcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| format!("connect: {e}"))?;
        s.set_read_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
        let _ = s.set_nodelay(true);
        let nonce = new_nonce().map_err(|e| format!("{e:?}"))?;
        let (mut hs, hello) = ClientHandshake::start(&key, nonce).map_err(|e| format!("start: {e:?}"))?;
        s.write_all(&hello.encode().map_err(|e| format!("{e:?}"))?).map_err(|e| e.to_string())?;
        let challenge = match read_plain(&mut s) {
            Ok(f) => f,
            Err(e) => return Ok(format!("stage=hello outcome=closed_without_reply ({e}): the phone has no stored credentials or dropped the socket")),
        };
        let proof = match hs.on_challenge(&challenge) {
            Ok(p) => p,
            Err(e) => return Ok(format!("stage=hello outcome=rejected error={e:?}")),
        };
        s.write_all(&proof.encode().map_err(|e| format!("{e:?}"))?).map_err(|e| e.to_string())?;
        let ok = match read_plain(&mut s) {
            Ok(f) => f,
            Err(e) => return Ok(format!("stage=proof outcome=closed_without_reply ({e})")),
        };
        Ok(match hs.on_ok(&ok) {
            Ok(_) => "stage=proof outcome=accepted (Mac and phone keys match)".to_owned(),
            Err(conduit_protocol::ProtocolError::PeerRejected(2)) => {
                "stage=proof outcome=rejected error=PeerRejected(2)=BadProof: the phone's stored session key differs from this Mac's Keychain key".to_owned()
            }
            Err(e) => format!("stage=proof outcome=rejected error={e:?}"),
        })
    })();
    wipe(&mut key);
    match outcome {
        Ok(line) => {
            println!("AUTHCHECK serial={serial} mac_peer_id_prefix={} {line}", stored.peer_id.chars().take(8).collect::<String>());
            i32::from(!line.contains("outcome=accepted"))
        }
        Err(e) => {
            println!("AUTHCHECK serial={serial} error={e:?}");
            1
        }
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--auth-check") {
        std::process::exit(auth_check());
    }
    if std::env::args().nth(1).as_deref() == Some("--pairing-check") {
        std::process::exit(pairing_check());
    }
    if std::env::args().nth(1).as_deref() == Some("--selftest") {
        std::process::exit(selftest());
    }
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("rtt_probe: {e}");
            std::process::exit(2);
        }
    };
    let rt = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("rtt_probe: runtime: {e}");
            std::process::exit(1);
        }
    };
    let code = match rt.block_on(run(args)) {
        Ok(()) => 0,
        Err(e) => {
            println!("RESULT phase=fatal error={e:?}");
            1
        }
    };
    rt.shutdown_timeout(Duration::from_secs(2));
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// F-22: the probe tells the user to grant a one-time read, never a lasting one.
    #[test]
    fn keychain_warning_asks_for_a_one_time_allow() {
        assert!(KEYCHAIN_PROMPT_WARNING.contains("\"Allow\""));
        assert!(KEYCHAIN_PROMPT_WARNING.contains("NOT \"Always Allow\""));
    }

    #[test]
    fn proc_net_listeners_decodes_v4_v6_and_mapped() {
        let text = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:6C81 00000000:0000 0A 00000000:00000000 00:00000000 00000000 10042 0 1 1 0000000000000000 100 0 0 10 0
   1: 00000000:6C81 00000000:0000 0A 00000000:00000000 00:00000000 00000000 10042 0 2 1 0000000000000000 100 0 0 10 0
   2: 0100007F:6C81 0100007F:D0C8 01 00000000:00000000 00:00000000 00000000 10042 0 3 1 0000000000000000 20 4 30 10 -1
   3: FC08B70A:0035 00000000:0000 0A 00000000:00000000 00:00000000 00000000 1051 0 4 1 0000000000000000 100 0 0 10 0
  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0000000000000000FFFF00000100007F:6C81 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000 10042 0 5 1 0000000000000000 100 0 0 10 0
   1: 00000000000000000000000001000000:6C81 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000 10042 0 6 1 0000000000000000 100 0 0 10 0
   2: 00000000000000000000000000000000:6C81 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000 10042 0 7 1 0000000000000000 100 0 0 10 0
";
        // The ESTABLISHED row (st 01) and the port-53 listener are skipped; mapped v6 dedups with v4.
        assert_eq!(proc_net_listeners(text, 27777), vec!["127.0.0.1:27777", "*:27777", "[::1]:27777"]);
        assert!(proc_net_listeners("garbage\n0: zz:6C81 x 0A", 27777).is_empty());
    }

    fn payload(version: u8, host: &str) -> Vec<u8> {
        let mut p = PAYLOAD_MAGIC.to_le_bytes().to_vec();
        p.push(version);
        let mut fields: Vec<&[u8]> = vec![&[7u8; 16], b"peer", b"V2437"];
        if version == 2 {
            fields.push(host.as_bytes());
        }
        for f in fields {
            p.extend_from_slice(&u16::try_from(f.len()).unwrap_or(0).to_le_bytes());
            p.extend_from_slice(f);
        }
        p
    }

    #[test]
    fn decodes_v2_payload_from_hex() {
        let p = payload(2, "10.20.30.175");
        let hex: String = p.iter().map(|b| format!("{b:02x}")).collect();
        let s = parse_payload(&decode_security_output(hex.as_bytes())).expect("parse");
        assert_eq!(s.key, vec![7u8; 16]);
        assert_eq!(s.peer_id, "peer");
        assert_eq!(s.last_lan_host.as_deref(), Some("10.20.30.175"));
        assert!(parse_payload(&[0u8; 8]).is_err());
        assert_eq!(parse_payload(&payload(2, "")).expect("empty host").last_lan_host, None);
        let v1 = parse_payload(&payload(1, "ignored")).expect("v1");
        assert_eq!((v1.peer_id.as_str(), v1.last_lan_host), ("peer", None));
        let mut trailing = payload(2, "h");
        trailing.push(0);
        assert!(parse_payload(&trailing).is_err());
    }

    #[test]
    fn filters_usb_serials() {
        let out = "List of devices attached\n\
            TESTSERIAL00001        device usb:17825792X product:V2437i model:V2437 device:V2437 transport_id:1295\n\
            9876543210             device usb:1048576X transport_id:1293\n\
            192.168.1.5:5555       device product:x model:Pixel transport_id:9\n\
            127.0.0.1:51234        device product:V2437i model:V2437 transport_id:10\n\
            adb-ABC._adb-tls-connect._tcp device product:x model:Pixel transport_id:11\n\
            R5CT1234               unauthorized usb:1-1 transport_id:12\n\
            bad;serial             device usb:1-2 model:x transport_id:13\n";
        // The Arduino-style gadget (no model:) is never a candidate, so it is never queried.
        assert_eq!(usb_serials(out), vec!["TESTSERIAL00001".to_owned()]);
    }

    #[test]
    fn builds_endpoints_like_the_app() {
        let eps = build_endpoints(
            &["10.20.30.175".into(), "8.8.8.8".into()],
            27777,
            Some("192.168.1.20"),
            Some("10.20.30.175"),
        );
        assert_eq!(endpoint_list(&eps), "10.20.30.175:27777,192.168.1.20:27777");
    }

    #[test]
    fn parses_tokens_and_percentiles() {
        assert_eq!(token_after("  mWakefulness=Asleep\n", "mWakefulness="), Some("Asleep"));
        assert_eq!(token_after("isFrozen=false isX", "isFrozen="), Some("false"));
        let v: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(percentile(&v, 0.5), 50.0);
        assert_eq!(errno_name(61), "ECONNREFUSED");
    }
}
