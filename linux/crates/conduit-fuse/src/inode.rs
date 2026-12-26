//! Inode numbers for virtual phone paths.
//!
//! The phone has no stable file ids, so every path the kernel learns about gets a fresh inode
//! number that is never reused for another path while this mount lives. The kernel holds a
//! reference count per inode (`lookup` replies add one, `forget` removes them); an inode the
//! kernel still references, or one with open file handles, is never evicted. Inodes handed out
//! only as `readdir` hints carry no reference and are evicted oldest first once the table holds
//! more than its limit, which keeps memory bounded however many folders are browsed.
//!
//! Paths are normalized virtual paths (`/`, `/DCIM`, `/DCIM/a.jpg`), as produced by
//! [`conduit_vfs::path::child_path`].

use conduit_vfs::path::is_within;
use std::collections::HashMap;

/// The mount root, always present and mapped to `/`.
pub const ROOT_INO: u64 = 1;

/// Default number of inodes kept before unreferenced ones are evicted.
pub const DEFAULT_LIMIT: usize = 16_384;

#[derive(Debug)]
struct Node {
    /// `None` once the file was deleted or replaced while the kernel still referenced it.
    path: Option<String>,
    /// Kernel references (`lookup`/`create`/`mkdir` replies minus `forget`).
    lookups: u64,
    /// Open file or directory handles.
    opens: u32,
    /// Clock value of the last use, for eviction order.
    used: u64,
}

impl Node {
    fn pinned(&self) -> bool {
        self.lookups > 0 || self.opens > 0
    }
}

/// Bidirectional inode <-> path map with kernel reference counts.
#[derive(Debug)]
pub struct InodeTable {
    nodes: HashMap<u64, Node>,
    by_path: HashMap<String, u64>,
    next: u64,
    clock: u64,
    limit: usize,
}

impl Default for InodeTable {
    fn default() -> Self {
        Self::with_limit(DEFAULT_LIMIT)
    }
}

