//! Screenshot handoff exports (Slice 7.1). Previews pass through memory only and are never logged.

use crate::{ConduitClient, ConduitError};
use conduit_protocol::ScreenshotEvent as WireScreenshot;
use conduit_transport::{ScreenshotFeed, ScreenshotUpdate as WireUpdate};
use std::fmt;
use std::sync::Arc;

/// A finalized phone screenshot. `preview_jpeg` is at most 64 KiB; the full-resolution file is
/// fetched separately through the VFS.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct ScreenshotInfo {
    pub media_id: u64,
    pub vfs_path: String,
    pub name: String,
    pub mime: String,
    pub size_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub taken_ms: i64,
    pub preview_jpeg: Vec<u8>,
}

impl fmt::Debug for ScreenshotInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScreenshotInfo")
            .field("media_id", &self.media_id)
            .field("size_bytes", &self.size_bytes)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("preview_len", &self.preview_jpeg.len())
            .finish_non_exhaustive()
    }
}

impl From<WireScreenshot> for ScreenshotInfo {
    fn from(s: WireScreenshot) -> Self {
        Self {
            media_id: s.media_id,
            vfs_path: s.vfs_path,
            name: s.name,
            mime: s.mime,
            size_bytes: s.size_bytes,
            width: s.width,
            height: s.height,
            taken_ms: s.taken_ms,
            preview_jpeg: s.preview_jpeg,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ScreenshotUpdate {
    Screenshot { screenshot: ScreenshotInfo },
    /// The tunnel dropped; the phone has stopped watching.
    Offline,
}

impl From<WireUpdate> for ScreenshotUpdate {
    fn from(u: WireUpdate) -> Self {
        match u {
            WireUpdate::Screenshot(s) => Self::Screenshot { screenshot: s.into() },
            WireUpdate::Offline => Self::Offline,
        }
    }
}

/// Receives screenshot events in order on a background thread.
#[uniffi::export(with_foreign)]
pub trait ScreenshotListener: Send + Sync {
    fn on_screenshot(&self, update: ScreenshotUpdate);
}

#[derive(uniffi::Object)]
pub struct ScreenshotSubscription {
    task: tokio::task::AbortHandle,
}

#[uniffi::export]
impl ScreenshotSubscription {
    pub fn cancel(&self) {
        self.task.abort();
    }
}

#[uniffi::export]
impl ConduitClient {
    /// Turns phone screenshot handoff on or off. The transport re-arms the watcher automatically
    /// after every reconnect while enabled.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn set_screenshot_handoff(&self, enabled: bool) -> Result<(), ConduitError> {
        Ok(self.handle().set_screenshot_handoff(enabled).await?)
    }

    /// Streams `handoff.screenshot` pushes and tunnel drops for as long as the subscription lives.
    pub fn subscribe_screenshots(&self, listener: Arc<dyn ScreenshotListener>) -> Arc<ScreenshotSubscription> {
        let feed = ScreenshotFeed::run(self.handle().clone(), move |u| listener.on_screenshot(u.into()));
        let task = match self.runtime() {
            Some(rt) => rt.spawn(feed),
            None => tokio::spawn(async {}),
        };
        Arc::new(ScreenshotSubscription { task: task.abort_handle() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    fn sample() -> WireScreenshot {
        WireScreenshot {
            media_id: 7,
            vfs_path: "/Pictures/Screenshots/a.png".into(),
            name: "a.png".into(),
            mime: "image/png".into(),
            size_bytes: 10,
            width: 100,
            height: 200,
            taken_ms: 1,
            preview_jpeg: vec![0xFF, 0xD8, 0xFF, 0xE0, 0xFF, 0xD9],
        }
    }

    #[test]
    fn exported_types_are_thread_safe_and_redacted() {
        assert_send_sync::<ScreenshotSubscription>();
        assert_send_sync::<ScreenshotUpdate>();
        assert_send_sync::<ScreenshotInfo>();
        let info = ScreenshotInfo::from(sample());
        let dbg = format!("{:?}", info);
        assert!(!dbg.contains("Screenshots") && !dbg.contains("a.png") && !dbg.contains("image/png"));
    }

    #[test]
    fn update_conversion_keeps_preview_only() {
        assert_eq!(
            ScreenshotUpdate::from(WireUpdate::Screenshot(sample())),
            ScreenshotUpdate::Screenshot { screenshot: ScreenshotInfo::from(sample()) }
        );
        assert_eq!(ScreenshotUpdate::from(WireUpdate::Offline), ScreenshotUpdate::Offline);
    }

    #[test]
    fn calls_fail_offline() {
        let c = ConduitClient::new(vec![7; 32], 27777, None, None).expect("client");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
        rt.block_on(async {
            assert!(matches!(c.set_screenshot_handoff(true).await, Err(ConduitError::NotConnected)));
        });
    }
}
