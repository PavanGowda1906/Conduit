//! The `fuser::Filesystem` implementation over [`CachingVfs`].
//!
//! FUSE callbacks arrive on the session thread and must not block it on the phone, so every
//! request that needs the phone is answered from a task spawned on the client's tokio runtime;
//! purely local requests (staging reads/writes, cached handles) are answered in place.
//!
//! Reads go straight to the phone in `MAX_CHUNK` ranges. Directory listings come from the shared
//! 2 s cache and are snapshotted per `opendir`, so paging through a folder is consistent. Writes
//! land in a private staging file per open file (see [`crate::staging`]) and are uploaded on
//! `flush`, `fsync` and `release`. Nothing here logs a path or file content: failures are logged
//! by operation and errno only.

use crate::inode::{InodeTable, ROOT_INO};
use crate::map::{self, errno, Identity, Op};
use crate::staging::{upload_errno, Staging};
use conduit_protocol::vfs::MAX_CHUNK;
use conduit_protocol::FileEntry;
use conduit_vfs::path::{child_path, parent};
use conduit_vfs::{CachingVfs, Depth, IfExists, VfsBackend, VfsError};
use fuser::{
    BsdFileFlags, Errno, FileAttr, FileHandle, FileType, Filesystem, FopenFlags, Generation, INodeNo, InitFlags,
    KernelConfig, LockOwner, OpenAccMode, OpenFlags, Owner, RenameFlags, ReplyAttr, ReplyCreate, ReplyData,
    ReplyDirectory, ReplyEmpty, ReplyEntry, ReplyOpen, ReplyStatfs, ReplyWrite, Request, TimeOrNow, WriteFlags,
};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

/// How long the kernel may cache attributes and names. Short, as the phone changes underneath.
const TTL: Duration = Duration::from_secs(1);

/// Open handles at most (the kernel's own fd limits normally stop far earlier).
const MAX_HANDLES: usize = 4096;

/// Block size reported by `statfs`.
const STATFS_BLOCK: u64 = 4096;

enum Kind {
    Dir(Arc<[FileEntry]>),
    Read,
    Write(Arc<Staging>),
}

struct OpenHandle {
    ino: u64,
    kind: Kind,
}

/// Per-mount settings.
pub(crate) struct FsConfig {
    pub staging_dir: PathBuf,
    pub identity: Identity,
}

struct Inner {
    vfs: Arc<CachingVfs>,
    rt: tokio::runtime::Handle,
    inodes: Mutex<InodeTable>,
    handles: Mutex<HashMap<u64, OpenHandle>>,
    next_fh: AtomicU64,
    staging_dir: PathBuf,
    identity: Identity,
    mounted_at: SystemTime,
}

pub(crate) struct ConduitFs {
    inner: Arc<Inner>,
}

impl ConduitFs {
    pub(crate) fn new(vfs: Arc<CachingVfs>, rt: tokio::runtime::Handle, config: FsConfig) -> Self {
        Self {
            inner: Arc::new(Inner {
                vfs,
                rt,
                inodes: Mutex::new(InodeTable::default()),
                handles: Mutex::new(HashMap::new()),
                next_fh: AtomicU64::new(1),
                staging_dir: config.staging_dir,
                identity: config.identity,
                mounted_at: SystemTime::now(),
            }),
        }
    }
}

impl Inner {
    fn inodes(&self) -> MutexGuard<'_, InodeTable> {
        self.inodes.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn handles(&self) -> MutexGuard<'_, HashMap<u64, OpenHandle>> {
        self.handles.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn spawn(&self, fut: impl Future<Output = ()> + Send + 'static) {
        // On a runtime that is shutting down the task is dropped, and so is its reply, which
        // fuser answers with EIO.
        self.rt.spawn(fut);
    }

    fn backend(&self) -> Arc<dyn VfsBackend> {
        Arc::clone(&self.vfs) as Arc<dyn VfsBackend>
    }

    fn path(&self, ino: u64) -> Result<String, Errno> {
        self.inodes().path(ino).ok_or(Errno::ENOENT)
    }

    fn writable(&self) -> Result<(), Errno> {
        if self.identity.read_only {
            Err(Errno::EROFS)
        } else {
            Ok(())
        }
    }

