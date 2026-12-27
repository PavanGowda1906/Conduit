//! USB presence of the paired phone, from one long-lived `adb track-devices -l` (no polling).
//!
//! The watcher reports [`UsbPresence`] on a `watch` channel that the connection manager and the
//! adb hooks read:
//! - `Present(serial)` only after the phone has been continuously attached in state `device` for
//!   [`PRESENT_HOLD`] (a wobbly cable or an `unauthorized` prompt never triggers a switch);
//! - `Absent` immediately when it goes away, so an unplugged session fails over to Wi-Fi at once;
//! - `Several` when more than one phone with the companion is attached: none of them is chosen;
//! - `Unknown` when adb is missing or not running, in which case the manager behaves as before
//!   (it simply tries USB).
//!
//! Phone selection follows the paired-phone-only rule: candidates are USB Android devices from
//! `adb devices -l` (state `device`, `model:` present, no TCP / mDNS / bridge serials), and a
//! candidate counts only once `adb -s <serial> shell pm path <package>` proves the companion is
//! installed, even when it is the only one. Zero or several verified phones mean "no phone".
//! Other adb devices (boards that speak adb, emulators) are never addressed beyond that check.

use crate::hooks::{adb_command, android_usb_serials, valid_package, valid_usb_serial};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::watch;
use tokio::task::{JoinHandle, JoinSet};

/// How long a newly seen phone must stay attached before it counts as present.
pub const PRESENT_HOLD: Duration = Duration::from_millis(1500);
/// Retry for a candidate whose `pm path` check failed (adbd still settling after attach).
const VERIFY_RETRY: Duration = Duration::from_secs(2);
const VERIFY_ATTEMPTS: u32 = 5;
const RESTART_MIN: Duration = Duration::from_secs(1);
const RESTART_MAX: Duration = Duration::from_secs(10);
/// `track-devices` payloads are a few hundred bytes; anything this large is not adb.
const MAX_BLOCK: usize = 32 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsbPresence {
    /// No watcher, adb missing, or the adb server is restarting.
    Unknown,
    Absent,
    /// The paired phone's adb serial.
    Present(String),
    /// This many phones with the companion are attached: adb selects none of them.
    Several(usize),
}

impl UsbPresence {
    pub fn serial(&self) -> Option<&str> {
        match self {
            Self::Present(s) => Some(s),
            _ => None,
        }
    }

    pub fn is_present(&self) -> bool {
        matches!(self, Self::Present(_))
    }
}

/// What the cable shows a computer that has no phone yet, for the guide that leads a new user. Only
/// for showing: which phone is *the* phone stays with [`UsbPresence`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewPhone {
    /// adb is missing or restarting.
    Unknown,
    /// No Android device that speaks adb: nothing plugged in, a cable that only charges, or USB
    /// debugging is off.
    Nothing,
    /// The phone asks its user whether to allow USB debugging.
    AsksForPermission,
    /// adb sees something on USB that this computer keeps from it: Linux without the udev rules.
    NoAccess,
    /// An authorized phone that has not said yet whether it has the companion.
    Checking,
    /// The only Android phone on USB, and it said that the companion is not installed.
    NeedsApp { serial: String, model: String },
    /// More than one: nothing is done to any of them.
    Several,
    /// A phone with the companion is there.
    Ready,
}

/// A presence channel: the watcher owns the sender, the manager and hooks hold receivers.
pub fn presence_channel() -> (watch::Sender<UsbPresence>, watch::Receiver<UsbPresence>) {
    watch::channel(UsbPresence::Unknown)
}

/// Splits `adb track-devices` output into complete device-list payloads. Each payload is a
/// 4-hex-digit length followed by that many bytes; a partial trailing block stays in `buf`.
/// Returns `Err` on a malformed length (the stream is not adb's; the caller restarts it).
pub fn take_track_blocks(buf: &mut Vec<u8>) -> Result<Vec<String>, ()> {
    let mut out = Vec::new();
    let mut at = 0;
    while buf.len() >= at + 4 {
        let head = std::str::from_utf8(&buf[at..at + 4]).map_err(|_| ())?;
        let len = usize::from_str_radix(head, 16).map_err(|_| ())?;
        if len > MAX_BLOCK {
            return Err(());
        }
        if buf.len() < at + 4 + len {
            break;
        }
        out.push(String::from_utf8_lossy(&buf[at + 4..at + 4 + len]).into_owned());
        at += 4 + len;
    }
    buf.drain(..at);
    Ok(out)
}

