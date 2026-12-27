//! Zero-click USB pairing exports: a USB phone watcher that runs before any pairing exists, and
//! `pair_over_usb` ("trust this computer": the authorized adb cable is the trust step). The
//! pairing token and session key are never logged.

use crate::pairing::PairedCredentials;
use crate::{ConduitError, NewUsbPhone, NewUsbPhoneListener, StateSubscription, UsbPhonePresence, UsbPresenceListener};
use conduit_transport::{AdbCliHooks, HookError, NewPhone, TransportError, UsbPresence, UsbWatch};
use std::sync::Arc;
use tokio::runtime::Runtime;
use tokio::sync::watch;

/// Why a USB pairing did not happen, in terms the Mac can act on.
fn map_usb_pair_err(e: TransportError) -> ConduitError {
    match e {
        TransportError::PhoneOff => ConduitError::PermissionDenied { reason: "phone_off".into() },
        TransportError::PhonePaused => ConduitError::PermissionDenied { reason: "phone_paused".into() },
        TransportError::Hook(HookError::Unsupported) => ConduitError::InvalidArgument { reason: "unsupported".into() },
        TransportError::Hook(HookError::InvalidArgument(what)) => ConduitError::InvalidArgument { reason: what.into() },
        other => other.into(),
    }
}

/// Pairs this Mac with the Conduit phone on USB `serial` (a serial the USB watcher reported)
/// without a QR code. Errors: `PermissionDenied{phone_off|phone_paused}` (the phone's user said
/// no; never retry on your own), `InvalidArgument{unsupported}` (the phone app predates USB
/// pairing), anything else is a transient adb or pairing failure.
#[uniffi::export(async_runtime = "tokio")]
pub async fn pair_over_usb(adb_path: String, serial: String, host_name: String) -> Result<PairedCredentials, ConduitError> {
    let creds = conduit_transport::pair_over_usb(&adb_path, &serial, AdbCliHooks::DEFAULT_PACKAGE, &host_name)
        .await
        .map_err(map_usb_pair_err)?;
    Ok(PairedCredentials {
        session_key: creds.session_key.to_vec(),
        peer_id: creds.peer_id.clone(),
        device_name: creds.device_name.clone(),
        sas_code: creds.sas_code.clone(),
    })
}

/// `adb track-devices` watcher for the Conduit phone that needs no pairing (a `ConduitClient`
/// needs a session key, so it cannot watch for the first plug-in). Same resolution rules as the
/// client's watcher: one verified `model:` USB device with the companion installed, never TCP,
/// mDNS or bridge serials. Stop it (or drop it) once a client exists.
#[derive(uniffi::Object)]
pub struct UsbPhoneWatcher {
    runtime: Option<Runtime>,
    watch: UsbWatch,
    rx: watch::Receiver<UsbPresence>,
    news: watch::Receiver<NewPhone>,
}

#[uniffi::export]
impl UsbPhoneWatcher {
    #[uniffi::constructor]
    pub fn new(adb_path: String) -> Result<Arc<Self>, ConduitError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("conduit-usb-watch")
            .enable_all()
            .build()
            .map_err(|e| ConduitError::Transport { message: e.to_string() })?;
        let (tx, rx) = conduit_transport::presence_channel();
        let (news_tx, news) = watch::channel(NewPhone::Unknown);
        let watch = {
            let _guard = runtime.enter();
            conduit_transport::spawn_adb_new_phone_watch(adb_path, AdbCliHooks::DEFAULT_PACKAGE.to_owned(), tx, news_tx)
        };
        Ok(Arc::new(Self { runtime: Some(runtime), watch, rx, news }))
    }

    pub fn presence(&self) -> UsbPhonePresence {
        UsbPhonePresence::from(&*self.rx.borrow())
    }

    /// Streams presence (current value first) until cancelled, stopped or dropped.
    pub fn subscribe(&self, listener: Arc<dyn UsbPresenceListener>) -> Arc<StateSubscription> {
        let mut rx = self.rx.clone();
        let fut = async move {
            let first = UsbPhonePresence::from(&*rx.borrow_and_update());
            listener.on_usb_presence(first);
            while rx.changed().await.is_ok() {
                let p = UsbPhonePresence::from(&*rx.borrow_and_update());
                listener.on_usb_presence(p);
            }
        };
        let task = crate::FeedTask::new(self.runtime.as_ref().map(|rt| rt.spawn(fut).abort_handle()));
        Arc::new(StateSubscription { task })
    }

    /// Streams what a phone that can't be used yet still needs (current value first), for the guide.
    pub fn subscribe_new_phone(&self, listener: Arc<dyn NewUsbPhoneListener>) -> Arc<StateSubscription> {
        let mut rx = self.news.clone();
        let fut = async move {
            let first = NewUsbPhone::from(&*rx.borrow_and_update());
            listener.on_new_usb_phone(first);
            while rx.changed().await.is_ok() {
                let p = NewUsbPhone::from(&*rx.borrow_and_update());
                listener.on_new_usb_phone(p);
            }
        };
        let task = crate::FeedTask::new(self.runtime.as_ref().map(|rt| rt.spawn(fut).abort_handle()));
        Arc::new(StateSubscription { task })
    }

    /// Kills the `adb track-devices` child now (synchronous, safe while the app quits).
    pub fn stop(&self) {
        self.watch.stop();
    }
}

impl Drop for UsbPhoneWatcher {
    fn drop(&mut self) {
        self.watch.stop();
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_background();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reason(e: ConduitError) -> String {
        match e {
            ConduitError::PermissionDenied { reason } => format!("denied:{reason}"),
            ConduitError::InvalidArgument { reason } => format!("invalid:{reason}"),
            other => format!("other:{other}"),
        }
    }

    #[test]
    fn refusals_map_to_stable_reasons() {
        assert_eq!(reason(map_usb_pair_err(TransportError::PhoneOff)), "denied:phone_off");
        assert_eq!(reason(map_usb_pair_err(TransportError::PhonePaused)), "denied:phone_paused");
        assert_eq!(reason(map_usb_pair_err(TransportError::Hook(HookError::Unsupported))), "invalid:unsupported");
        assert!(matches!(map_usb_pair_err(TransportError::Timeout), ConduitError::Timeout));
    }

    /// A missing adb reports Unknown and never crashes; stop and drop are safe in any order.
    #[test]
    fn watcher_without_adb_is_harmless() {
        let w = UsbPhoneWatcher::new("/nonexistent/conduit-test-adb".into()).expect("watcher");
        assert_ne!(w.presence().state, crate::UsbPhoneState::Present);
        w.stop();
        w.stop();
        drop(w);
    }

    #[test]
    fn rejects_bad_serial_without_running_adb() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
        let err = rt
            .block_on(pair_over_usb("false".into(), "1.2.3.4:5555".into(), "Mac".into()))
            .expect_err("must refuse");
        assert_eq!(reason(err), "invalid:serial");
    }
}
