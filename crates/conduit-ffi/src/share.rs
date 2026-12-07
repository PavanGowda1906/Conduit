//! Wireless share / open handoff exports. URLs, text, clipboard text, file names and file bytes
//! pass through memory (or the caller-chosen download path) only and are never logged.

use crate::{ConduitClient, ConduitError};
use conduit_protocol::{ShareContent, ShareEvent};
use conduit_transport::{ShareFeed, ShareUpdate as WireUpdate};
use std::fmt;
use std::sync::Arc;
use tokio::io::AsyncWriteExt;

/// Download chunk size; well below the 4 MiB protocol cap and the 9 MiB frame cap.
const DOWNLOAD_CHUNK: u32 = 2 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct SharedFileInfo {
    pub name: String,
    pub mime: String,
    pub size_bytes: u64,
}

impl fmt::Debug for SharedFileInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedFileInfo").field("size_bytes", &self.size_bytes).finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ShareUpdate {
    Url { share_id: u64, url: String },
    Text { share_id: u64, text: String },
    Files { share_id: u64, files: Vec<SharedFileInfo> },
    /// The phone pushed its clipboard (Quick Settings tile / notification action).
    Clipboard { share_id: u64, text: String },
    /// The tunnel dropped; staged files on the phone are no longer reachable.
    Offline,
}

impl fmt::Debug for ShareUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Url { .. } => f.write_str("ShareUpdate::Url"),
            Self::Text { .. } => f.write_str("ShareUpdate::Text"),
            Self::Files { files, .. } => write!(f, "ShareUpdate::Files(count={})", files.len()),
            Self::Clipboard { .. } => f.write_str("ShareUpdate::Clipboard"),
            Self::Offline => f.write_str("ShareUpdate::Offline"),
        }
    }
}

impl From<WireUpdate> for ShareUpdate {
    fn from(u: WireUpdate) -> Self {
        match u {
            WireUpdate::Offline => Self::Offline,
            WireUpdate::Share(ShareEvent { share_id, content }) => match content {
                ShareContent::Url(url) => Self::Url { share_id, url },
                ShareContent::Text(text) => Self::Text { share_id, text },
                ShareContent::Clipboard(text) => Self::Clipboard { share_id, text },
                ShareContent::Files(files) => Self::Files {
                    share_id,
                    files: files
                        .into_iter()
                        .map(|f| SharedFileInfo { name: f.name, mime: f.mime, size_bytes: f.size_bytes })
                        .collect(),
                },
            },
        }
    }
}

/// Receives phone shares in order on a background thread.
#[uniffi::export(with_foreign)]
pub trait ShareListener: Send + Sync {
    fn on_share(&self, update: ShareUpdate);
}

#[derive(uniffi::Object)]
pub struct ShareSubscription {
    task: tokio::task::AbortHandle,
}

#[uniffi::export]
impl ShareSubscription {
    pub fn cancel(&self) {
        self.task.abort();
    }
}

#[uniffi::export]
impl ConduitClient {
    /// Streams `handoff.share` pushes and tunnel drops for as long as the subscription lives.
    pub fn subscribe_shares(&self, listener: Arc<dyn ShareListener>) -> Arc<ShareSubscription> {
        let feed = ShareFeed::run(self.handle().clone(), move |u| listener.on_share(u.into()));
        let task = match self.runtime() {
            Some(rt) => rt.spawn(feed),
            None => tokio::spawn(async {}),
        };
        Arc::new(ShareSubscription { task: task.abort_handle() })
    }