/// Which candidate is the phone, given the candidates' `pm path` results so far.
/// Exactly one verified candidate is the phone; zero or several mean none.
pub fn pick_phone(candidates: &[String], verified: &HashMap<String, bool>) -> Option<String> {
    let mut found = candidates.iter().filter(|s| verified.get(*s).copied().unwrap_or(false));
    let first = found.next()?;
    if found.next().is_some() {
        return None;
    }
    Some(first.clone())
}

fn presence_of(candidates: &[String], verified: &HashMap<String, bool>) -> UsbPresence {
    match candidates.iter().filter(|s| verified.get(*s).copied().unwrap_or(false)).count() {
        0 => UsbPresence::Absent,
        1 => pick_phone(candidates, verified).map_or(UsbPresence::Absent, UsbPresence::Present),
        n => UsbPresence::Several(n),
    }
}

/// `missing`: the candidates that said they do not have the companion; one that has not answered is
/// in neither set.
fn new_phone(devices_l: &str, candidates: &[String], verified: &HashMap<String, bool>, missing: &HashSet<String>) -> NewPhone {
    match candidates.iter().filter(|s| verified.get(*s).copied().unwrap_or(false)).count() {
        0 => {}
        1 => return NewPhone::Ready,
        _ => return NewPhone::Several,
    }
    match candidates {
        [] if asks_for_permission(devices_l) => NewPhone::AsksForPermission,
        [] if keeps_adb_out(devices_l) => NewPhone::NoAccess,
        [] => NewPhone::Nothing,
        [one] if missing.contains(one) => {
            NewPhone::NeedsApp { serial: one.clone(), model: model_of(devices_l, one).unwrap_or_default() }
        }
        [_] => NewPhone::Checking,
        _ => NewPhone::Several,
    }
}

/// A device on USB that waits for its user. It has no `model:` yet, so it may be something else than a
/// phone; it is never addressed.
fn asks_for_permission(devices_l: &str) -> bool {
    devices_l.lines().any(|line| {
        let mut fields = line.split_whitespace();
        fields.next().is_some_and(valid_usb_serial)
            && fields.next() == Some("unauthorized")
            && fields.any(|f| f.starts_with("usb:"))
    })
}

/// `no permissions (missing udev rules? …); see […] usb:1-2 …`. adb may not even know its serial.
fn keeps_adb_out(devices_l: &str) -> bool {
    devices_l.lines().any(|line| {
        let mut fields = line.split_whitespace().skip(1);
        fields.next() == Some("no") && fields.next() == Some("permissions") && fields.any(|f| f.starts_with("usb:"))
    })
}

/// The name the phone gives itself, as words (`SM_A057F` is "SM A057F").
fn model_of(devices_l: &str, serial: &str) -> Option<String> {
    let line = devices_l.lines().find(|l| l.split_whitespace().next() == Some(serial))?;
    let model = line.split_whitespace().find_map(|f| f.strip_prefix("model:"))?;
    Some(model.replace('_', " "))
}

/// Turns raw observations into the debounced presence: `Absent` / `Unknown` pass through at
/// once, `Present(s)` only after it has been observed continuously for `hold`.
pub async fn debounce_presence(
    mut raw: watch::Receiver<UsbPresence>,
    out: watch::Sender<UsbPresence>,
    hold: Duration,
) {
    loop {
        let now = raw.borrow_and_update().clone();
        match now {
            UsbPresence::Present(_) => {
                if *out.borrow() != now {
                    // Wait out the hold unless the raw value changes first.
                    tokio::select! {
                        _ = tokio::time::sleep(hold) => { out.send_replace(now); }
                        changed = raw.changed() => {
                            if changed.is_err() { return; }
                            continue;
                        }
                    }
                }
            }
            other => {
                out.send_if_modified(|cur| {
                    if *cur == other {
                        false
                    } else {
                        *cur = other.clone();
                        true
                    }
                });
            }
        }
        if raw.changed().await.is_err() {
            return;
        }
    }
}

