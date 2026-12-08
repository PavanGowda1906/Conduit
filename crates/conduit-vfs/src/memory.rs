//! In-memory [`VfsBackend`] with the same status semantics as the Android companion.
//! Used as the mock phone in tests (here and in `conduit-webdav`).

use crate::backend::{Depth, IfExists, VfsBackend, VfsFuture};
use crate::error::VfsError;
use crate::path::{ensure_mutable, file_name, is_within, normalize, parent};
use conduit_protocol::vfs::{ListPage, MediaPage, ReadChunk, Thumbnail, MAX_CHUNK, MAX_PAGE_LIMIT, MAX_SEARCH_RESULTS};
use conduit_protocol::{FileEntry, MediaCategory, StorageSummary};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

#[derive(Clone)]
enum Node {
    Dir { mtime_ms: i64 },
    File { data: Vec<u8>, mtime_ms: i64 },
}

struct Staged {
    path: String,
    expected: u64,
    overwrite: bool,
    data: Vec<u8>,
}

struct State {
    nodes: BTreeMap<String, Node>,
    writes: HashMap<u32, Staged>,
    next_id: u32,
    clock: i64,
    /// Every path that was ever committed, created, renamed to, or deleted (for leak assertions).
    touched: Vec<String>,
}

/// Counters let tests assert how many calls reached the "phone".
#[derive(Default)]
pub struct CallCounts {
    pub list: AtomicUsize,
    pub stat: AtomicUsize,
    pub read: AtomicUsize,
    pub write_chunk: AtomicUsize,
}

pub struct MemoryVfs {
    state: Mutex<State>,
    pub calls: CallCounts,
}

impl Default for MemoryVfs {
    fn default() -> Self {
        Self::new()
    }
}

fn mime_for(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "mp4" => "video/mp4",
        "mp3" => "audio/mpeg",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        _ => "application/octet-stream",
    }
}

