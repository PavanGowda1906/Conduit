//! Streaming file transfers between the Mac and the phone in bounded `MAX_CHUNK` pieces, so memory
//! stays flat regardless of file size, plus an in-memory history of recent transfers.

use crate::backend::VfsBackend;
use crate::error::VfsError;
use crate::path::normalize;
use conduit_protocol::vfs::{ReadChunk, MAX_CHUNK};
use conduit_protocol::FileEntry;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::task::JoinHandle;

/// Concurrent `vfs.read` requests in flight during a download (`READ_WINDOW * MAX_CHUNK` bytes max).
pub const READ_WINDOW: usize = 4;
pub const DEFAULT_HISTORY: usize = 256;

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

/// Bounded ring buffer (memory only; never written to disk).
pub struct TransferHistory {
    capacity: usize,
    records: Mutex<VecDeque<TransferRecord>>,
}

impl Default for TransferHistory {
    fn default() -> Self {
        Self::new(DEFAULT_HISTORY)
    }
}

impl TransferHistory {
    pub fn new(capacity: usize) -> Self {
        Self { capacity: capacity.max(1), records: Mutex::new(VecDeque::new()) }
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
    let result = download_inner(backend, remote, local).await;
    history.record(TransferDirection::ToMac, remote, local, result.as_ref().map(|b| *b));
    result
}

async fn download_inner(backend: Arc<dyn VfsBackend>, remote: &str, local: &Path) -> Result<u64, VfsError> {
    if !local.is_absolute() {
        return Err(VfsError::InvalidPath);
    }
    let remote = normalize(remote)?;
    let entry = backend.stat(&remote).await?;
    if entry.is_dir {
        return Err(VfsError::Conflict);
    }
    let size = entry.size;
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
    let result = upload_inner(backend, local, remote, overwrite).await;
    history.record(TransferDirection::ToPhone, remote, local, result.as_ref().map(|e| e.size));
    result
}

async fn upload_inner(backend: Arc<dyn VfsBackend>, local: &Path, remote: &str, overwrite: bool) -> Result<FileEntry, VfsError> {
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
        }
        if offset != size {
            return Err(VfsError::Conflict); // local file changed while uploading
        }
        Ok::<(), VfsError>(())
    }
    .await;
    match sent {
        Ok(()) => backend.write_commit(id).await,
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
    }

    impl Guarded {
        fn check(&self) {
            if self.handle.busy_count() == 0 {
                self.unguarded.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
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
        let g = Arc::new(Guarded { inner: mem, handle: handle.clone(), unguarded: Default::default() });
        let dir = tmpdir("guard");
        let local = dir.join("in.bin");
        let h = TransferHistory::default();
        download_file(g.clone(), "/Download/in.bin", &local, &h).await.expect("download");
        upload_file(g.clone(), &local, "/Download/out.bin", false, &h).await.expect("upload");
        assert_eq!(g.unguarded.load(std::sync::atomic::Ordering::SeqCst), 0, "every call ran under the guard");
        assert_eq!(handle.busy_count(), 0, "released when the transfer ends");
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
