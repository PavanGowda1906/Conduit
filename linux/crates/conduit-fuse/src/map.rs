//! Pure mappings between the VFS and FUSE worlds: entry names to jailed phone paths, phone
//! entries to file attributes, and [`VfsError`] to errno values.

use conduit_protocol::FileEntry;
use conduit_vfs::path::{child_path, ensure_mutable};
use conduit_vfs::VfsError;
use fuser::{Errno, FileAttr, FileType, INodeNo};
use std::ffi::OsStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Longest single file name accepted (Linux `NAME_MAX`).
pub const NAME_MAX: usize = 255;

/// Block size reported to tools such as `cp`, which size their buffers from it.
pub const BLOCK_SIZE: u32 = 128 * 1024;

/// Which operation failed, for errors whose errno depends on it (a conflict is `EEXIST` for
/// `mkdir` but `ENOTEMPTY` for `rmdir`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Lookup,
    Read,
    Write,
    Create,
    Mkdir,
    Unlink,
    Rmdir,
    Rename,
    Other,
}

/// The errno a file-system caller sees for `e` during `op`.
pub fn errno(e: &VfsError, op: Op) -> Errno {
    match e {
        VfsError::InvalidPath => Errno::EINVAL,
        VfsError::OutsideJail => Errno::EACCES,
        VfsError::ProtectedRoot => Errno::EPERM,
        VfsError::NotFound => Errno::ENOENT,
        VfsError::Forbidden => Errno::EACCES,
        VfsError::Conflict => match op {
            Op::Create | Op::Mkdir | Op::Rename => Errno::EEXIST,
            Op::Rmdir => Errno::ENOTEMPTY,
            Op::Unlink => Errno::EISDIR,
            Op::Lookup | Op::Read | Op::Write | Op::Other => Errno::EIO,
        },
        VfsError::RangeNotSatisfiable => Errno::EINVAL,
        VfsError::InsufficientStorage => Errno::ENOSPC,
        VfsError::Unavailable => Errno::EHOSTDOWN,
        VfsError::Timeout => Errno::ETIMEDOUT,
        VfsError::Remote(_) => Errno::EIO,
        VfsError::Protocol(_) => Errno::EPROTO,
        VfsError::Io(kind) => io_errno(*kind),
        VfsError::Transport(_) if e.is_phone_refusal() => Errno::EHOSTDOWN,
        VfsError::Transport(_) => Errno::EIO,
        VfsError::TooLarge => Errno::EFBIG,
    }
}

/// The errno for a local I/O failure (staging file).
pub fn io_errno(kind: std::io::ErrorKind) -> Errno {
    use std::io::ErrorKind as K;
    match kind {
        K::NotFound => Errno::ENOENT,
        K::PermissionDenied => Errno::EACCES,
        K::StorageFull => Errno::ENOSPC,
        K::OutOfMemory => Errno::ENOMEM,
        K::InvalidInput => Errno::EINVAL,
        _ => Errno::EIO,
    }
}

/// The jailed phone path of entry `name` inside folder `parent` (a normalized path).
///
/// Only a single plain UTF-8 component is accepted, so a name can never climb out of its folder
/// or alias a storage root (`sdcard` in the mount root would otherwise mean the root itself).
pub fn child(parent: &str, name: &OsStr) -> Result<String, Errno> {
    let name = name.to_str().ok_or(Errno::EINVAL)?;
    if name.len() > NAME_MAX {
        return Err(Errno::ENAMETOOLONG);
    }
    child_path(parent, name).map_err(|e| errno(&e, Op::Other))
}

/// The path of `name` in `parent` that is about to be deleted or renamed: protected roots in any
/// spelling are refused with `EPERM`.
pub fn mutable_child(parent: &str, name: &OsStr) -> Result<String, Errno> {
    let path = child(parent, name)?;
    ensure_mutable(&path).map_err(|e| errno(&e, Op::Other))
}

/// Owner and permission bits shown for every entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identity {
    pub uid: u32,
    pub gid: u32,
    pub read_only: bool,
}

impl Identity {
    /// The user running this process.
    pub fn current(read_only: bool) -> Self {
        // SAFETY: getuid/getgid have no preconditions and cannot fail.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        Self { uid, gid, read_only }
    }

    fn perm(&self, dir: bool) -> u16 {
        match (dir, self.read_only) {
            (true, false) => 0o755,
            (true, true) => 0o555,
            (false, false) => 0o644,
            (false, true) => 0o444,
        }
    }
}

/// Phone milliseconds since the epoch as a `SystemTime` (negative or absurd values clamp to the
/// epoch).
pub fn time_of(ms: i64) -> SystemTime {
    u64::try_from(ms).ok().and_then(|ms| UNIX_EPOCH.checked_add(Duration::from_millis(ms))).unwrap_or(UNIX_EPOCH)
}

