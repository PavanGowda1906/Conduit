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
/// At most this many directory listings are kept; the least recently used one is dropped first.
pub const MAX_CACHED_DIRS: usize = 256;

struct Cached {
    at: Instant,
    /// LRU clock value of the last hit.
    used: u64,
    entries: Arc<[FileEntry]>,
    /// Name -> index into `entries` (first occurrence), so `stat` is not a linear scan.
    by_name: HashMap<String, usize>,
}

impl Cached {
    fn new(entries: Arc<[FileEntry]>, used: u64) -> Self {
        let mut by_name = HashMap::with_capacity(entries.len());
        for (i, e) in entries.iter().enumerate() {
            by_name.entry(e.name.clone()).or_insert(i);
        }
        Self { at: Instant::now(), used, entries, by_name }
    }
}

#[derive(Default)]
struct State {
    dirs: HashMap<String, Cached>,
    /// write id -> destination path, so commit/abort know what to invalidate.
    writes: HashMap<u32, String>,
    generation: u64,
    clock: u64,
}

impl State {
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// A fresh listing of `dir`, marked as just used.
    fn hit(&mut self, dir: &str, ttl: Duration) -> Option<&Cached> {
        let now = self.tick();
        let c = self.dirs.get_mut(dir).filter(|c| c.at.elapsed() < ttl)?;
        c.used = now;
        Some(c)
    }

    fn insert(&mut self, dir: &str, entries: Arc<[FileEntry]>, ttl: Duration) {
        if !self.dirs.contains_key(dir) && self.dirs.len() >= MAX_CACHED_DIRS {
            self.dirs.retain(|_, c| c.at.elapsed() < ttl);
            if self.dirs.len() >= MAX_CACHED_DIRS {
                let lru = self.dirs.iter().min_by_key(|(_, c)| c.used).map(|(k, _)| k.clone());
                if let Some(k) = lru {
                    self.dirs.remove(&k);
                }
            }
        }
        let used = self.tick();
        self.dirs.insert(dir.to_owned(), Cached::new(entries, used));
    }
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

    fn fresh(&self, dir: &str) -> Option<Arc<[FileEntry]>> {
        self.lock().hit(dir, self.ttl).map(|c| Arc::clone(&c.entries))
    }

    /// `Some(entry or NotFound)` when a fresh listing of `dir` is cached.
    fn fresh_entry(&self, dir: &str, name: &str) -> Option<Result<FileEntry, VfsError>> {
        let mut s = self.lock();
        let c = s.hit(dir, self.ttl)?;
        Some(c.by_name.get(name).and_then(|&i| c.entries.get(i)).cloned().ok_or(VfsError::NotFound))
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

    #[cfg(test)]
    fn cached_dirs(&self) -> usize {
        self.lock().dirs.len()
    }

    async fn cached_listing(&self, dir: &str) -> Result<Arc<[FileEntry]>, VfsError> {
        if let Some(hit) = self.fresh(dir) {
            return Ok(hit);
        }
        let generation = self.lock().generation;
        let entries = self.inner.list_all(dir).await?;
        let mut s = self.lock();
        if s.generation == generation {
            s.insert(dir, Arc::clone(&entries), self.ttl);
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

    fn list_all<'a>(&'a self, path: &'a str) -> VfsFuture<'a, Arc<[FileEntry]>> {
        Box::pin(async move { self.cached_listing(&normalize(path)?).await })
    }

    fn stat<'a>(&'a self, path: &'a str) -> VfsFuture<'a, FileEntry> {
        Box::pin(async move {
            let p = normalize(path)?;
            if let Some(hit) = parent(&p).and_then(|d| self.fresh_entry(d, file_name(&p))) {
                return hit;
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
        let names: Vec<String> = cache.list_all("/DCIM").await.expect("list").iter().map(|e| e.name.clone()).collect();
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

    #[tokio::test(start_paused = true)]
    async fn directory_cache_is_capped_with_lru_eviction() {
        let mem = Arc::new(MemoryVfs::new());
        for i in 0..=MAX_CACHED_DIRS {
            mem.put_file(&format!("/d{i}/f.txt"), b"x").expect("put");
        }
        let cache = CachingVfs::new(Arc::clone(&mem) as Arc<dyn VfsBackend>);
        for i in 0..MAX_CACHED_DIRS {
            cache.list_all(&format!("/d{i}")).await.expect("list");
        }
        assert_eq!(cache.cached_dirs(), MAX_CACHED_DIRS);
        // Touch d0 (a stat hit counts as a use), so d1 is now the least recently used.
        assert_eq!(cache.stat("/d0/f.txt").await.expect("stat").size, 1);
        let before = mem.calls.list.load(Ordering::Relaxed);
        cache.list_all(&format!("/d{MAX_CACHED_DIRS}")).await.expect("list");
        assert_eq!(cache.cached_dirs(), MAX_CACHED_DIRS, "never grows past the cap");
        cache.list_all("/d0").await.expect("list");
        cache.list_all("/d2").await.expect("list");
        assert_eq!(mem.calls.list.load(Ordering::Relaxed), before + 1, "d0 and d2 still cached");
        cache.list_all("/d1").await.expect("list");
        assert_eq!(mem.calls.list.load(Ordering::Relaxed), before + 2, "d1 was evicted");
    }

    #[tokio::test(start_paused = true)]
    async fn listings_are_shared_and_stat_uses_the_name_index() {
        let (mem, cache) = setup();
        for i in 0..500 {
            mem.put_file(&format!("/DCIM/img{i:04}.jpg"), &[0u8; 3]).expect("put");
        }
        let a = cache.list_all("/DCIM").await.expect("list");
        let b = cache.list_all("/DCIM").await.expect("list");
        assert!(Arc::ptr_eq(&a, &b), "a cache hit hands out the same listing, not a copy");
        assert_eq!(a, mem.list_all("/DCIM").await.expect("direct"), "same entries in the backend's order");
        assert_eq!(cache.stat("/DCIM/img0499.jpg").await.expect("stat").path, "/DCIM/img0499.jpg");
        assert_eq!(cache.stat("/DCIM/b.jpg").await.expect("stat").size, 4);
        assert_eq!(cache.stat("/DCIM/img9999.jpg").await, Err(VfsError::NotFound));
        assert_eq!(mem.calls.stat.load(Ordering::Relaxed), 0, "every stat answered from the index");
        assert_eq!(mem.calls.list.load(Ordering::Relaxed), 2, "one cached listing plus the direct one");
    }
}
