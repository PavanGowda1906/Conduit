//! Wireless share / open handoff exports. URLs, text, clipboard text, file names and file bytes
//! pass through memory (or the caller-chosen download path) only and are never logged.

use crate::{ConduitClient, ConduitError};
use conduit_protocol::{ShareContent, ShareEvent};
use conduit_transport::{ShareFeed, ShareUpdate as WireUpdate};
use conduit_vfs::{BoxFuture, RemoveOnDrop, Window};
use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;
use tokio::io::AsyncWriteExt;

/// Download chunk size; well below the 4 MiB protocol cap and the 9 MiB frame cap.
const DOWNLOAD_CHUNK: u32 = 2 * 1024 * 1024;
/// `handoff.read_shared` requests in flight during a share download.
const DOWNLOAD_WINDOW: usize = 2;

/// R-18: a full disk is a kind Swift can match; other local errors keep their kind's text.
fn fs_err(e: std::io::Error) -> ConduitError {
    match e.kind() {
        std::io::ErrorKind::StorageFull => ConduitError::StorageFull,
        kind => ConduitError::FileSystem { message: kind.to_string() },
    }
}

fn read_shared(
    handle: &conduit_transport::TransportHandle,
    share_id: u64,
    index: u16,
    offset: u64,
    length: u32,
) -> BoxFuture<'_, Result<Vec<u8>, ConduitError>> {
    Box::pin(async move { Ok(handle.handoff_read_shared(share_id, index, offset, length).await?) })
}