/// The running watcher. [`UsbWatch::stop`] is synchronous so it also works while the app quits
/// (async cleanup does not run then, and the `adb` child would outlive the app).
pub struct UsbWatch {
    task: JoinHandle<()>,
    child: Arc<Mutex<Option<tokio::process::Child>>>,
}

impl UsbWatch {
    pub fn stop(&self) {
        self.task.abort();
        if let Some(mut child) = crate::lock(&self.child).take() {
            let _ = child.start_kill();
        }
    }
}

impl Drop for UsbWatch {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Runs `adb track-devices -l` until stopped and reports the debounced presence of the phone
/// that has `package` installed on `out`.
pub fn spawn_adb_usb_watch(adb_path: String, package: String, out: watch::Sender<UsbPresence>) -> UsbWatch {
    spawn_adb_new_phone_watch(adb_path, package, out, watch::channel(NewPhone::Unknown).0)
}

/// The same, and what a phone that can't be used yet still needs on `news`.
pub fn spawn_adb_new_phone_watch(
    adb_path: String,
    package: String,
    out: watch::Sender<UsbPresence>,
    news: watch::Sender<NewPhone>,
) -> UsbWatch {
    let child: Arc<Mutex<Option<tokio::process::Child>>> = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&child);
    let task = tokio::spawn(async move {
        if !valid_package(&package) {
            out.send_replace(UsbPresence::Unknown);
            return;
        }
        let (raw_tx, raw_rx) = watch::channel(UsbPresence::Unknown);
        let debounce = tokio::spawn(debounce_presence(raw_rx, out, PRESENT_HOLD));
        let mut restart = RESTART_MIN;
        let mut verified: HashMap<String, bool> = HashMap::new();
        loop {
            let ran_for = std::time::Instant::now();
            track_once(&adb_path, &package, &raw_tx, &news, &mut verified, &slot).await;
            // adb missing, killed or restarting: say so, then try again with a capped backoff.
            raw_tx.send_replace(UsbPresence::Unknown);
            news.send_replace(NewPhone::Unknown);
            if ran_for.elapsed() > Duration::from_secs(30) {
                restart = RESTART_MIN;
            }
            tokio::time::sleep(restart).await;
            restart = (restart * 2).min(RESTART_MAX);
            if raw_tx.is_closed() {
                break;
            }
        }
        debounce.abort();
    });
    UsbWatch { task, child }
}

