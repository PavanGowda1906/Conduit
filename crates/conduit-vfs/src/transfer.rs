//! Streaming file transfers between the Mac and the phone in bounded `MAX_CHUNK` pieces, so memory
//! stays flat regardless of file size, plus an in-memory history of recent transfers.

use crate::backend::VfsBackend;
use crate::error::VfsError;
use crate::path::normalize;
use conduit_protocol::vfs::{ReadChunk, MAX_CHUNK};
use conduit_protocol::FileEntry;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::task::JoinHandle;

/// Concurrent `vfs.read` requests in flight during a download (`READ_WINDOW * MAX_CHUNK` bytes max).
pub const READ_WINDOW: usize = 4;
pub const DEFAULT_HISTORY: usize = 256;
/// How long a finished transfer stays listed by [`TransferHistory::active`], so a poller sees how
/// it ended even when it started and finished between two polls.
pub const DEFAULT_LINGER: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferDirection {
    ToMac,
    ToPhone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferRecord {
    pub direction: TransferDirection,
    pub remote_path: String,
    pub local_path: String,
    pub bytes: u64,
    pub timestamp_ms: i64,
    pub succeeded: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferState {
    Running,
    Done,
    Failed,
}

/// A transfer in flight or just ended: how far it got, for progress bars and speed graphs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveTransfer {
    pub id: u64,
    pub direction: TransferDirection,
    pub state: TransferState,
    /// Last path component only (no folders, never file content).
    pub name: String,
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub started_ms: i64,
}

struct LiveEntry {
    direction: TransferDirection,
    name: String,
    total: u64,
    done: Arc<AtomicU64>,
    started_ms: i64,
    /// Set when the [`TransferProgress`] is dropped.
    ended: Option<(TransferState, Instant)>,
}

/// Registration of one live transfer. Call [`finish`](Self::finish) once the data is safely in
/// place; dropping it ends the transfer as `Done` if finished and `Failed` otherwise (error or
/// aborted task), so no row can stay stuck mid-progress.
pub struct TransferProgress<'a> {
    history: &'a TransferHistory,
    id: u64,
    done: Arc<AtomicU64>,
    finished: bool,
}

impl TransferProgress<'_> {
    /// Adds `bytes` that reached their destination.
    pub fn advance(&self, bytes: u64) {
        self.done.fetch_add(bytes, Ordering::Relaxed);
    }

    /// Marks the transfer as completed successfully.
    pub fn finish(&mut self) {
        self.finished = true;
    }

    pub fn id(&self) -> u64 {
        self.id
    }
}

impl Drop for TransferProgress<'_> {
    fn drop(&mut self) {
        let state = if self.finished { TransferState::Done } else { TransferState::Failed };
        let mut live = self.history.live.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = live.get_mut(&self.id) {
            entry.ended = Some((state, Instant::now()));
        }
    }
}

/// Bounded ring buffer of finished transfers plus the set of live ones (memory only; never
/// written to disk).
pub struct TransferHistory {
    capacity: usize,
    records: Mutex<VecDeque<TransferRecord>>,
    live: Mutex<BTreeMap<u64, LiveEntry>>,
    next_id: AtomicU64,
    linger: Duration,
}

impl Default for TransferHistory {
    fn default() -> Self {
        Self::new(DEFAULT_HISTORY)
    }
}

impl TransferHistory {
    pub fn new(capacity: usize) -> Self {
        Self::with_linger(capacity, DEFAULT_LINGER)
    }

    /// Like [`new`](Self::new), keeping ended transfers in [`active`](Self::active) for `linger`.
    pub fn with_linger(capacity: usize, linger: Duration) -> Self {
        Self {
            capacity: capacity.max(1),
            records: Mutex::new(VecDeque::new()),
            live: Mutex::new(BTreeMap::new()),
            next_id: AtomicU64::new(1),
            linger,
        }
    }

    fn prune(&self, live: &mut BTreeMap<u64, LiveEntry>) {
        live.retain(|_, e| e.ended.map_or(true, |(_, at)| at.elapsed() < self.linger));
    }

