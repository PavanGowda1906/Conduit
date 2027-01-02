//! Streaming file transfers between the Mac and the phone in bounded `MAX_CHUNK` pieces, so memory
//! stays flat regardless of file size, plus an in-memory history of recent transfers.

use crate::backend::{IfExists, VfsBackend};
use crate::error::VfsError;
use crate::path::normalize;
use crate::pipeline::Window;
use crate::settle::settled;
use conduit_protocol::vfs::{ReadChunk, MAX_CHUNK};
use conduit_protocol::FileEntry;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Concurrent `vfs.read` requests in flight during a download (`READ_WINDOW * MAX_CHUNK` bytes max).
pub const READ_WINDOW: usize = 4;
/// `vfs.write_chunk` requests in flight during an upload (`WRITE_WINDOW * MAX_CHUNK` bytes max).
pub const WRITE_WINDOW: usize = 4;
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
    /// The link broke it, and it is tried again once the phone is back. Its state is `Running` meanwhile.
    pub waiting: bool,
}

/// What [`TransferHistory::wait`] keeps of the try that broke.
struct Waiting {
    /// As the app calls the file.
    name: String,
    /// Its line in the history. Only the last try gets one.
    record: Option<TransferRecord>,
}

struct LiveEntry {
    direction: TransferDirection,
    name: String,
    total: u64,
    done: Arc<AtomicU64>,
    started_ms: i64,
    /// Set when the [`TransferProgress`] is dropped.
    ended: Option<(TransferState, Instant)>,
    waiting: Option<Waiting>,
}

