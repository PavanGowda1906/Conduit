//! Pairing (a link from the phone, a QR code, the USB cable), the saved phones, and starting the client.
//!
//! Every way of pairing ends in the same block (`conduit_host::hold`): the new key stays in memory,
//! and only [`confirm_pairing`], the user's "Codes match", saves it and connects. There is no
//! function that pairs and saves in one step. [`cancel_pairing`] and two minutes of silence wipe it.

use super::types::{BridgeError, ErrorKind, HeldPairing, PairedInfo, PairingCodeInfo, PairingNetwork, SavedPhone, UsbPhoneInfo};
use crate::core::{self, on_runtime, runtime};
use conduit_host::hold::{Desk, Held, HoldError, CONFIRM_WINDOW};
use conduit_host::usb_pair::{self, UsbPairError};
use conduit_host::{adb, creds, host};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;
use zeroize::Zeroizing;

fn adb_path() -> Result<PathBuf, BridgeError> {
    adb::locate_adb().ok_or_else(|| BridgeError::new(ErrorKind::AdbMissing, "adb not found: install Android platform-tools"))
}

fn adb_err(e: adb::AdbError) -> BridgeError {
    BridgeError::platform(e.to_string())
}

fn cred_err(e: creds::CredError) -> BridgeError {
    BridgeError::platform(e.to_string())
}

/// Phones on USB with whether the companion is installed. Empty when adb is missing.
pub async fn list_usb_phones() -> Result<Vec<UsbPhoneInfo>, BridgeError> {
    let Some(adb) = adb::locate_adb() else { return Ok(vec![]) };
    runtime()?
        .spawn(async move {
            let phones = adb::list_phones(&adb).await.map_err(adb_err)?;
            let mut out = Vec::with_capacity(phones.len());
            for p in phones {
                let has_companion = adb::has_companion(&adb, &p.serial).await.unwrap_or(false);
                out.push(UsbPhoneInfo { serial: p.serial, model: p.model, has_companion });
            }
            Ok(out)
        })
        .await
        .map_err(|e| BridgeError::platform(format!("task failed: {e}")))?
}

/// Checks a pasted code without contacting the phone.
#[flutter_rust_bridge::frb(sync)]
pub fn parse_pairing_code(code: String) -> Result<PairingCodeInfo, BridgeError> {
    let info = conduit_ffi::parse_pairing_uri(code.trim().to_string())?;
    let over_usb = info.host.parse::<IpAddr>().map(|ip| ip.is_loopback()).unwrap_or(false);
    Ok(PairingCodeInfo { device_name: shown_name(&info.device_name), host: info.host, port: info.port, over_usb })
}

/// The one phone to pair with over USB: `requested`, or the only attached phone with the
/// companion. Several candidates and no choice is an error (never guess between phones).
async fn pick_serial(adb: &std::path::Path, requested: Option<String>) -> Result<String, BridgeError> {
    if let Some(s) = requested {
        if !adb::is_valid_usb_serial(&s) {
            return Err(BridgeError::new(ErrorKind::InvalidArgument, "invalid phone serial"));
        }
        return Ok(s);
    }
    let mut with_companion = Vec::new();
    for p in adb::list_phones(adb).await.map_err(adb_err)? {
        if adb::has_companion(adb, &p.serial).await.unwrap_or(false) {
            with_companion.push(p.serial);
        }
    }
    match with_companion.len() {
        1 => Ok(with_companion.remove(0)),
        0 => Err(BridgeError::new(ErrorKind::NotFound, "no phone with Conduit on USB")),
        _ => Err(BridgeError::new(ErrorKind::InvalidArgument, "several phones with Conduit on USB: choose one")),
    }
}

