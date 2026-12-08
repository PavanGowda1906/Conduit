//! In-memory home for macOS Finder metadata (`.DS_Store`, `._*`, `.Spotlight-V100`, ...).
//! None of it is ever sent to the phone; the store is capped and evicts oldest files first.

use conduit_protocol::FileEntry;
use conduit_vfs::path::{file_name, is_within, parent};
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_CAP: usize = 16 * 1024 * 1024;
/// F-47: files and folders kept at most, so empty entries cannot grow the store (and every
/// eviction scan) without bound.
pub const MAX_ENTRIES: usize = 4096;

struct File {
    data: Vec<u8>,
    mtime_ms: i64,
    seq: u64,
}

#[derive(Default)]
struct State {
    files: BTreeMap<String, File>,
    dirs: HashMap<String, i64>,
    total: usize,
    seq: u64,
}

pub struct MetaStore {
    cap: usize,
    state: Mutex<State>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct TooLarge;

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX)).unwrap_or(0)
}

impl MetaStore {
    pub fn new(cap: usize) -> Self {
        Self { cap, state: Mutex::new(State::default()) }
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn cap(&self) -> usize {
        self.cap
    }

    #[cfg(test)]
    pub fn total_bytes(&self) -> usize {
        self.with(|s| s.total)
    }

    pub fn put(&self, path: &str, data: Vec<u8>) -> Result<(), TooLarge> {
        if data.len() > self.cap {
            return Err(TooLarge);
        }
        self.with(|s| {
            if let Some(old) = s.files.remove(path) {
                s.total -= old.data.len();
            }
            while s.total + data.len() > self.cap || s.files.len() + s.dirs.len() >= MAX_ENTRIES {
                let Some(oldest) = s.files.iter().min_by_key(|(_, f)| f.seq).map(|(k, _)| k.clone()) else { break };
                if let Some(f) = s.files.remove(&oldest) {
                    s.total -= f.data.len();
                }
            }
            s.seq += 1;
            s.total += data.len();
            let seq = s.seq;
            s.files.insert(path.to_owned(), File { data, mtime_ms: now_ms(), seq });
            Ok(())
        })
    }

    pub fn get(&self, path: &str) -> Option<(Vec<u8>, i64)> {
        self.with(|s| s.files.get(path).map(|f| (f.data.clone(), f.mtime_ms)))
    }

    /// `false` if something already exists there.
    pub fn mkdir(&self, path: &str) -> bool {
        self.with(|s| {
            if s.dirs.contains_key(path) || s.files.contains_key(path) || s.files.len() + s.dirs.len() >= MAX_ENTRIES {
                return false;
            }
            s.dirs.insert(path.to_owned(), now_ms());
            true
        })
    }

    pub fn stat(&self, path: &str) -> Option<FileEntry> {
        self.with(|s| {
            if let Some(f) = s.files.get(path) {
                return Some(entry(path, false, f.data.len() as u64, f.mtime_ms));
            }
            s.dirs.get(path).map(|m| entry(path, true, 0, *m))
        })
    }

    /// Removes a file, or a directory and everything below it. `false` if nothing was there.
    pub fn delete(&self, path: &str) -> bool {
        self.with(|s| {
            let mut found = s.dirs.remove(path).is_some();
            if let Some(f) = s.files.remove(path) {
                s.total -= f.data.len();
                found = true;
            }
            s.dirs.retain(|k, _| !is_within(k, path));
            let doomed: Vec<String> = s.files.keys().filter(|k| is_within(k, path)).cloned().collect();
            for k in doomed {
                if let Some(f) = s.files.remove(&k) {
                    s.total -= f.data.len();
                }
            }
            found
        })
    }

    pub fn rename(&self, from: &str, to: &str) -> bool {
        let Some((data, _)) = self.get(from) else {
            let moved = self.with(|s| s.dirs.remove(from).map(|m| s.dirs.insert(to.to_owned(), m)).is_some());
            return moved;
        };
        self.delete(from);
        self.put(to, data).is_ok()
    }

    pub fn children(&self, dir: &str) -> Vec<FileEntry> {
        self.with(|s| {
            let files = s.files.iter().filter(|(p, _)| parent(p) == Some(dir)).map(|(p, f)| entry(p, false, f.data.len() as u64, f.mtime_ms));
            let dirs = s.dirs.iter().filter(|(p, _)| parent(p) == Some(dir)).map(|(p, m)| entry(p, true, 0, *m));
            files.chain(dirs).collect()
        })
    }
}

fn entry(path: &str, is_dir: bool, size: u64, mtime_ms: i64) -> FileEntry {
    FileEntry {
        path: path.to_owned(),
        name: file_name(path).to_owned(),
        is_dir,
        size,
        mtime_ms,
        mime: if is_dir { String::new() } else { "application/octet-stream".into() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_evicts_and_lists() {
        let m = MetaStore::new(10);
        m.put("/a/.DS_Store", vec![1; 4]).expect("put");
        m.put("/a/._x", vec![2; 4]).expect("put");
        assert_eq!(m.total_bytes(), 8);
        m.put("/b/.DS_Store", vec![3; 4]).expect("put"); // evicts the oldest
        assert!(m.get("/a/.DS_Store").is_none());
        assert_eq!(m.total_bytes(), 8);
        assert_eq!(m.put("/huge", vec![0; 11]), Err(TooLarge));
        assert!(m.mkdir("/.Trashes"));
        assert!(!m.mkdir("/.Trashes"));
        m.put("/.Trashes/501", vec![]).expect("put");
        assert_eq!(m.children("/").len(), 1);
        assert_eq!(m.children("/a")[0].name, "._x");
        assert!(m.delete("/.Trashes"));
        assert!(m.stat("/.Trashes/501").is_none());
        assert!(m.rename("/a/._x", "/a/._y"));
        assert_eq!(m.get("/a/._y").map(|d| d.0), Some(vec![2; 4]));
    }

    /// F-47: zero-byte files cannot grow the store past `MAX_ENTRIES`; folders stop at the cap.
    #[test]
    fn entry_count_is_bounded() {
        let m = MetaStore::new(DEFAULT_CAP);
        for i in 0..MAX_ENTRIES + 50 {
            m.put(&format!("/._{i}"), Vec::new()).expect("put");
        }
        assert!(m.with(|s| s.files.len() + s.dirs.len()) <= MAX_ENTRIES);
        assert!(m.get(&format!("/._{}", MAX_ENTRIES + 49)).is_some(), "newest kept");
        assert!(m.get("/._0").is_none(), "oldest evicted");
        assert!(!m.mkdir("/.Trashes"), "no room for another folder");
    }
}