    fn root_attr(&self) -> FileAttr {
        map::attr(ROOT_INO, true, 0, self.mounted_at, self.identity)
    }

    fn local_attr(&self, ino: u64, staging: &Staging) -> FileAttr {
        map::attr(ino, false, staging.len(), staging.modified(), self.identity)
    }

    /// The staging of handle `fh`, if it is a writable handle.
    fn staging_of(&self, fh: u64) -> Option<Arc<Staging>> {
        match self.handles().get(&fh) {
            Some(OpenHandle { kind: Kind::Write(s), .. }) => Some(Arc::clone(s)),
            _ => None,
        }
    }

    /// The staging shared by every writable handle open on `ino`.
    fn writer_for(&self, ino: u64) -> Option<Arc<Staging>> {
        self.handles().values().find_map(|h| match &h.kind {
            Kind::Write(s) if h.ino == ino => Some(Arc::clone(s)),
            _ => None,
        })
    }

    /// The staging open for `path`, if a writable handle holds one.
    fn writer_for_path(&self, path: &str) -> Option<Arc<Staging>> {
        let ino = self.inodes().find(path)?;
        self.writer_for(ino)
    }

    fn insert_handle(&self, ino: u64, kind: Kind) -> Result<u64, Errno> {
        if !self.inodes().open(ino) {
            return Err(Errno::ENOENT);
        }
        let mut handles = self.handles();
        if handles.len() >= MAX_HANDLES {
            drop(handles);
            self.inodes().close(ino);
            return Err(Errno::EMFILE);
        }
        let fh = self.next_fh.fetch_add(1, Ordering::Relaxed);
        handles.insert(fh, OpenHandle { ino, kind });
        Ok(fh)
    }

    fn new_staging(&self, dirty: bool) -> Result<Staging, Errno> {
        Staging::create(&self.staging_dir, dirty).map_err(|e| {
            log::warn!("fuse: staging file unavailable ({:?})", e.kind());
            map::io_errno(e.kind())
        })
    }

    /// Uploads `staging` to wherever `ino` lives now. A file deleted while open is discarded.
    async fn upload(&self, ino: u64, staging: &Staging) -> Result<(), Errno> {
        if !staging.is_dirty() {
            return Ok(());
        }
        let Some(path) = self.inodes().path(ino) else { return Ok(()) };
        match staging.upload_if_dirty(self.backend(), &path).await {
            Ok(_) => Ok(()),
            Err(e) => {
                let code = upload_errno(&e);
                log::warn!("fuse: upload failed (errno {})", code.code());
                Err(code)
            }
        }
    }

    /// Replies with the attributes of `ino` (local while a writer holds it, else from the phone).
    fn reply_attr(self: &Arc<Self>, ino: u64, fh: Option<u64>, reply: ReplyAttr) {
        if ino == ROOT_INO {
            reply.attr(&TTL, &self.root_attr());
            return;
        }
        if let Some(s) = fh.and_then(|fh| self.staging_of(fh)).or_else(|| self.writer_for(ino)) {
            reply.attr(&TTL, &self.local_attr(ino, &s));
            return;
        }
        let path = match self.path(ino) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let me = Arc::clone(self);
        self.spawn(async move {
            match me.vfs.stat(&path).await {
                Ok(e) => reply.attr(&TTL, &map::entry_attr(ino, &e, me.identity)),
                Err(e) => reply.error(errno(&e, Op::Lookup)),
            }
        });
    }
}

/// Reads up to `size` bytes at `offset` from the phone in `MAX_CHUNK` pieces. Reading at or
/// past the end yields no data.
async fn read_range(vfs: &CachingVfs, path: &str, offset: u64, size: u32) -> Result<Vec<u8>, VfsError> {
    let size = size as usize;
    let mut out = Vec::with_capacity(size.min(MAX_CHUNK));
    let mut at = offset;
    while out.len() < size {
        let want = (size - out.len()).min(MAX_CHUNK) as u32;
        match vfs.read(path, at, want).await {
            Ok(chunk) => {
                let n = chunk.data.len().min(want as usize);
                out.extend_from_slice(&chunk.data[..n]);
                at += n as u64;
                if chunk.eof || n == 0 {
                    break;
                }
            }
            Err(VfsError::RangeNotSatisfiable) => break,
            // Hand back what arrived; the next read reports the error.
            Err(_) if !out.is_empty() => break,
            Err(e) => return Err(e),
        }
    }
    Ok(out)
}

