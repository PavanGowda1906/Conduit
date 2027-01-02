//! Wireless scrcpy: which adb serial reaches the phone without the cable, and how it gets there. Not exposed to Dart.

use crate::api::types::{BridgeError, ErrorKind, RouteKind};
use crate::core::{self, on_runtime};
use conduit_host::wireless::{self, Device, PORT};
use conduit_host::{adb, creds};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The serial of a bridge that was checked to lead to the paired phone.
fn ready() -> MutexGuard<'static, Option<(u16, String)>> {
    static READY: Mutex<Option<(u16, String)>> = Mutex::new(None);
    READY.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One attempt at a time: two would restart adbd under each other.
static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(crate) fn adb_path() -> Result<PathBuf, BridgeError> {
    adb::locate_adb().ok_or_else(|| BridgeError::new(ErrorKind::AdbMissing, "adb was not found"))
}

fn pinned() -> Result<Option<String>, BridgeError> {
    Ok(creds::load().map_err(|e| BridgeError::platform(e.to_string()))?.and_then(|c| c.usb_serial))
}

fn needs_usb() -> BridgeError {
    BridgeError::new(ErrorKind::NeedsUsb, "the phone must be on the cable once")
}

fn lan_host() -> Option<std::net::IpAddr> {
    let route: crate::api::types::Route = core::client().ok()?.session().route.into();
    if route.kind != RouteKind::Wifi {
        return None;
    }
    route.host?.parse().ok()
}

/// Only while the current client still holds that bridge: another phone has another one.
pub(crate) fn bridge_serial() -> Option<String> {
    let port = core::client().ok()?.adb_bridge_local_port()?;
    ready().as_ref().filter(|(p, _)| *p == port).map(|(_, s)| s.clone())
}

/// The client goes away, and its bridge with it: adb forgets it too.
pub(crate) fn forget() {
    let Some((port, _)) = ready().take() else { return };
    if let (Ok(rt), Ok(adb)) = (core::runtime(), adb_path()) {
        rt.spawn(async move { wireless::disconnect(&adb, &Device::Bridge(port)).await });
    }
}

/// The paired phone on the cable, or through the bridge.
pub(crate) async fn phone_serial(adb: &Path) -> Result<String, BridgeError> {
    match adb::paired_phone(adb, pinned()?.as_deref()).await {
        Ok(s) => Ok(s),
        Err(adb::AdbError::NoPhone | adb::AdbError::InvalidSerial) => match bridge_serial() {
            Some(s) => Ok(s),
            None => resume(false).await.map_err(|_| needs_usb()),
        },
        Err(e) => Err(BridgeError::platform(e.to_string())),
    }
}

/// Connects to a port that is open already. `repair`: opens it over the phone's Wireless debugging if it is not.
pub(crate) async fn resume(repair: bool) -> Result<String, BridgeError> {
    let _one = ONE.lock().await;
    connect(repair).await
}

async fn connect(repair: bool) -> Result<String, BridgeError> {
    let (adb, wanted) = (adb_path()?, pinned()?);
    let host = lan_host().ok_or_else(|| BridgeError::new(ErrorKind::NotConnected, "not connected over the network"))?;
    let c = core::client()?;
    if !c.adb_bridge_info().enabled {
        return Err(needs_usb());
    }
    if c.adb_bridge_info().armed_port != Some(PORT) {
        // Only tells the phone where its own adbd listens; whether it does shows below.
        let c = c.clone();
        on_runtime(async move { c.adb_bridge_arm(PORT).await }).await?;
    }
    if let Ok(s) = through_bridge(&adb, wanted.as_deref()).await {
        return Ok(s);
    }
    if !repair {
        return Err(needs_usb());
    }
    wireless::open_port_without_cable(&adb, wanted.as_deref(), host).await.map_err(|_| needs_usb())?;
    through_bridge(&adb, wanted.as_deref()).await
}

async fn through_bridge(adb: &Path, wanted: Option<&str>) -> Result<String, BridgeError> {
    let c = core::client()?;
    let starting = c.clone();
    let port = on_runtime(async move { starting.start_adb_bridge().await }).await?;
    if let Some((p, s)) = ready().as_ref() {
        if *p == port {
            return Ok(s.clone());
        }
    }
    match wireless::connect(adb, port, wanted).await {
        Ok(serial) => {
            c.set_adb_bridge_serial(Some(serial.clone())).map_err(BridgeError::from)?;
            *ready() = Some((port, serial.clone()));
            Ok(serial)
        }
        Err(_) => {
            c.stop_adb_bridge();
            Err(BridgeError::new(ErrorKind::Transport, "adb did not answer through the tunnel"))
        }
    }
}

/// Opens 5555 over the cable, or without one if the phone allows it, and connects when the phone is on the network.
pub(crate) async fn arm() -> Result<(), BridgeError> {
    let _one = ONE.lock().await;
    let (adb, wanted) = (adb_path()?, pinned()?);
    let c = core::client()?;
    if !c.adb_bridge_info().supported {
        return Err(BridgeError::new(ErrorKind::OldPhoneApp, "the phone app has no adb bridge"));
    }
    let on = c.clone();
    on_runtime(async move { on.adb_bridge_set_enabled(true).await }).await?;
    if let Ok(serial) = adb::paired_phone(&adb, wanted.as_deref()).await {
        wireless::open_port(&adb, &Device::Usb(serial)).await.map_err(|e| BridgeError::platform(e.to_string()))?;
        // Opening it restarts adbd, and with it a tunnel over the cable.
        for wait in [0u64, 1, 2, 3] {
            tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
            let Ok(c) = core::client() else { continue };
            match on_runtime(async move { c.adb_bridge_arm(PORT).await }).await {
                Ok(_) => break,
                Err(e) if wait == 3 => return Err(e),
                Err(_) => {}
            }
        }
        return if lan_host().is_some() { connect(false).await.map(|_| ()) } else { Ok(()) };
    }
    connect(true).await.map(|_| ())
}

/// Lets go of the bridge. 5555 on the phone stays as it is.
pub(crate) async fn let_go() {
    let Some((port, _)) = ready().take() else { return };
    if let Ok(c) = core::client() {
        let _ = c.set_adb_bridge_serial(None);
        if let Ok(adb) = adb_path() {
            wireless::disconnect(&adb, &Device::Bridge(port)).await;
        }
        c.stop_adb_bridge();
    }
}

/// Turns it off: the phone forwards nothing any more. Never closes 5555, which Shizuku shares.
pub(crate) async fn disarm() -> Result<(), BridgeError> {
    let _one = ONE.lock().await;
    let_go().await;
    let c = core::client()?;
    c.stop_adb_bridge();
    let off = c.clone();
    on_runtime(async move { off.adb_bridge_set_enabled(false).await }).await.map(|_| ())
}