async fn track_once(
    adb_path: &str,
    package: &str,
    raw: &watch::Sender<UsbPresence>,
    news: &watch::Sender<NewPhone>,
    verified: &mut HashMap<String, bool>,
    slot: &Arc<Mutex<Option<tokio::process::Child>>>,
) {
    let mut cmd = adb_command(adb_path);
    cmd.args(["track-devices", "-l"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let Ok(mut child) = cmd.spawn() else { return };
    let Some(mut stdout) = child.stdout.take() else { return };
    // Parked where `UsbWatch::stop` can kill it; dropped (killed) when this run ends.
    let _guard = ChildSlot::park(slot, child);
    let adb = adb_path.to_owned();
    let pkg = package.to_owned();
    let verify = move |serial: String| {
        let (adb, pkg) = (adb.clone(), pkg.clone());
        async move { has_package(&adb, &serial, &pkg).await }
    };
    track_stream(&mut stdout, verify, raw, news, verified).await;
}

/// An unverified candidate with attempts left and no check running.
fn needs_check(
    s: &String,
    verified: &HashMap<String, bool>,
    attempts: &HashMap<String, u32>,
    in_flight: &HashMap<tokio::task::Id, String>,
) -> bool {
    !verified.get(s).copied().unwrap_or(false)
        && !in_flight.values().any(|f| f == s)
        && attempts.get(s).copied().unwrap_or(0) < VERIFY_ATTEMPTS
}

/// Follows one `track-devices -l` stream until it ends. Candidates are verified with `verify`
/// (`pm path`) on separate tasks, so a slow check (a second Android device whose adbd is still
/// settling: up to 5 s) never delays the next device list, and an unplug is reported at once
/// (F-49). A check whose device left meanwhile is ignored; at most one check per serial runs.
/// `verify` gives `None` when the phone did not answer.
async fn track_stream<R, V, Fut>(
    stdout: &mut R,
    verify: V,
    raw: &watch::Sender<UsbPresence>,
    news: &watch::Sender<NewPhone>,
    verified: &mut HashMap<String, bool>,
) where
    R: AsyncRead + Unpin,
    V: Fn(String) -> Fut,
    Fut: Future<Output = Option<bool>> + Send + 'static,
{
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 4096];
    let mut candidates: Vec<String> = Vec::new();
    let mut devices = String::new();
    let mut missing: HashSet<String> = HashSet::new();
    let mut attempts: HashMap<String, u32> = HashMap::new();
    // Running checks, by task id (a failed task still names its serial).
    let mut checks: JoinSet<(String, Option<bool>)> = JoinSet::new();
    let mut in_flight: HashMap<tokio::task::Id, String> = HashMap::new();
    loop {
        // Re-check unverified candidates now and then: `pm path` can fail for a moment right
        // after attach, and the device list will not change again to prompt a retry.
        let pending_retry = candidates.iter().any(|s| needs_check(s, verified, &attempts, &in_flight));
        let start_checks = tokio::select! {
            r = stdout.read(&mut chunk) => match r {
                Ok(0) | Err(_) => return,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    let Ok(blocks) = take_track_blocks(&mut buf) else { return };
                    let Some(latest) = blocks.into_iter().next_back() else { continue };
                    devices = latest;
                    candidates = android_usb_serials(&devices);
                    // Forget devices that left so a re-attached one is verified afresh.
                    verified.retain(|s, _| candidates.contains(s));
                    missing.retain(|s| candidates.contains(s));
                    attempts.retain(|s, _| candidates.contains(s));
                    true
                }
            },
            Some(done) = checks.join_next_with_id(), if !checks.is_empty() => {
                let (id, result) = match done {
                    Ok((id, (serial, answer))) => (id, Some((serial, answer))),
                    Err(e) => (e.id(), None),
                };
                in_flight.remove(&id);
                if let Some((serial, answer)) = result {
                    // The device may have left while it was being checked.
                    if candidates.contains(&serial) {
                        match answer {
                            Some(false) => { missing.insert(serial.clone()); }
                            Some(true) => { missing.remove(&serial); }
                            None => {}
                        }
                        verified.insert(serial, answer == Some(true));
                    }
                }
                // A failed check is retried on the next list or after `VERIFY_RETRY`, not now.
                false
            },
            _ = tokio::time::sleep(VERIFY_RETRY), if pending_retry => true,
        };
        if start_checks {
            let due: Vec<String> =
                candidates.iter().filter(|s| needs_check(s, verified, &attempts, &in_flight)).cloned().collect();
            for s in due {
                *attempts.entry(s.clone()).or_insert(0) += 1;
                let check = verify(s.clone());
                let serial = s.clone();
                let handle = checks.spawn(async move { (serial, check.await) });
                in_flight.insert(handle.id(), s);
            }
        }
        send_changed(raw, presence_of(&candidates, verified));
        send_changed(news, new_phone(&devices, &candidates, verified, &missing));
    }
}

fn send_changed<T: PartialEq>(to: &watch::Sender<T>, next: T) {
    to.send_if_modified(|cur| {
        let changed = *cur != next;
        if changed {
            *cur = next;
        }
        changed
    });
}

/// Holds the child in the shared slot for one `track_once` run and kills it when the run ends.
struct ChildSlot<'a>(&'a Arc<Mutex<Option<tokio::process::Child>>>);

impl<'a> ChildSlot<'a> {
    fn park(slot: &'a Arc<Mutex<Option<tokio::process::Child>>>, child: tokio::process::Child) -> Self {
        *crate::lock(slot) = Some(child);
        Self(slot)
    }
}

impl Drop for ChildSlot<'_> {
    fn drop(&mut self) {
        if let Some(mut c) = crate::lock(self.0).take() {
            let _ = c.start_kill();
        }
    }
}

/// Whether the companion is installed; `None` when the phone did not say.
async fn has_package(adb_path: &str, serial: &str, package: &str) -> Option<bool> {
    let mut cmd = adb_command(adb_path);
    cmd.args(["-s", serial, "shell", "pm", "path", package])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(5), cmd.output()).await.ok()?.ok()?;
    installed(out.status.code(), &String::from_utf8_lossy(&out.stdout), &String::from_utf8_lossy(&out.stderr))
}