impl LiveEntry {
    fn new(direction: TransferDirection, name: String, total: u64, done: Arc<AtomicU64>) -> Self {
        Self { direction, name, total, done, started_ms: now_ms(), ended: None, waiting: None }
    }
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
        live.retain(|_, e| e.waiting.is_some() || e.ended.map_or(true, |(_, at)| at.elapsed() < self.linger));
    }

    /// Registers a live transfer of `total_bytes`, shown under the last component of `path`.
    /// A file that waits for its next try goes on in its old row.
    pub fn begin(&self, direction: TransferDirection, path: &str, total_bytes: u64) -> TransferProgress<'_> {
        let done = Arc::new(AtomicU64::new(0));
        let name = display_name(path);
        let mut live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        self.prune(&mut live);
        let id = live
            .iter()
            .find(|(_, e)| e.waiting.is_some() && e.direction == direction && e.name == name)
            .map_or_else(|| self.next_id.fetch_add(1, Ordering::Relaxed), |(id, _)| *id);
        live.insert(id, LiveEntry::new(direction, name, total_bytes, Arc::clone(&done)));
        TransferProgress { history: self, id, done, finished: false }
    }

    /// The link broke the copy of the file `name`, and the app tries it again: until then its row is one that waits, not
    /// one that failed. Call [`Self::settle`] when that is over, however it ended.
    pub fn wait(&self, direction: TransferDirection, name: &str) {
        let mut live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        let mut records = self.records.lock().unwrap_or_else(|e| e.into_inner());
        let at = records.iter().rposition(|r| !r.succeeded && r.direction == direction && display_name(&r.remote_path) == name);
        let record = at.and_then(|i| records.remove(i));
        drop(records);
        let own = |e: &&mut LiveEntry| e.direction == direction && e.waiting.as_ref().is_some_and(|w| w.name == name);
        if let Some(w) = live.values_mut().find(own).and_then(|e| e.waiting.as_mut()) {
            // It broke again before it had a row.
            w.record = record.or(w.record.take());
            return;
        }
        let broke = |e: &LiveEntry| matches!(e.ended, Some((TransferState::Failed, _))) && e.direction == direction;
        // Its row may have another name (a free one on this computer): then it is the one that broke just now.
        let just_now = |e: &LiveEntry| e.ended.is_some_and(|(_, at)| at.elapsed() < Duration::from_secs(1));
        let mut rows = live.iter().rev().filter(|(_, e)| e.waiting.is_none() && broke(e));
        let id = rows.clone().find(|(_, e)| e.name == name).or_else(|| rows.find(|(_, e)| just_now(e))).map(|(id, _)| *id);
        let id = id.unwrap_or_else(|| {
            // It broke before the phone had said how large the file is.
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            live.insert(id, LiveEntry::new(direction, name.to_owned(), 0, Arc::default()));
            id
        });
        if let Some(e) = live.get_mut(&id) {
            e.waiting = Some(Waiting { name: name.to_owned(), record });
        }
    }

    /// The end of [`Self::wait`]. Nothing to do if another try has taken the row over.
    pub fn settle(&self, direction: TransferDirection, name: &str, arrived: bool) {
        let mut live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        let mine = |e: &&mut LiveEntry| e.direction == direction && e.waiting.as_ref().is_some_and(|w| w.name == name);
        let Some(e) = live.values_mut().find(mine) else { return };
        e.ended = Some((if arrived { TransferState::Done } else { TransferState::Failed }, Instant::now()));
        let record = e.waiting.take().and_then(|w| w.record);
        drop(live);
        // A later try that broke before it had a row has its own line.
        let known = |r: &TransferRecord| self.snapshot().iter().any(|n| n.timestamp_ms >= r.timestamp_ms && n.remote_path == r.remote_path);
        if let Some(r) = record.filter(|r| !arrived && !known(r)) {
            self.push(r);
        }
    }

    /// Running transfers plus those that ended within the linger window, oldest first.
    pub fn active(&self) -> Vec<ActiveTransfer> {
        let mut live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        self.prune(&mut live);
        live.iter()
            .map(|(id, e)| {
                let waiting = e.waiting.is_some();
                let state = e.ended.filter(|_| !waiting).map_or(TransferState::Running, |(s, _)| s);
                let done = e.done.load(Ordering::Relaxed).min(e.total);
                ActiveTransfer {
                    id: *id,
                    direction: e.direction,
                    state,
                    name: e.name.clone(),
                    total_bytes: e.total,
                    done_bytes: if state == TransferState::Done { e.total } else { done },
                    started_ms: e.started_ms,
                    waiting,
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

    /// One that failed before the phone had said how large the file is never ran: it is listed all the same.
    fn failed(&self, direction: TransferDirection, remote: &str) {
        let name = display_name(remote);
        let mut live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        if !live.values().any(|e| e.direction == direction && e.name == name && (e.ended.is_some() || e.waiting.is_some())) {
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            let ended = Some((TransferState::Failed, Instant::now()));
            live.insert(id, LiveEntry { ended, ..LiveEntry::new(direction, name, 0, Arc::default()) });
        }
    }

    fn record(&self, direction: TransferDirection, remote: &str, local: &Path, result: Result<u64, &VfsError>) {
        let (bytes, succeeded, error) = match result {
            Ok(b) => (b, true, None),
            Err(e) => {
                // A name that is taken is answered by the app: another name, or the question what to do.
                if *e != VfsError::Conflict {
                    self.failed(direction, remote);
                }
                (0, false, Some(e.to_string()))
            }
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

/// Suffix of a download that is still arriving.
pub const PART_SUFFIX: &str = ".conduit-part";

/// `.<name>.<tag>.conduit-part` beside `local`, unique per call.
fn part_path(local: &Path, attempt: u64) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    // Only to recognize it by: the whole of a long name would leave no room for the tag.
    let name: String = local.file_name().unwrap_or_default().to_string_lossy().chars().take(40).collect();
    local.with_file_name(format!(".{name}.{:x}-{n:x}-{nanos:x}-{attempt}{PART_SUFFIX}", std::process::id()))
}

/// Creates a fresh partial file for `local` (F-46): a unique name, so two downloads to the same
/// place never share one, and `create_new` (`O_EXCL`), which never follows a symlink planted at
/// that name and never truncates someone else's file. The guard removes the file on any failure,
/// also when the caller is cancelled while the file is being made: it comes from where that happens.
async fn create_part(local: &Path) -> Result<(PathBuf, tokio::fs::File, RemoveOnDrop), VfsError> {
    let local = local.to_owned();
    let made = tokio::task::spawn_blocking(move || {
        for attempt in 0..8 {
            let part = part_path(&local, attempt);
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&part) {
                Ok(file) => return Ok((part.clone(), file, RemoveOnDrop::new(part))),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err(VfsError::Conflict)
    });
    let (part, file, guard) = made.await.map_err(std::io::Error::from)??;
    Ok((part, tokio::fs::File::from_std(file), guard))
}

/// Copies phone `remote` to Mac `local` (replacing it). Data lands in a hidden
/// `.<name>.<tag>.conduit-part` first and is renamed into place only when complete.
pub async fn download_file(
    backend: Arc<dyn VfsBackend>,
    remote: &str,
    local: &Path,
    history: &TransferHistory,
) -> Result<u64, VfsError> {
    // From the first read through the rename into place: never switch routes mid-file.
    let _busy = backend.busy_guard();
    let result = settled(|| download_inner(Arc::clone(&backend), remote, local, history)).await;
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
    let (part, mut file, mut part_guard) = create_part(local).await?;
    let b: &dyn VfsBackend = &*backend;
    let path = remote.as_str();
    let result = async {
        let chunk = MAX_CHUNK as u64;
        // An empty file still gets one read so a size change on the phone is detected.
        let mut offsets = (0..size.max(1)).step_by(MAX_CHUNK);
        // Reads run in this task (no spawn): a cancelled download stops all of them.
        let mut window: Window<'_, Result<ReadChunk, VfsError>> = Window::new(READ_WINDOW);
        let mut pending: VecDeque<u64> = VecDeque::with_capacity(READ_WINDOW);
        let mut written: u64 = 0;
        loop {
            while !window.is_full() {
                let Some(offset) = offsets.next() else { break };
                window.push(b.read(path, offset, MAX_CHUNK as u32)).await;
                pending.push_back(offset);
            }
            let (Some(got), Some(offset)) = (window.next().await, pending.pop_front()) else { break };
            let got = got?;
            if got.total_size != size {
                return Err(VfsError::Conflict); // changed on the phone mid-transfer
            }
            let expected = chunk.min(size.saturating_sub(offset));
            if got.data.len() as u64 != expected {
                return Err(VfsError::Protocol(conduit_protocol::ProtocolError::Truncated));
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
    let n = result?;
    tokio::fs::rename(&part, local).await?;
    part_guard.disarm();
    progress.finish();
    Ok(n)
}

/// Deletes a local file when dropped unless [`disarm`](Self::disarm)ed: partial downloads never
/// survive an error or a cancelled caller.
pub struct RemoveOnDrop {
    path: Option<PathBuf>,
}

impl RemoveOnDrop {
    pub fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    /// Keeps the file.
    pub fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        if let Some(p) = self.path.take() {
            // A single unlink; cheap enough for a drop path.
            let _ = std::fs::remove_file(p);
        }
    }
}

/// One staged phone write, the single place for its lifecycle (audit 4.1 collapse, F-13): the
/// busy guard is held from `write_open` until the write ends, a failure is aborted, and a
/// cancelled caller (the future dropped) aborts it from a detached task because `Drop` cannot
/// await; outside a tokio runtime nothing is sent.
pub struct StagedWrite {
    backend: Arc<dyn VfsBackend>,
    id: u32,
    armed: bool,
    _busy: Option<conduit_transport::BusyGuard>,
}

impl StagedWrite {
    pub async fn open(
        backend: Arc<dyn VfsBackend>,
        path: &str,
        expected_size: u64,
        overwrite: IfExists,
    ) -> Result<Self, VfsError> {
        let busy = backend.busy_guard();
        let id = backend.write_open(path, expected_size, overwrite).await?;
        Ok(Self { backend, id, armed: true, _busy: busy })
    }

    pub fn id(&self) -> u32 {
        self.id
    }

    /// Sends in-memory bytes from offset 0 in `MAX_CHUNK` pieces.
    pub async fn write_all(&self, data: &[u8]) -> Result<(), VfsError> {
        for (i, chunk) in data.chunks(MAX_CHUNK).enumerate() {
            self.backend.write_chunk(self.id, (i * MAX_CHUNK) as u64, chunk).await?;
        }
        Ok(())
    }

    pub async fn commit(mut self) -> Result<FileEntry, VfsError> {
        self.armed = false;
        self.backend.write_commit(self.id).await
    }

    pub async fn abort(mut self) {
        self.armed = false;
        let _ = self.backend.write_abort(self.id).await;
    }

    /// Commits after `Ok`, aborts after `Err` (and returns that error).
    pub async fn finish<T>(self, sent: Result<T, VfsError>) -> Result<FileEntry, VfsError> {
        match sent {
            Ok(_) => self.commit().await,
            Err(e) => {
                self.abort().await;
                Err(e)
            }
        }
    }
}

impl Drop for StagedWrite {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let (b, id) = (Arc::clone(&self.backend), self.id);
            rt.spawn(async move {
                let _ = b.write_abort(id).await;
            });
        }
    }
}

async fn read_full(file: &mut tokio::fs::File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = file.read(&mut buf[filled..]).await?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

/// Copies Mac `local` to phone `remote` through a staged write (aborted on any failure).
pub async fn upload_file(
    backend: Arc<dyn VfsBackend>,
    local: &Path,
    remote: &str,
    overwrite: IfExists,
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
    overwrite: IfExists,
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
    // First the phone takes the name: one that is taken is no copy that failed, the app tries another.
    let staged = StagedWrite::open(Arc::clone(&backend), &remote, size, overwrite).await?;
    let mut progress = history.begin(TransferDirection::ToPhone, &remote, size);
    let id = staged.id();
    let b: &dyn VfsBackend = &*backend;
    let sent = async {
        // Up to WRITE_WINDOW chunks in flight, sent in offset order; each owns its buffer.
        let mut window: Window<'_, Result<(usize, Vec<u8>), VfsError>> = Window::new(WRITE_WINDOW);
        let mut spare: Vec<Vec<u8>> = Vec::new();
        let mut offset: u64 = 0;
        let mut eof = false;
        loop {
            while !eof && !window.is_full() {
                let mut buf = spare.pop().unwrap_or_else(|| vec![0u8; MAX_CHUNK]);
                let filled = read_full(&mut file, &mut buf).await?;
                if filled == 0 {
                    eof = true;
                    break;
                }
                if filled < MAX_CHUNK {
                    // A short frame may be sent ahead of full chunks still queued: let those
                    // land first so the phone sees offsets in order.
                    while let Some(r) = window.next().await {
                        let (n, done) = r?;
                        progress.advance(n as u64);
                        spare.push(done);
                    }
                }
                let at = offset;
                window
                    .push(Box::pin(async move {
                        let r = b.write_chunk(id, at, &buf[..filled]).await;
                        r.map(|()| (filled, buf))
                    }))
                    .await;
                offset += filled as u64;
            }
            let Some(r) = window.next().await else { break };
            let (n, done) = r?;
            progress.advance(n as u64);
            spare.push(done);
        }
        if offset != size {
            return Err(VfsError::Conflict); // local file changed while uploading
        }
        Ok::<(), VfsError>(())
    }
    .await;
    let entry = staged.finish(sent).await?;
    progress.finish();
    Ok(entry)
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
        fn write_open<'a>(&'a self, p: &'a str, e: u64, o: IfExists) -> crate::backend::VfsFuture<'a, u32> { self.check(); self.inner.write_open(p, e, o) }
        fn write_chunk<'a>(&'a self, id: u32, o: u64, d: &'a [u8]) -> crate::backend::VfsFuture<'a, ()> { self.check(); self.inner.write_chunk(id, o, d) }
        fn write_commit(&self, id: u32) -> crate::backend::VfsFuture<'_, FileEntry> { self.check(); self.inner.write_commit(id) }
        fn write_abort(&self, id: u32) -> crate::backend::VfsFuture<'_, ()> { self.inner.write_abort(id) }
        fn mkdir<'a>(&'a self, p: &'a str) -> crate::backend::VfsFuture<'a, ()> { self.inner.mkdir(p) }
        fn rename<'a>(&'a self, f: &'a str, t: &'a str, o: IfExists) -> crate::backend::VfsFuture<'a, ()> { self.inner.rename(f, t, o) }
        fn delete<'a>(&'a self, p: &'a str, r: crate::backend::Depth) -> crate::backend::VfsFuture<'a, ()> { self.inner.delete(p, r) }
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
        upload_file(g.clone(), &local, "/Download/out.bin", IfExists::Fail, &h).await.expect("upload");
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

    #[test]
    fn a_copy_that_is_tried_again_waits_in_its_row_and_goes_on_there() {
        use TransferDirection::{ToMac, ToPhone};
        let h = TransferHistory::with_linger(8, Duration::ZERO);
        let gone = || VfsError::Unavailable;
        let look = || h.active().into_iter().map(|t| (t.id, t.name, t.state, t.waiting)).collect::<Vec<_>>();
        let first = h.begin(ToMac, "/DCIM/a.mp4", 10);
        first.advance(4);
        let id = first.id();
        drop(first);
        h.record(ToMac, "/DCIM/a.mp4", Path::new("/x/a.mp4"), Err(&gone()));
        h.wait(ToMac, "a.mp4");
        assert_eq!(look(), [(id, "a.mp4".into(), TransferState::Running, true)], "waits, however long it takes");
        assert!(h.snapshot().is_empty(), "a try that is repeated is no failure to list");
        // Broken again before the phone said anything about the file: the same row, and still one.
        h.record(ToMac, "/DCIM/a.mp4", Path::new("/x/a.mp4"), Err(&gone()));
        h.wait(ToMac, "a.mp4");
        assert_eq!((look().len(), h.snapshot().len()), (1, 0));
        // The other way is another file.
        let other = h.begin(ToPhone, "/Download/a.mp4", 1);
        assert_ne!(other.id(), id);
        drop(other);
        let mut again = h.begin(ToMac, "/DCIM/a.mp4", 10);
        assert_eq!(look(), [(id, "a.mp4".into(), TransferState::Running, false)]);
        h.settle(ToMac, "a.mp4", true);
        assert_eq!(look().len(), 1, "taken over: nothing to settle");
        again.finish();
        drop(again);
        assert!(h.active().is_empty() && h.snapshot().is_empty());
    }

    #[test]
    fn a_copy_that_waited_in_vain_has_failed() {
        let h = TransferHistory::default();
        let to = TransferDirection::ToMac;
        // It broke before it had a row.
        h.record(to, "/DCIM/a.mp4", Path::new("/x/a.mp4"), Err(&VfsError::Unavailable));
        h.wait(to, "a.mp4");
        assert!(h.active().len() == 1 && h.active()[0].waiting && h.snapshot().is_empty());
        h.settle(to, "a.mp4", false);
        assert_eq!((h.active()[0].state, h.active()[0].waiting, h.snapshot().len()), (TransferState::Failed, false, 1));
        // Saved under a free name: the row that broke just now is the one that is meant.
        drop(h.begin(to, "/x/b (2).jpg", 5));
        h.wait(to, "b.jpg");
        let now: Vec<_> = h.active().into_iter().map(|t| (t.name, t.waiting)).collect();
        assert_eq!(now, [("a.mp4".to_owned(), false), ("b (2).jpg".to_owned(), true)]);
        // It had arrived after all.
        h.settle(to, "b.jpg", true);
        assert_eq!(h.active()[1].state, TransferState::Done);
        // The last try has its own line.
        h.record(to, "/DCIM/c", Path::new("/x/c"), Err(&VfsError::Unavailable));
        h.wait(to, "c");
        h.record(to, "/DCIM/c", Path::new("/x/c"), Err(&VfsError::NotFound));
        h.settle(to, "c", false);
        assert_eq!(h.snapshot().iter().filter(|r| r.remote_path == "/DCIM/c").count(), 1);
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
        upload_file(g.clone(), &local, "/Download/up.bin", IfExists::Fail, &h).await.expect("upload");
        let mut seen: Vec<_> = std::mem::take(&mut *g.seen.lock().expect("seen"));
        assert!(seen.remove(0).is_empty(), "no row before the phone took the name");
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
        assert!(upload_file(mem, &local, "/Missing/dir/x.bin", IfExists::Fail, &h).await.is_err());
        let ended: Vec<_> = h.active().into_iter().map(|t| (t.name, t.state, t.direction, t.total_bytes)).collect();
        assert_eq!(
            ended,
            [
                ("nope.bin".to_owned(), TransferState::Failed, TransferDirection::ToMac, 0),
                ("x.bin".to_owned(), TransferState::Failed, TransferDirection::ToPhone, 0),
            ],
            "they never ran, and are listed all the same"
        );
        assert_eq!(h.snapshot().len(), 2);
    }

    /// 4.1 collapse: one staged-write lifecycle. Dropped (a cancelled caller) aborts; a failed
    /// body aborts; a good one commits once.
    #[tokio::test]
    async fn staged_writes_abort_when_dropped_or_failed_and_commit_once() {
        let mem = Arc::new(MemoryVfs::new());
        let backend: Arc<dyn VfsBackend> = mem.clone();
        let dropped = StagedWrite::open(Arc::clone(&backend), "/a.bin", 3, IfExists::Fail).await.expect("open");
        assert_eq!(mem.open_writes(), 1);
        drop(dropped);
        tokio::task::yield_now().await;
        tokio::task::yield_now().await;
        assert_eq!(mem.open_writes(), 0, "aborted on drop");

        let failed = StagedWrite::open(Arc::clone(&backend), "/b.bin", 3, IfExists::Fail).await.expect("open");
        assert_eq!(failed.finish::<()>(Err(VfsError::Conflict)).await, Err(VfsError::Conflict));
        assert_eq!(mem.open_writes(), 0);
        assert!(!mem.exists("/b.bin"));

        let good = StagedWrite::open(Arc::clone(&backend), "/c.bin", 3, IfExists::Fail).await.expect("open");
        let sent = good.write_all(b"abc").await;
        assert_eq!(good.finish(sent).await.expect("commit").size, 3);
        assert!(mem.exists("/c.bin"));
    }

    fn no_parts(dir: &Path) -> bool {
        std::fs::read_dir(dir)
            .expect("dir")
            .all(|e| !e.expect("entry").file_name().to_string_lossy().ends_with(PART_SUFFIX))
    }

    /// F-46: the partial file is never opened through a symlink planted at its name, and two
    /// downloads to the same place get different partial files.
    #[tokio::test]
    async fn partial_files_are_unique_and_never_follow_symlinks() {
        let dir = tmpdir("part");
        let local = dir.join("x.bin");
        let (a, fa, _a) = create_part(&local).await.expect("first");
        let (b, fb, _b) = create_part(&local).await.expect("second");
        assert_ne!(a, b);
        assert!(a.file_name().expect("name").to_string_lossy().starts_with(".x.bin."));
        drop((fa, fb));
        #[cfg(unix)]
        {
            let victim = dir.join("victim");
            std::fs::write(&victim, b"keep").expect("write");
            let planted = part_path(&local, 99);
            std::os::unix::fs::symlink(&victim, &planted).expect("symlink");
            let opened = tokio::fs::OpenOptions::new().write(true).create_new(true).open(&planted).await;
            assert_eq!(opened.expect_err("O_EXCL").kind(), std::io::ErrorKind::AlreadyExists);
            assert_eq!(std::fs::read(&victim).expect("read"), b"keep");
        }
    }

    /// File systems take 255 bytes (Linux) or characters (Mac) for a name.
    #[tokio::test]
    async fn files_with_the_longest_names_arrive() {
        let dir = tmpdir("long");
        for name in ["n".repeat(255), "नमस्ते".repeat(14), "写真".repeat(42)] {
            let (_, _file, _guard) = create_part(&dir.join(name)).await.expect("part");
        }
        let longest = part_path(&dir.join("😀".repeat(63)), 7);
        assert!(longest.file_name().expect("name").len() <= 255);
    }

    /// Cancelled just as the partial file is made: it goes as well.
    #[tokio::test]
    async fn a_download_cancelled_at_its_first_step_leaves_no_file() {
        let dir = tmpdir("cancel-part");
        for i in 0..200 {
            let local = dir.join(format!("{i}.bin"));
            // Asked once, then dropped.
            let _ = tokio::time::timeout(std::time::Duration::ZERO, create_part(&local)).await;
        }
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while !no_parts(&dir) {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("nothing left behind");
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
        assert!(no_parts(&dir));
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
        assert!(!dir.join("n").exists() && no_parts(&dir));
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
        let entry = upload_file(mem.clone(), &local, "/Download/doc.pdf", IfExists::Fail, &h).await.expect("upload");
        assert_eq!(entry.size, data.len() as u64);
        assert_eq!(mem.file("/Download/doc.pdf").expect("on phone"), data);
        assert_eq!(mem.calls.write_chunk.load(std::sync::atomic::Ordering::Relaxed), 4);
        assert_eq!(mem.open_writes(), 0);
        assert_eq!(h.snapshot()[0].direction, TransferDirection::ToPhone);

        // Existing target without overwrite: rejected at open, nothing staged.
        assert_eq!(upload_file(mem.clone(), &local, "/Download/doc.pdf", IfExists::Fail, &h).await, Err(VfsError::Conflict));
        assert!(h.active().iter().all(|t| t.state == TransferState::Done), "the app finds another name: nothing failed");
        // Missing parent directory.
        assert_eq!(upload_file(mem.clone(), &local, "/Nope/doc.pdf", IfExists::Fail, &h).await, Err(VfsError::NotFound));
        assert_eq!(mem.open_writes(), 0);
        assert!(upload_file(mem.clone(), &local, "/Download/doc.pdf", IfExists::Replace, &h).await.is_ok());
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

    /// Memory phone with response latency: handles each request in arrival order (like the
    /// companion's single RPC worker), then answers after `delay`. Records arrival offsets and
    /// the peak number of requests in flight; can fail or hang the request at one offset.
    struct Slow {
        inner: Arc<MemoryVfs>,
        handle: conduit_transport::TransportHandle,
        delay: Duration,
        arrivals: Mutex<Vec<u64>>,
        live: std::sync::atomic::AtomicUsize,
        peak: std::sync::atomic::AtomicUsize,
        commits: std::sync::atomic::AtomicUsize,
        fail_at: Option<u64>,
        hang_at: Option<u64>,
    }

    impl Slow {
        fn new(inner: Arc<MemoryVfs>) -> Self {
            Self {
                inner,
                handle: spawn_handle(),
                delay: Duration::from_millis(25),
                arrivals: Mutex::default(),
                live: Default::default(),
                peak: Default::default(),
                commits: Default::default(),
                fail_at: None,
                hang_at: None,
            }
        }

        fn track<'a, T: Send + 'a>(&'a self, offset: u64, f: crate::backend::VfsFuture<'a, T>) -> crate::backend::VfsFuture<'a, T> {
            use std::sync::atomic::Ordering::SeqCst;
            self.arrivals.lock().expect("arrivals").push(offset);
            let now = self.live.fetch_add(1, SeqCst) + 1;
            self.peak.fetch_max(now, SeqCst);
            let (fail, hang) = (self.fail_at == Some(offset), self.hang_at == Some(offset));
            Box::pin(async move {
                let r = if fail { Err(VfsError::Unavailable) } else { f.await };
                if hang {
                    std::future::pending::<()>().await;
                }
                tokio::time::sleep(self.delay).await;
                self.live.fetch_sub(1, SeqCst);
                r
            })
        }

        fn arrivals(&self) -> Vec<u64> {
            self.arrivals.lock().expect("arrivals").clone()
        }

        fn peak(&self) -> usize {
            self.peak.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    impl VfsBackend for Slow {
        fn list<'a>(&'a self, p: &'a str, o: u32, l: u32) -> crate::backend::VfsFuture<'a, conduit_protocol::vfs::ListPage> { self.inner.list(p, o, l) }
        fn stat<'a>(&'a self, p: &'a str) -> crate::backend::VfsFuture<'a, FileEntry> { self.inner.stat(p) }
        fn read<'a>(&'a self, p: &'a str, o: u64, l: u32) -> crate::backend::VfsFuture<'a, conduit_protocol::vfs::ReadChunk> { self.track(o, self.inner.read(p, o, l)) }
        fn write_open<'a>(&'a self, p: &'a str, e: u64, o: IfExists) -> crate::backend::VfsFuture<'a, u32> { self.inner.write_open(p, e, o) }
        fn write_chunk<'a>(&'a self, id: u32, o: u64, d: &'a [u8]) -> crate::backend::VfsFuture<'a, ()> { self.track(o, self.inner.write_chunk(id, o, d)) }
        fn write_commit(&self, id: u32) -> crate::backend::VfsFuture<'_, FileEntry> {
            self.commits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.inner.write_commit(id)
        }
        fn write_abort(&self, id: u32) -> crate::backend::VfsFuture<'_, ()> { self.inner.write_abort(id) }
        fn mkdir<'a>(&'a self, p: &'a str) -> crate::backend::VfsFuture<'a, ()> { self.inner.mkdir(p) }
        fn rename<'a>(&'a self, f: &'a str, t: &'a str, o: IfExists) -> crate::backend::VfsFuture<'a, ()> { self.inner.rename(f, t, o) }
        fn delete<'a>(&'a self, p: &'a str, r: crate::backend::Depth) -> crate::backend::VfsFuture<'a, ()> { self.inner.delete(p, r) }
        fn storage_summary(&self) -> crate::backend::VfsFuture<'_, conduit_protocol::StorageSummary> { self.inner.storage_summary() }
        fn media_query<'a>(&'a self, c: conduit_protocol::MediaCategory, q: &'a str, o: u32, l: u32) -> crate::backend::VfsFuture<'a, conduit_protocol::vfs::MediaPage> { self.inner.media_query(c, q, o, l) }
        fn media_thumb<'a>(&'a self, p: &'a str, m: u16) -> crate::backend::VfsFuture<'a, conduit_protocol::vfs::Thumbnail> { self.inner.media_thumb(p, m) }
        fn search<'a>(&'a self, r: &'a str, q: &'a str, l: u32) -> crate::backend::VfsFuture<'a, conduit_protocol::vfs::ListPage> { self.inner.search(r, q, l) }
        fn busy_guard(&self) -> Option<conduit_transport::BusyGuard> { Some(self.handle.busy_guard()) }
    }

    fn chunk_offsets(len: usize) -> Vec<u64> {
        (0..len.max(1)).step_by(MAX_CHUNK).map(|o| o as u64).collect()
    }

    /// Task 9: chunks in flight, sent in order, byte-identical, staged commit / rename still done.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn pipelined_transfers_are_byte_identical_and_in_order() {
        let mem = Arc::new(MemoryVfs::new());
        let data = pattern(MAX_CHUNK * 6 + 99);
        mem.put_file("/Download/in.bin", &data).expect("put");
        let dir = tmpdir("pipe");
        let h = TransferHistory::default();

        let up = Arc::new(Slow::new(Arc::clone(&mem)));
        let local = dir.join("src.bin");
        std::fs::write(&local, &data).expect("write");
        let entry = upload_file(up.clone(), &local, "/Download/up.bin", IfExists::Fail, &h).await.expect("upload");
        assert_eq!(entry.size, data.len() as u64);
        assert!(mem.file("/Download/up.bin").expect("on phone") == data, "upload byte-identical");
        assert_eq!(up.arrivals(), chunk_offsets(data.len()), "write_chunks reach the phone in offset order");
        assert_eq!(up.peak(), WRITE_WINDOW, "upload keeps {WRITE_WINDOW} chunks in flight");
        assert_eq!(up.commits.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(mem.open_writes(), 0);

        let down = Arc::new(Slow::new(Arc::clone(&mem)));
        let out = dir.join("down.bin");
        let n = download_file(down.clone(), "/Download/in.bin", &out, &h).await.expect("download");
        assert_eq!(n, data.len() as u64);
        assert!(std::fs::read(&out).expect("read") == data, "download byte-identical");
        assert!(no_parts(&dir), ".conduit-part renamed into place");
        assert_eq!(down.arrivals(), chunk_offsets(data.len()));
        assert_eq!(down.peak(), READ_WINDOW);
        assert_eq!(down.handle.busy_count(), 0);
    }

    #[tokio::test]
    async fn an_error_mid_pipeline_aborts_cleanly() {
        let mem = Arc::new(MemoryVfs::new());
        let data = pattern(MAX_CHUNK * 6 + 1);
        mem.put_file("/Download/in.bin", &data).expect("put");
        let dir = tmpdir("pipe-fail");
        let h = TransferHistory::default();
        let local = dir.join("src.bin");
        std::fs::write(&local, &data).expect("write");

        let mut up = Slow::new(Arc::clone(&mem));
        up.fail_at = Some(2 * MAX_CHUNK as u64);
        let up = Arc::new(up);
        assert_eq!(upload_file(up.clone(), &local, "/Download/up.bin", IfExists::Fail, &h).await, Err(VfsError::Unavailable));
        assert!(!mem.exists("/Download/up.bin"), "nothing committed");
        assert_eq!(mem.open_writes(), 0, "staged write aborted");
        assert_eq!(up.commits.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(up.arrivals().len() <= 2 + WRITE_WINDOW, "stops sending after the failure");
        assert_eq!(up.handle.busy_count(), 0);

        let mut down = Slow::new(Arc::clone(&mem));
        down.fail_at = Some(3 * MAX_CHUNK as u64);
        let down = Arc::new(down);
        let out = dir.join("down.bin");
        assert_eq!(download_file(down.clone(), "/Download/in.bin", &out, &h).await, Err(VfsError::Unavailable));
        assert!(!out.exists() && no_parts(&dir), "no partial file left");
        assert!(down.arrivals().len() <= 3 + READ_WINDOW);
        assert!(h.snapshot().iter().take(2).all(|r| !r.succeeded));
    }

    /// R-12: a cancelled transfer stops, releases the busy guard and leaves nothing behind.
    #[tokio::test]
    async fn cancelled_transfers_stop_and_clean_up() {
        let mem = Arc::new(MemoryVfs::new());
        let data = pattern(MAX_CHUNK * 8);
        mem.put_file("/Download/in.bin", &data).expect("put");
        let dir = tmpdir("pipe-cancel");
        let h = TransferHistory::default();

        let mut down = Slow::new(Arc::clone(&mem));
        down.hang_at = Some(2 * MAX_CHUNK as u64);
        let down = Arc::new(down);
        let out = dir.join("down.bin");
        let run = download_file(down.clone(), "/Download/in.bin", &out, &h);
        assert!(tokio::time::timeout(Duration::from_millis(100), run).await.is_err(), "hung");
        let reads = down.arrivals().len();
        assert!(!out.exists() && no_parts(&dir), "partial file removed on cancel");
        assert_eq!(down.handle.busy_count(), 0, "busy guard released");
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(down.arrivals().len(), reads, "no reads after cancellation");

        let mut up = Slow::new(Arc::clone(&mem));
        up.hang_at = Some(MAX_CHUNK as u64);
        let up = Arc::new(up);
        let local = dir.join("src.bin");
        std::fs::write(&local, &data).expect("write");
        let run = upload_file(up.clone(), &local, "/Download/up.bin", IfExists::Fail, &h);
        assert!(tokio::time::timeout(Duration::from_millis(100), run).await.is_err(), "hung");
        assert_eq!(up.handle.busy_count(), 0, "busy guard released");
        for _ in 0..50 {
            if mem.open_writes() == 0 {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(mem.open_writes(), 0, "the staged write was aborted on the phone");
        assert!(!mem.exists("/Download/up.bin"));
    }
}