fn lookup_errno(e: Errno) -> Errno {
    // A name that can never exist on the phone (an alias of the storage root, a bad encoding)
    // simply is not there.
    if e == Errno::EINVAL {
        Errno::ENOENT
    } else {
        e
    }
}

impl Filesystem for ConduitFs {
    fn init(&mut self, _req: &Request, config: &mut KernelConfig) -> std::io::Result<()> {
        // O_TRUNC arrives with open() instead of a separate setattr(size = 0) round trip.
        let _ = config.add_capabilities(InitFlags::FUSE_ATOMIC_O_TRUNC);
        Ok(())
    }

    fn lookup(&self, _req: &Request, parent_ino: INodeNo, name: &OsStr, reply: ReplyEntry) {
        let inner = Arc::clone(&self.inner);
        let path = match inner.path(parent_ino.0).and_then(|p| map::child(&p, name).map_err(lookup_errno)) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        if let Some(s) = inner.writer_for_path(&path) {
            // Created here and not uploaded yet: only the local copy knows it.
            let ino = inner.inodes().lookup(&path);
            reply.entry(&TTL, &inner.local_attr(ino, &s), Generation(0));
            return;
        }
        let me = Arc::clone(&inner);
        inner.spawn(async move {
            match me.vfs.stat(&path).await {
                Ok(e) => {
                    let ino = me.inodes().lookup(&path);
                    reply.entry(&TTL, &map::entry_attr(ino, &e, me.identity), Generation(0));
                }
                Err(e) => reply.error(errno(&e, Op::Lookup)),
            }
        });
    }

    fn forget(&self, _req: &Request, ino: INodeNo, nlookup: u64) {
        self.inner.inodes().forget(ino.0, nlookup);
    }

    fn getattr(&self, _req: &Request, ino: INodeNo, fh: Option<FileHandle>, reply: ReplyAttr) {
        self.inner.reply_attr(ino.0, fh.map(|h| h.0), reply);
    }

    fn setattr(
        &self,
        _req: &Request,
        ino: INodeNo,
        _mode: Option<u32>,
        _uid: Option<u32>,
        _gid: Option<u32>,
        size: Option<u64>,
        _atime: Option<TimeOrNow>,
        _mtime: Option<TimeOrNow>,
        _ctime: Option<SystemTime>,
        fh: Option<FileHandle>,
        _crtime: Option<SystemTime>,
        _chgtime: Option<SystemTime>,
        _bkuptime: Option<SystemTime>,
        _flags: Option<BsdFileFlags>,
        _kill_suid_gid: bool,
        reply: ReplyAttr,
    ) {
        let inner = Arc::clone(&self.inner);
        let ino = ino.0;
        // Mode, owner and times are not stored on the phone; they are accepted and ignored so
        // `cp -p` and `touch` keep working. Only a size change does anything.
        let Some(size) = size else { return inner.reply_attr(ino, fh.map(|h| h.0), reply) };
        if let Err(e) = inner.writable() {
            return reply.error(e);
        }
        if ino == ROOT_INO {
            return reply.error(Errno::EISDIR);
        }
        if let Some(s) = fh.and_then(|h| inner.staging_of(h.0)).or_else(|| inner.writer_for(ino)) {
            return match s.set_len(size) {
                Ok(()) => reply.attr(&TTL, &inner.local_attr(ino, &s)),
                Err(e) => reply.error(map::io_errno(e.kind())),
            };
        }
        // Not open for writing: truncate through a one-off staged copy.
        let path = match inner.path(ino) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let staging = match inner.new_staging(false) {
            Ok(s) => s,
            Err(e) => return reply.error(e),
        };
        let me = Arc::clone(&inner);
        inner.spawn(async move {
            let result = async {
                if size > 0 {
                    staging.fill_from(me.vfs.as_ref(), &path).await.map_err(|e| errno(&e, Op::Read))?;
                }
                staging.set_len(size).map_err(|e| map::io_errno(e.kind()))?;
                staging.upload_if_dirty(me.backend(), &path).await.map_err(|e| upload_errno(&e))
            }
            .await;
            match result {
                Ok(Some(e)) => reply.attr(&TTL, &map::entry_attr(ino, &e, me.identity)),
                Ok(None) => reply.attr(&TTL, &me.local_attr(ino, &staging)),
                Err(e) => reply.error(e),
            }
        });
    }