    /// Opens an `http`/`https` URL on the phone. Other schemes are rejected before sending.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn handoff_open_url(&self, url: String) -> Result<(), ConduitError> {
        Ok(self.handle().handoff_open_url(&url).await?)
    }

    /// Opens a file the Mac wrote below `/Download/Conduit/` on the phone.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn handoff_open_file(&self, vfs_path: String) -> Result<(), ConduitError> {
        Ok(self.handle().handoff_open_file(&vfs_path).await?)
    }

    /// Pulls file `index` of a phone share into `local_path` (absolute, must not exist yet) and
    /// checks the byte count against `expected_size`. A partial file is removed on any failure.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn handoff_download_shared(
        &self,
        share_id: u64,
        index: u16,
        local_path: String,
        expected_size: u64,
    ) -> Result<u64, ConduitError> {
        let local = crate::files::local_path(&local_path)?;
        let handle = self.handle().clone();
        let transfers = Arc::clone(&self.transfers);
        self.on_runtime(async move {
            // The share's chunks are served by one phone session: never switch routes mid-file.
            let _busy = handle.busy_guard();
            let mut progress = transfers.begin(conduit_vfs::TransferDirection::ToMac, &local_path, expected_size);
            let mut file = tokio::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&local)
                .await
                .map_err(|e| ConduitError::FileSystem { message: e.kind().to_string() })?;
            let result: Result<u64, ConduitError> = async {
                let mut offset = 0u64;
                loop {
                    let chunk = handle.handoff_read_shared(share_id, index, offset, DOWNLOAD_CHUNK).await?;
                    if chunk.is_empty() {
                        break;
                    }
                    offset = offset.saturating_add(chunk.len() as u64);
                    if offset > expected_size {
                        return Err(ConduitError::Conflict);
                    }
                    file.write_all(&chunk)
                        .await
                        .map_err(|e| ConduitError::FileSystem { message: e.kind().to_string() })?;
                    progress.advance(chunk.len() as u64);
                }
                file.flush().await.map_err(|e| ConduitError::FileSystem { message: e.kind().to_string() })?;
                if offset != expected_size {
                    return Err(ConduitError::Conflict);
                }
                progress.finish();
                Ok(offset)
            }
            .await;
            drop(file);
            if result.is_err() {
                let _ = tokio::fs::remove_file(&local).await;
            }
            result
        })
        .await
    }

    /// Lets the phone delete the staged files of a share. Best effort; errors are reported.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn handoff_release_shared(&self, share_id: u64) -> Result<(), ConduitError> {
        Ok(self.handle().handoff_release_shared(share_id).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_protocol::SharedFile;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn exported_types_are_thread_safe_and_redacted() {
        assert_send_sync::<ShareSubscription>();
        assert_send_sync::<ShareUpdate>();
        let url = ShareUpdate::Url { share_id: 1, url: "https://secret.example".into() };
        let clip = ShareUpdate::Clipboard { share_id: 1, text: "hunter2".into() };
        let dbg = format!("{url:?}{clip:?}{:?}", SharedFileInfo { name: "pw.txt".into(), mime: "a/b".into(), size_bytes: 1 });
        assert!(!dbg.contains("secret") && !dbg.contains("hunter2") && !dbg.contains("pw.txt"), "{dbg}");
    }

    #[test]
    fn wire_updates_convert_flat() {
        let files = WireUpdate::Share(ShareEvent {
            share_id: 4,
            content: ShareContent::Files(vec![SharedFile { name: "a".into(), mime: "b/c".into(), size_bytes: 3 }]),
        });
        assert_eq!(
            ShareUpdate::from(files),
            ShareUpdate::Files {
                share_id: 4,
                files: vec![SharedFileInfo { name: "a".into(), mime: "b/c".into(), size_bytes: 3 }]
            }
        );
        assert_eq!(ShareUpdate::from(WireUpdate::Offline), ShareUpdate::Offline);
    }

    #[test]
    fn calls_fail_offline_and_reject_bad_input() {
        let c = ConduitClient::new(vec![7; 32], 27777, None, None).expect("client");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
        rt.block_on(async {
            assert!(matches!(c.handoff_open_url("https://a.b".into()).await, Err(ConduitError::NotConnected)));
            assert!(c.handoff_open_url("javascript:1".into()).await.is_err());
            assert!(matches!(
                c.handoff_download_shared(1, 0, "relative".into(), 1).await,
                Err(ConduitError::InvalidArgument { .. })
            ));
        });
    }
}