impl MemoryVfs {
    pub fn new() -> Self {
        let mut nodes = BTreeMap::new();
        nodes.insert("/".to_owned(), Node::Dir { mtime_ms: 0 });
        Self {
            state: Mutex::new(State { nodes, writes: HashMap::new(), next_id: 1, clock: 1_700_000_000_000, touched: Vec::new() }),
            calls: CallCounts::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A poisoned lock only means a test panicked mid-call; keep serving.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Test setup: create a file (and its parents).
    pub fn put_file(&self, path: &str, data: &[u8]) -> Result<(), VfsError> {
        let p = normalize(path)?;
        let mut s = self.lock();
        let mut dir = parent(&p).map(str::to_owned);
        while let Some(d) = dir {
            s.nodes.entry(d.clone()).or_insert(Node::Dir { mtime_ms: 0 });
            dir = parent(&d).map(str::to_owned);
        }
        s.clock += 1;
        let mtime_ms = s.clock;
        s.nodes.insert(p, Node::File { data: data.to_vec(), mtime_ms });
        Ok(())
    }

    pub fn file(&self, path: &str) -> Option<Vec<u8>> {
        let p = normalize(path).ok()?;
        match self.lock().nodes.get(&p) {
            Some(Node::File { data, .. }) => Some(data.clone()),
            _ => None,
        }
    }

    pub fn exists(&self, path: &str) -> bool {
        normalize(path).is_ok_and(|p| self.lock().nodes.contains_key(&p))
    }

    pub fn open_writes(&self) -> usize {
        self.lock().writes.len()
    }

    pub fn touched_paths(&self) -> Vec<String> {
        self.lock().touched.clone()
    }

    fn entry(path: &str, node: &Node) -> FileEntry {
        let name = file_name(path).to_owned();
        match node {
            Node::Dir { mtime_ms } => FileEntry { path: path.to_owned(), name, is_dir: true, size: 0, mtime_ms: *mtime_ms, mime: String::new() },
            Node::File { data, mtime_ms } => FileEntry {
                path: path.to_owned(),
                mime: mime_for(&name).to_owned(),
                name,
                is_dir: false,
                size: data.len() as u64,
                mtime_ms: *mtime_ms,
            },
        }
    }

    fn children(s: &State, dir: &str) -> Vec<FileEntry> {
        let mut out: Vec<FileEntry> = s
            .nodes
            .iter()
            .filter(|(p, _)| p.as_str() != "/" && parent(p) == Some(dir))
            .map(|(p, n)| Self::entry(p, n))
            .collect();
        out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        out
    }

    fn require_dir(s: &State, p: &str) -> Result<(), VfsError> {
        match s.nodes.get(p) {
            Some(Node::Dir { .. }) => Ok(()),
            Some(Node::File { .. }) => Err(VfsError::Conflict),
            None => Err(VfsError::NotFound),
        }
    }
}

impl VfsBackend for MemoryVfs {
    fn list<'a>(&'a self, path: &'a str, offset: u32, limit: u32) -> VfsFuture<'a, ListPage> {
        Box::pin(async move {
            self.calls.list.fetch_add(1, Ordering::Relaxed);
            let p = normalize(path)?;
            let s = self.lock();
            Self::require_dir(&s, &p)?;
            let all = Self::children(&s, &p);
            let start = (offset as usize).min(all.len());
            let end = start.saturating_add(limit.min(MAX_PAGE_LIMIT) as usize).min(all.len());
            Ok(ListPage { entries: all[start..end].to_vec(), has_more: end < all.len() })
        })
    }

    fn stat<'a>(&'a self, path: &'a str) -> VfsFuture<'a, FileEntry> {
        Box::pin(async move {
            self.calls.stat.fetch_add(1, Ordering::Relaxed);
            let p = normalize(path)?;
            let s = self.lock();
            s.nodes.get(&p).map(|n| Self::entry(&p, n)).ok_or(VfsError::NotFound)
        })
    }

    fn read<'a>(&'a self, path: &'a str, offset: u64, length: u32) -> VfsFuture<'a, ReadChunk> {
        Box::pin(async move {
            self.calls.read.fetch_add(1, Ordering::Relaxed);
            let p = normalize(path)?;
            if length as usize > MAX_CHUNK {
                return Err(VfsError::InvalidPath);
            }
            let s = self.lock();
            match s.nodes.get(&p) {
                None => Err(VfsError::NotFound),
                Some(Node::Dir { .. }) => Err(VfsError::Conflict),
                Some(Node::File { data, .. }) => {
                    let total = data.len() as u64;
                    if offset > total {
                        return Err(VfsError::RangeNotSatisfiable);
                    }
                    let start = offset as usize;
                    let end = start.saturating_add(length as usize).min(data.len());
                    Ok(ReadChunk { total_size: total, eof: end == data.len(), data: data[start..end].to_vec() })
                }
            }
        })
    }

    fn write_open<'a>(&'a self, path: &'a str, expected_size: u64, overwrite: IfExists) -> VfsFuture<'a, u32> {
        Box::pin(async move {
            let p = normalize(path)?;
            let mut s = self.lock();
            let par = parent(&p).ok_or(VfsError::Conflict)?;
            Self::require_dir(&s, par).map_err(|e| if e == VfsError::Conflict { VfsError::NotFound } else { e })?;
            match s.nodes.get(&p) {
                Some(Node::Dir { .. }) => return Err(VfsError::Conflict),
                Some(Node::File { .. }) if !overwrite.replaces() => return Err(VfsError::Conflict),
                _ => {}
            }
            let id = s.next_id;
            s.next_id += 1;
            s.writes.insert(id, Staged { path: p, expected: expected_size, overwrite: overwrite.replaces(), data: Vec::new() });
            Ok(id)
        })
    }

    fn write_chunk<'a>(&'a self, write_id: u32, offset: u64, data: &'a [u8]) -> VfsFuture<'a, ()> {
        Box::pin(async move {
            self.calls.write_chunk.fetch_add(1, Ordering::Relaxed);
            if data.len() > MAX_CHUNK {
                return Err(VfsError::TooLarge);
            }
            let mut s = self.lock();
            let w = s.writes.get_mut(&write_id).ok_or(VfsError::NotFound)?;
            let end = offset + data.len() as u64;
            if offset != w.data.len() as u64 || (w.expected > 0 && end > w.expected) {
                return Err(VfsError::RangeNotSatisfiable);
            }
            w.data.extend_from_slice(data);
            Ok(())
        })
    }

    fn write_commit(&self, write_id: u32) -> VfsFuture<'_, FileEntry> {
        Box::pin(async move {
            let mut s = self.lock();
            let w = s.writes.remove(&write_id).ok_or(VfsError::NotFound)?;
            if w.expected > 0 && w.data.len() as u64 != w.expected {
                return Err(VfsError::Conflict);
            }
            match s.nodes.get(&w.path) {
                Some(Node::Dir { .. }) => return Err(VfsError::Conflict),
                Some(Node::File { .. }) if !w.overwrite => return Err(VfsError::Conflict),
                _ => {}
            }
            s.clock += 1;
            let node = Node::File { data: w.data, mtime_ms: s.clock };
            let entry = Self::entry(&w.path, &node);
            s.touched.push(w.path.clone());
            s.nodes.insert(w.path, node);
            Ok(entry)
        })
    }

    fn write_abort(&self, write_id: u32) -> VfsFuture<'_, ()> {
        Box::pin(async move { self.lock().writes.remove(&write_id).map(drop).ok_or(VfsError::NotFound) })
    }

