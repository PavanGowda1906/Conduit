//! The phone's shared storage as a FUSE mount, served from `conduit-vfs` through the client's
//! 2 s directory cache (the Linux counterpart of the macOS WebDAV + Finder mount).
//! See docs/linux/PLAN.md section 2.2.
//!
//! ```ignore
//! let vfs = client.vfs_backend();
//! let at = conduit_fuse::default_mountpoint("V2437")?;
//! let mount = PhoneMount::mount(vfs, runtime.handle().clone(), &at, "V2437")?;
//! // ... later, from a worker thread (unmounting can wait a few seconds):
//! mount.unmount()?;
//! ```
//!
//! The mount uses fuser's pure-Rust session with the setuid `fusermount3` helper, so no
//! libfuse headers are needed to build and only `fuse3` is needed at run time. Every path is
//! jailed by `conduit-vfs`; the storage roots can never be deleted or renamed. Writes are
//! staged in private anonymous files under `$XDG_RUNTIME_DIR/conduit/.staging` and uploaded on
//! close. Nothing here logs file names or contents.

mod fs;
pub mod inode;
pub mod map;
pub mod staging;

use conduit_vfs::CachingVfs;
use fuser::{BackgroundSession, Config, MountOption};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use thiserror::Error;

/// Why a mount could not be set up or torn down.
#[derive(Debug, Error)]
pub enum MountError {
    /// `/dev/fuse` is missing (kernel module not loaded, or a sandbox without it).
    #[error("FUSE is not available: /dev/fuse is missing")]
    NoFuseDevice,
    /// `fusermount3` is not installed (the `fuse3` package).
    #[error("FUSE is not available: fusermount3 was not found (install the fuse3 package)")]
    NoFusermount,
    /// `$XDG_RUNTIME_DIR` is unset or not an absolute path.
    #[error("XDG_RUNTIME_DIR is not set")]
    NoRuntimeDir,
    /// The mountpoint exists and is not a folder.
    #[error("the mountpoint is not a folder")]
    NotADirectory,
    #[error("{context}: {source}")]
    Io {
        context: &'static str,
        #[source]
        source: io::Error,
    },
}

impl MountError {
    fn io(context: &'static str) -> impl FnOnce(io::Error) -> Self {
        move |source| Self::Io { context, source }
    }
}

/// Mount behaviour beyond the defaults of [`PhoneMount::mount`].
#[derive(Debug, Clone, Default)]
pub struct MountConfig {
    /// Refuse every change (`EROFS`).
    pub read_only: bool,
    /// Where writable files are staged; defaults to `$XDG_RUNTIME_DIR/conduit/.staging` (a
    /// hidden name, which [`folder_name`] never produces, so no mountpoint can collide with it).
    /// It must not be the mountpoint or lie inside it: staging into the mount would deadlock the
    /// single FUSE thread and send the staged bytes to the phone.
    /// `$XDG_RUNTIME_DIR` is usually a size-limited tmpfs, so very large uploads may want a
    /// folder on disk (it is created `0700`; staged files are `0600` and unlinked at once).
    pub staging_dir: Option<PathBuf>,
}

/// A mounted phone. Unmounted by [`unmount`](Self::unmount) or when dropped.
///
/// Unmounting waits for the kernel connection to end (up to a few seconds when the mount is
/// busy), so call it, or drop the mount, off the UI thread.
#[derive(Debug)]
pub struct PhoneMount {
    session: Option<BackgroundSession>,
    mountpoint: PathBuf,
}

impl PhoneMount {
    /// Mounts the phone's files read-write at `mountpoint` (created `0700` if missing). Phone
    /// requests run on `rt`, which must outlive the mount.
    pub fn mount(
        vfs: Arc<CachingVfs>,
        rt: tokio::runtime::Handle,
        mountpoint: &Path,
        volume_name: &str,
    ) -> Result<Self, MountError> {
        Self::mount_with(vfs, rt, mountpoint, volume_name, MountConfig::default())
    }

