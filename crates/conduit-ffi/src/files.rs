//! File system, media and Finder-mount exports (Slice 3).

use crate::{ConduitClient, ConduitError};
use conduit_protocol::vfs::{MAX_CHUNK, MAX_PAGE_LIMIT, MAX_SEARCH_RESULTS, MAX_THUMB_PX};
use conduit_protocol::{FileEntry, MediaCategory as WireCategory};
use conduit_vfs::{AbortOnDrop, TransferDirection as VfsDirection, TransferRecord, VfsBackend, VfsError};
use conduit_webdav::WebDavServer;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

impl From<VfsError> for ConduitError {
    fn from(e: VfsError) -> Self {
        match e {
            VfsError::NotFound => Self::NotFound,
            VfsError::Forbidden | VfsError::OutsideJail | VfsError::ProtectedRoot => {
                Self::PermissionDenied { reason: e.to_string() }
            }
            VfsError::InvalidPath => Self::InvalidArgument { reason: "invalid path".into() },
            VfsError::Conflict => Self::Conflict,
            VfsError::Unavailable => Self::NotConnected,
            VfsError::Timeout => Self::Timeout,
            VfsError::InsufficientStorage => Self::StorageFull,
            // R-18: transport kinds keep their own mapping (paused, off, focus, hook).
            VfsError::Transport(t) => t.into(),
            other => Self::FileSystem { message: other.to_string() },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FileItem {
    /// Virtual path; `/` is the phone's shared storage root.
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime_ms: i64,
    pub mime: String,
}

impl From<FileEntry> for FileItem {
    fn from(e: FileEntry) -> Self {
        Self { path: e.path, name: e.name, is_dir: e.is_dir, size: e.size, mtime_ms: e.mtime_ms, mime: e.mime }
    }
}

fn items(entries: Vec<FileEntry>) -> Vec<FileItem> {
    entries.into_iter().map(FileItem::from).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FileListPage {
    pub entries: Vec<FileItem>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct StorageInfo {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub free_bytes: u64,
    /// `MANAGE_EXTERNAL_STORAGE` granted on the phone; without it every file call is denied.
    pub all_files_access: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MediaCategory {
    Recent,
    Images,
    Videos,
    Audio,
    Documents,
    WhatsApp,
    Downloads,
}

impl From<MediaCategory> for WireCategory {
    fn from(c: MediaCategory) -> Self {
        match c {
            MediaCategory::Recent => Self::Recent,
            MediaCategory::Images => Self::Images,
            MediaCategory::Videos => Self::Videos,
            MediaCategory::Audio => Self::Audio,
            MediaCategory::Documents => Self::Documents,
            MediaCategory::WhatsApp => Self::WhatsApp,
            MediaCategory::Downloads => Self::Downloads,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MediaPage {
    pub entries: Vec<FileItem>,
    pub total_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Thumbnail {
    pub mime: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TransferDirection {
    ToMac,
    ToPhone,
}

impl From<TransferDirection> for VfsDirection {
    fn from(d: TransferDirection) -> Self {
        match d {
            TransferDirection::ToMac => VfsDirection::ToMac,
            TransferDirection::ToPhone => VfsDirection::ToPhone,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TransferItem {
    pub direction: TransferDirection,
    pub remote_path: String,
    pub local_path: String,
    pub bytes: u64,
    pub timestamp_ms: i64,
    pub succeeded: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TransferState {
    Running,
    Done,
    Failed,
}

/// A transfer running or just ended: polled by the Mac for progress bars and the speed graph.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ActiveTransferItem {
    pub id: u64,
    pub direction: TransferDirection,
    pub state: TransferState,
    /// File name only.
    pub name: String,
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub started_ms: i64,
    /// The link broke it, and it goes on once the phone is back (`vfs_transfer_waits`). Its state is `Running`.
    pub waiting: bool,
}

impl From<conduit_vfs::ActiveTransfer> for ActiveTransferItem {
    fn from(t: conduit_vfs::ActiveTransfer) -> Self {
        Self {
            id: t.id,
            direction: match t.direction {
                VfsDirection::ToMac => TransferDirection::ToMac,
                VfsDirection::ToPhone => TransferDirection::ToPhone,
            },
            state: match t.state {
                conduit_vfs::TransferState::Running => TransferState::Running,
                conduit_vfs::TransferState::Done => TransferState::Done,
                conduit_vfs::TransferState::Failed => TransferState::Failed,
            },
            name: t.name,
            total_bytes: t.total_bytes,
            done_bytes: t.done_bytes,
            started_ms: t.started_ms,
            waiting: t.waiting,
        }
    }
}

impl From<TransferRecord> for TransferItem {
    fn from(r: TransferRecord) -> Self {
        Self {
            direction: match r.direction {
                VfsDirection::ToMac => TransferDirection::ToMac,
                VfsDirection::ToPhone => TransferDirection::ToPhone,
            },
            remote_path: r.remote_path,
            local_path: r.local_path,
            bytes: r.bytes,
            timestamp_ms: r.timestamp_ms,
            succeeded: r.succeeded,
            error: r.error,
        }
    }
}

/// Where and how to reach the loopback WebDAV server. `auth_token` is the HTTP Basic password
/// for user [`WEBDAV_USERNAME`]; pass it to NetFS in memory and never log it.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct WebDavMount {
    pub port: u16,
    pub auth_token: String,
    /// Percent-encoded URL path to mount (`/Pixel%208/`); its last component is the volume name.
    pub mount_path: String,
    /// Sanitized volume name (also used as the mount-point folder name).
    pub volume_name: String,
}

impl std::fmt::Debug for WebDavMount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebDavMount")
            .field("port", &self.port)
            .field("mount_path", &self.mount_path)
            .field("volume_name", &self.volume_name)
            .finish_non_exhaustive()
    }
}

pub const WEBDAV_USERNAME: &str = conduit_webdav::USERNAME;

/// Upper bound for [`ConduitClient::vfs_read_file`] so a caller cannot ask for arbitrary memory.
pub const MAX_READ_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Basic-auth user name expected by the WebDAV server.
#[uniffi::export]
pub fn webdav_username() -> String {
    WEBDAV_USERNAME.to_owned()
}

pub(crate) fn local_path(p: &str) -> Result<PathBuf, ConduitError> {
    let path = PathBuf::from(p);
    if !path.is_absolute() || p.contains('\0') {
        return Err(ConduitError::InvalidArgument { reason: "local path must be absolute".into() });
    }
    Ok(path)
}

impl ConduitClient {
    /// The phone file system behind the shared 2 s directory cache, for Rust hosts that serve
    /// files themselves (the Linux FUSE mount). A plain method, not part of the UniFFI surface.
    pub fn vfs_backend(&self) -> Arc<conduit_vfs::CachingVfs> {
        Arc::clone(&self.vfs)
    }

    fn backend(&self) -> Arc<dyn VfsBackend> {
        Arc::clone(&self.vfs) as Arc<dyn VfsBackend>
    }

    /// Runs `fut` on the client's own runtime (transfers use `tokio::fs`). The task is aborted
    /// when the caller is dropped (a cancelled Swift task), so a cancelled transfer stops and
    /// releases its busy guard instead of running to the last byte. A panic inside still comes
    /// back as an error through the `JoinError`.
    pub(crate) async fn on_runtime<T, F>(&self, fut: F) -> Result<T, ConduitError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, ConduitError>> + Send + 'static,
    {
        match self.runtime() {
            Some(rt) => AbortOnDrop::new(rt.spawn(fut))
                .await
                .map_err(|_| ConduitError::Transport { message: "task failed".into() })?,
            None => Err(ConduitError::NotConnected),
        }
    }
}

#[uniffi::export]
impl ConduitClient {
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn vfs_list(&self, path: String, offset: u32, limit: u32) -> Result<FileListPage, ConduitError> {
        let b = self.backend();
        self.on_runtime(async move {
            let page = b.list(&path, offset, limit.clamp(1, MAX_PAGE_LIMIT)).await?;
            Ok(FileListPage { entries: items(page.entries), has_more: page.has_more })
        })
        .await
    }

    /// Searches the phone below `root` (`/` = all shared storage) for names containing `query`
    /// (case-insensitive), shallower folders first, at most `limit` (<= 500) entries. `has_more`
    /// means the phone stopped early (result cap or time budget). A phone app without
    /// `vfs.search` answers `NotFound` for `root == "/"`. The query is never logged.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn vfs_search(&self, root: String, query: String, limit: u32) -> Result<FileListPage, ConduitError> {
        let b = self.backend();
        self.on_runtime(async move {
            let page = b.search(&root, &query, limit.clamp(1, MAX_SEARCH_RESULTS)).await?;
            Ok(FileListPage { entries: items(page.entries), has_more: page.has_more })
        })
        .await
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn vfs_stat(&self, path: String) -> Result<FileItem, ConduitError> {
        let b = self.backend();
        self.on_runtime(async move { Ok(b.stat(&path).await?.into()) }).await
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn vfs_mkdir(&self, path: String) -> Result<(), ConduitError> {
        let b = self.backend();
        self.on_runtime(async move { Ok(b.mkdir(&path).await?) }).await
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn vfs_rename(&self, from: String, to: String, overwrite: bool) -> Result<(), ConduitError> {
        let b = self.backend();
        self.on_runtime(async move { Ok(b.rename(&from, &to, overwrite.into()).await?) }).await
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn vfs_delete(&self, path: String, recursive: bool) -> Result<(), ConduitError> {
        let b = self.backend();
        self.on_runtime(async move { Ok(b.delete(&path, recursive.into()).await?) }).await
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn vfs_storage_summary(&self) -> Result<StorageInfo, ConduitError> {
        let b = self.backend();
        self.on_runtime(async move {
            let s = b.storage_summary().await?;
            Ok(StorageInfo {
                total_bytes: s.total_bytes,
                used_bytes: s.used_bytes,
                free_bytes: s.free_bytes,
                all_files_access: s.all_files_access,
            })
        })
        .await
    }

    /// Streams phone `remote_path` into Mac `local_path` (absolute; replaced if it exists).
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn vfs_download_file(&self, remote_path: String, local_path: String) -> Result<u64, ConduitError> {
        let (b, h, local) = (self.backend(), Arc::clone(&self.transfers), self::local_path(&local_path)?);
        self.on_runtime(async move { Ok(conduit_vfs::download_file(b, &remote_path, &local, &h).await?) }).await
    }

    /// Reads a whole phone file into memory (at most `max_bytes`, capped at 16 MiB). Intended for
    /// small previews such as a screenshot copied to the Mac pasteboard; never logged.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn vfs_read_file(&self, remote_path: String, max_bytes: u32) -> Result<Vec<u8>, ConduitError> {
        let limit = u64::from(max_bytes).clamp(1, MAX_READ_FILE_BYTES);
        let b = self.backend();
        self.on_runtime(async move {
            let entry = b.stat(&remote_path).await?;
            if entry.is_dir {
                return Err(ConduitError::InvalidArgument { reason: "not a file".into() });
            }
            if entry.size > limit {
                return Err(ConduitError::InvalidArgument { reason: "file too large".into() });
            }
            let mut out = Vec::with_capacity(usize::try_from(entry.size).unwrap_or(0));
            let mut offset = 0u64;
            loop {
                let chunk = b.read(&remote_path, offset, u32::try_from(MAX_CHUNK).unwrap_or(u32::MAX)).await?;
                if chunk.total_size != entry.size {
                    return Err(ConduitError::Conflict);
                }
                out.extend_from_slice(&chunk.data);
                if out.len() as u64 > limit {
                    return Err(ConduitError::InvalidArgument { reason: "file too large".into() });
                }
                if chunk.eof {
                    break;
                }
                if chunk.data.is_empty() {
                    return Err(ConduitError::FileSystem { message: "short read".into() });
                }
                offset = offset.saturating_add(chunk.data.len() as u64);
            }
            if out.len() as u64 != entry.size {
                return Err(ConduitError::Conflict);
            }
            Ok(out)
        })
        .await
    }

    /// Streams Mac `local_path` to phone `remote_path` through a staged, atomic write.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn vfs_upload_file(&self, local_path: String, remote_path: String, overwrite: bool) -> Result<FileItem, ConduitError> {
        let (b, h, local) = (self.backend(), Arc::clone(&self.transfers), self::local_path(&local_path)?);
        self.on_runtime(async move { Ok(conduit_vfs::upload_file(b, &local, &remote_path, overwrite.into(), &h).await?.into()) })
            .await
    }

    /// Recent transfers, newest first (memory only).
    pub fn vfs_transfer_history(&self) -> Vec<TransferItem> {
        self.transfers.snapshot().into_iter().map(TransferItem::from).collect()
    }

    /// The app tries the copy of the file `name` again, which the link broke: its row waits instead of having failed,
    /// and the next try goes on in it. `vfs_transfer_settled` ends that.
    pub fn vfs_transfer_waits(&self, direction: TransferDirection, name: String) {
        self.transfers.wait(direction.into(), &name);
    }

    /// The copy that waited is over. Nothing happens if a later try has a row of its own.
    pub fn vfs_transfer_settled(&self, direction: TransferDirection, name: String, arrived: bool) {
        self.transfers.settle(direction.into(), &name, arrived);
    }

    /// Transfers in flight right now (file uploads, downloads and phone share pulls), oldest
    /// first. Cheap: one lock and a copy, safe to poll several times a second.
    pub fn vfs_active_transfers(&self) -> Vec<ActiveTransferItem> {
        self.transfers.active().into_iter().map(ActiveTransferItem::from).collect()
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn media_query(&self, category: MediaCategory, search: String, offset: u32, limit: u32) -> Result<MediaPage, ConduitError> {
        let b = self.backend();
        self.on_runtime(async move {
            let p = b.media_query(category.into(), &search, offset, limit.clamp(1, MAX_PAGE_LIMIT)).await?;
            Ok(MediaPage { entries: items(p.entries), total_count: p.total_count })
        })
        .await
    }

    /// JPEG thumbnail, at most `max_px` (<= 256) on the long edge and 64 KiB.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn media_thumbnail(&self, path: String, max_px: u16) -> Result<Thumbnail, ConduitError> {
        let b = self.backend();
        self.on_runtime(async move {
            let t = b.media_thumb(&path, max_px.clamp(16, MAX_THUMB_PX)).await?;
            Ok(Thumbnail { mime: t.mime, bytes: t.data })
        })
        .await
    }

    /// Starts (or returns) the loopback WebDAV server for Finder: its `127.0.0.1` port, the
    /// per-start Basic-auth token, and the URL path that makes macOS show `volume_name`.
    /// A stop/start cycle always yields a new token. While running, the first name is kept.
    pub fn start_webdav_mount_server(&self, volume_name: String) -> Result<WebDavMount, ConduitError> {
        let rt = self.runtime().ok_or(ConduitError::NotConnected)?;
        let mut slot = self.webdav.lock().map_err(|_| ConduitError::Transport { message: "lock poisoned".into() })?;
        let describe = |s: &WebDavServer| WebDavMount {
            port: s.port(),
            auth_token: s.auth_token().to_owned(),
            mount_path: s.mount_path(),
            volume_name: s.volume_name().to_owned(),
        };
        if let Some(s) = slot.as_ref() {
            return Ok(describe(s));
        }
        let server = WebDavServer::start_named(self.backend(), rt.handle(), &volume_name)
            .map_err(|e| ConduitError::FileSystem { message: format!("webdav start failed: {}", e.kind()) })?;
        let mount = describe(&server);
        *slot = Some(server);
        Ok(mount)
    }

    /// Stops the WebDAV server and drops its connections (idempotent).
    pub fn stop_webdav_mount_server(&self) {
        let server = conduit_transport::lock(&self.webdav).take();
        drop(server);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webdav_server_lifecycle_and_offline_errors() {
        let c = ConduitClient::new(vec![7; 32], 27777, None, None).expect("client");
        let m = c.start_webdav_mount_server("Pixel 8 / Pro".into()).expect("start");
        assert_eq!((m.volume_name.as_str(), m.mount_path.as_str()), ("Pixel 8 _ Pro", "/Pixel%208%20_%20Pro/"));
        assert_ne!(m.port, 0);
        assert_eq!(m.auth_token.len(), 64);
        assert!(!format!("{m:?}").contains(&m.auth_token), "token redacted from Debug");
        assert_eq!(c.start_webdav_mount_server("Other".into()).expect("again"), m, "idempotent while running");
        assert!(std::net::TcpStream::connect(("127.0.0.1", m.port)).is_ok());
        c.stop_webdav_mount_server();
        c.stop_webdav_mount_server();
        let fresh = c.start_webdav_mount_server("Other".into()).expect("restart");
        assert_eq!(fresh.volume_name, "Other");
        assert_ne!(fresh.auth_token, m.auth_token, "new token per start");
        c.stop_webdav_mount_server();
        assert_eq!(webdav_username(), "conduit");
        assert!(c.vfs_transfer_history().is_empty());

        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
        rt.block_on(async {
            assert!(matches!(c.vfs_list("/".into(), 0, 10).await, Err(ConduitError::NotConnected)));
            assert!(matches!(c.vfs_search("/".into(), "img".into(), 50).await, Err(ConduitError::NotConnected)));
            assert!(matches!(c.vfs_stat("/a/../b".into()).await, Err(ConduitError::PermissionDenied { .. })));
            assert!(matches!(c.vfs_delete("/sdcard".into(), true).await, Err(ConduitError::PermissionDenied { .. })));
            assert!(matches!(
                c.vfs_download_file("/a".into(), "relative/path".into()).await,
                Err(ConduitError::InvalidArgument { .. })
            ));
        });
    }

    struct SetOnDrop(Arc<std::sync::atomic::AtomicBool>);
    impl Drop for SetOnDrop {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// R-12: work started for a caller stops when the caller is cancelled.
    #[test]
    fn on_runtime_work_is_cancelled_with_its_caller() {
        let c = ConduitClient::new(vec![7; 32], 27777, None, None).expect("client");
        let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let guard = SetOnDrop(Arc::clone(&dropped));
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
        rt.block_on(async {
            let work = c.on_runtime(async move {
                let _guard = guard;
                std::future::pending::<Result<(), ConduitError>>().await
            });
            assert!(tokio::time::timeout(std::time::Duration::from_millis(50), work).await.is_err(), "still running");
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !dropped.load(std::sync::atomic::Ordering::SeqCst) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(dropped.load(std::sync::atomic::Ordering::SeqCst), "the spawned task was aborted");

        let ok = rt.block_on(c.on_runtime(async { Ok(5u8) }));
        assert_eq!(ok.ok(), Some(5));
    }
}
