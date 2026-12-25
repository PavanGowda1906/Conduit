//! Private local staging for files opened for writing.
//!
//! The phone accepts only sequential, staged uploads (`write_open` / `write_chunk` /
//! `write_commit`), while programs write at arbitrary offsets. Each writable handle therefore
//! gets an anonymous local file: created `0600` with `O_EXCL` in the private staging folder and
//! unlinked at once, so nobody else can open it and it vanishes with the handle (or a crash).
//! On `flush`/`fsync`/`release` the whole file is uploaded through a staged write that replaces
//! the phone file; any failure aborts the staged write so the phone never keeps half a file.

use crate::map::{errno, Op};
use conduit_protocol::vfs::MAX_CHUNK;
use conduit_protocol::FileEntry;
use conduit_vfs::{IfExists, StagedWrite, VfsBackend, VfsError};
use fuser::Errno;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::SystemTime;

/// Creates `dir` (and parents) as a private `0700` folder, tightening an existing one we own.
pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let meta = std::fs::symlink_metadata(dir)?;
    if !meta.is_dir() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "staging path is not a folder"));
    }
    if meta.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// One writable handle's local copy of the file.
#[derive(Debug)]
pub struct Staging {
    file: File,
    len: AtomicU64,
    /// Local changes not yet on the phone.
    dirty: AtomicBool,
    /// Last local change, shown as the file's mtime while it is open.
    modified: std::sync::Mutex<SystemTime>,
    /// One upload at a time per handle (a `flush` racing the `release`).
    upload: tokio::sync::Mutex<()>,
}

impl Staging {
    /// A fresh anonymous staging file in `dir`. `dirty` marks it as needing an upload even if
    /// nothing is written (a newly created or truncated file).
    pub fn create(dir: &Path, dirty: bool) -> io::Result<Self> {
        ensure_private_dir(dir)?;
        let file = create_unique(dir)?;
        Ok(Self {
            file,
            len: AtomicU64::new(0),
            dirty: AtomicBool::new(dirty),
            modified: std::sync::Mutex::new(SystemTime::now()),
            upload: tokio::sync::Mutex::new(()),
        })
    }

    pub fn len(&self) -> u64 {
        self.len.load(Ordering::Acquire)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty.load(Ordering::Acquire)
    }

    pub fn modified(&self) -> SystemTime {
        *self.modified.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn touch(&self) {
        self.dirty.store(true, Ordering::Release);
        *self.modified.lock().unwrap_or_else(|e| e.into_inner()) = SystemTime::now();
    }

    /// Writes `data` at `offset`, growing the file as needed.
    pub fn write_at(&self, offset: u64, data: &[u8]) -> io::Result<usize> {
        self.file.write_all_at(data, offset)?;
        let end = offset.saturating_add(data.len() as u64);
        self.len.fetch_max(end, Ordering::AcqRel);
        self.touch();
        Ok(data.len())
    }

    /// Up to `size` bytes from `offset` (fewer at the end of the file).
    pub fn read_at(&self, offset: u64, size: u32) -> io::Result<Vec<u8>> {
        let len = self.len();
        if offset >= len {
            return Ok(Vec::new());
        }
        let want = (len - offset).min(u64::from(size));
        let mut buf = vec![0u8; usize::try_from(want).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?];
        let mut filled = 0;
        while filled < buf.len() {
            let n = self.file.read_at(&mut buf[filled..], offset + filled as u64)?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        buf.truncate(filled);
        Ok(buf)
    }

    /// Truncates or extends (with zeros) to `len` bytes.
    pub fn set_len(&self, len: u64) -> io::Result<()> {
        self.file.set_len(len)?;
        self.len.store(len, Ordering::Release);
        self.touch();
        Ok(())
    }

    /// Copies the phone file at `path` into this (empty) staging file, for a file opened for
    /// writing without `O_TRUNC`. Leaves the staging clean: an untouched handle uploads nothing.
    pub async fn fill_from(&self, vfs: &dyn VfsBackend, path: &str) -> Result<(), VfsError> {
        let mut offset = 0u64;
        let mut total = None;
        loop {
            let chunk = vfs.read(path, offset, MAX_CHUNK as u32).await?;
            if *total.get_or_insert(chunk.total_size) != chunk.total_size {
                return Err(VfsError::Conflict); // changed on the phone while reading
            }
            if !chunk.data.is_empty() {
                self.file.write_all_at(&chunk.data, offset)?;
                offset += chunk.data.len() as u64;
            }
            if offset != chunk.total_size && (chunk.eof || chunk.data.is_empty()) {
                return Err(VfsError::Conflict); // changed on the phone while reading
            }
            if chunk.eof || offset >= chunk.total_size {
                break;
            }
        }
        self.len.store(offset, Ordering::Release);
        self.dirty.store(false, Ordering::Release);
        Ok(())
    }

    /// Uploads the staged contents to `path` on the phone if there are local changes. Writes
    /// that land during the upload leave the staging dirty for the next flush.
    pub async fn upload_if_dirty(&self, vfs: Arc<dyn VfsBackend>, path: &str) -> Result<Option<FileEntry>, VfsError> {
        let _one = self.upload.lock().await;
        if !self.dirty.swap(false, Ordering::AcqRel) {
            return Ok(None);
        }
        match self.upload_now(vfs, path).await {
            Ok(entry) => Ok(Some(entry)),
            Err(e) => {
                self.dirty.store(true, Ordering::Release);
                Err(e)
            }
        }
    }

    async fn upload_now(&self, vfs: Arc<dyn VfsBackend>, path: &str) -> Result<FileEntry, VfsError> {
        let size = self.len();
        let staged = StagedWrite::open(Arc::clone(&vfs), path, size, IfExists::Replace).await?;
        let id = staged.id();
        let sent = async {
            let mut buf = vec![0u8; MAX_CHUNK];
            let mut offset = 0u64;
            while offset < size {
                let want = usize::try_from((size - offset).min(MAX_CHUNK as u64)).map_err(|_| VfsError::TooLarge)?;
                let n = read_exact_at(&self.file, &mut buf[..want], offset)?;
                vfs.write_chunk(id, offset, &buf[..n]).await?;
                offset += n as u64;
            }
            Ok::<(), VfsError>(())
        }
        .await;
        staged.finish(sent).await
    }
}

/// Fills `buf` from `offset`; a file shorter than expected (truncated concurrently) is a
/// conflict rather than a silent short upload.
fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> Result<usize, VfsError> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = file.read_at(&mut buf[filled..], offset + filled as u64)?;
        if n == 0 {
            return Err(VfsError::Conflict);
        }
        filled += n;
    }
    Ok(filled)
}

