//! Pairing (code over USB), the saved pairing, and starting the client from it.

use super::types::{BridgeError, ErrorKind, PairOutcome, PairedInfo, PairingCodeInfo, PairingNetwork, UsbPhoneInfo};
use std::sync::{Arc, Mutex, OnceLock};
use crate::core::{self, on_runtime, runtime};
use conduit_host::{adb, creds, host};
use std::net::IpAddr;
use std::path::PathBuf;
use zeroize::Zeroizing;

fn adb_path() -> Result<PathBuf, BridgeError> {
    adb::locate_adb().ok_or_else(|| BridgeError::new(ErrorKind::Platform, "adb not found: install Android platform-tools"))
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
    Ok(PairingCodeInfo { device_name: info.device_name, host: info.host, port: info.port, over_usb })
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

/// Pairs with the phone that shows `code`. A loopback code is reached over USB through a
/// temporary `adb -s <serial> forward`. Saves the pairing and starts the client.
pub async fn pair_with_code(code: String, usb_serial: Option<String>) -> Result<PairOutcome, BridgeError> {
    let code = code.trim().to_string();
    let info = parse_pairing_code(code.clone())?;
    let host_name = host::computer_name();
    let rt = runtime()?;
    let (paired, serial, adb_used) = if info.over_usb {
        let adb = adb_path()?;
        let serial = pick_serial(&adb, usb_serial).await?;
        let port = info.port;
        adb::forward(&adb, &serial, port, port).await.map_err(adb_err)?;
        let result = on_runtime(conduit_ffi::pair_from_uri(code, host_name)).await;
        let _ = adb::remove_forward(&adb, &serial, port).await;
        (result?, Some(serial), Some(adb))
    } else {
        let r = rt.spawn(conduit_ffi::pair_from_uri(code, host_name)).await;
        let paired = r.map_err(|e| BridgeError::platform(format!("task failed: {e}")))??;
        (paired, usb_serial, adb::locate_adb())
    };
    let saved = creds::Credentials {
        session_key: Zeroizing::new(paired.session_key),
        peer_id: paired.peer_id,
        device_name: paired.device_name,
        last_lan_host: if info.over_usb { None } else { Some(info.host) },
        usb_serial: serial,
    };
    creds::save(&saved).map_err(cred_err)?;
    let outcome = PairOutcome {
        device_name: saved.device_name.clone(),
        sas_code: paired.sas_code,
        peer_short: creds::short_peer(&saved.peer_id),
    };
    start_client(&saved, adb_used)?;
    Ok(outcome)
}

fn start_client(c: &creds::Credentials, adb: Option<PathBuf>) -> Result<(), BridgeError> {
    super::client::create_client(
        c.session_key.to_vec(),
        adb.map(|p| p.to_string_lossy().into_owned()),
        c.usb_serial.clone(),
    )?;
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

fn qr_slot() -> &'static Mutex<Option<Arc<conduit_ffi::PairingSessionHandle>>> {
    static SLOT: OnceLock<Mutex<Option<Arc<conduit_ffi::PairingSessionHandle>>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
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
/// QR code. Replaces (cancels) any previous session. Rust enforces the 120 s expiry.
pub async fn start_qr_pairing(bind_ip: String) -> Result<String, BridgeError> {
    cancel_qr_pairing();
    let name = host::computer_name();
    let handle = on_runtime(conduit_ffi::start_pairing_session(bind_ip, name)).await?;
    let uri = handle.uri();
    *qr_slot().lock().map_err(|_| BridgeError::platform("pairing state poisoned"))? = Some(handle);
    Ok(uri)
}

/// Waits for the phone to scan and finish pairing; saves the pairing and starts the client.
pub async fn await_qr_pairing() -> Result<PairOutcome, BridgeError> {
    let handle = qr_slot()
        .lock()
        .map_err(|_| BridgeError::platform("pairing state poisoned"))?
        .clone()
        .ok_or_else(|| BridgeError::new(ErrorKind::InvalidArgument, "no pairing in progress"))?;
    let result = on_runtime(async move { handle.await_result().await }).await;
    if let Ok(mut s) = qr_slot().lock() {
        s.take();
    }
    let r = result?;
    let saved = creds::Credentials {
        session_key: Zeroizing::new(r.session_key),
        peer_id: r.peer_id,
        device_name: r.device_name,
        last_lan_host: Some(r.remote_host).filter(|h| is_private_host(h)),
        usb_serial: None,
    };
    creds::save(&saved).map_err(cred_err)?;
    let outcome = PairOutcome {
        device_name: saved.device_name.clone(),
        sas_code: r.sas_code,
        peer_short: creds::short_peer(&saved.peer_id),
    };
    start_client(&saved, adb::locate_adb())?;
    Ok(outcome)
}

/// Stops showing the QR code (closing the dialog, retry, network switch).
#[flutter_rust_bridge::frb(sync)]
pub fn cancel_qr_pairing() {
    if let Ok(mut s) = qr_slot().lock() {
        if let Some(h) = s.take() {
            h.cancel();
        }
    }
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

/// Forgets the pairing locally (the phone keeps its key until it pairs again).
pub fn unpair() -> Result<(), BridgeError> {
    super::client::drop_client()?;
    creds::delete().map_err(cred_err)
}

/// Where adb was found (Settings > Local Tools), or `None`.
#[flutter_rust_bridge::frb(sync)]
pub fn located_adb() -> Option<String> {
    adb::locate_adb().map(|p| p.to_string_lossy().into_owned())
}