    /// [`mount`](Self::mount) with explicit options.
    pub fn mount_with(
        vfs: Arc<CachingVfs>,
        rt: tokio::runtime::Handle,
        mountpoint: &Path,
        volume_name: &str,
        config: MountConfig,
    ) -> Result<Self, MountError> {
        if !Path::new("/dev/fuse").exists() {
            return Err(MountError::NoFuseDevice);
        }
        let fusermount = find_in_path("fusermount3").ok_or(MountError::NoFusermount)?;
        if !mountpoint.is_absolute() {
            return Err(MountError::Io {
                context: "mountpoint",
                source: io::Error::new(io::ErrorKind::InvalidInput, "mountpoint must be absolute"),
            });
        }
        let staging_dir = match config.staging_dir {
            Some(d) => d,
            None => runtime_dir()?.join(STAGING_DIR),
        };
        // Checked before anything is created: lexically first, then again on the real paths.
        check_staging(mountpoint, &staging_dir)?;
        prepare_mountpoint(mountpoint, &fusermount)?;
        staging::ensure_private_dir(&staging_dir).map_err(MountError::io("staging folder"))?;
        check_staging(
            &mountpoint.canonicalize().map_err(MountError::io("mountpoint"))?,
            &staging_dir.canonicalize().map_err(MountError::io("staging folder"))?,
        )?;

        let fs_config = fs::FsConfig { staging_dir, identity: map::Identity::current(config.read_only) };
        let name = volume_label(volume_name);
        let mut options = vec![
            MountOption::FSName(name),
            MountOption::Subtype("conduit".to_owned()),
            MountOption::DefaultPermissions,
            MountOption::NoDev,
            MountOption::NoSuid,
        ];
        if config.read_only {
            options.push(MountOption::RO);
        }
        // AutoUnmount cleans up after a crash but needs fusermount3 3.15+ for a normal user
        // (Ubuntu 24.04 ships 3.14): try it first, then mount without it.
        let mut with_auto = options.clone();
        with_auto.push(MountOption::AutoUnmount);
        let session = match spawn(&vfs, &rt, &fs_config, mountpoint, with_auto) {
            Ok(s) => s,
            Err(first) => {
                log::info!("fuse: mount with auto_unmount failed ({:?}), retrying without", first.kind());
                spawn(&vfs, &rt, &fs_config, mountpoint, options).map_err(MountError::io("mount"))?
            }
        };
        Ok(Self { session: Some(session), mountpoint: mountpoint.to_owned() })
    }

    /// Where the phone is mounted.
    pub fn mountpoint(&self) -> &Path {
        &self.mountpoint
    }

    /// Unmounts and waits for the session to end. `EBUSY` means a program still uses the mount;
    /// it was detached lazily and goes away once that program lets go.
    pub fn unmount(mut self) -> Result<(), MountError> {
        match self.session.take() {
            Some(s) => s.umount_and_join().map_err(MountError::io("unmount")),
            None => Ok(()),
        }
    }
}

impl Drop for PhoneMount {
    fn drop(&mut self) {
        if let Some(s) = self.session.take() {
            if let Err(e) = s.umount_and_join() {
                log::warn!("fuse: unmount on drop failed ({:?})", e.kind());
            }
        }
    }
}

fn spawn(
    vfs: &Arc<CachingVfs>,
    rt: &tokio::runtime::Handle,
    fs_config: &fs::FsConfig,
    mountpoint: &Path,
    options: Vec<MountOption>,
) -> io::Result<BackgroundSession> {
    let fs = fs::ConduitFs::new(
        Arc::clone(vfs),
        rt.clone(),
        fs::FsConfig { staging_dir: fs_config.staging_dir.clone(), identity: fs_config.identity },
    );
    let mut config = Config::default();
    config.mount_options = options;
    config.n_threads = Some(1);
    fuser::spawn_mount(fs, mountpoint, &config)
}

/// Creates the mountpoint if needed. A stale mount left by a crashed session ("transport
/// endpoint is not connected") is detached first with `fusermount3 -u -z`.
fn prepare_mountpoint(mountpoint: &Path, fusermount: &Path) -> Result<(), MountError> {
    match std::fs::metadata(mountpoint) {
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => Err(MountError::NotADirectory),
        Err(e) if e.raw_os_error() == Some(libc::ENOTCONN) => {
            let status = Command::new(fusermount)
                .arg("-u")
                .arg("-z")
                .arg("--")
                .arg(mountpoint)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map_err(MountError::io("fusermount3"))?;
            if !status.success() {
                return Err(MountError::Io {
                    context: "stale mount",
                    source: io::Error::from_raw_os_error(libc::ENOTCONN),
                });
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(mountpoint).map_err(MountError::io("mountpoint"))
        }
        Err(e) => Err(MountError::Io { context: "mountpoint", source: e }),
    }
}

/// Default staging folder name under [`runtime_dir`]. Hidden, so it can never equal a
/// [`folder_name`] (those never start with a dot).
const STAGING_DIR: &str = ".staging";

/// Refuses a staging folder that is relative, equal to the mountpoint or inside it.
fn check_staging(mountpoint: &Path, staging_dir: &Path) -> Result<(), MountError> {
    let inside = |reason: &'static str| MountError::Io {
        context: "staging folder",
        source: io::Error::new(io::ErrorKind::InvalidInput, reason),
    };
    if !staging_dir.is_absolute() {
        return Err(inside("staging folder must be absolute"));
    }
    if lexical(staging_dir).starts_with(lexical(mountpoint)) {
        return Err(inside("staging folder must not be the mountpoint or inside it"));
    }
    Ok(())
}

/// `path` with `.` dropped and `..` applied (no symlink resolution; see the canonical re-check).
fn lexical(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `$XDG_RUNTIME_DIR/conduit`, created `0700`.
pub fn runtime_dir() -> Result<PathBuf, MountError> {
    let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_absolute()).ok_or(MountError::NoRuntimeDir)?;
    let dir = base.join("conduit");
    staging::ensure_private_dir(&dir).map_err(MountError::io("runtime folder"))?;
    Ok(dir)
}