/// Copies exactly `expected` bytes of a staged share into `out`, `DOWNLOAD_WINDOW` reads in
/// flight. Chunks are requested at fixed offsets below `expected`, then one probe at `expected`
/// must come back empty; a wrong-length chunk or a non-empty probe means the file is not the
/// announced size (`Conflict`). Never reads past `expected` (the phone rejects offsets past the
/// end).
async fn pull_shared<'r, R, W>(read: R, expected: u64, out: &mut W, mut advance: impl FnMut(u64)) -> Result<u64, ConduitError>
where
    R: Fn(u64, u32) -> BoxFuture<'r, Result<Vec<u8>, ConduitError>>,
    W: tokio::io::AsyncWrite + Unpin,
{
    let mut window: Window<'r, Result<Vec<u8>, ConduitError>> = Window::new(DOWNLOAD_WINDOW);
    let mut lens: VecDeque<u64> = VecDeque::with_capacity(DOWNLOAD_WINDOW);
    let mut next = 0u64;
    let mut probed = false;
    let mut done = 0u64;
    loop {
        while !window.is_full() && !probed {
            if next < expected {
                let len = (expected - next).min(u64::from(DOWNLOAD_CHUNK));
                window.push(read(next, len as u32)).await;
                lens.push_back(len);
                next += len;
            } else {
                window.push(read(expected, DOWNLOAD_CHUNK)).await;
                lens.push_back(0);
                probed = true;
            }
        }
        let (Some(got), Some(len)) = (window.next().await, lens.pop_front()) else { break };
        let chunk = got?;
        if chunk.len() as u64 != len {
            return Err(ConduitError::Conflict);
        }
        if len == 0 {
            break; // the probe at `expected` found the end
        }
        out.write_all(&chunk).await.map_err(fs_err)?;
        done += len;
        advance(len);
    }
    out.flush().await.map_err(fs_err)?;
    Ok(done)
}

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
    task: crate::FeedTask,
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
        let task = self.spawn_feed(feed);
        Arc::new(ShareSubscription { task })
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
                .map_err(fs_err)?;
            // Removes the partial file on any failure, including a cancelled caller.
            let mut partial = RemoveOnDrop::new(local.clone());
            let read = |offset, length| read_shared(&handle, share_id, index, offset, length);
            let n = pull_shared(read, expected_size, &mut file, |n| progress.advance(n)).await?;
            drop(file);
            partial.disarm();
            progress.finish();
            Ok(n)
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

    /// Mock phone share: serves `data`, rejects offsets past the end like `ShareStaging.read`,
    /// records request offsets and the peak number of reads in flight.
    struct MockShare {
        data: Vec<u8>,
        fail_at: Option<u64>,
        offsets: std::sync::Mutex<Vec<u64>>,
        live: std::sync::atomic::AtomicUsize,
        peak: std::sync::atomic::AtomicUsize,
    }

    impl MockShare {
        fn new(data: Vec<u8>) -> Self {
            Self { data, fail_at: None, offsets: Default::default(), live: Default::default(), peak: Default::default() }
        }

        fn read(&self, offset: u64, length: u32) -> BoxFuture<'_, Result<Vec<u8>, ConduitError>> {
            use std::sync::atomic::Ordering::SeqCst;
            Box::pin(async move {
                self.offsets.lock().expect("offsets").push(offset);
                let now = self.live.fetch_add(1, SeqCst) + 1;
                self.peak.fetch_max(now, SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(2)).await;
                self.live.fetch_sub(1, SeqCst);
                if self.fail_at == Some(offset) {
                    return Err(ConduitError::NotFound);
                }
                let size = self.data.len() as u64;
                if offset > size {
                    return Err(ConduitError::FileSystem { message: "offset past end".into() });
                }
                let end = (offset + u64::from(length)).min(size);
                Ok(self.data[offset as usize..end as usize].to_vec())
            })
        }
    }

    fn pattern(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 7 % 253) as u8).collect()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn share_download_pipelines_and_is_byte_identical() {
        let data = pattern(DOWNLOAD_CHUNK as usize * 3 + 11);
        let phone = MockShare::new(data.clone());
        let mut out = Vec::new();
        let mut progress = 0u64;
        let n = pull_shared(|o, l| phone.read(o, l), data.len() as u64, &mut out, |b| progress += b).await.expect("pull");
        assert_eq!((n, progress), (data.len() as u64, data.len() as u64));
        assert!(out == data, "byte-identical");
        let c = u64::from(DOWNLOAD_CHUNK);
        assert_eq!(*phone.offsets.lock().expect("o"), vec![0, c, 2 * c, 3 * c, data.len() as u64], "ends with one probe");
        assert_eq!(phone.peak.load(std::sync::atomic::Ordering::SeqCst), DOWNLOAD_WINDOW);

        let empty = MockShare::new(Vec::new());
        let mut out = Vec::new();
        assert_eq!(pull_shared(|o, l| empty.read(o, l), 0, &mut out, |_| {}).await.expect("empty"), 0);
    }

    #[tokio::test]
    async fn share_download_rejects_size_mismatch_and_stops_on_errors() {
        let data = pattern(DOWNLOAD_CHUNK as usize + 5);
        let size = data.len() as u64;
        let phone = MockShare::new(data);
        let mut out = Vec::new();
        assert!(matches!(pull_shared(|o, l| phone.read(o, l), size - 1, &mut out, |_| {}).await, Err(ConduitError::Conflict)), "bigger than announced");
        let mut out = Vec::new();
        assert!(matches!(pull_shared(|o, l| phone.read(o, l), size + 1, &mut out, |_| {}).await, Err(ConduitError::Conflict)), "smaller than announced");

        let mut failing = MockShare::new(pattern(DOWNLOAD_CHUNK as usize * 4));
        failing.fail_at = Some(u64::from(DOWNLOAD_CHUNK));
        let mut out = Vec::new();
        let r = pull_shared(|o, l| failing.read(o, l), failing.data.len() as u64, &mut out, |_| {}).await;
        assert!(matches!(r, Err(ConduitError::NotFound)));
        assert_eq!(out.len(), DOWNLOAD_CHUNK as usize, "only the chunk before the error was written");
        assert!(failing.offsets.lock().expect("o").len() <= 3, "no reads issued after the failure");
    }

    #[test]
    fn remove_on_drop_cleans_partial_files() {
        let dir = std::env::temp_dir().join(format!("conduit-share-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let (a, b) = (dir.join("a.part"), dir.join("b.done"));
        std::fs::write(&a, b"x").expect("a");
        std::fs::write(&b, b"x").expect("b");
        drop(RemoveOnDrop::new(a.clone()));
        let mut keep = RemoveOnDrop::new(b.clone());
        keep.disarm();
        drop(keep);
        assert!(!a.exists() && b.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
