//! Screenshot handoff RPC and the `handoff.screenshot` push feed.

use crate::error::TransportError;
use crate::manager::TransportHandle;
use crate::session_feed::{run_session_feed, SessionDown, SessionFeed};
use conduit_protocol::handoff::{encode_screenshot_watch, METHOD_HANDOFF_SET_SCREENSHOT_WATCH};
use conduit_protocol::rpc::STATUS_OK;
use conduit_protocol::{Push, ScreenshotEvent};

impl TransportHandle {
    /// Turns the phone's screenshot watcher on or off. The desired state is remembered so the feed
    /// can re-arm it after a reconnect.
    pub async fn set_screenshot_handoff(&self, enabled: bool) -> Result<(), TransportError> {
        self.call_screenshot_watch(enabled).await?;
        self.remember_screenshot_handoff(enabled);
        Ok(())
    }

    async fn call_screenshot_watch(&self, enabled: bool) -> Result<(), TransportError> {
        let resp = self.call(METHOD_HANDOFF_SET_SCREENSHOT_WATCH, encode_screenshot_watch(enabled)).await?;
        if resp.status == STATUS_OK {
            Ok(())
        } else {
            Err(TransportError::Remote(resp.status))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenshotUpdate {
    /// A finalized screenshot was discovered on the phone.
    Screenshot(ScreenshotEvent),
    /// The tunnel left `Active`; the phone has stopped watching.
    Offline,
}

/// Forwards `handoff.screenshot` pushes and re-arms the phone watcher on every reconnect when the
/// computer still wants screenshots. Malformed or unrelated pushes are ignored and never logged.
pub struct ScreenshotFeed;

impl ScreenshotFeed {
    /// Runs until the transport is gone. `sink` is called on the feed task, in event order.
    pub async fn run<F>(handle: TransportHandle, sink: F)
    where
        F: FnMut(ScreenshotUpdate) + Send,
    {
        run_session_feed(handle, Screenshots { sink }).await;
    }
}

struct Screenshots<F> {
    sink: F,
}

impl<F: FnMut(ScreenshotUpdate) + Send> SessionFeed for Screenshots<F> {
    /// The phone forgets the watch with its session: re-arm it on every new one (a reconnect or
    /// a Wi-Fi -> USB swap) while the computer still wants screenshots.
    async fn up(&mut self, handle: &TransportHandle) {
        if handle.screenshot_handoff_enabled() {
            // Best effort: the next session or a user toggle retries.
            let _ = handle.call_screenshot_watch(true).await;
        }
    }

    fn down(&mut self, _handle: &TransportHandle, why: SessionDown) {
        if why == SessionDown::Left {
            (self.sink)(ScreenshotUpdate::Offline);
        }
    }

    async fn push(&mut self, _handle: &TransportHandle, p: &Push) {
        if let Ok(Some(ev)) = ScreenshotEvent::from_push(p) {
            (self.sink)(ScreenshotUpdate::Screenshot(ev));
        }
    }

    /// Screenshots are one-shot: a lagged receiver simply misses the preview.
    async fn lagged(&mut self, _handle: &TransportHandle) {}
}

// ---------------------------------------------------------------------------------------------
// Wireless share / open handoff (phone share sheet + clipboard push, Mac -> phone open).
// ---------------------------------------------------------------------------------------------

use conduit_protocol::share::{
    encode_open_file, encode_open_url, encode_release_shared,
    METHOD_HANDOFF_OPEN_FILE, METHOD_HANDOFF_OPEN_URL, METHOD_HANDOFF_READ_SHARED, METHOD_HANDOFF_RELEASE_SHARED,
};
use conduit_protocol::{ReadSharedRequest, ShareEvent};

impl TransportHandle {
    /// Asks the phone to open an `http`/`https` URL. Anything else is rejected before sending.
    pub async fn handoff_open_url(&self, url: &str) -> Result<(), TransportError> {
        let body = encode_open_url(url).map_err(TransportError::Protocol)?;
        self.call_ok(METHOD_HANDOFF_OPEN_URL, body).await.map(|_| ())
    }

    /// Asks the phone to open a file previously written below `/Download/Conduit/`.
    pub async fn handoff_open_file(&self, vfs_path: &str) -> Result<(), TransportError> {
        let body = encode_open_file(vfs_path).map_err(TransportError::Protocol)?;
        self.call_ok(METHOD_HANDOFF_OPEN_FILE, body).await.map(|_| ())
    }

    /// Reads up to `length` bytes of a file the phone staged for a share. An empty result means
    /// end of file.
    pub async fn handoff_read_shared(
        &self,
        share_id: u64,
        index: u16,
        offset: u64,
        length: u32,
    ) -> Result<Vec<u8>, TransportError> {
        let body = ReadSharedRequest { share_id, index, offset, length }
            .encode()
            .map_err(TransportError::Protocol)?;
        self.call_ok(METHOD_HANDOFF_READ_SHARED, body).await
    }

    /// Tells the phone it may delete the staged files of a share.
    pub async fn handoff_release_shared(&self, share_id: u64) -> Result<(), TransportError> {
        self.call_ok(METHOD_HANDOFF_RELEASE_SHARED, encode_release_shared(share_id)).await.map(|_| ())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareUpdate {
    /// The phone shared a URL, text, files or pushed its clipboard.
    Share(ShareEvent),
    /// The tunnel left `Active`; staged files on the phone are no longer reachable.
    Offline,
}

/// Forwards `handoff.share` pushes. Malformed or unrelated pushes are dropped silently and never
/// logged.
pub struct ShareFeed;

impl ShareFeed {
    pub async fn run<F>(handle: TransportHandle, sink: F)
    where
        F: FnMut(ShareUpdate) + Send,
    {
        run_session_feed(handle, Shares { sink }).await;
    }
}

struct Shares<F> {
    sink: F,
}

impl<F: FnMut(ShareUpdate) + Send> SessionFeed for Shares<F> {
    async fn up(&mut self, _handle: &TransportHandle) {}

    fn down(&mut self, _handle: &TransportHandle, why: SessionDown) {
        if why == SessionDown::Left {
            (self.sink)(ShareUpdate::Offline);
        }
    }

    async fn push(&mut self, _handle: &TransportHandle, p: &Push) {
        if let Ok(Some(ev)) = ShareEvent::from_push(p) {
            (self.sink)(ShareUpdate::Share(ev));
        }
    }

    /// A missed share cannot be fetched again; nothing to repair.
    async fn lagged(&mut self, _handle: &TransportHandle) {}
}
