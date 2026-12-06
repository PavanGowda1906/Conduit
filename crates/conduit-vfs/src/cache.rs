//! Short-TTL directory cache in front of a [`VfsBackend`].
//!
//! Finder issues many `PROPFIND`s for the same folders; each directory listing is fetched once
//! and served for `ttl` (default 2s). `stat` is answered from a fresh parent listing when one is
//! cached. Every mutation invalidates the affected directories (whether or not it succeeded) and
//! bumps a generation counter so a listing fetched concurrently with a mutation is never cached.

use crate::backend::{VfsBackend, VfsFuture};
use crate::error::VfsError;
use crate::path::{file_name, is_within, normalize, parent};
use conduit_protocol::vfs::{ListPage, MediaPage, ReadChunk, Thumbnail};
use conduit_protocol::{FileEntry, MediaCategory, StorageSummary};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::time::Instant;

pub const DEFAULT_TTL: Duration = Duration::from_secs(2);

struct Cached {
    at: Instant,
    entries: Arc<Vec<FileEntry>>,
}

#[derive(Default)]
struct State {
    dirs: HashMap<String, Cached>,
    /// write id -> destination path, so commit/abort know what to invalidate.
    writes: HashMap<u32, String>,
    generation: u64,
}

pub struct CachingVfs {
    inner: Arc<dyn VfsBackend>,
    ttl: Duration,
    state: Mutex<State>,
}

impl CachingVfs {
    pub fn new(inner: Arc<dyn VfsBackend>) -> Self {
        Self::with_ttl(inner, DEFAULT_TTL)
    }

    pub fn with_ttl(inner: Arc<dyn VfsBackend>, ttl: Duration) -> Self {
        Self { inner, ttl, state: Mutex::new(State::default()) }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn fresh(&self, dir: &str) -> Option<Arc<Vec<FileEntry>>> {
        let s = self.lock();
        s.dirs.get(dir).filter(|c| c.at.elapsed() < self.ttl).map(|c| Arc::clone(&c.entries))
    }

    /// Drops the parent listing of `path` and every cached listing at or below `path`.
    fn invalidate(&self, path: &str) {
        let mut s = self.lock();
        s.generation += 1;
        if let Some(p) = parent(path) {
            s.dirs.remove(p);
        }
        s.dirs.retain(|k, _| !is_within(k, path));
    }

    /// Drops every cached listing (used when the phone reconnects).
    pub fn clear(&self) {
        let mut s = self.lock();
        s.generation += 1;
        s.dirs.clear();
    }

    async fn cached_listing(&self, dir: &str) -> Result<Arc<Vec<FileEntry>>, VfsError> {
        if let Some(hit) = self.fresh(dir) {
            return Ok(hit);
        }
        let generation = self.lock().generation;
        let entries = Arc::new(self.inner.list_all(dir).await?);
        let mut s = self.lock();
        if s.generation == generation {
            s.dirs.insert(dir.to_owned(), Cached { at: Instant::now(), entries: Arc::clone(&entries) });
        }
        Ok(entries)
    }
}

impl VfsBackend for CachingVfs {
    fn list<'a>(&'a self, path: &'a str, offset: u32, limit: u32) -> VfsFuture<'a, ListPage> {
        Box::pin(async move {
            let all = self.cached_listing(&normalize(path)?).await?;
            let start = (offset as usize).min(all.len());
            let end = start.saturating_add(limit as usize).min(all.len());
            Ok(ListPage { entries: all[start..end].to_vec(), has_more: end < all.len() })
        })
    }

    fn list_all<'a>(&'a self, path: &'a str) -> VfsFuture<'a, Vec<FileEntry>> {
        Box::pin(async move { Ok(self.cached_listing(&normalize(path)?).await?.as_ref().clone()) })
    }

    fn stat<'a>(&'a self, path: &'a str) -> VfsFuture<'a, FileEntry> {
        Box::pin(async move {
            let p = normalize(path)?;
            if let Some(dir) = parent(&p).and_then(|d| self.fresh(d)) {
                let name = file_name(&p);
                return dir.iter().find(|e| e.name == name).cloned().ok_or(VfsError::NotFound);
            }
            self.inner.stat(&p).await
        })
    }

