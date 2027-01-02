//! A phone that is plugged in while no phone is paired: offered to the user, never paired by itself.
//!
//! **Off** until it was tried with a real phone: see [`USB_PAIRING`].

use super::types::{BridgeError, UsbOffer};
use crate::core::runtime;
use crate::frb_generated::StreamSink;
use crate::offers::offers;
use conduit_ffi::{UsbPhonePresence, UsbPhoneState, UsbPhoneWatcher, UsbPresenceListener};
use conduit_host::{adb, creds};
use std::sync::Arc;

/// Turn on only after the steps in `docs/PLATFORM.md` (Pairing) passed with a real phone.
const USB_PAIRING: bool = false;

/// Whether pairing over the cable is offered. Developers try it with `CONDUIT_USB_PAIRING=1`.
#[flutter_rust_bridge::frb(sync)]
pub fn usb_pairing_enabled() -> bool {
    USB_PAIRING || std::env::var_os("CONDUIT_USB_PAIRING").is_some_and(|v| v == "1")
}

struct OnPresence(Arc<StreamSink<UsbOffer>>);

impl UsbPresenceListener for OnPresence {
    fn on_usb_presence(&self, presence: UsbPhonePresence) {
        let serial = match (presence.state, presence.serial) {
            (UsbPhoneState::Present, Some(s)) => s,
            _ => {
                offers().current = None;
                return;
            }
        };
        let sink = self.0.clone();
        if let Ok(rt) = runtime() {
            rt.spawn(async move {
                let Some(adb) = adb::locate_adb() else { return };
                let Ok(phones) = adb::list_phones(&adb).await else { return };
                let Some(phone) = phones.into_iter().find(|p| p.serial == serial) else { return };
                let id = {
                    let mut o = offers();
                    o.count += 1;
                    let id = format!("usb-{}", o.count);
                    o.current = Some((id.clone(), serial));
                    id
                };
                let _ = sink.add(UsbOffer { id, model: phone.model });
            });
        }
    }
}

/// Watches the cable while no phone is paired. Does nothing while USB pairing is off.
pub fn watch_usb_offers(sink: StreamSink<UsbOffer>) -> Result<(), BridgeError> {
    stop_usb_offers();
    if !usb_pairing_enabled() || !creds::phones().map_err(|e| BridgeError::platform(e.to_string()))?.is_empty() {
        return Ok(());
    }
    let Some(adb) = adb::locate_adb() else { return Ok(()) };
    let watcher = UsbPhoneWatcher::new(adb.to_string_lossy().into_owned())?;
    let sub = watcher.subscribe(Arc::new(OnPresence(Arc::new(sink))));
    offers().watch = Some((watcher, sub));
    Ok(())
}

/// Ends the watch (a phone is paired now, or the app quits).
pub fn stop_usb_offers() {
    let old = {
        let mut o = offers();
        o.current = None;
        o.watch.take()
    };
    if let Some((watcher, sub)) = old {
        sub.cancel();
        watcher.stop();
    }
}