    /// Registers a live transfer of `total_bytes`, shown under the last component of `path`.
    pub fn begin(&self, direction: TransferDirection, path: &str, total_bytes: u64) -> TransferProgress<'_> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let done = Arc::new(AtomicU64::new(0));
        let name = display_name(path);
        let entry =
            LiveEntry { direction, name, total: total_bytes, done: Arc::clone(&done), started_ms: now_ms(), ended: None };
        let mut live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        self.prune(&mut live);
        live.insert(id, entry);
        TransferProgress { history: self, id, done, finished: false }
    }

    /// Running transfers plus those that ended within the linger window, oldest first.
    pub fn active(&self) -> Vec<ActiveTransfer> {
        let mut live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        self.prune(&mut live);
        live.iter()
            .map(|(id, e)| {
                let state = e.ended.map_or(TransferState::Running, |(s, _)| s);
                let done = e.done.load(Ordering::Relaxed).min(e.total);
                ActiveTransfer {
                    id: *id,
                    direction: e.direction,
                    state,
                    name: e.name.clone(),
                    total_bytes: e.total,
                    done_bytes: if state == TransferState::Done { e.total } else { done },
                    started_ms: e.started_ms,
                }
            })
            .collect()
    }

    pub fn push(&self, record: TransferRecord) {
        let mut r = self.records.lock().unwrap_or_else(|e| e.into_inner());
        if r.len() == self.capacity {
            r.pop_front();
        }
        r.push_back(record);
    }

    /// Newest first.
    pub fn snapshot(&self) -> Vec<TransferRecord> {
        self.records.lock().unwrap_or_else(|e| e.into_inner()).iter().rev().cloned().collect()
    }

    fn record(&self, direction: TransferDirection, remote: &str, local: &Path, result: Result<u64, &VfsError>) {
        let (bytes, succeeded, error) = match result {
            Ok(b) => (b, true, None),
            Err(e) => (0, false, Some(e.to_string())),
        };
        self.push(TransferRecord {
            direction,
            remote_path: remote.to_owned(),
            local_path: local.display().to_string(),
            bytes,
            timestamp_ms: now_ms(),
            succeeded,
            error,
        });
    }
}

fn display_name(path: &str) -> String {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default().to_owned()
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX)).unwrap_or(0)
}

fn part_path(local: &Path) -> PathBuf {
    let mut name = local.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".conduit-part");
    local.with_file_name(name)
}

/// Copies phone `remote` to Mac `local` (replacing it). Data lands in `<local>.conduit-part`
/// first and is renamed into place only when complete.
pub async fn download_file(
    backend: Arc<dyn VfsBackend>,
    remote: &str,
    local: &Path,
    history: &TransferHistory,
) -> Result<u64, VfsError> {
    // From the first read through the rename into place: never switch routes mid-file.
    let _busy = backend.busy_guard();
    let result = download_inner(backend, remote, local, history).await;
    history.record(TransferDirection::ToMac, remote, local, result.as_ref().map(|b| *b));
    result
}

async fn download_inner(
    backend: Arc<dyn VfsBackend>,
    remote: &str,
    local: &Path,
    history: &TransferHistory,
) -> Result<u64, VfsError> {
    if !local.is_absolute() {
        return Err(VfsError::InvalidPath);
    }
    let remote = normalize(remote)?;
    let entry = backend.stat(&remote).await?;
    if entry.is_dir {
        return Err(VfsError::Conflict);
    }
    let size = entry.size;
    let mut progress = history.begin(TransferDirection::ToMac, &remote, size);
    let part = part_path(local);
    let mut file = tokio::fs::File::create(&part).await?;
    let result = async {
        let chunk = MAX_CHUNK as u64;
        // An empty file still gets one read so a size change on the phone is detected.
        let mut offsets = (0..size.max(1)).step_by(MAX_CHUNK);
        let mut inflight: VecDeque<(u64, JoinHandle<Result<ReadChunk, VfsError>>)> = VecDeque::new();
        let mut written: u64 = 0;
        loop {
            while inflight.len() < READ_WINDOW {
                let Some(offset) = offsets.next() else { break };
                let (b, p) = (Arc::clone(&backend), remote.clone());
                inflight.push_back((offset, tokio::spawn(async move { b.read(&p, offset, MAX_CHUNK as u32).await })));
            }
            let Some((offset, task)) = inflight.pop_front() else { break };
            let got = task.await.map_err(|_| VfsError::Io("read task failed".into()))??;
            if got.total_size != size {
                return Err(VfsError::Conflict); // changed on the phone mid-transfer
            }
            let expected = chunk.min(size.saturating_sub(offset));
            if got.data.len() as u64 != expected {
                return Err(VfsError::Protocol("short read".into()));
            }
            file.write_all(&got.data).await?;
            written += expected;
            progress.advance(expected);
        }
        file.flush().await?;
        file.sync_all().await?;
        Ok::<u64, VfsError>(written)
    }
    .await;
    drop(file);
    match result {
        Ok(n) => {
            tokio::fs::rename(&part, local).await?;
            progress.finish();
            Ok(n)
        }
        Err(e) => {
            let _ = tokio::fs::remove_file(&part).await;
            Err(e)
        }
    }
}

