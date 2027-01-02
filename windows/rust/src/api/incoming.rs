//! Phone -> PC handoff: screenshots taken on the phone, and links/text/files shared to this PC.
//! Content stays in memory until the user saves it.

use super::types::BridgeError;
use crate::core::{self, on_runtime, runtime};
use crate::frb_generated::StreamSink;
use conduit_ffi::{ScreenshotListener, ShareListener};
use conduit_host::received;
use std::sync::Arc;

#[derive(Clone, PartialEq, Eq)]
pub struct Screenshot {
    pub offline: bool,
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

impl std::fmt::Debug for Screenshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Screenshot").field("offline", &self.offline).field("size_bytes", &self.size_bytes).finish_non_exhaustive()
    }
}

struct ShotForwarder(StreamSink<Screenshot>);

impl ScreenshotListener for ShotForwarder {
    fn on_screenshot(&self, update: conduit_ffi::ScreenshotUpdate) {
        let s = match update {
            conduit_ffi::ScreenshotUpdate::Screenshot { screenshot: s } => Screenshot {
                offline: false,
                media_id: s.media_id,
                vfs_path: s.vfs_path,
                name: s.name,
                mime: s.mime,
                size_bytes: s.size_bytes,
                width: s.width,
                height: s.height,
                taken_ms: s.taken_ms,
                preview_jpeg: s.preview_jpeg,
            },
            conduit_ffi::ScreenshotUpdate::Offline => Screenshot {
                offline: true,
                media_id: 0,
                vfs_path: String::new(),
                name: String::new(),
                mime: String::new(),
                size_bytes: 0,
                width: 0,
                height: 0,
                taken_ms: 0,
                preview_jpeg: vec![],
            },
        };
        let _ = self.0.add(s);
    }
}

pub async fn set_screenshot_handoff(enabled: bool) -> Result<(), BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.set_screenshot_handoff(enabled).await }).await
}

pub fn watch_screenshots(sink: StreamSink<Screenshot>) -> Result<(), BridgeError> {
    let c = core::client()?;
    let sub = c.subscribe_screenshots(Arc::new(ShotForwarder(sink)));
    core::lock()?.replace_sub("screenshots", sub);
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareKind {
    Url,
    Text,
    Files,
    Clipboard,
    Offline,
}

#[derive(Clone, PartialEq, Eq)]
pub struct SharedFile {
    pub name: String,
    pub mime: String,
    pub size_bytes: u64,
}

/// `text` holds the URL / text / clipboard text; `files` for `Files`.
#[derive(Clone, PartialEq, Eq)]
pub struct IncomingShare {
    pub kind: ShareKind,
    pub share_id: u64,
    pub text: String,
    pub files: Vec<SharedFile>,
}

impl std::fmt::Debug for IncomingShare {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IncomingShare").field("kind", &self.kind).field("files", &self.files.len()).finish_non_exhaustive()
    }
}

struct ShareForwarder(StreamSink<IncomingShare>);

impl ShareListener for ShareForwarder {
    fn on_share(&self, update: conduit_ffi::ShareUpdate) {
        use conduit_ffi::ShareUpdate as U;
        let s = match update {
            U::Url { share_id, url } => IncomingShare { kind: ShareKind::Url, share_id, text: url, files: vec![] },
            U::Text { share_id, text } => IncomingShare { kind: ShareKind::Text, share_id, text, files: vec![] },
            U::Clipboard { share_id, text } => IncomingShare { kind: ShareKind::Clipboard, share_id, text, files: vec![] },
            U::Files { share_id, files } => IncomingShare {
                kind: ShareKind::Files,
                share_id,
                text: String::new(),
                files: files.into_iter().map(|f| SharedFile { name: f.name, mime: f.mime, size_bytes: f.size_bytes }).collect(),
            },
            U::Offline => IncomingShare { kind: ShareKind::Offline, share_id: 0, text: String::new(), files: vec![] },
        };
        let _ = self.0.add(s);
    }
}

pub fn watch_shares(sink: StreamSink<IncomingShare>) -> Result<(), BridgeError> {
    let c = core::client()?;
    let sub = c.subscribe_shares(Arc::new(ShareForwarder(sink)));
    core::lock()?.replace_sub("shares", sub);
    Ok(())
}

/// Saves file `index` of a share to `local_path` (absolute, must not exist); checks the size.
pub async fn download_shared(share_id: u64, index: u16, local_path: String, expected_size: u64) -> Result<u64, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.handoff_download_shared(share_id, index, local_path, expected_size).await }).await
}

/// Saves file `index` of a share to `Downloads\Conduit`, under a safe and free name, with the Mark-of-the-Web.
pub async fn save_shared(share_id: u64, index: u16, name: String, expected_size: u64) -> Result<(), BridgeError> {
    let c = core::client()?;
    runtime()?
        .spawn(async move {
            let dir = received::folder().ok_or(received::ReceiveError::NoFolder)?;
            let arriving = received::Arriving::for_folder(&dir)?;
            c.handoff_download_shared(share_id, index, arriving.path().to_string_lossy().into_owned(), expected_size).await?;
            arriving.place(&dir, &name)?;
            Ok(())
        })
        .await
        .map_err(|_| BridgeError::platform("task failed"))?
}

/// Saves text from the phone as a file in `Downloads\Conduit`.
pub fn save_shared_text(name: String, text: String) -> Result<(), BridgeError> {
    let dir = received::folder().ok_or(received::ReceiveError::NoFolder)?;
    let arriving = received::Arriving::for_folder(&dir)?;
    arriving.write_text(&text)?;
    arriving.place(&dir, &name)?;
    Ok(())
}

pub async fn release_shared(share_id: u64) -> Result<(), BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.handoff_release_shared(share_id).await }).await
}