    fn mkdir<'a>(&'a self, path: &'a str) -> VfsFuture<'a, ()> {
        Box::pin(async move {
            let p = normalize(path)?;
            let mut s = self.lock();
            if s.nodes.contains_key(&p) {
                return Err(VfsError::Conflict);
            }
            let par = parent(&p).ok_or(VfsError::Conflict)?;
            Self::require_dir(&s, par).map_err(|_| VfsError::NotFound)?;
            s.clock += 1;
            let mtime_ms = s.clock;
            s.touched.push(p.clone());
            s.nodes.insert(p, Node::Dir { mtime_ms });
            Ok(())
        })
    }

    fn rename<'a>(&'a self, from: &'a str, to: &'a str, overwrite: IfExists) -> VfsFuture<'a, ()> {
        Box::pin(async move {
            let (from, to) = (ensure_mutable(from)?, ensure_mutable(to)?);
            let mut s = self.lock();
            let src_is_dir = match s.nodes.get(&from) {
                None => return Err(VfsError::NotFound),
                Some(n) => matches!(n, Node::Dir { .. }),
            };
            if from == to {
                return Ok(());
            }
            if is_within(&to, &from) {
                return Err(VfsError::Conflict);
            }
            let to_parent = parent(&to).ok_or(VfsError::Conflict)?;
            Self::require_dir(&s, to_parent).map_err(|_| VfsError::NotFound)?;
            match s.nodes.get(&to) {
                Some(Node::Dir { .. }) => return Err(VfsError::Conflict),
                Some(Node::File { .. }) if !overwrite.replaces() || src_is_dir => return Err(VfsError::Conflict),
                _ => {}
            }
            let moved: Vec<String> = s.nodes.keys().filter(|k| is_within(k, &from)).cloned().collect();
            for old in moved {
                if let Some(node) = s.nodes.remove(&old) {
                    let new = format!("{to}{}", &old[from.len()..]);
                    s.touched.push(new.clone());
                    s.nodes.insert(new, node);
                }
            }
            Ok(())
        })
    }

    fn delete<'a>(&'a self, path: &'a str, recursive: Depth) -> VfsFuture<'a, ()> {
        Box::pin(async move {
            let p = ensure_mutable(path)?;
            let mut s = self.lock();
            if !s.nodes.contains_key(&p) {
                return Err(VfsError::NotFound);
            }
            let doomed: Vec<String> = s.nodes.keys().filter(|k| is_within(k, &p)).cloned().collect();
            if doomed.len() > 1 && !recursive.is_recursive() {
                return Err(VfsError::Conflict);
            }
            for k in doomed {
                s.nodes.remove(&k);
            }
            s.touched.push(p);
            Ok(())
        })
    }

    fn storage_summary(&self) -> VfsFuture<'_, StorageSummary> {
        Box::pin(async move {
            let used: u64 = self
                .lock()
                .nodes
                .values()
                .map(|n| if let Node::File { data, .. } = n { data.len() as u64 } else { 0 })
                .sum();
            let total = 64u64 << 30;
            Ok(StorageSummary { total_bytes: total, used_bytes: used, free_bytes: total - used, all_files_access: true })
        })
    }

    fn media_query<'a>(&'a self, category: MediaCategory, search: &'a str, offset: u32, limit: u32) -> VfsFuture<'a, MediaPage> {
        Box::pin(async move {
            let needle = search.to_lowercase();
            let s = self.lock();
            let matches: Vec<FileEntry> = s
                .nodes
                .iter()
                .filter_map(|(p, n)| matches!(n, Node::File { .. }).then(|| Self::entry(p, n)))
                .filter(|e| match category {
                    MediaCategory::Recent => true,
                    MediaCategory::Images => e.mime.starts_with("image/"),
                    MediaCategory::Videos => e.mime.starts_with("video/"),
                    MediaCategory::Audio => e.mime.starts_with("audio/"),
                    MediaCategory::Documents => e.mime == "application/pdf" || e.mime.starts_with("text/"),
                    MediaCategory::WhatsApp => e.path.contains("/WhatsApp/"),
                    MediaCategory::Downloads => e.path.starts_with("/Download/"),
                })
                .filter(|e| needle.is_empty() || e.name.to_lowercase().contains(&needle))
                .collect();
            let start = (offset as usize).min(matches.len());
            let end = start.saturating_add(limit.min(MAX_PAGE_LIMIT) as usize).min(matches.len());
            Ok(MediaPage { total_count: matches.len() as u32, entries: matches[start..end].to_vec() })
        })
    }

    fn media_thumb<'a>(&'a self, path: &'a str, _max_px: u16) -> VfsFuture<'a, Thumbnail> {
        Box::pin(async move {
            let p = normalize(path)?;
            match self.lock().nodes.get(&p) {
                Some(Node::File { .. }) if mime_for(&p).starts_with("image/") => {
                    Ok(Thumbnail { mime: "image/jpeg".into(), data: vec![0xFF, 0xD8, 0xFF, 0xD9] })
                }
                Some(_) => Err(VfsError::NotFound),
                None => Err(VfsError::NotFound),
            }
        })
    }

    fn search<'a>(&'a self, root: &'a str, query: &'a str, limit: u32) -> VfsFuture<'a, ListPage> {
        Box::pin(async move {
            let root = normalize(root)?;
            let needle = query.trim().to_lowercase();
            if needle.is_empty() {
                return Err(VfsError::InvalidPath);
            }
            let s = self.lock();
            match s.nodes.get(&root) {
                Some(Node::Dir { .. }) => {}
                Some(_) => return Err(VfsError::Conflict),
                None if root == "/" => {}
                None => return Err(VfsError::NotFound),
            }
            let mut hits: Vec<FileEntry> = s
                .nodes
                .iter()
                .filter(|(p, _)| p.as_str() != root && is_within(p, &root))
                .filter(|(p, _)| file_name(p).to_lowercase().contains(&needle))
                .map(|(p, n)| Self::entry(p, n))
                .collect();
            // Same order as the phone's breadth-first walk: shallower first.
            hits.sort_by(|a, b| a.path.matches('/').count().cmp(&b.path.matches('/').count()).then(a.path.cmp(&b.path)));
            let cap = limit.clamp(1, MAX_SEARCH_RESULTS) as usize;
            let has_more = hits.len() > cap;
            hits.truncate(cap);
            Ok(ListPage { entries: hits, has_more })
        })
    }
}