fn create_unique(dir: &Path) -> io::Result<File> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for _ in 0..16 {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
        let path: PathBuf = dir.join(format!(".stage-{:x}-{n:x}-{nanos:x}", std::process::id()));
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&path)
        {
            Ok(file) => {
                // Anonymous from here on: no other process can open it and it never outlives us.
                std::fs::remove_file(&path)?;
                return Ok(file);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

/// The errno for a failed upload during `flush`/`fsync`/`release`.
pub fn upload_errno(e: &VfsError) -> Errno {
    errno(e, Op::Write)
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_vfs::memory::MemoryVfs;

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("conduit-fuse-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn pattern(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 7 % 251) as u8).collect()
    }

    #[test]
    fn staging_is_private_and_anonymous() {
        let d = tmpdir("private");
        let s = Staging::create(&d, false).expect("create");
        let mode = std::fs::metadata(&d).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        assert_eq!(std::fs::read_dir(&d).expect("ls").count(), 0, "the staging file is unlinked");
        assert!(s.is_empty());
        assert!(!s.is_dirty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn random_writes_and_reads() {
        let d = tmpdir("rw");
        let s = Staging::create(&d, false).expect("create");
        s.write_at(4, b"world").expect("w");
        s.write_at(0, b"hey ").expect("w");
        assert_eq!(s.len(), 9);
        assert!(s.is_dirty());
        assert_eq!(s.read_at(0, 100).expect("r"), b"hey world");
        assert_eq!(s.read_at(4, 3).expect("r"), b"wor");
        assert!(s.read_at(9, 10).expect("r").is_empty());
        s.set_len(3).expect("trunc");
        assert_eq!(s.read_at(0, 100).expect("r"), b"hey");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn upload_replaces_phone_file_in_chunks() {
        let d = tmpdir("upload");
        let mem = Arc::new(MemoryVfs::new());
        mem.put_file("/Download/old.bin", b"old").expect("put");
        let s = Staging::create(&d, false).expect("create");
        let data = pattern(MAX_CHUNK * 2 + 17);
        // Written back to front, as a program seeking around would.
        s.write_at(MAX_CHUNK as u64, &data[MAX_CHUNK..]).expect("w");
        s.write_at(0, &data[..MAX_CHUNK]).expect("w");
        let vfs: Arc<dyn VfsBackend> = mem.clone();
        let entry = s.upload_if_dirty(Arc::clone(&vfs), "/Download/old.bin").await.expect("upload");
        assert_eq!(entry.map(|e| e.size), Some(data.len() as u64));
        assert_eq!(mem.file("/Download/old.bin").as_deref(), Some(data.as_slice()));
        assert!(!s.is_dirty());
        assert!(s.upload_if_dirty(vfs, "/Download/old.bin").await.expect("noop").is_none());
        assert_eq!(mem.open_writes(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn new_empty_file_is_created() {
        let d = tmpdir("empty");
        let mem = Arc::new(MemoryVfs::new());
        let s = Staging::create(&d, true).expect("create");
        let vfs: Arc<dyn VfsBackend> = mem.clone();
        s.upload_if_dirty(vfs, "/empty.txt").await.expect("upload");
        assert_eq!(mem.file("/empty.txt").as_deref(), Some(&b""[..]));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn fill_then_edit_then_upload() {
        let d = tmpdir("fill");
        let mem = Arc::new(MemoryVfs::new());
        let data = pattern(MAX_CHUNK + 5);
        mem.put_file("/notes.txt", &data).expect("put");
        let s = Staging::create(&d, false).expect("create");
        s.fill_from(mem.as_ref(), "/notes.txt").await.expect("fill");
        assert_eq!(s.len(), data.len() as u64);
        assert!(!s.is_dirty(), "a filled but untouched file uploads nothing");
        s.write_at(1, b"XY").expect("w");
        let vfs: Arc<dyn VfsBackend> = mem.clone();
        s.upload_if_dirty(vfs, "/notes.txt").await.expect("upload");
        let mut expected = data.clone();
        expected[1..3].copy_from_slice(b"XY");
        assert_eq!(mem.file("/notes.txt"), Some(expected));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn failed_upload_stays_dirty() {
        let d = tmpdir("fail");
        let mem = Arc::new(MemoryVfs::new());
        let s = Staging::create(&d, false).expect("create");
        s.write_at(0, b"x").expect("w");
        let vfs: Arc<dyn VfsBackend> = mem.clone();
        // The parent folder does not exist on the phone.
        assert!(s.upload_if_dirty(vfs, "/missing/x.txt").await.is_err());
        assert!(s.is_dirty());
        assert_eq!(mem.open_writes(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }
}