/// A phone's own name as it may be shown: no control or text-direction characters.
fn shown_name(raw: &str) -> String {
    let bidi = |c: char| matches!(c, '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let name: String = raw.chars().filter(|c| !c.is_control() && !bidi(*c)).take(64).collect();
    let name = name.trim();
    if name.is_empty() { "Android phone".into() } else { name.to_string() }
}

/// Who has to hear about a yes or no besides this PC.
enum PhoneSide {
    /// The phone saved the pairing by itself (link, QR): only its user can remove it there.
    Saved,
    /// The phone holds it too (USB) and waits for this PC.
    Waits { adb: PathBuf, serial: String },
}

fn desk() -> MutexGuard<'static, Desk<PhoneSide>> {
    static DESK: OnceLock<Mutex<Desk<PhoneSide>>> = OnceLock::new();
    DESK.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner)
}

/// Wipes a held pairing (on drop) and tells a phone that waits for the answer.
fn refuse(held: Option<Held<PhoneSide>>) {
    let Some(Held { credentials, extra: PhoneSide::Waits { adb, serial } }) = held else { return };
    let peer = credentials.peer_id.clone();
    drop(credentials);
    if let Ok(rt) = runtime() {
        rt.spawn(async move { usb_pair::discard(&adb, &serial, &peer).await });
    }
}

fn ended() -> BridgeError {
    BridgeError::new(ErrorKind::Cancelled, "this pairing has ended")
}

fn usb_err(e: UsbPairError) -> BridgeError {
    let kind = match &e {
        UsbPairError::Adb(adb::AdbError::Timeout) => ErrorKind::Timeout,
        UsbPairError::Adb(_) => ErrorKind::NotFound,
        UsbPairError::Off | UsbPairError::Paused => ErrorKind::PhoneRefused,
        UsbPairError::Busy => ErrorKind::PhoneBusy,
        UsbPairError::OldPhoneApp => ErrorKind::OldPhoneApp,
        UsbPairError::Gone => ErrorKind::Cancelled,
    };
    BridgeError::new(kind, e.to_string())
}

/// A pairing as the phone left it, before the user compared anything.
struct Finished {
    credentials: creds::Credentials,
    sas_code: String,
    phone: PhoneSide,
}

/// Puts what the phone answered on the desk, unless attempt `id` ended meanwhile.
fn hold(id: &str, done: Result<Finished, BridgeError>) -> Result<HeldPairing, BridgeError> {
    let done = match done {
        Ok(d) => d,
        Err(e) => {
            let ours = desk().is_current(id);
            refuse(desk().cancel(id));
            return Err(if ours { e } else { ended() });
        }
    };
    let shown = HeldPairing { device_name: done.credentials.device_name.clone(), sas_code: done.sas_code };
    let held = Held { credentials: done.credentials, extra: done.phone };
    let result = desk().hold(id, held, Instant::now());
    if let Err(late) = result {
        refuse(Some(late));
        return Err(ended());
    }
    let id = id.to_string();
    runtime()?.spawn(async move {
        tokio::time::sleep(CONFIRM_WINDOW).await;
        refuse(desk().cancel(&id));
    });
    Ok(shown)
}

/// Pairs with the phone whose "Pair with a code" link is `code`. A loopback link is reached over
/// USB through a temporary `adb -s <serial> forward`. `id` names the attempt. Saves nothing.
pub async fn begin_link_pairing(id: String, code: String, usb_serial: Option<String>) -> Result<HeldPairing, BridgeError> {
    let code = Zeroizing::new(code);
    let info = parse_pairing_code(code.trim().to_string())?;
    refuse(desk().begin(&id));
    let work = async move {
        let serial = if info.over_usb { Some(pick_serial(&adb_path()?, usb_serial).await?) } else { None };
        let (paired, over_usb) = match serial {
            Some(serial) => (pair_over_forward(&code, &info, &serial).await?, Some(serial)),
            None => (conduit_ffi::pair_from_uri(code.trim().to_string(), host::computer_name()).await?, None),
        };
        let last_lan_host = if info.over_usb { None } else { Some(info.host) };
        Ok(finished(paired, last_lan_host, over_usb, PhoneSide::Saved))
    };
    let done = spawned(work).await;
    hold(&id, done)
}