    fn mkdir(
        &self,
        _req: &Request,
        parent_ino: INodeNo,
        name: &OsStr,
        _mode: u32,
        _umask: u32,
        _owner: Owner,
        reply: ReplyEntry,
    ) {
        let inner = Arc::clone(&self.inner);
        let path = match inner.writable().and_then(|()| inner.path(parent_ino.0)).and_then(|p| map::child(&p, name)) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let me = Arc::clone(&inner);
        inner.spawn(async move {
            if let Err(e) = me.vfs.mkdir(&path).await {
                return reply.error(errno(&e, Op::Mkdir));
            }
            let stat = me.vfs.stat(&path).await;
            let ino = me.inodes().lookup(&path);
            let attr = match stat {
                Ok(e) => map::entry_attr(ino, &e, me.identity),
                // Created but not visible yet: a fresh empty folder is what is there.
                Err(_) => map::attr(ino, true, 0, SystemTime::now(), me.identity),
            };
            reply.entry(&TTL, &attr, Generation(0));
        });
    }

    fn unlink(&self, _req: &Request, parent_ino: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        self.remove(parent_ino, name, false, reply);
    }

    fn rmdir(&self, _req: &Request, parent_ino: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        self.remove(parent_ino, name, true, reply);
    }

    fn rename(
        &self,
        _req: &Request,
        parent_ino: INodeNo,
        name: &OsStr,
        newparent: INodeNo,
        newname: &OsStr,
        flags: RenameFlags,
        _owner: Option<Owner>,
        reply: ReplyEmpty,
    ) {
        let inner = Arc::clone(&self.inner);
        if let Err(e) = inner.writable() {
            return reply.error(e);
        }
        if flags.intersects(RenameFlags::RENAME_EXCHANGE | RenameFlags::RENAME_WHITEOUT) {
            return reply.error(Errno::EINVAL);
        }
        let overwrite = if flags.contains(RenameFlags::RENAME_NOREPLACE) { IfExists::Fail } else { IfExists::Replace };
        let paths = inner.path(parent_ino.0).and_then(|p| map::mutable_child(&p, name)).and_then(|from| {
            let to = inner.path(newparent.0).and_then(|p| map::mutable_child(&p, newname))?;
            Ok((from, to))
        });
        let (from, to) = match paths {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let me = Arc::clone(&inner);
        inner.spawn(async move {
            // A file written here but not flushed yet must exist on the phone before it moves
            // (editors write a temporary file and rename it over the original).
            let pending = me.inodes().find(&from).and_then(|ino| me.writer_for(ino).map(|s| (ino, s)));
            if let Some((ino, s)) = pending {
                if let Err(e) = me.upload(ino, &s).await {
                    return reply.error(e);
                }
            }
            match me.vfs.rename(&from, &to, overwrite).await {
                Ok(()) => {
                    me.inodes().rename(&from, &to);
                    reply.ok();
                }
                Err(e) => reply.error(errno(&e, Op::Rename)),
            }
        });
    }

    fn open(&self, _req: &Request, ino: INodeNo, flags: OpenFlags, _kill_suid_gid: bool, reply: ReplyOpen) {
        let inner = Arc::clone(&self.inner);
        let ino = ino.0;
        if ino == ROOT_INO {
            return reply.error(Errno::EISDIR);
        }
        if flags.acc_mode() == OpenAccMode::O_RDONLY {
            return match inner.insert_handle(ino, Kind::Read) {
                Ok(fh) => reply.opened(FileHandle(fh), FopenFlags::empty()),
                Err(e) => reply.error(e),
            };
        }
        if let Err(e) = inner.writable() {
            return reply.error(e);
        }
        let truncate = flags.0 & libc::O_TRUNC != 0;
        if let Some(s) = inner.writer_for(ino) {
            // Another handle already stages this file: share its copy.
            if truncate {
                if let Err(e) = s.set_len(0) {
                    return reply.error(map::io_errno(e.kind()));
                }
            }
            return match inner.insert_handle(ino, Kind::Write(s)) {
                Ok(fh) => reply.opened(FileHandle(fh), FopenFlags::empty()),
                Err(e) => reply.error(e),
            };
        }
        let path = match inner.path(ino) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let staging = match inner.new_staging(truncate) {
            Ok(s) => s,
            Err(e) => return reply.error(e),
        };
        if truncate {
            return match inner.insert_handle(ino, Kind::Write(Arc::new(staging))) {
                Ok(fh) => reply.opened(FileHandle(fh), FopenFlags::empty()),
                Err(e) => reply.error(e),
            };
        }
        let me = Arc::clone(&inner);
        inner.spawn(async move {
            if let Err(e) = staging.fill_from(me.vfs.as_ref(), &path).await {
                return reply.error(errno(&e, Op::Read));
            }
            match me.insert_handle(ino, Kind::Write(Arc::new(staging))) {
                Ok(fh) => reply.opened(FileHandle(fh), FopenFlags::empty()),
                Err(e) => reply.error(e),
            }
        });
    }

    fn read(
        &self,
        _req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        size: u32,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        reply: ReplyData,
    ) {
        let inner = Arc::clone(&self.inner);
        let ino = ino.0;
        if let Some(s) = inner.staging_of(fh.0).or_else(|| inner.writer_for(ino)) {
            return match s.read_at(offset, size) {
                Ok(data) => reply.data(&data),
                Err(e) => reply.error(map::io_errno(e.kind())),
            };
        }
        let path = match inner.path(ino) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let me = Arc::clone(&inner);
        inner.spawn(async move {
            match read_range(&me.vfs, &path, offset, size).await {
                Ok(data) => reply.data(&data),
                Err(e) => reply.error(errno(&e, Op::Read)),
            }
        });
    }

    fn write(
        &self,
        _req: &Request,
        _ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        data: &[u8],
        _write_flags: WriteFlags,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        reply: ReplyWrite,
    ) {
        let Some(s) = self.inner.staging_of(fh.0) else { return reply.error(Errno::EBADF) };
        match s.write_at(offset, data) {
            Ok(n) => reply.written(u32::try_from(n).unwrap_or(u32::MAX)),
            Err(e) => reply.error(map::io_errno(e.kind())),
        }
    }

    fn flush(&self, _req: &Request, ino: INodeNo, fh: FileHandle, _lock_owner: LockOwner, reply: ReplyEmpty) {
        self.sync_handle(ino, fh, reply);
    }

    fn fsync(&self, _req: &Request, ino: INodeNo, fh: FileHandle, _datasync: bool, reply: ReplyEmpty) {
        self.sync_handle(ino, fh, reply);
    }

    fn release(
        &self,
        _req: &Request,
        _ino: INodeNo,
        fh: FileHandle,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        _flush: bool,
        reply: ReplyEmpty,
    ) {
        let inner = Arc::clone(&self.inner);
        let Some(handle) = inner.handles().remove(&fh.0) else { return reply.ok() };
        // The handle's own inode: the one it pinned on open.
        let ino = handle.ino;
        match handle.kind {
            Kind::Write(s) if s.is_dirty() => {
                let me = Arc::clone(&inner);
                inner.spawn(async move {
                    let r = me.upload(ino, &s).await;
                    me.inodes().close(ino);
                    match r {
                        Ok(()) => reply.ok(),
                        Err(e) => reply.error(e),
                    }
                });
            }
            _ => {
                inner.inodes().close(ino);
                reply.ok();
            }
        }
    }

    fn opendir(&self, _req: &Request, ino: INodeNo, _flags: OpenFlags, reply: ReplyOpen) {
        let inner = Arc::clone(&self.inner);
        let ino = ino.0;
        let path = match inner.path(ino) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let me = Arc::clone(&inner);
        inner.spawn(async move {
            match me.vfs.list_all(&path).await {
                Ok(entries) => match me.insert_handle(ino, Kind::Dir(entries)) {
                    Ok(fh) => reply.opened(FileHandle(fh), FopenFlags::empty()),
                    Err(e) => reply.error(e),
                },
                Err(VfsError::Conflict) => reply.error(Errno::ENOTDIR),
                Err(e) => reply.error(errno(&e, Op::Other)),
            }
        });
    }

    fn readdir(&self, _req: &Request, ino: INodeNo, fh: FileHandle, offset: u64, mut reply: ReplyDirectory) {
        let inner = &self.inner;
        let entries = match inner.handles().get(&fh.0) {
            Some(OpenHandle { kind: Kind::Dir(e), .. }) => Arc::clone(e),
            _ => return reply.error(Errno::EBADF),
        };
        let path = match inner.path(ino.0) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let mut inodes = inner.inodes();
        let parent_ino = parent(&path).map_or(ROOT_INO, |p| inodes.ino_for(p));
        let total = entries.len() as u64 + 2;
        for i in offset..total {
            let next = i + 1;
            let full = match i {
                0 => reply.add(ino, next, FileType::Directory, "."),
                1 => reply.add(INodeNo(parent_ino), next, FileType::Directory, ".."),
                _ => {
                    let Some(e) = usize::try_from(i - 2).ok().and_then(|k| entries.get(k)) else { break };
                    // A name the phone should never send (`/`, `..`) is skipped, not followed.
                    let Ok(child) = child_path(&path, &e.name) else { continue };
                    let kind = if e.is_dir { FileType::Directory } else { FileType::RegularFile };
                    reply.add(INodeNo(inodes.ino_for(&child)), next, kind, &e.name)
                }
            };
            if full {
                break;
            }
        }
        drop(inodes);
        reply.ok();
    }

    fn releasedir(&self, _req: &Request, _ino: INodeNo, fh: FileHandle, _flags: OpenFlags, reply: ReplyEmpty) {
        let removed = self.inner.handles().remove(&fh.0);
        if let Some(h) = removed {
            self.inner.inodes().close(h.ino);
        }
        reply.ok();
    }

    fn statfs(&self, _req: &Request, _ino: INodeNo, reply: ReplyStatfs) {
        let me = Arc::clone(&self.inner);
        self.inner.spawn(async move {
            match me.vfs.storage_summary().await {
                Ok(s) => {
                    let free = s.free_bytes / STATFS_BLOCK;
                    reply.statfs(
                        s.total_bytes / STATFS_BLOCK,
                        free,
                        free,
                        0,
                        0,
                        STATFS_BLOCK as u32,
                        map::NAME_MAX as u32,
                        STATFS_BLOCK as u32,
                    );
                }
                Err(e) => reply.error(errno(&e, Op::Other)),
            }
        });
    }

    fn create(
        &self,
        _req: &Request,
        parent_ino: INodeNo,
        name: &OsStr,
        _mode: u32,
        _umask: u32,
        flags: i32,
        _kill_suid_gid: bool,
        _owner: Owner,
        reply: ReplyCreate,
    ) {
        let inner = Arc::clone(&self.inner);
        let path = match inner.writable().and_then(|()| inner.path(parent_ino.0)).and_then(|p| map::child(&p, name)) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let exclusive = flags & libc::O_EXCL != 0;
        let truncate = flags & libc::O_TRUNC != 0;
        if let Some(s) = inner.writer_for_path(&path) {
            if exclusive {
                return reply.error(Errno::EEXIST);
            }
            if truncate {
                if let Err(e) = s.set_len(0) {
                    return reply.error(map::io_errno(e.kind()));
                }
            }
            let ino = inner.inodes().lookup(&path);
            return match inner.insert_handle(ino, Kind::Write(Arc::clone(&s))) {
                Ok(fh) => reply.created(&TTL, &inner.local_attr(ino, &s), Generation(0), FileHandle(fh), FopenFlags::empty()),
                Err(e) => {
                    inner.inodes().forget(ino, 1);
                    reply.error(e)
                }
            };
        }
        let me = Arc::clone(&inner);
        inner.spawn(async move {
            let existing = match me.vfs.stat(&path).await {
                Ok(e) if e.is_dir => return reply.error(Errno::EISDIR),
                Ok(_) if exclusive => return reply.error(Errno::EEXIST),
                Ok(e) => Some(e),
                Err(VfsError::NotFound) => None,
                Err(e) => return reply.error(errno(&e, Op::Create)),
            };
            // A new file, or one being truncated, is uploaded on close even if left empty.
            let keep = existing.is_some() && !truncate;
            let staging = match me.new_staging(!keep) {
                Ok(s) => s,
                Err(e) => return reply.error(e),
            };
            if keep {
                if let Err(e) = staging.fill_from(me.vfs.as_ref(), &path).await {
                    return reply.error(errno(&e, Op::Read));
                }
            }
            let staging = Arc::new(staging);
            let ino = me.inodes().lookup(&path);
            match me.insert_handle(ino, Kind::Write(Arc::clone(&staging))) {
                Ok(fh) => reply.created(&TTL, &me.local_attr(ino, &staging), Generation(0), FileHandle(fh), FopenFlags::empty()),
                Err(e) => {
                    me.inodes().forget(ino, 1);
                    reply.error(e)
                }
            }
        });
    }
}

impl ConduitFs {
    fn sync_handle(&self, ino: INodeNo, fh: FileHandle, reply: ReplyEmpty) {
        let inner = Arc::clone(&self.inner);
        let Some(s) = inner.staging_of(fh.0).filter(|s| s.is_dirty()) else { return reply.ok() };
        let me = Arc::clone(&inner);
        inner.spawn(async move {
            match me.upload(ino.0, &s).await {
                Ok(()) => reply.ok(),
                Err(e) => reply.error(e),
            }
        });
    }