/// The default mountpoint for a phone: `$XDG_RUNTIME_DIR/conduit/<device name>`. The folder
/// itself is created on mount.
pub fn default_mountpoint(device_name: &str) -> Result<PathBuf, MountError> {
    Ok(runtime_dir()?.join(folder_name(device_name)))
}

/// A safe single folder name for a device: letters, digits, space, `-`, `_`, `.`; never hidden,
/// never empty, at most 64 bytes.
pub fn folder_name(device_name: &str) -> String {
    let cleaned: String = device_name
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.') { c } else { '_' })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.').trim();
    let mut out = String::new();
    for c in trimmed.chars() {
        if out.len() + c.len_utf8() > 64 {
            break;
        }
        out.push(c);
    }
    let out = out.trim_end().to_owned();
    if out.is_empty() || out.chars().all(|c| c == '.') {
        "Phone".to_owned()
    } else {
        out
    }
}

/// The name shown as the mount source (`mount`, file managers): the device name without
/// control characters, commas or backslashes.
fn volume_label(volume_name: &str) -> String {
    let label: String = volume_name.chars().filter(|c| !c.is_control() && !matches!(c, ',' | '\\')).take(64).collect();
    let label = label.trim();
    if label.is_empty() {
        "Phone".to_owned()
    } else {
        label.to_owned()
    }
}

fn find_in_path(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).filter(|d| d.is_absolute()).map(|d| d.join(program)).find(|p| is_executable(p))
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_are_single_safe_components() {
        assert_eq!(folder_name("V2437"), "V2437");
        assert_eq!(folder_name("Sam's vivo"), "Sam_s vivo");
        assert_eq!(folder_name("../../etc"), "_.._etc");
        assert_eq!(folder_name("a/b"), "a_b");
        assert_eq!(folder_name(".hidden"), "hidden");
        assert_eq!(folder_name(".."), "Phone");
        assert_eq!(folder_name("   "), "Phone");
        assert_eq!(folder_name(""), "Phone");
        assert_eq!(folder_name("x\0y\n"), "x_y_");
        assert!(folder_name(&"é".repeat(100)).len() <= 64);
        for n in ["../x", "a/../b", "/abs", "..", "."] {
            let f = folder_name(n);
            assert!(!f.contains('/') && f != ".." && f != "." && !f.starts_with('.'), "{n:?} -> {f:?}");
        }
    }

    #[test]
    fn staging_inside_or_at_the_mountpoint_is_refused() {
        let mp = Path::new("/run/user/1000/conduit/Phone");
        assert!(check_staging(mp, mp).is_err());
        assert!(check_staging(mp, &mp.join("staging")).is_err());
        assert!(check_staging(mp, Path::new("/run/user/1000/conduit/Phone/./x/../y")).is_err());
        assert!(check_staging(mp, Path::new("/run/user/1000/conduit/other/../Phone")).is_err());
        assert!(check_staging(mp, Path::new("relative/staging")).is_err());
        assert!(check_staging(mp, Path::new("/run/user/1000/conduit/.staging")).is_ok());
        assert!(check_staging(mp, Path::new("/run/user/1000/conduit/Phone2")).is_ok());
        assert!(check_staging(mp, Path::new("/run/user/1000/conduit")).is_ok());
    }

    #[test]
    fn no_device_name_collides_with_the_default_staging_folder() {
        for n in ["staging", ".staging", "..staging", " .staging", "Staging", STAGING_DIR] {
            assert_ne!(folder_name(n), STAGING_DIR, "{n:?}");
        }
        let base = Path::new("/run/user/1000/conduit");
        let staging = base.join(STAGING_DIR);
        for n in ["staging", ".staging"] {
            assert!(check_staging(&base.join(folder_name(n)), &staging).is_ok(), "{n:?}");
        }
    }

    #[test]
    fn volume_labels_drop_option_separators() {
        assert_eq!(volume_label("vivo, V2437"), "vivo V2437");
        assert_eq!(volume_label("a\\b\nc"), "abc");
        assert_eq!(volume_label("  "), "Phone");
    }

    #[test]
    fn stale_or_missing_mountpoints_are_prepared() {
        let d = std::env::temp_dir().join(format!("conduit-fuse-mp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mp = d.join("Phone");
        prepare_mountpoint(&mp, Path::new("/nonexistent/fusermount3")).expect("create");
        assert!(mp.is_dir());
        prepare_mountpoint(&mp, Path::new("/nonexistent/fusermount3")).expect("exists");
        let file = d.join("file");
        std::fs::write(&file, b"").expect("write");
        assert!(matches!(prepare_mountpoint(&file, Path::new("/nonexistent")), Err(MountError::NotADirectory)));
        let _ = std::fs::remove_dir_all(&d);
    }
}