async fn spawned<T: Send + 'static>(
    work: impl std::future::Future<Output = Result<T, BridgeError>> + Send + 'static,
) -> Result<T, BridgeError> {
    runtime()?.spawn(work).await.map_err(|e| BridgeError::platform(format!("task failed: {e}")))?
}

/// Runs the pairing in `code` through the cable; the forward is removed whatever happens.
async fn pair_over_forward(code: &str, info: &PairingCodeInfo, serial: &str) -> Result<conduit_ffi::PairedCredentials, BridgeError> {
    let adb = adb_path()?;
    adb::forward(&adb, serial, info.port, info.port).await.map_err(adb_err)?;
    let result = conduit_ffi::pair_from_uri(code.trim().to_string(), host::computer_name()).await;
    let _ = adb::remove_forward(&adb, serial, info.port).await;
    Ok(result?)
}

fn finished(p: conduit_ffi::PairedCredentials, last_lan_host: Option<String>, usb_serial: Option<String>, phone: PhoneSide) -> Finished {
    let credentials = creds::Credentials {
        session_key: Zeroizing::new(p.session_key),
        peer_id: p.peer_id,
        device_name: shown_name(&p.device_name),
        last_lan_host,
        usb_serial,
    };
    Finished { credentials, sas_code: p.sas_code, phone }
}

/// Pairs over the cable with the phone of a USB offer. Both sides hold the result.
pub async fn begin_usb_pairing(id: String, offer_id: String) -> Result<HeldPairing, BridgeError> {
    if !super::usb_offers::usb_pairing_enabled() {
        return Err(BridgeError::new(ErrorKind::PermissionDenied, "pairing over USB is turned off"));
    }
    let serial = crate::offers::take_offer(&offer_id).ok_or_else(|| BridgeError::new(ErrorKind::NotFound, "the phone is no longer on USB"))?;
    refuse(desk().begin(&id));
    let work = async move {
        let adb = adb_path()?;
        if !adb::has_companion(&adb, &serial).await.map_err(adb_err)? {
            return Err(BridgeError::new(ErrorKind::NotFound, "no phone with Conduit on USB"));
        }
        let link = usb_pair::open(&adb, &serial).await.map_err(usb_err)?;
        let info = parse_pairing_code(link.to_string())?;
        if !info.over_usb {
            return Err(BridgeError::new(ErrorKind::InvalidArgument, "the phone gave an address that is not its own"));
        }
        let paired = pair_over_forward(&link, &info, &serial).await?;
        let phone = PhoneSide::Waits { adb, serial: serial.clone() };
        Ok(finished(paired, None, Some(serial), phone))
    };
    let done = spawned(work).await;
    hold(&id, done)
}

/// The user clicked "Codes match": the phone is told (USB), then the pairing is saved and the
/// client starts. The only way a pairing is ever saved. Works once per attempt.
pub async fn confirm_pairing(id: String) -> Result<SavedPhone, BridgeError> {
    let answer = desk().confirm(&id, Instant::now());
    let held = match answer {
        Ok(h) => h,
        Err((why, back)) => {
            refuse(back);
            return Err(match why {
                HoldError::Ended => ended(),
                HoldError::Expired => BridgeError::new(ErrorKind::Timeout, why.to_string()),
                HoldError::NotReady => BridgeError::new(ErrorKind::InvalidArgument, why.to_string()),
            });
        }
    };
    spawned(async move {
        if let PhoneSide::Waits { adb, serial } = &held.extra {
            if let Err(e) = usb_pair::confirm(adb, serial, &held.credentials.peer_id).await {
                refuse(Some(held));
                return Err(usb_err(e));
            }
        }
        // Blocking: the credential store, and the old client owns a runtime that must not be dropped in async code.
        tokio::task::spawn_blocking(move || save_and_start(&held.credentials))
            .await
            .map_err(|e| BridgeError::platform(format!("task failed: {e}")))?
    })
    .await
}