impl InodeTable {
    /// A table that starts evicting unreferenced inodes above `limit` entries (at least 16).
    pub fn with_limit(limit: usize) -> Self {
        let mut t = Self { nodes: HashMap::new(), by_path: HashMap::new(), next: ROOT_INO + 1, clock: 0, limit: limit.max(16) };
        t.nodes.insert(ROOT_INO, Node { path: Some("/".to_owned()), lookups: 0, opens: 0, used: 0 });
        t.by_path.insert("/".to_owned(), ROOT_INO);
        t
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// Number of inodes currently known (the root included).
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Always `false`: the root is never removed.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The path of `ino`, or `None` for an unknown, evicted or deleted inode.
    pub fn path(&self, ino: u64) -> Option<String> {
        self.nodes.get(&ino).and_then(|n| n.path.clone())
    }

    /// The inode currently mapped to `path`, if any (no reference taken).
    pub fn find(&self, path: &str) -> Option<u64> {
        self.by_path.get(path).copied()
    }

    /// The inode for `path`, created if needed, without taking a kernel reference (`readdir`).
    pub fn ino_for(&mut self, path: &str) -> u64 {
        let now = self.tick();
        if let Some(&ino) = self.by_path.get(path) {
            if let Some(n) = self.nodes.get_mut(&ino) {
                n.used = now;
            }
            return ino;
        }
        let ino = self.next;
        self.next += 1;
        self.nodes.insert(ino, Node { path: Some(path.to_owned()), lookups: 0, opens: 0, used: now });
        self.by_path.insert(path.to_owned(), ino);
        self.evict_if_needed(ino);
        ino
    }

    /// The inode for `path` with one more kernel reference (`lookup`, `create`, `mkdir` replies).
    pub fn lookup(&mut self, path: &str) -> u64 {
        let ino = self.ino_for(path);
        if ino != ROOT_INO {
            if let Some(n) = self.nodes.get_mut(&ino) {
                n.lookups = n.lookups.saturating_add(1);
            }
        }
        ino
    }

    /// Drops `n` kernel references to `ino`.
    pub fn forget(&mut self, ino: u64, n: u64) {
        if ino == ROOT_INO {
            return;
        }
        if let Some(node) = self.nodes.get_mut(&ino) {
            node.lookups = node.lookups.saturating_sub(n);
            self.drop_if_dead(ino);
        }
    }

    /// Records an open handle on `ino` (the inode stays until [`close`](Self::close)).
    pub fn open(&mut self, ino: u64) -> bool {
        let now = self.tick();
        match self.nodes.get_mut(&ino) {
            Some(n) if n.path.is_some() => {
                n.opens = n.opens.saturating_add(1);
                n.used = now;
                true
            }
            _ => false,
        }
    }

    /// Releases an open handle on `ino`.
    pub fn close(&mut self, ino: u64) {
        if let Some(n) = self.nodes.get_mut(&ino) {
            n.opens = n.opens.saturating_sub(1);
            self.drop_if_dead(ino);
        }
    }

    /// `path` and everything below it were deleted: their inodes no longer name a path.
    pub fn remove_path(&mut self, path: &str) {
        if path == "/" {
            return;
        }
        let gone: Vec<String> = self.by_path.keys().filter(|k| is_within(k, path)).cloned().collect();
        for k in gone {
            if let Some(ino) = self.by_path.remove(&k) {
                if let Some(n) = self.nodes.get_mut(&ino) {
                    n.path = None;
                }
                self.drop_if_dead(ino);
            }
        }
    }

    /// `from` (and everything below it) now lives at `to`. Whatever was at `to` is replaced.
    pub fn rename(&mut self, from: &str, to: &str) {
        if from == to || from == "/" || to == "/" {
            return;
        }
        self.remove_path(to);
        let moved: Vec<String> = self.by_path.keys().filter(|k| is_within(k, from)).cloned().collect();
        for old in moved {
            let new = format!("{to}{}", &old[from.len()..]);
            if let Some(ino) = self.by_path.remove(&old) {
                if let Some(n) = self.nodes.get_mut(&ino) {
                    n.path = Some(new.clone());
                }
                self.by_path.insert(new, ino);
            }
        }
    }

    fn drop_if_dead(&mut self, ino: u64) {
        let dead = self.nodes.get(&ino).is_some_and(|n| n.path.is_none() && !n.pinned());
        if dead {
            self.nodes.remove(&ino);
        }
    }

    /// Above the limit, evicts unreferenced inodes (oldest first) down to three quarters of it,
    /// so the scan runs once per many insertions. `keep` (the inode just handed out) stays.
    fn evict_if_needed(&mut self, keep: u64) {
        if self.nodes.len() <= self.limit {
            return;
        }
        let target = self.limit * 3 / 4;
        let mut candidates: Vec<(u64, u64)> = self
            .nodes
            .iter()
            .filter(|&(&ino, n)| ino != ROOT_INO && ino != keep && !n.pinned())
            .map(|(&ino, n)| (n.used, ino))
            .collect();
        candidates.sort_unstable();
        let excess = self.nodes.len().saturating_sub(target);
        for (_, ino) in candidates.into_iter().take(excess) {
            if let Some(n) = self.nodes.remove(&ino) {
                if let Some(p) = n.path {
                    self.by_path.remove(&p);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_is_fixed() {
        let mut t = InodeTable::default();
        assert_eq!(t.path(ROOT_INO).as_deref(), Some("/"));
        assert_eq!(t.lookup("/"), ROOT_INO);
        t.forget(ROOT_INO, 100);
        t.remove_path("/");
        assert_eq!(t.path(ROOT_INO).as_deref(), Some("/"));
        assert!(!t.is_empty());
    }

    #[test]
    fn same_path_same_inode_and_never_reused() {
        let mut t = InodeTable::default();
        let a = t.lookup("/DCIM");
        assert_eq!(t.ino_for("/DCIM"), a);
        assert_eq!(t.find("/DCIM"), Some(a));
        let b = t.ino_for("/Music");
        assert_ne!(a, b);
        t.remove_path("/Music");
        assert_eq!(t.path(b), None);
        let c = t.ino_for("/Music");
        assert_ne!(b, c, "a deleted path gets a fresh inode");
    }

    #[test]
    fn forget_keeps_mapping_until_deleted() {
        let mut t = InodeTable::default();
        let a = t.lookup("/a.txt");
        t.lookup("/a.txt");
        t.forget(a, 1);
        assert_eq!(t.path(a).as_deref(), Some("/a.txt"));
        t.remove_path("/a.txt");
        // Still referenced once: the inode survives with no path.
        assert_eq!(t.path(a), None);
        assert_eq!(t.len(), 2);
        t.forget(a, 1);
        assert_eq!(t.len(), 1);
    }

    #[test]
    fn open_handles_pin_deleted_inodes() {
        let mut t = InodeTable::default();
        let a = t.ino_for("/x");
        assert!(t.open(a));
        t.remove_path("/x");
        assert_eq!(t.len(), 2);
        assert!(!t.open(a), "a deleted inode cannot be opened again");
        t.close(a);
        assert_eq!(t.len(), 1);
    }

    #[test]
    fn rename_moves_descendants_and_replaces_target() {
        let mut t = InodeTable::default();
        let dir = t.lookup("/A");
        let file = t.lookup("/A/b/c.txt");
        let other = t.lookup("/AB");
        let victim = t.lookup("/Z");
        t.rename("/A", "/Z");
        assert_eq!(t.path(dir).as_deref(), Some("/Z"));
        assert_eq!(t.path(file).as_deref(), Some("/Z/b/c.txt"));
        assert_eq!(t.path(other).as_deref(), Some("/AB"), "a sibling with a common prefix stays");
        assert_eq!(t.path(victim), None, "the replaced target loses its path");
        assert_eq!(t.find("/Z"), Some(dir));
        assert_eq!(t.find("/A"), None);
    }

    #[test]
    fn remove_path_covers_subtree_only() {
        let mut t = InodeTable::default();
        let a = t.ino_for("/a/x");
        let ab = t.ino_for("/ab");
        t.remove_path("/a");
        assert_eq!(t.path(a), None);
        assert_eq!(t.path(ab).as_deref(), Some("/ab"));
    }

    #[test]
    fn bounded_by_evicting_unreferenced_oldest_first() {
        let mut t = InodeTable::with_limit(64);
        let pinned = t.lookup("/keep");
        let open = t.ino_for("/open");
        assert!(t.open(open));
        let first = t.ino_for("/f0");
        for i in 1..1000 {
            t.ino_for(&format!("/f{i}"));
            assert!(t.len() <= 65, "len {}", t.len());
        }
        assert_eq!(t.path(pinned).as_deref(), Some("/keep"));
        assert_eq!(t.path(open).as_deref(), Some("/open"));
        assert_eq!(t.path(first), None, "the oldest hint was evicted");
        assert_eq!(t.find("/f999").map(|i| t.path(i)), Some(Some("/f999".to_owned())));
    }

    #[test]
    fn pinned_entries_may_exceed_limit() {
        let mut t = InodeTable::with_limit(16);
        let inos: Vec<u64> = (0..40).map(|i| t.lookup(&format!("/p{i}"))).collect();
        assert_eq!(t.len(), 41);
        for (i, ino) in inos.iter().enumerate() {
            assert_eq!(t.path(*ino), Some(format!("/p{i}")));
        }
    }
}