    /// `unlink` (`dir == false`) and `rmdir` (`dir == true`).
    fn remove(&self, parent_ino: INodeNo, name: &OsStr, dir: bool, reply: ReplyEmpty) {
        let inner = Arc::clone(&self.inner);
        let path = match inner.writable().and_then(|()| inner.path(parent_ino.0)).and_then(|p| map::mutable_child(&p, name)) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let op = if dir { Op::Rmdir } else { Op::Unlink };
        let me = Arc::clone(&inner);
        inner.spawn(async move {
            match me.vfs.stat(&path).await {
                Ok(e) if e.is_dir && !dir => return reply.error(Errno::EISDIR),
                Ok(e) if !e.is_dir && dir => return reply.error(Errno::ENOTDIR),
                Ok(_) => {}
                // Created here and never uploaded: forgetting the path discards it.
                Err(VfsError::NotFound) if !dir && me.writer_for_path(&path).is_some() => {
                    me.inodes().remove_path(&path);
                    return reply.ok();
                }
                Err(e) => return reply.error(errno(&e, op)),
            }
            match me.vfs.delete(&path, Depth::Single).await {
                Ok(()) => {
                    me.inodes().remove_path(&path);
                    reply.ok();
                }
                Err(e) => reply.error(errno(&e, op)),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_vfs::memory::MemoryVfs;

    #[tokio::test]
    async fn ranged_reads_span_chunks_and_stop_at_eof() {
        let mem = Arc::new(MemoryVfs::new());
        let data: Vec<u8> = (0..MAX_CHUNK * 2 + 10).map(|i| (i % 253) as u8).collect();
        mem.put_file("/v.bin", &data).expect("put");
        let vfs = CachingVfs::new(mem);
        let got = read_range(&vfs, "/v.bin", 5, (MAX_CHUNK + 100) as u32).await.expect("read");
        assert_eq!(got, data[5..5 + MAX_CHUNK + 100]);
        let tail = read_range(&vfs, "/v.bin", (MAX_CHUNK * 2) as u64, 4096).await.expect("tail");
        assert_eq!(tail, data[MAX_CHUNK * 2..]);
        let past = read_range(&vfs, "/v.bin", (data.len() + 50) as u64, 4096).await.expect("past end");
        assert!(past.is_empty());
        assert_eq!(read_range(&vfs, "/nope", 0, 10).await, Err(VfsError::NotFound));
    }

    #[test]
    fn invalid_names_are_absent_on_lookup() {
        assert_eq!(lookup_errno(Errno::EINVAL), Errno::ENOENT);
        assert_eq!(lookup_errno(Errno::ENAMETOOLONG), Errno::ENAMETOOLONG);
    }
}