fn save_and_start(c: &creds::Credentials) -> Result<SavedPhone, BridgeError> {
    creds::save(c).map_err(|e| BridgeError::new(ErrorKind::NotSavedHere, e.to_string()))?;
    // The phone keeps one pairing: an earlier one with the same phone is dead now.
    if let Some(serial) = &c.usb_serial {
        for old in all_phones()?.iter().filter(|p| p.peer_id != c.peer_id && p.usb_serial.as_ref() == Some(serial)) {
            let _ = creds::delete_phone(&old.peer_id);
        }
    }
    start_client(c, adb::locate_adb())?;
    Ok(SavedPhone { id: c.peer_id.clone(), name: c.device_name.clone(), in_use: true })
}

/// "Cancel", "They don't match", closing the window: nothing of attempt `id` is left on this PC,
/// also when the phone answers later.
#[flutter_rust_bridge::frb(sync)]
pub fn cancel_pairing(id: String) {
    let stopped = qr_slot().take_if(|(i, _)| *i == id);
    if let Some((_, handle)) = stopped {
        handle.cancel();
    }
    refuse(desk().cancel(&id));
}

fn all_phones() -> Result<Vec<creds::Credentials>, BridgeError> {
    let mut out = Vec::new();
    for id in creds::phones().map_err(cred_err)? {
        // A damaged entry must not hide the other phones.
        out.extend(creds::load_phone(&id).ok().flatten());
    }
    Ok(out)
}

fn start_client(c: &creds::Credentials, adb: Option<PathBuf>) -> Result<(), BridgeError> {
    // One client serves one phone: it must never address another paired phone on the cable.
    let others: Vec<creds::Credentials> = all_phones()?.into_iter().filter(|p| p.peer_id != c.peer_id).collect();
    let policy = conduit_ffi::UsbPolicy {
        known: c.usb_serial.clone(),
        strict: !others.is_empty(),
        foreign: others.into_iter().filter_map(|mut p| p.usb_serial.take()).collect(),
    };
    let adb = adb.map(|p| p.to_string_lossy().into_owned());
    super::client::install_client(conduit_ffi::ConduitClient::for_phone(c.session_key.clone(), core::COMPANION_PORT, adb, policy)?)?;
    let client = core::client()?;
    if let Some(host) = c.last_lan_host.as_ref().filter(|h| is_private_host(h)) {
        let _ = client.set_lan_endpoints(vec![conduit_ffi::LanEndpoint { host: host.clone(), port: core::COMPANION_PORT }]);
    }
    client.connect();
    Ok(())
}

/// RFC 1918 / link-local IPv4 or ULA / link-local IPv6; never loopback or public addresses.
fn is_private_host(h: &str) -> bool {
    match h.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => conduit_host::lan::is_private_v4(v4) || v4.is_link_local(),
        Ok(IpAddr::V6(v6)) => (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80,
        Err(_) => false,
    }
}

// --- QR pairing (this PC shows the QR; the phone scans it and connects over the LAN) --------

type QrSession = (String, Arc<conduit_ffi::PairingSessionHandle>);

/// The attempt whose QR code is on screen.
fn qr_slot() -> MutexGuard<'static, Option<QrSession>> {
    static SLOT: OnceLock<Mutex<Option<QrSession>>> = OnceLock::new();
    SLOT.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner)
}

/// Local networks to pair on, best first (Wi-Fi first).
#[flutter_rust_bridge::frb(sync)]
pub fn pairing_networks() -> Vec<PairingNetwork> {
    conduit_host::lan::pairing_interfaces()
        .into_iter()
        .map(|i| PairingNetwork { name: i.name, ip: i.ip.to_string(), label: i.label })
        .collect()
}

/// Starts a pairing listener on `bind_ip` and returns the `conduit://pair?...` URI to show as a
/// QR code. Ends any attempt before it. Rust enforces the 120 s expiry.
pub async fn start_qr_pairing(id: String, bind_ip: String) -> Result<String, BridgeError> {
    let before = qr_slot().take();
    if let Some((_, old)) = before {
        old.cancel();
    }
    refuse(desk().begin(&id));
    let handle = match on_runtime(conduit_ffi::start_pairing_session(bind_ip, host::computer_name())).await {
        Ok(h) => h,
        Err(e) => {
            refuse(desk().cancel(&id));
            return Err(e);
        }
    };
    if !desk().is_current(&id) {
        handle.cancel();
        return Err(ended());
    }
    let uri = handle.uri();
    *qr_slot() = Some((id, handle));
    Ok(uri)
}