/// Attributes of inode `ino` with the given kind, size and modification time.
pub fn attr(ino: u64, is_dir: bool, size: u64, mtime: SystemTime, owner: Identity) -> FileAttr {
    let size = if is_dir { 0 } else { size };
    FileAttr {
        ino: INodeNo(ino),
        size,
        blocks: size.div_ceil(512),
        atime: mtime,
        mtime,
        ctime: mtime,
        crtime: mtime,
        kind: if is_dir { FileType::Directory } else { FileType::RegularFile },
        perm: owner.perm(is_dir),
        nlink: if is_dir { 2 } else { 1 },
        uid: owner.uid,
        gid: owner.gid,
        rdev: 0,
        blksize: BLOCK_SIZE,
        flags: 0,
    }
}

/// Attributes of a phone entry.
pub fn entry_attr(ino: u64, e: &FileEntry, owner: Identity) -> FileAttr {
    attr(ino, e.is_dir, e.size, time_of(e.mtime_ms), owner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    const OWNER: Identity = Identity { uid: 1000, gid: 1000, read_only: false };

    #[test]
    fn child_paths_are_jailed() {
        assert_eq!(child("/", OsStr::new("DCIM")), Ok("/DCIM".to_owned()));
        assert_eq!(child("/DCIM", OsStr::new("a b.jpg")), Ok("/DCIM/a b.jpg".to_owned()));
        for bad in ["", ".", "..", "a/b", "a\0b"] {
            assert_eq!(child("/DCIM", OsStr::new(bad)), Err(Errno::EINVAL), "{bad:?}");
        }
        // Aliases of the storage root never resolve to the root through the mount root.
        assert_eq!(child("/", OsStr::new("sdcard")), Err(Errno::EINVAL));
        assert_eq!(child("/", OsStr::new("..")), Err(Errno::EINVAL));
        assert_eq!(child("/", OsStr::from_bytes(b"\xff\xfe")), Err(Errno::EINVAL));
        assert_eq!(child("/", OsStr::new(&"x".repeat(256))), Err(Errno::ENAMETOOLONG));
        assert!(child("/", OsStr::new(&"x".repeat(255))).is_ok());
    }

    #[test]
    fn protected_roots_cannot_be_mutated() {
        assert_eq!(mutable_child("/", OsStr::new("DCIM")), Ok("/DCIM".to_owned()));
        assert!(mutable_child("/", OsStr::new("sdcard")).is_err());
        assert!(mutable_child("/", OsStr::new("storage")).is_err(), "/storage is a protected spelling");
        assert_eq!(mutable_child("/", OsStr::new("storage")), Err(Errno::EPERM));
    }

    #[test]
    fn errno_mapping_depends_on_operation() {
        assert_eq!(errno(&VfsError::NotFound, Op::Lookup), Errno::ENOENT);
        assert_eq!(errno(&VfsError::Conflict, Op::Mkdir), Errno::EEXIST);
        assert_eq!(errno(&VfsError::Conflict, Op::Rmdir), Errno::ENOTEMPTY);
        assert_eq!(errno(&VfsError::Conflict, Op::Unlink), Errno::EISDIR);
        assert_eq!(errno(&VfsError::Conflict, Op::Read), Errno::EIO);
        assert_eq!(errno(&VfsError::ProtectedRoot, Op::Unlink), Errno::EPERM);
        assert_eq!(errno(&VfsError::Forbidden, Op::Read), Errno::EACCES);
        assert_eq!(errno(&VfsError::OutsideJail, Op::Read), Errno::EACCES);
        assert_eq!(errno(&VfsError::InsufficientStorage, Op::Write), Errno::ENOSPC);
        assert_eq!(errno(&VfsError::Unavailable, Op::Read), Errno::EHOSTDOWN);
        assert_eq!(errno(&VfsError::Timeout, Op::Read), Errno::ETIMEDOUT);
        assert_eq!(errno(&VfsError::Remote(500), Op::Read), Errno::EIO);
        assert_eq!(errno(&VfsError::TooLarge, Op::Other), Errno::EFBIG);
        assert_eq!(errno(&VfsError::Io(std::io::ErrorKind::StorageFull), Op::Write), Errno::ENOSPC);
        assert_eq!(errno(&VfsError::Io(std::io::ErrorKind::PermissionDenied), Op::Write), Errno::EACCES);
    }

    #[test]
    fn attributes() {
        let e = FileEntry {
            path: "/a.txt".into(),
            name: "a.txt".into(),
            is_dir: false,
            size: 1025,
            mtime_ms: 1_700_000_000_123,
            mime: "text/plain".into(),
        };
        let a = entry_attr(7, &e, OWNER);
        assert_eq!(a.ino, INodeNo(7));
        assert_eq!(a.size, 1025);
        assert_eq!(a.blocks, 3);
        assert_eq!(a.kind, FileType::RegularFile);
        assert_eq!(a.perm, 0o644);
        assert_eq!(a.mtime, UNIX_EPOCH + Duration::from_millis(1_700_000_000_123));
        let d = attr(1, true, 99, UNIX_EPOCH, Identity { read_only: true, ..OWNER });
        assert_eq!((d.size, d.kind, d.perm, d.nlink), (0, FileType::Directory, 0o555, 2));
        assert_eq!(time_of(-5), UNIX_EPOCH);
        assert!(time_of(i64::MAX) >= UNIX_EPOCH);
    }
}
