//! State behind `api::usb_offers` (kept out of `api/`, so nothing of it reaches Dart).

use conduit_ffi::{StateSubscription, UsbPhoneWatcher};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

#[derive(Default)]
pub(crate) struct Offers {
    pub watch: Option<(Arc<UsbPhoneWatcher>, Arc<StateSubscription>)>,
    /// The phone on offer: id for the UI, serial for adb.
    pub current: Option<(String, String)>,
    pub count: u64,
}

pub(crate) fn offers() -> MutexGuard<'static, Offers> {
    static OFFERS: OnceLock<Mutex<Offers>> = OnceLock::new();
    OFFERS.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner)
}

/// The serial behind an offer, once.
pub(crate) fn take_offer(id: &str) -> Option<String> {
    offers().current.take_if(|(i, _)| i == id).map(|(_, serial)| serial)
}