/// Waits for the phone to scan and finish pairing. Saves nothing.
pub async fn await_qr_pairing(id: String) -> Result<HeldPairing, BridgeError> {
    let handle = qr_slot().as_ref().filter(|(i, _)| *i == id).map(|(_, h)| h.clone()).ok_or_else(ended)?;
    let result = on_runtime(async move { handle.await_result().await }).await;
    qr_slot().take_if(|(i, _)| *i == id);
    let done = result.map(|r| {
        let paired = conduit_ffi::PairedCredentials {
            session_key: r.session_key,
            peer_id: r.peer_id,
            device_name: r.device_name,
            sas_code: r.sas_code,
        };
        finished(paired, Some(r.remote_host).filter(|h| is_private_host(h)), None, PhoneSide::Saved)
    });
    hold(&id, done)
}

// --- Saved phones ---------------------------------------------------------------------------

/// All phones paired with this PC.
pub fn saved_phones() -> Result<Vec<SavedPhone>, BridgeError> {
    // `load` also moves the single entry of earlier builds over.
    let in_use = creds::load().map_err(cred_err)?.map(|c| c.peer_id.clone());
    let mut phones: Vec<SavedPhone> = all_phones()?
        .iter()
        .map(|c| SavedPhone { id: c.peer_id.clone(), name: c.device_name.clone(), in_use: in_use.as_ref() == Some(&c.peer_id) })
        .collect();
    phones.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    Ok(phones)
}

/// Disconnects from the phone in use and connects to another saved one.
pub fn use_phone(id: String) -> Result<(), BridgeError> {
    let Some(c) = creds::load_phone(&id).map_err(cred_err)? else {
        return Err(BridgeError::new(ErrorKind::NotFound, "that phone is not paired"));
    };
    super::client::drop_client()?;
    creds::use_phone(&id).map_err(cred_err)?;
    start_client(&c, adb::locate_adb())
}

pub fn rename_phone(id: String, name: String) -> Result<(), BridgeError> {
    let name = name.trim();
    if name.is_empty() || name != shown_name(name) {
        return Err(BridgeError::new(ErrorKind::InvalidArgument, "that name can't be used"));
    }
    creds::rename_phone(&id, name).map_err(cred_err)
}

/// Forgets one phone on this PC (the phone keeps its side until its user taps Unpair there).
pub fn forget_phone(id: String) -> Result<(), BridgeError> {
    let in_use = creds::load().map_err(cred_err)?.is_some_and(|c| c.peer_id == id);
    if in_use {
        super::client::drop_client()?;
        // What the phone put on this PC's clipboard goes with it.
        let _ = conduit_host::clipboard::clear_if_ours();
    }
    creds::delete_phone(&id).map_err(cred_err)
}

/// The saved pairing, or `None`.
pub fn paired_info() -> Result<Option<PairedInfo>, BridgeError> {
    Ok(creds::load().map_err(cred_err)?.map(|c| PairedInfo {
        device_name: c.device_name.clone(),
        peer_short: creds::short_peer(&c.peer_id),
        last_lan_host: c.last_lan_host.clone(),
        usb_serial: c.usb_serial.clone(),
    }))
}

/// Starts (and connects) the client from the saved pairing. `false` when not paired.
pub fn start_saved_client() -> Result<bool, BridgeError> {
    let Some(c) = creds::load().map_err(cred_err)? else { return Ok(false) };
    start_client(&c, adb::locate_adb())?;
    Ok(true)
}

/// Forgets the phone in use (the old app's Unpair).
pub fn unpair() -> Result<(), BridgeError> {
    match creds::load().map_err(cred_err)? {
        Some(c) => forget_phone(c.peer_id.clone()),
        None => super::client::drop_client(),
    }
}

