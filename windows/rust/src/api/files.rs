//! Phone files: browse, transfer, storage, media library, thumbnails.

use super::types::BridgeError;
use crate::core::{self, on_runtime};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneFile {
    /// Virtual path; `/` is the phone's shared-storage root.
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime_ms: i64,
    pub mime: String,
}

impl From<conduit_ffi::FileItem> for PhoneFile {
    fn from(f: conduit_ffi::FileItem) -> Self {
        Self { path: f.path, name: f.name, is_dir: f.is_dir, size: f.size, mtime_ms: f.mtime_ms, mime: f.mime }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePage {
    pub entries: Vec<PhoneFile>,
    pub has_more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Storage {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub free_bytes: u64,
    pub all_files_access: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Recent,
    Images,
    Videos,
    Audio,
    Documents,
    WhatsApp,
    Downloads,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaListing {
    pub entries: Vec<PhoneFile>,
    pub total_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfer {
    pub to_pc: bool,
    pub remote_path: String,
    pub local_path: String,
    pub bytes: u64,
    pub timestamp_ms: i64,
    pub succeeded: bool,
    pub error: Option<String>,
}

pub async fn list_dir(path: String, offset: u32, limit: u32) -> Result<FilePage, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.vfs_list(path, offset, limit).await })
        .await
        .map(|p| FilePage { entries: p.entries.into_iter().map(PhoneFile::from).collect(), has_more: p.has_more })
}

pub async fn stat(path: String) -> Result<PhoneFile, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.vfs_stat(path).await }).await.map(PhoneFile::from)
}

pub async fn mkdir(path: String) -> Result<(), BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.vfs_mkdir(path).await }).await
}

pub async fn rename(from: String, to: String, overwrite: bool) -> Result<(), BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.vfs_rename(from, to, overwrite).await }).await
}

pub async fn delete(path: String, recursive: bool) -> Result<(), BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.vfs_delete(path, recursive).await }).await
}

pub async fn storage_summary() -> Result<Storage, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.vfs_storage_summary().await }).await.map(|s| Storage {
        total_bytes: s.total_bytes,
        used_bytes: s.used_bytes,
        free_bytes: s.free_bytes,
        all_files_access: s.all_files_access,
    })
}

/// Downloads to an absolute local path; returns bytes written.
pub async fn download(remote_path: String, local_path: String) -> Result<u64, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.vfs_download_file(remote_path, local_path).await }).await
}

pub async fn upload(local_path: String, remote_path: String, overwrite: bool) -> Result<PhoneFile, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.vfs_upload_file(local_path, remote_path, overwrite).await }).await.map(PhoneFile::from)
}

#[flutter_rust_bridge::frb(sync)]
pub fn transfer_history() -> Result<Vec<Transfer>, BridgeError> {
    Ok(core::client()?
        .vfs_transfer_history()
        .into_iter()
        .map(|t| Transfer {
            to_pc: matches!(t.direction, conduit_ffi::TransferDirection::ToMac),
            remote_path: t.remote_path,
            local_path: t.local_path,
            bytes: t.bytes,
            timestamp_ms: t.timestamp_ms,
            succeeded: t.succeeded,
            error: t.error,
        })
        .collect())
}

pub async fn media_query(kind: MediaKind, search: Option<String>, offset: u32, limit: u32) -> Result<MediaListing, BridgeError> {
    let c = core::client()?;
    use conduit_ffi::MediaCategory as M;
    let cat = match kind {
        MediaKind::Recent => M::Recent,
        MediaKind::Images => M::Images,
        MediaKind::Videos => M::Videos,
        MediaKind::Audio => M::Audio,
        MediaKind::Documents => M::Documents,
        MediaKind::WhatsApp => M::WhatsApp,
        MediaKind::Downloads => M::Downloads,
    };
    let search = search.unwrap_or_default();
    on_runtime(async move { c.media_query(cat, search, offset, limit).await })
        .await
        .map(|p| MediaListing { entries: p.entries.into_iter().map(PhoneFile::from).collect(), total_count: p.total_count })
}

/// A small preview (16..256 px). Bytes stay in memory.
pub async fn thumbnail(path: String, max_px: u16) -> Result<Vec<u8>, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.media_thumbnail(path, max_px).await }).await.map(|t| t.bytes)
}

/// Reads a whole phone file into memory (at most `max_bytes`, capped at 16 MiB by the core).
pub async fn read_file(path: String, max_bytes: u32) -> Result<Vec<u8>, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.vfs_read_file(path, max_bytes).await }).await
}
