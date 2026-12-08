//! [`VfsBackend`] over the authenticated tunnel (`vfs.*` / `media.*` RPCs).

use crate::backend::{Depth, IfExists, VfsBackend, VfsFuture};
use crate::error::VfsError;
use crate::path::{ensure_mutable, normalize};
use conduit_protocol::rpc::STATUS_OK;
use conduit_protocol::vfs::*;
use conduit_protocol::{FileEntry, MediaCategory, StorageSummary};
use conduit_transport::TransportHandle;

#[derive(Clone)]
pub struct TunnelVfsBackend {
    handle: TransportHandle,
}

impl TunnelVfsBackend {
    pub fn new(handle: TransportHandle) -> Self {
        Self { handle }
    }

    async fn call(&self, method: &str, body: Vec<u8>) -> Result<Vec<u8>, VfsError> {
        let resp = self.handle.call(method, body).await?;
        if resp.status == STATUS_OK {
            Ok(resp.body)
        } else {
            Err(VfsError::from_status(resp.status))
        }
    }

    async fn call_empty(&self, method: &str, body: Vec<u8>) -> Result<(), VfsError> {
        self.call(method, body).await.map(drop)
    }
}

impl VfsBackend for TunnelVfsBackend {
    fn list<'a>(&'a self, path: &'a str, offset: u32, limit: u32) -> VfsFuture<'a, ListPage> {
        Box::pin(async move {
            let req = ListRequest { path: normalize(path)?, offset, limit: limit.min(MAX_PAGE_LIMIT) };
            Ok(ListPage::decode(&self.call(METHOD_VFS_LIST, req.encode()?).await?)?)
        })
    }

    fn stat<'a>(&'a self, path: &'a str) -> VfsFuture<'a, FileEntry> {
        Box::pin(async move {
            let body = encode_path_request(&normalize(path)?)?;
            Ok(FileEntry::decode(&self.call(METHOD_VFS_STAT, body).await?)?)
        })
    }

    fn read<'a>(&'a self, path: &'a str, offset: u64, length: u32) -> VfsFuture<'a, ReadChunk> {
        Box::pin(async move {
            let req = ReadRequest { path: normalize(path)?, offset, length: length.min(MAX_CHUNK as u32) };
            Ok(ReadChunk::decode_owned(self.call(METHOD_VFS_READ, req.encode()?).await?)?)
        })
    }

    fn write_open<'a>(&'a self, path: &'a str, expected_size: u64, overwrite: IfExists) -> VfsFuture<'a, u32> {
        Box::pin(async move {
            let req = WriteOpenRequest { path: normalize(path)?, expected_size, overwrite: overwrite.replaces() };
            Ok(decode_write_id(&self.call(METHOD_VFS_WRITE_OPEN, req.encode()?).await?)?)
        })
    }

    fn write_chunk<'a>(&'a self, write_id: u32, offset: u64, data: &'a [u8]) -> VfsFuture<'a, ()> {
        Box::pin(async move {
            let body = WriteChunkRequest::encode_parts(write_id, offset, data)?;
            self.call_empty(METHOD_VFS_WRITE_CHUNK, body).await
        })
    }

    fn write_commit(&self, write_id: u32) -> VfsFuture<'_, FileEntry> {
        Box::pin(async move {
            Ok(FileEntry::decode(&self.call(METHOD_VFS_WRITE_COMMIT, encode_write_id(write_id)).await?)?)
        })
    }

    fn write_abort(&self, write_id: u32) -> VfsFuture<'_, ()> {
        Box::pin(async move { self.call_empty(METHOD_VFS_WRITE_ABORT, encode_write_id(write_id)).await })
    }

    fn mkdir<'a>(&'a self, path: &'a str) -> VfsFuture<'a, ()> {
        Box::pin(async move { self.call_empty(METHOD_VFS_MKDIR, encode_path_request(&normalize(path)?)?).await })
    }

    fn rename<'a>(&'a self, from: &'a str, to: &'a str, overwrite: IfExists) -> VfsFuture<'a, ()> {
        Box::pin(async move {
            let req = RenameRequest { from: ensure_mutable(from)?, to: ensure_mutable(to)?, overwrite: overwrite.replaces() };
            self.call_empty(METHOD_VFS_RENAME, req.encode()?).await
        })
    }

    fn delete<'a>(&'a self, path: &'a str, recursive: Depth) -> VfsFuture<'a, ()> {
        Box::pin(async move {
            let req = DeleteRequest { path: ensure_mutable(path)?, recursive: recursive.is_recursive() };
            self.call_empty(METHOD_VFS_DELETE, req.encode()?).await
        })
    }

    fn storage_summary(&self) -> VfsFuture<'_, StorageSummary> {
        Box::pin(async move { Ok(StorageSummary::decode(&self.call(METHOD_VFS_STORAGE_SUMMARY, Vec::new()).await?)?) })
    }

    fn media_query<'a>(&'a self, category: MediaCategory, search: &'a str, offset: u32, limit: u32) -> VfsFuture<'a, MediaPage> {
        Box::pin(async move {
            let req = MediaQueryRequest { category, search: search.to_owned(), offset, limit: limit.min(MAX_PAGE_LIMIT) };
            Ok(MediaPage::decode(&self.call(METHOD_MEDIA_QUERY, req.encode()?).await?)?)
        })
    }

    fn media_thumb<'a>(&'a self, path: &'a str, max_px: u16) -> VfsFuture<'a, Thumbnail> {
        Box::pin(async move {
            let req = ThumbRequest { path: normalize(path)?, max_px: max_px.clamp(16, MAX_THUMB_PX) };
            Ok(Thumbnail::decode(&self.call(METHOD_MEDIA_THUMB, req.encode()?).await?)?)
        })
    }

    fn busy_guard(&self) -> Option<conduit_transport::BusyGuard> {
        Some(self.handle.busy_guard())
    }

    fn search<'a>(&'a self, root: &'a str, query: &'a str, limit: u32) -> VfsFuture<'a, ListPage> {
        Box::pin(async move {
            let query = query.trim();
            if query.is_empty() {
                return Err(VfsError::InvalidPath);
            }
            let req = SearchRequest { root: normalize(root)?, query: query.to_owned(), limit: limit.clamp(1, MAX_SEARCH_RESULTS) };
            let page = ListPage::decode(&self.call(METHOD_VFS_SEARCH, req.encode()?).await?)?;
            if page.entries.len() > MAX_SEARCH_RESULTS as usize {
                return Err(VfsError::Protocol(conduit_protocol::ProtocolError::Malformed("too many search results")));
            }
            Ok(page)
        })
    }
}
