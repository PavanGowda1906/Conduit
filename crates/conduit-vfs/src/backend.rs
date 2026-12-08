//! The async file-system interface shared by the tunnel, the cache and the WebDAV server.

use crate::error::VfsError;
use conduit_protocol::vfs::{ListPage, MediaPage, ReadChunk, Thumbnail, MAX_PAGE_LIMIT};
use conduit_protocol::{FileEntry, MediaCategory, StorageSummary};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// What a write or rename does when the destination file exists (R-27: not a bare `bool`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IfExists {
    Fail,
    Replace,
}

impl IfExists {
    pub fn replaces(self) -> bool {
        self == Self::Replace
    }
}

/// `true` means [`IfExists::Replace`] (the FFI and wire spelling).
impl From<bool> for IfExists {
    fn from(replace: bool) -> Self {
        if replace { Self::Replace } else { Self::Fail }
    }
}

/// Whether a delete may remove a non-empty folder (R-27).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    Single,
    Recursive,
}

impl Depth {
    pub fn is_recursive(self) -> bool {
        self == Self::Recursive
    }
}

/// `true` means [`Depth::Recursive`].
impl From<bool> for Depth {
    fn from(recursive: bool) -> Self {
        if recursive { Self::Recursive } else { Self::Single }
    }
}

pub type VfsFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, VfsError>> + Send + 'a>>;

/// Refuse to materialize directories larger than this in one listing.
pub const MAX_DIR_ENTRIES: usize = 100_000;

/// Paths are virtual (`/` = phone shared storage). Implementations must jail every path.
pub trait VfsBackend: Send + Sync {
    fn list<'a>(&'a self, path: &'a str, offset: u32, limit: u32) -> VfsFuture<'a, ListPage>;
    fn stat<'a>(&'a self, path: &'a str) -> VfsFuture<'a, FileEntry>;
    /// At most `MAX_CHUNK` bytes from `offset`.
    fn read<'a>(&'a self, path: &'a str, offset: u64, length: u32) -> VfsFuture<'a, ReadChunk>;
    /// `expected_size == 0` means unknown. Returns a write id.
    fn write_open<'a>(&'a self, path: &'a str, expected_size: u64, overwrite: IfExists) -> VfsFuture<'a, u32>;
    /// Chunks must be sequential (`offset` == bytes written so far) and at most `MAX_CHUNK`.
    fn write_chunk<'a>(&'a self, write_id: u32, offset: u64, data: &'a [u8]) -> VfsFuture<'a, ()>;
    fn write_commit(&self, write_id: u32) -> VfsFuture<'_, FileEntry>;
    fn write_abort(&self, write_id: u32) -> VfsFuture<'_, ()>;
    fn mkdir<'a>(&'a self, path: &'a str) -> VfsFuture<'a, ()>;
    fn rename<'a>(&'a self, from: &'a str, to: &'a str, overwrite: IfExists) -> VfsFuture<'a, ()>;
    fn delete<'a>(&'a self, path: &'a str, recursive: Depth) -> VfsFuture<'a, ()>;
    fn storage_summary(&self) -> VfsFuture<'_, StorageSummary>;
    fn media_query<'a>(
        &'a self,
        category: MediaCategory,
        search: &'a str,
        offset: u32,
        limit: u32,
    ) -> VfsFuture<'a, MediaPage>;
    fn media_thumb<'a>(&'a self, path: &'a str, max_px: u16) -> VfsFuture<'a, Thumbnail>;
    /// Entries under `root` whose name contains `query` (case-insensitive), at most
    /// `MAX_SEARCH_RESULTS`; `has_more` means the search stopped early.
    fn search<'a>(&'a self, root: &'a str, query: &'a str, limit: u32) -> VfsFuture<'a, ListPage>;

    /// Held for a whole multi-call transfer so the tunnel does not switch routes under it (the
    /// phone discards a replaced session's staged uploads). `None` for local backends.
    fn busy_guard(&self) -> Option<conduit_transport::BusyGuard> {
        None
    }

    /// Every entry of a directory, paging through `list`. Shared, so a cached listing is handed
    /// out without copying it.
    fn list_all<'a>(&'a self, path: &'a str) -> VfsFuture<'a, Arc<[FileEntry]>> {
        Box::pin(async move {
            let mut all = Vec::new();
            loop {
                let offset = u32::try_from(all.len()).map_err(|_| VfsError::TooLarge)?;
                let page = self.list(path, offset, MAX_PAGE_LIMIT).await?;
                let got = page.entries.len();
                all.extend(page.entries);
                if all.len() > MAX_DIR_ENTRIES {
                    return Err(VfsError::TooLarge);
                }
                if !page.has_more || got == 0 {
                    return Ok(Arc::from(all));
                }
            }
        })
    }
}