/// `pm path` names the files of an app that is there. For one that is not it says nothing at all and ends
/// with 1; a phone that is starting up, or gone, ends with an error in words.
fn installed(code: Option<i32>, stdout: &str, stderr: &str) -> Option<bool> {
    match code {
        Some(0) if stdout.contains("package:") => Some(true),
        Some(0 | 1) if stdout.trim().is_empty() && stderr.trim().is_empty() => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: &str = "PHONE0001";
    /// A phone line plus a board that also speaks adb but has no `model:`.
    fn listing() -> String {
        format!(
            "{PHONE}        device usb:1-1 product:demo model:Demo_Phone device:demo transport_id:2\n\
             BOARD0001             device usb:2-1 transport_id:1\n"
        )
    }

    fn framed(s: &str) -> Vec<u8> {
        let mut v = format!("{:04x}", s.len()).into_bytes();
        v.extend_from_slice(s.as_bytes());
        v
    }

    #[test]
    fn splits_length_prefixed_blocks_and_keeps_partial_tail() {
        let one = listing();
        let mut buf = framed(&one);
        buf.extend_from_slice(&framed(""));
        let tail = framed("abc");
        buf.extend_from_slice(&tail[..5]);
        let blocks = take_track_blocks(&mut buf).expect("ok");
        assert_eq!(blocks, vec![one, String::new()]);
        assert_eq!(buf, tail[..5].to_vec(), "partial block kept for the next read");
        buf.extend_from_slice(&tail[5..]);
        assert_eq!(take_track_blocks(&mut buf).expect("ok"), vec!["abc".to_string()]);
        assert!(buf.is_empty());
        assert!(take_track_blocks(&mut b"zzzz".to_vec()).is_err(), "not hex");
        assert!(take_track_blocks(&mut b"ffff".to_vec()).is_err(), "over cap");
    }

    #[test]
    fn candidates_skip_boards_tcp_mdns_bridge_and_unready_devices() {
        let text = format!(
            "{}\
             emulator-5554 offline product:sdk model:sdk device:x\n\
             UNAUTH0001 unauthorized usb:3-1 transport_id:4\n\
             192.168.1.5:5555 device product:p model:Phone device:d\n\
             adb-PHONE0002._adb-tls-connect._tcp device product:p model:Phone device:d\n\
             127.0.0.1:41234 device product:p model:Phone device:d\n",
            listing()
        );
        assert_eq!(android_usb_serials(&text), vec![PHONE.to_string()]);
    }

    #[test]
    fn a_phone_counts_only_once_verified_and_only_alone() {
        let one = vec![PHONE.to_string()];
        let mut v = HashMap::new();
        assert_eq!(pick_phone(&one, &v), None, "unverified even when it is the only one");
        v.insert(PHONE.to_string(), false);
        assert_eq!(pick_phone(&one, &v), None, "no companion installed");
        v.insert(PHONE.to_string(), true);
        assert_eq!(pick_phone(&one, &v), Some(PHONE.to_string()));
        let two = vec![PHONE.to_string(), "OTHER".to_string()];
        v.insert("OTHER".to_string(), true);
        assert_eq!(pick_phone(&two, &v), None, "two paired phones: never guess");
        assert_eq!(presence_of(&two, &v), UsbPresence::Several(2));
        v.insert("OTHER".to_string(), false);
        assert_eq!(pick_phone(&two, &v), Some(PHONE.to_string()));
    }

    #[tokio::test(start_paused = true)]
    async fn present_waits_out_the_hold_and_absent_is_immediate() {
        let (raw_tx, raw_rx) = watch::channel(UsbPresence::Unknown);
        let (out_tx, mut out_rx) = watch::channel(UsbPresence::Unknown);
        tokio::spawn(debounce_presence(raw_rx, out_tx, PRESENT_HOLD));
        tokio::task::yield_now().await;

        raw_tx.send_replace(UsbPresence::Present(PHONE.into()));
        tokio::time::sleep(Duration::from_millis(1000)).await;
        assert_eq!(*out_rx.borrow(), UsbPresence::Unknown, "still inside the hold");
        // A wobble restarts the hold.
        raw_tx.send_replace(UsbPresence::Absent);
        tokio::task::yield_now().await;
        assert_eq!(*out_rx.borrow_and_update(), UsbPresence::Absent, "absent passes through at once");
        raw_tx.send_replace(UsbPresence::Present(PHONE.into()));
        tokio::time::sleep(Duration::from_millis(1499)).await;
        assert_eq!(*out_rx.borrow(), UsbPresence::Absent);
        tokio::time::sleep(Duration::from_millis(2)).await;
        assert_eq!(*out_rx.borrow(), UsbPresence::Present(PHONE.into()));

        raw_tx.send_replace(UsbPresence::Absent);
        tokio::task::yield_now().await;
        assert_eq!(*out_rx.borrow(), UsbPresence::Absent);
    }

    /// F-49: a slow `pm path` check of a second Android device must not delay the next device
    /// list: the unplug is reported at once, and the stale check result is ignored.
    #[tokio::test]
    async fn a_slow_verification_never_delays_unplug_detection() {
        let (mut adb_out, mut stdout) = tokio::io::duplex(4096);
        let (raw_tx, mut raw_rx) = watch::channel(UsbPresence::Unknown);
        let (news_tx, news_rx) = watch::channel(NewPhone::Unknown);
        let verify = |serial: String| async move {
            if serial == "OTHER0001" {
                // A device whose adbd is still settling: the check takes seconds.
                tokio::time::sleep(Duration::from_secs(3)).await;
                return Some(true);
            }
            Some(serial == PHONE)
        };
        let task = tokio::spawn(async move {
            let mut verified = HashMap::new();
            track_stream(&mut stdout, verify, &raw_tx, &news_tx, &mut verified).await;
            verified
        });
        async fn wait_for(rx: &mut watch::Receiver<UsbPresence>, want: UsbPresence, within: Duration) {
            let res = tokio::time::timeout(within, async {
                while *rx.borrow_and_update() != want {
                    if rx.changed().await.is_err() {
                        return;
                    }
                }
            })
            .await;
            assert!(res.is_ok(), "never saw {want:?} within {within:?}, at {:?}", *rx.borrow());
        }
        use tokio::io::AsyncWriteExt;
        adb_out.write_all(&framed(&listing())).await.expect("list");
        wait_for(&mut raw_rx, UsbPresence::Present(PHONE.into()), Duration::from_secs(2)).await;
        assert_eq!(*news_rx.borrow(), NewPhone::Ready);
        // A second Android device appears (its check is slow), then everything is unplugged.
        let two = format!("{}OTHER0001 device usb:1-2 product:o model:Other device:o transport_id:3\n", listing());
        adb_out.write_all(&framed(&two)).await.expect("two");
        tokio::time::sleep(Duration::from_millis(50)).await;
        let t = std::time::Instant::now();
        adb_out.write_all(&framed("")).await.expect("empty");
        wait_for(&mut raw_rx, UsbPresence::Absent, Duration::from_secs(1)).await;
        assert!(t.elapsed() < Duration::from_millis(900), "unplug waited for the slow check");
        assert_eq!(*news_rx.borrow(), NewPhone::Nothing);
        // The slow check finishing later must not resurrect a device that left.
        tokio::time::sleep(Duration::from_millis(3200)).await;
        assert_eq!(*raw_rx.borrow(), UsbPresence::Absent);
        drop(adb_out);
        let verified = task.await.expect("tracker ends with the stream");
        assert!(verified.is_empty(), "no stale verification kept: {verified:?}");
    }

    fn only(serial: &str) -> (Vec<String>, HashSet<String>) {
        (vec![serial.to_string()], HashSet::from([serial.to_string()]))
    }

    #[test]
    fn a_new_phone_is_offered_the_app_only_when_it_said_it_has_none() {
        let list = listing();
        let (one, missing) = only(PHONE);
        let none = HashMap::new();
        assert_eq!(new_phone(&list, &one, &none, &HashSet::new()), NewPhone::Checking, "no answer is not a no");
        assert_eq!(new_phone(&list, &one, &none, &missing),
                   NewPhone::NeedsApp { serial: PHONE.into(), model: "Demo Phone".into() });
        assert_eq!(new_phone(&list, &one, &HashMap::from([(PHONE.to_string(), true)]), &missing), NewPhone::Ready);
    }

    /// Rule 2: with more than one phone there is no telling which one is meant.
    #[test]
    fn several_new_phones_get_nothing() {
        let list = format!("{}OTHER0001 device usb:1-2 product:o model:Other device:o transport_id:3\n", listing());
        let two = android_usb_serials(&list);
        assert_eq!(two.len(), 2);
        let missing: HashSet<String> = two.iter().cloned().collect();
        assert_eq!(new_phone(&list, &two, &HashMap::new(), &missing), NewPhone::Several);
        let has = |s: &[&str]| s.iter().map(|s| (s.to_string(), true)).collect::<HashMap<_, _>>();
        assert_eq!(new_phone(&list, &two, &has(&["OTHER0001"]), &missing), NewPhone::Ready, "one of them has it");
        assert_eq!(new_phone(&list, &two, &has(&["OTHER0001", PHONE]), &missing), NewPhone::Several);
    }

    #[test]
    fn a_board_or_a_wireless_phone_is_nobody_new() {
        for list in [
            "BOARD0001 device usb:2-1 transport_id:1\n",
            "192.168.1.5:5555 device product:p model:Phone device:d\n",
            "adb-PHONE0002._adb-tls-connect._tcp unauthorized transport_id:4\n",
            "127.0.0.1:41234 device product:p model:Phone device:d\n",
            "PHONE0003 offline usb:3-1 transport_id:4\n",
            "",
        ] {
            assert_eq!(new_phone(list, &android_usb_serials(list), &HashMap::new(), &HashSet::new()), NewPhone::Nothing, "{list}");
        }
        let asks = "PHONE0003 unauthorized usb:3-1 transport_id:4\n";
        assert_eq!(new_phone(asks, &android_usb_serials(asks), &HashMap::new(), &HashSet::new()), NewPhone::AsksForPermission);
        // Linux without the udev rules; the phone that asks comes first.
        let kept = "????????????  no permissions (missing udev rules? user is in the plugdev group); see [http://x.y/z] usb:1-2 transport_id:9\n";
        for (list, says) in [(kept.to_string(), NewPhone::NoAccess), (format!("{kept}{asks}"), NewPhone::AsksForPermission)] {
            assert_eq!(android_usb_serials(&list), Vec::<String>::new());
            assert_eq!(new_phone(&list, &[], &HashMap::new(), &HashSet::new()), says);
        }
    }

    /// Read from phones: Android 16, and adb itself when the phone is gone.
    #[test]
    fn only_silence_means_not_installed() {
        assert_eq!(installed(Some(0), "package:/data/app/x/base.apk\n", ""), Some(true));
        assert_eq!(installed(Some(1), "", ""), Some(false));
        assert_eq!(installed(Some(1), "", "adb: device 'PHONE0001' not found\n"), None);
        assert_eq!(installed(Some(20), "", "cmd: Can't find service: package\n"), None);
        assert_eq!(installed(Some(1), "Error: Could not access the Package Manager\n", ""), None);
        assert_eq!(installed(None, "", ""), None);
    }

    /// `stop` kills the adb child synchronously (the app may be exiting right after).
    #[cfg(unix)]
    #[tokio::test]
    async fn stop_kills_the_adb_child_at_once() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("conduit-usbwatch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let fake = dir.join("adb");
        std::fs::write(&fake, "#!/bin/sh\nexec sleep 30\n").expect("write");
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let (tx, _rx) = presence_channel();
        let w = spawn_adb_usb_watch(fake.to_string_lossy().into_owned(), "com.example.app".into(), tx);
        let mut pid = None;
        for _ in 0..100 {
            pid = w.child.lock().expect("lock").as_ref().and_then(|c| c.id());
            if pid.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let pid = pid.expect("child started");
        w.stop();
        assert!(w.child.lock().expect("lock").is_none());
        // Killed processes are reaped by tokio; `kill -0` fails once it is gone.
        let mut gone = false;
        for _ in 0..100 {
            let alive = std::process::Command::new("kill").args(["-0", &pid.to_string()]).status().map(|s| s.success()).unwrap_or(false);
            if !alive {
                gone = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(gone, "adb child still running after stop");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