/// Copies Mac `local` to phone `remote` through a staged write (aborted on any failure).
pub async fn upload_file(
    backend: Arc<dyn VfsBackend>,
    local: &Path,
    remote: &str,
    overwrite: bool,
    history: &TransferHistory,
) -> Result<FileEntry, VfsError> {
    // From write_open through write_commit: the phone drops a replaced session's staged file.
    let _busy = backend.busy_guard();
    let result = upload_inner(backend, local, remote, overwrite, history).await;
    history.record(TransferDirection::ToPhone, remote, local, result.as_ref().map(|e| e.size));
    result
}

async fn upload_inner(
    backend: Arc<dyn VfsBackend>,
    local: &Path,
    remote: &str,
    overwrite: bool,
    history: &TransferHistory,
) -> Result<FileEntry, VfsError> {
    if !local.is_absolute() {
        return Err(VfsError::InvalidPath);
    }
    let remote = normalize(remote)?;
    let mut file = tokio::fs::File::open(local).await?;
    let meta = file.metadata().await?;
    if !meta.is_file() {
        return Err(VfsError::Conflict);
    }
    let size = meta.len();
    let mut progress = history.begin(TransferDirection::ToPhone, &remote, size);
    let id = backend.write_open(&remote, size, overwrite).await?;
    let sent = async {
        let mut buf = vec![0u8; MAX_CHUNK];
        let mut offset: u64 = 0;
        loop {
            let mut filled = 0;
            while filled < buf.len() {
                let n = file.read(&mut buf[filled..]).await?;
                if n == 0 {
                    break;
                }
                filled += n;
            }
            if filled == 0 {
                break;
            }
            backend.write_chunk(id, offset, &buf[..filled]).await?;
            offset += filled as u64;
            progress.advance(filled as u64);
        }
        if offset != size {
            return Err(VfsError::Conflict); // local file changed while uploading
        }
        Ok::<(), VfsError>(())
    }
    .await;
    match sent {
        Ok(()) => {
            let entry = backend.write_commit(id).await?;
            progress.finish();
            Ok(entry)
        }
        Err(e) => {
            let _ = backend.write_abort(id).await;
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryVfs;

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("conduit-vfs-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("tmp");
        d
    }

    fn pattern(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 31 % 251) as u8).collect()
    }

    /// Memory phone whose every chunk checks that the transfer holds the tunnel's busy guard.
    struct Guarded {
        inner: Arc<MemoryVfs>,
        handle: conduit_transport::TransportHandle,
        unguarded: std::sync::atomic::AtomicUsize,
        /// When set, every call records the live transfers it can see.
        watch: Option<Arc<TransferHistory>>,
        seen: Mutex<Vec<Vec<ActiveTransfer>>>,
    }

    impl Guarded {
        fn new(inner: Arc<MemoryVfs>, handle: conduit_transport::TransportHandle, watch: Option<Arc<TransferHistory>>) -> Self {
            Self { inner, handle, unguarded: Default::default(), watch, seen: Mutex::default() }
        }

        fn check(&self) {
            if self.handle.busy_count() == 0 {
                self.unguarded.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            if let Some(h) = &self.watch {
                self.seen.lock().expect("seen").push(h.active());
            }
        }
    }

    impl VfsBackend for Guarded {
        fn list<'a>(&'a self, p: &'a str, o: u32, l: u32) -> crate::backend::VfsFuture<'a, conduit_protocol::vfs::ListPage> { self.inner.list(p, o, l) }
        fn stat<'a>(&'a self, p: &'a str) -> crate::backend::VfsFuture<'a, FileEntry> { self.inner.stat(p) }
        fn read<'a>(&'a self, p: &'a str, o: u64, l: u32) -> crate::backend::VfsFuture<'a, conduit_protocol::vfs::ReadChunk> {
            self.check();
            self.inner.read(p, o, l)
        }
        fn write_open<'a>(&'a self, p: &'a str, e: u64, o: bool) -> crate::backend::VfsFuture<'a, u32> { self.check(); self.inner.write_open(p, e, o) }
        fn write_chunk<'a>(&'a self, id: u32, o: u64, d: &'a [u8]) -> crate::backend::VfsFuture<'a, ()> { self.check(); self.inner.write_chunk(id, o, d) }
        fn write_commit(&self, id: u32) -> crate::backend::VfsFuture<'_, FileEntry> { self.check(); self.inner.write_commit(id) }
        fn write_abort(&self, id: u32) -> crate::backend::VfsFuture<'_, ()> { self.inner.write_abort(id) }
        fn mkdir<'a>(&'a self, p: &'a str) -> crate::backend::VfsFuture<'a, ()> { self.inner.mkdir(p) }
        fn rename<'a>(&'a self, f: &'a str, t: &'a str, o: bool) -> crate::backend::VfsFuture<'a, ()> { self.inner.rename(f, t, o) }
        fn delete<'a>(&'a self, p: &'a str, r: bool) -> crate::backend::VfsFuture<'a, ()> { self.inner.delete(p, r) }
        fn storage_summary(&self) -> crate::backend::VfsFuture<'_, conduit_protocol::StorageSummary> { self.inner.storage_summary() }
        fn media_query<'a>(&'a self, c: conduit_protocol::MediaCategory, q: &'a str, o: u32, l: u32) -> crate::backend::VfsFuture<'a, conduit_protocol::vfs::MediaPage> { self.inner.media_query(c, q, o, l) }
        fn media_thumb<'a>(&'a self, p: &'a str, m: u16) -> crate::backend::VfsFuture<'a, conduit_protocol::vfs::Thumbnail> { self.inner.media_thumb(p, m) }
        fn search<'a>(&'a self, r: &'a str, q: &'a str, l: u32) -> crate::backend::VfsFuture<'a, conduit_protocol::vfs::ListPage> { self.inner.search(r, q, l) }
        fn busy_guard(&self) -> Option<conduit_transport::BusyGuard> { Some(self.handle.busy_guard()) }
    }

    /// An Auto-mode USB upgrade must never land between two chunks of one file.
    #[tokio::test]
    async fn transfers_hold_the_busy_guard_from_first_to_last_call() {
        let mem = Arc::new(MemoryVfs::new());
        let data = pattern(MAX_CHUNK * 3 + 7);
        mem.put_file("/Download/in.bin", &data).expect("put");
        let handle = conduit_transport::TransportHandle::spawn(
            conduit_transport::TransportConfig::new(1, vec![7; 32]),
            Arc::new(conduit_transport::NoopHooks),
        );
        let g = Arc::new(Guarded::new(mem, handle.clone(), None));
        let dir = tmpdir("guard");
        let local = dir.join("in.bin");
        let h = TransferHistory::default();
        download_file(g.clone(), "/Download/in.bin", &local, &h).await.expect("download");
        upload_file(g.clone(), &local, "/Download/out.bin", false, &h).await.expect("upload");
        assert_eq!(g.unguarded.load(std::sync::atomic::Ordering::SeqCst), 0, "every call ran under the guard");
        assert_eq!(handle.busy_count(), 0, "released when the transfer ends");
    }

    fn spawn_handle() -> conduit_transport::TransportHandle {
        conduit_transport::TransportHandle::spawn(
            conduit_transport::TransportConfig::new(1, vec![7; 32]),
            Arc::new(conduit_transport::NoopHooks),
        )
    }

    #[test]
    fn progress_registry_tracks_ends_and_prunes() {
        let h = TransferHistory::default();
        assert!(h.active().is_empty());
        let a = h.begin(TransferDirection::ToPhone, "/sdcard/Download/a.zip", 10);
        let mut b = h.begin(TransferDirection::ToMac, "/Users/x/b.mov/", 4);
        a.advance(3);
        b.advance(9); // never reported past the total
        let live = h.active();
        assert_eq!(live.len(), 2);
        assert_eq!((live[0].id, live[0].name.as_str(), live[0].done_bytes, live[0].total_bytes), (a.id(), "a.zip", 3, 10));
        assert_eq!((live[1].name.as_str(), live[1].done_bytes, live[1].direction), ("b.mov", 4, TransferDirection::ToMac));
        assert!(live.iter().all(|t| t.state == TransferState::Running));
        let (a_id, b_id) = (a.id(), b.id());
        drop(a); // never finished: an error or an aborted task
        b.finish();
        drop(b);
        let ended = h.active();
        assert_eq!(ended.iter().map(|t| (t.id, t.state)).collect::<Vec<_>>(),
                   vec![(a_id, TransferState::Failed), (b_id, TransferState::Done)], "still listed while lingering");
        assert_eq!(ended[0].done_bytes, 3, "a failed row keeps how far it got");
        assert!(h.snapshot().is_empty(), "the live registry never writes history by itself");

        let quick = TransferHistory::with_linger(8, Duration::ZERO);
        drop(quick.begin(TransferDirection::ToMac, "x", 1));
        assert!(quick.active().is_empty(), "ended rows are pruned after the linger window");
    }

    /// The progress a UI polls grows chunk by chunk, and the row disappears when the file is done.
    #[tokio::test]
    async fn transfers_report_progress_while_running() {
        let mem = Arc::new(MemoryVfs::new());
        let data = pattern(MAX_CHUNK * 3 + 7);
        mem.put_file("/Download/in.bin", &data).expect("put");
        let h = Arc::new(TransferHistory::default());
        let g = Arc::new(Guarded::new(mem, spawn_handle(), Some(Arc::clone(&h))));
        let dir = tmpdir("progress");
        let local = dir.join("in.bin");
        let size = data.len() as u64;

        std::fs::write(&local, &data).expect("write");
        upload_file(g.clone(), &local, "/Download/up.bin", false, &h).await.expect("upload");
        let seen: Vec<_> = std::mem::take(&mut *g.seen.lock().expect("seen"));
        let done: Vec<u64> = seen.iter().filter_map(|v| v.first()).map(|t| t.done_bytes).collect();
        assert!(seen.iter().all(|v| v.len() == 1 && v[0].direction == TransferDirection::ToPhone && v[0].total_bytes == size));
        assert_eq!(done.first(), Some(&0), "registered before the first byte");
        assert!(done.windows(2).all(|w| w[0] <= w[1]), "never goes backwards");
        assert_eq!(done.last(), Some(&(MAX_CHUNK as u64 * 3 + 7)), "commit sees every byte sent");
        assert_eq!(seen[0][0].name, "up.bin");
        assert!(seen.iter().all(|v| v[0].state == TransferState::Running));
        let ended = h.active();
        assert_eq!((ended.len(), ended[0].state, ended[0].done_bytes), (1, TransferState::Done, size));

        download_file(g.clone(), "/Download/in.bin", &dir.join("down.bin"), &h).await.expect("download");
        let seen = std::mem::take(&mut *g.seen.lock().expect("seen"));
        let mine: Vec<_> = seen.iter().filter_map(|v| v.iter().find(|t| t.direction == TransferDirection::ToMac)).collect();
        assert!(!mine.is_empty() && mine.iter().all(|t| t.total_bytes == size && t.state == TransferState::Running));
        let down = h.active().into_iter().find(|t| t.direction == TransferDirection::ToMac).expect("listed");
        assert_eq!((down.state, down.done_bytes, down.name.as_str()), (TransferState::Done, size, "in.bin"));
    }

    #[tokio::test]
    async fn failed_transfers_end_as_failed() {
        let mem = Arc::new(MemoryVfs::new());
        let h = TransferHistory::default();
        let dir = tmpdir("progress-fail");
        assert!(download_file(mem.clone(), "/nope.bin", &dir.join("n"), &h).await.is_err());
        let local = dir.join("x.bin");
        std::fs::write(&local, pattern(10)).expect("write");
        // No parent folder on the phone: write_open fails after the transfer registered.
        assert!(upload_file(mem, &local, "/Missing/dir/x.bin", false, &h).await.is_err());
        let ended = h.active();
        assert_eq!(ended.len(), 1, "the download failed before it knew the size, so it never registered");
        assert_eq!((ended[0].state, ended[0].direction), (TransferState::Failed, TransferDirection::ToPhone));
        assert_eq!(h.snapshot().len(), 2);
    }

    #[tokio::test]
    async fn download_streams_in_bounded_chunks() {
        let mem = Arc::new(MemoryVfs::new());
        let data = pattern(MAX_CHUNK * 5 + 123);
        mem.put_file("/Movies/big.mp4", &data).expect("put");
        let dir = tmpdir("dl");
        let local = dir.join("big.mp4");
        let h = TransferHistory::default();
        let n = download_file(mem.clone(), "/sdcard/Movies/big.mp4", &local, &h).await.expect("download");
        assert_eq!(n, data.len() as u64);
        assert_eq!(std::fs::read(&local).expect("read"), data);
        assert!(!part_path(&local).exists());
        assert_eq!(mem.calls.read.load(std::sync::atomic::Ordering::Relaxed), 6, "one read per 256 KiB chunk");
        let rec = &h.snapshot()[0];
        assert_eq!((rec.direction, rec.succeeded, rec.bytes), (TransferDirection::ToMac, true, n));
        assert_eq!(rec.remote_path, "/sdcard/Movies/big.mp4");
    }

    #[tokio::test]
    async fn download_empty_and_missing() {
        let mem = Arc::new(MemoryVfs::new());
        mem.put_file("/empty.txt", b"").expect("put");
        let dir = tmpdir("dl0");
        let h = TransferHistory::default();
        assert_eq!(download_file(mem.clone(), "/empty.txt", &dir.join("e.txt"), &h).await, Ok(0));
        assert_eq!(std::fs::read(dir.join("e.txt")).expect("read").len(), 0);
        let err = download_file(mem.clone(), "/nope", &dir.join("n"), &h).await;
        assert_eq!(err, Err(VfsError::NotFound));
        assert!(!dir.join("n").exists() && !part_path(&dir.join("n")).exists());
        let latest = &h.snapshot()[0];
        assert!(!latest.succeeded && latest.error.is_some());
        assert_eq!(download_file(mem, "/empty.txt", Path::new("relative"), &h).await, Err(VfsError::InvalidPath));
    }

    #[tokio::test]
    async fn upload_streams_and_commits() {
        let mem = Arc::new(MemoryVfs::new());
        mem.put_file("/Download/.keep", b"").expect("put");
        let dir = tmpdir("ul");
        let local = dir.join("doc.pdf");
        let data = pattern(MAX_CHUNK * 3 + 7);
        std::fs::write(&local, &data).expect("write");
        let h = TransferHistory::default();
        let entry = upload_file(mem.clone(), &local, "/Download/doc.pdf", false, &h).await.expect("upload");
        assert_eq!(entry.size, data.len() as u64);
        assert_eq!(mem.file("/Download/doc.pdf").expect("on phone"), data);
        assert_eq!(mem.calls.write_chunk.load(std::sync::atomic::Ordering::Relaxed), 4);
        assert_eq!(mem.open_writes(), 0);
        assert_eq!(h.snapshot()[0].direction, TransferDirection::ToPhone);

        // Existing target without overwrite: rejected at open, nothing staged.
        assert_eq!(upload_file(mem.clone(), &local, "/Download/doc.pdf", false, &h).await, Err(VfsError::Conflict));
        // Missing parent directory.
        assert_eq!(upload_file(mem.clone(), &local, "/Nope/doc.pdf", false, &h).await, Err(VfsError::NotFound));
        assert_eq!(mem.open_writes(), 0);
        assert!(upload_file(mem.clone(), &local, "/Download/doc.pdf", true, &h).await.is_ok());
    }

    #[test]
    fn history_is_a_bounded_ring() {
        let h = TransferHistory::new(3);
        for i in 0..5 {
            h.push(TransferRecord {
                direction: TransferDirection::ToMac,
                remote_path: format!("/{i}"),
                local_path: String::new(),
                bytes: i,
                timestamp_ms: 0,
                succeeded: true,
                error: None,
            });
        }
        let names: Vec<String> = h.snapshot().into_iter().map(|r| r.remote_path).collect();
        assert_eq!(names, ["/4", "/3", "/2"]);
    }
}