    fn read<'a>(&'a self, path: &'a str, offset: u64, length: u32) -> VfsFuture<'a, ReadChunk> {
        self.inner.read(path, offset, length)
    }

    fn write_open<'a>(&'a self, path: &'a str, expected_size: u64, overwrite: bool) -> VfsFuture<'a, u32> {
        Box::pin(async move {
            let p = normalize(path)?;
            let id = self.inner.write_open(&p, expected_size, overwrite).await?;
            self.lock().writes.insert(id, p);
            Ok(id)
        })
    }

    fn write_chunk<'a>(&'a self, write_id: u32, offset: u64, data: &'a [u8]) -> VfsFuture<'a, ()> {
        self.inner.write_chunk(write_id, offset, data)
    }

    fn write_commit(&self, write_id: u32) -> VfsFuture<'_, FileEntry> {
        Box::pin(async move {
            let r = self.inner.write_commit(write_id).await;
            let path = self.lock().writes.remove(&write_id);
            if let Some(p) = path {
                self.invalidate(&p);
            }
            r
        })
    }

    fn write_abort(&self, write_id: u32) -> VfsFuture<'_, ()> {
        Box::pin(async move {
            self.lock().writes.remove(&write_id);
            self.inner.write_abort(write_id).await
        })
    }

    fn mkdir<'a>(&'a self, path: &'a str) -> VfsFuture<'a, ()> {
        Box::pin(async move {
            let p = normalize(path)?;
            let r = self.inner.mkdir(&p).await;
            self.invalidate(&p);
            r
        })
    }

    fn rename<'a>(&'a self, from: &'a str, to: &'a str, overwrite: bool) -> VfsFuture<'a, ()> {
        Box::pin(async move {
            let (f, t) = (normalize(from)?, normalize(to)?);
            let r = self.inner.rename(&f, &t, overwrite).await;
            self.invalidate(&f);
            self.invalidate(&t);
            r
        })
    }

    fn delete<'a>(&'a self, path: &'a str, recursive: bool) -> VfsFuture<'a, ()> {
        Box::pin(async move {
            let p = normalize(path)?;
            let r = self.inner.delete(&p, recursive).await;
            self.invalidate(&p);
            r
        })
    }

    fn storage_summary(&self) -> VfsFuture<'_, StorageSummary> {
        self.inner.storage_summary()
    }

    fn media_query<'a>(&'a self, category: MediaCategory, search: &'a str, offset: u32, limit: u32) -> VfsFuture<'a, MediaPage> {
        self.inner.media_query(category, search, offset, limit)
    }

    fn media_thumb<'a>(&'a self, path: &'a str, max_px: u16) -> VfsFuture<'a, Thumbnail> {
        self.inner.media_thumb(path, max_px)
    }

    fn busy_guard(&self) -> Option<conduit_transport::BusyGuard> {
        self.inner.busy_guard()
    }

    /// Never cached: a search is typed once and must see the phone as it is now.
    fn search<'a>(&'a self, root: &'a str, query: &'a str, limit: u32) -> VfsFuture<'a, ListPage> {
        self.inner.search(root, query, limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryVfs;
    use std::sync::atomic::Ordering;

    fn setup() -> (Arc<MemoryVfs>, CachingVfs) {
        let mem = Arc::new(MemoryVfs::new());
        mem.put_file("/DCIM/a.jpg", b"aaa").expect("put");
        mem.put_file("/DCIM/b.jpg", b"bbbb").expect("put");
        let cache = CachingVfs::new(Arc::clone(&mem) as Arc<dyn VfsBackend>);
        (mem, cache)
    }

    #[tokio::test(start_paused = true)]
    async fn serves_listing_and_stat_from_cache_within_ttl() {
        let (mem, cache) = setup();
        assert_eq!(cache.list_all("/DCIM").await.expect("list").len(), 2);
        assert_eq!(cache.list("/sdcard/DCIM", 1, 10).await.expect("page").entries[0].name, "b.jpg");
        assert_eq!(cache.stat("/DCIM/a.jpg").await.expect("stat").size, 3);
        assert_eq!(cache.stat("/DCIM/zzz").await, Err(VfsError::NotFound));
        assert_eq!(mem.calls.list.load(Ordering::Relaxed), 1);
        assert_eq!(mem.calls.stat.load(Ordering::Relaxed), 0);

        tokio::time::advance(DEFAULT_TTL + Duration::from_millis(1)).await;
        cache.list_all("/DCIM").await.expect("list");
        assert_eq!(mem.calls.list.load(Ordering::Relaxed), 2, "expired after ttl");
    }

    #[tokio::test(start_paused = true)]
    async fn mutations_invalidate() {
        let (mem, cache) = setup();
        cache.list_all("/DCIM").await.expect("list");

        let id = cache.write_open("/DCIM/c.jpg", 2, false).await.expect("open");
        cache.write_chunk(id, 0, b"cc").await.expect("chunk");
        cache.write_commit(id).await.expect("commit");
        assert_eq!(cache.list_all("/DCIM").await.expect("list").len(), 3, "commit invalidated");

        cache.mkdir("/DCIM/sub").await.expect("mkdir");
        assert_eq!(cache.list_all("/DCIM").await.expect("list").len(), 4, "mkdir invalidated");

        cache.list_all("/DCIM/sub").await.expect("sub");
        cache.rename("/DCIM/sub", "/DCIM/sub2", false).await.expect("rename");
        let names: Vec<String> = cache.list_all("/DCIM").await.expect("list").into_iter().map(|e| e.name).collect();
        assert!(names.contains(&"sub2".to_owned()) && !names.contains(&"sub".to_owned()));
        assert_eq!(cache.list_all("/DCIM/sub").await, Err(VfsError::NotFound), "descendant listing dropped");

        cache.delete("/DCIM/a.jpg", false).await.expect("delete");
        assert_eq!(cache.stat("/DCIM/a.jpg").await, Err(VfsError::NotFound));
        assert!(mem.calls.list.load(Ordering::Relaxed) >= 5);
    }

    #[tokio::test]
    async fn search_walks_the_whole_tree_and_is_never_cached() {
        let (mem, cache) = setup();
        mem.put_file("/Download/Holiday IMG.png", b"x").expect("put");
        mem.put_file("/Documents/notes/img-list.txt", b"x").expect("put");
        cache.mkdir("/Pictures").await.expect("mkdir");
        cache.mkdir("/Pictures/Imgur").await.expect("mkdir");

        let page = cache.search("/", "IMG", 100).await.expect("search");
        let paths: Vec<&str> = page.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(
            paths,
            ["/Download/Holiday IMG.png", "/Pictures/Imgur", "/Documents/notes/img-list.txt"],
            "case-insensitive, files and folders, shallower first"
        );
        assert!(!page.has_more);
        assert!(page.entries.iter().any(|e| e.is_dir));

        let scoped = cache.search("/sdcard/Documents", "img", 100).await.expect("scoped");
        assert_eq!(scoped.entries.len(), 1, "only under the root (alias accepted)");

        let capped = cache.search("/", "g", 1).await.expect("capped");
        assert_eq!(capped.entries.len(), 1);
        assert!(capped.has_more, "stopped early");

        assert_eq!(cache.search("/", "   ", 10).await, Err(VfsError::InvalidPath), "blank query");
        assert_eq!(cache.search("/nope", "a", 10).await, Err(VfsError::NotFound));
        assert_eq!(cache.search("/a/../b", "a", 10).await, Err(VfsError::OutsideJail));

        mem.put_file("/DCIM/img-new.jpg", b"x").expect("put");
        let again = cache.search("/", "img", 100).await.expect("again");
        assert!(again.entries.iter().any(|e| e.path == "/DCIM/img-new.jpg"), "fresh every time");
    }

    #[tokio::test(start_paused = true)]
    async fn failed_mutation_still_invalidates() {
        let (mem, cache) = setup();
        cache.list_all("/DCIM").await.expect("list");
        assert_eq!(cache.mkdir("/DCIM/a.jpg").await, Err(VfsError::Conflict));
        cache.list_all("/DCIM").await.expect("list");
        assert_eq!(mem.calls.list.load(Ordering::Relaxed), 2);
    }
}