/// Where adb was found (Settings > Local Tools), or `None`.
#[flutter_rust_bridge::frb(sync)]
pub fn located_adb() -> Option<String> {
    adb::locate_adb().map(|p| p.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_the_phone_are_plain_text() {
        assert_eq!(shown_name("  Pixel 9 "), "Pixel 9");
        assert_eq!(shown_name("a\u{202e}b\nc"), "abc");
        assert_eq!(shown_name("\u{200f}"), "Android phone");
        assert_eq!(shown_name(&"x".repeat(200)).len(), 64);
    }

    async fn phone(name: &str) -> (String, tokio::task::JoinHandle<conduit_ffi::LanPairingResult>) {
        let s = conduit_ffi::start_pairing_session("127.0.0.1".into(), name.into()).await.expect("phone side");
        (s.uri(), tokio::spawn(async move { s.await_result().await.expect("paired") }))
    }

    /// Runs a real pairing against the core's own responder and puts the result on the desk.
    async fn pair(id: &str) -> Result<HeldPairing, BridgeError> {
        let (uri, done) = phone("Phone").await;
        let p = conduit_ffi::pair_from_uri(uri, "PC".into()).await.expect("pairs");
        let other = done.await.expect("join");
        let held = hold(id, Ok(finished(p, None, None, PhoneSide::Saved)))?;
        assert_eq!(held.sas_code, other.sas_code);
        Ok(held)
    }

    /// The whole rule in one go (the desk is one per process, so the steps share a test): a finished
    /// pairing neither saves nor starts anything, and is gone after Cancel, a newer one, or a second use.
    #[test]
    fn nothing_is_saved_or_connected_before_the_click() {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("rt");
        let before = creds::phones().expect("store");
        let untouched = || {
            assert_eq!(creds::phones().expect("store"), before);
            assert!(!super::super::client::has_client());
        };
        rt.block_on(async {
            refuse(desk().begin("a"));
            assert_eq!(pair("a").await.expect("held").device_name, "Phone");
            untouched();
            cancel_pairing("a".into());
            assert_eq!(confirm_pairing("a".into()).await.expect_err("cancelled").kind, ErrorKind::Cancelled);

            // Cancelled while the phone was still answering.
            refuse(desk().begin("b"));
            cancel_pairing("b".into());
            assert_eq!(pair("b").await.map(|_| ()).expect_err("late").kind, ErrorKind::Cancelled);

            refuse(desk().begin("c"));
            pair("c").await.expect("held");
            refuse(desk().begin("d"));
            assert_eq!(confirm_pairing("c".into()).await.expect_err("replaced").kind, ErrorKind::Cancelled);
            assert_eq!(confirm_pairing("d".into()).await.expect_err("no codes yet").kind, ErrorKind::InvalidArgument);
            cancel_pairing("d".into());

            // A QR code that nobody scanned.
            let uri = start_qr_pairing("q".into(), "127.0.0.1".into()).await.expect("qr");
            cancel_pairing("q".into());
            assert!(conduit_ffi::pair_from_uri(uri, "Phone".into()).await.is_err(), "the code is dead");
            assert_eq!(await_qr_pairing("q".into()).await.map(|_| ()).expect_err("ended").kind, ErrorKind::Cancelled);

            // Scanned, and still nothing without the click.
            let uri = start_qr_pairing("r".into(), "127.0.0.1".into()).await.expect("qr");
            let scan = tokio::spawn(conduit_ffi::pair_from_uri(uri, "Phone".into()));
            let held = await_qr_pairing("r".into()).await.expect("held");
            assert_eq!(held.sas_code, scan.await.expect("join").expect("scan").sas_code);
            untouched();
            cancel_pairing("r".into());
        });
        untouched();
    }

    #[test]
    fn usb_pairing_is_off() {
        if std::env::var_os("CONDUIT_USB_PAIRING").is_some() {
            return;
        }
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
        let e = rt.block_on(begin_usb_pairing("u".into(), "offer".into())).map(|_| ()).expect_err("off");
        assert_eq!(e.kind, ErrorKind::PermissionDenied);
    }
}
