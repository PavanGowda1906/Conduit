//! The scrcpy installed on this computer: its version, whether the engine speaks that version's protocol, and
//! its server file.
//!
//! scrcpy's protocol is internal and changes between releases, and the server refuses any client whose
//! version string differs from its own. So the engine only runs with releases whose reader, writer and option
//! parser were compared source against source; anything else is [`MirrorError::Unsupported`].

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use crate::error::MirrorError;

/// Releases checked against their source. 4.0 introduced session packets and flexible displays; 4.1 to 5.2
/// kept the video, audio, control and device-message formats and every option the engine sends. 3.x and older
/// use other packet flags and send the picture size only once. On Android 17, 5.1 makes every new display with system
/// decorations a desktop and 5.2 only on request (`vd_desktop_mode`); PC Mode's display has no decorations.
const SUPPORTED: [&str; 6] = ["4.0", "4.1", "5.0", "5.0.1", "5.1", "5.2"];

/// The release whose server file Conduit brings along, as `scrcpy-server-<version>` in its data directory
/// (`linux/scripts/fetch-scrcpy-server.sh` gets it and checks it).
const OWN: &str = "5.0.1";

const VERSION_TIMEOUT: Duration = Duration::from_secs(5);

/// Whether the engine can drive the server of this scrcpy release.
pub fn is_supported_version(version: &str) -> bool {
    SUPPORTED.contains(&version)
}

/// A scrcpy the engine can use: a supported version and its server file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerInstall {
    version: String,
    jar: PathBuf,
}

/// Version answers by program path, invalidated when the file changes (a package update).
type VersionCache = Option<HashMap<PathBuf, (Option<SystemTime>, String)>>;
static VERSIONS: Mutex<VersionCache> = Mutex::new(None);

impl ServerInstall {
    /// Asks `scrcpy` (an absolute path, or a name to look up on `PATH`) for its version and finds its server
    /// file: `$SCRCPY_SERVER_PATH`, then `share/scrcpy/scrcpy-server` next to the program, then the usual
    /// prefixes. The version answer is remembered until the program file changes.
    pub async fn discover(scrcpy: impl AsRef<Path>) -> Result<ServerInstall, MirrorError> {
        let program = resolve_program(scrcpy.as_ref(), std::env::var_os("PATH").as_deref())
            .ok_or(MirrorError::ScrcpyMissing)?;
        let version = version_of(&program).await?;
        if !is_supported_version(&version) {
            return Err(MirrorError::Unsupported { version });
        }
        let jar = find_jar(std::env::var_os("SCRCPY_SERVER_PATH").as_deref(), &program)
            .ok_or(MirrorError::ServerJarMissing)?;
        Ok(ServerInstall { version, jar })
    }

    /// The installed scrcpy when the engine can use it, else the server file Conduit brings along: nobody has
    /// to install scrcpy for the mirror, and an update of scrcpy does not break it.
    pub async fn find(scrcpy: Option<&Path>) -> Result<ServerInstall, MirrorError> {
        Self::find_in(scrcpy, &own_dirs(std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME"))).await
    }

    async fn find_in(scrcpy: Option<&Path>, own: &[PathBuf]) -> Result<ServerInstall, MirrorError> {
        let installed = match scrcpy {
            Some(program) => Self::discover(program).await,
            None => Err(MirrorError::ScrcpyMissing),
        };
        installed.or_else(|e| {
            let name = format!("scrcpy-server-{OWN}");
            own.iter().find_map(|d| Self::new(OWN, d.join(&name)).ok()).ok_or(e)
        })
    }

    /// Whether Conduit's own server file is there, for when scrcpy is not.
    pub fn has_own() -> bool {
        let name = format!("scrcpy-server-{OWN}");
        own_dirs(std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME")).iter().any(|d| is_regular(&d.join(&name)))
    }

    /// For a server file whose version is already known (tests, a bundled server).
    pub fn new(version: &str, jar: impl Into<PathBuf>) -> Result<ServerInstall, MirrorError> {
        if !is_supported_version(version) {
            return Err(MirrorError::Unsupported { version: version.to_owned() });
        }
        let jar = jar.into();
        if !is_regular(&jar) {
            return Err(MirrorError::ServerJarMissing);
        }
        Ok(ServerInstall { version: version.to_owned(), jar })
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn jar(&self) -> &Path {
        &self.jar
    }
}

/// Where Conduit's own files are: a per-user install, then the packages.
fn own_dirs(data_home: Option<OsString>, home: Option<OsString>) -> Vec<PathBuf> {
    let user = data_home
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home.map(PathBuf::from).filter(|p| p.is_absolute()).map(|h| h.join(".local/share")));
    user.into_iter().chain(["/usr/local/share".into(), "/usr/share".into()]).map(|d| d.join("conduit")).collect()
}

fn is_regular(path: &Path) -> bool {
    path.is_absolute() && std::fs::metadata(path).is_ok_and(|m| m.is_file())
}

fn resolve_program(name: &Path, path: Option<&OsStr>) -> Option<PathBuf> {
    if name.is_absolute() {
        return is_regular(name).then(|| name.to_path_buf());
    }
    // Only bare names are looked up: a relative path would depend on the working directory.
    if name.components().count() != 1 {
        return None;
    }
    std::env::split_paths(path?).filter(|d| d.is_absolute()).map(|d| d.join(name)).find(|p| is_regular(p))
}

fn find_jar(explicit: Option<&OsStr>, program: &Path) -> Option<PathBuf> {
    if let Some(p) = explicit.filter(|p| !p.is_empty()) {
        // scrcpy itself uses only this one when it is set; a wrong one must not be papered over.
        return Some(PathBuf::from(p)).filter(|p| is_regular(p));
    }
    let beside = |program: &Path| Some(program.parent()?.parent()?.join("share/scrcpy/scrcpy-server"));
    let real = std::fs::canonicalize(program).ok();
    [
        beside(program),
        real.as_deref().and_then(beside),
        // Portable builds keep both files in one directory.
        real.as_deref().and_then(Path::parent).map(|d| d.join("scrcpy-server")),
        Some("/usr/local/share/scrcpy/scrcpy-server".into()),
        Some("/usr/share/scrcpy/scrcpy-server".into()),
    ]
    .into_iter()
    .flatten()
    .find(|p| is_regular(p))
}

async fn version_of(program: &Path) -> Result<String, MirrorError> {
    let modified = std::fs::metadata(program).and_then(|m| m.modified()).ok();
    if let Some((at, version)) = cache().as_ref().and_then(|c| c.get(program)) {
        if *at == modified {
            return Ok(version.clone());
        }
    }
    let mut cmd = tokio::process::Command::new(program);
    cmd.arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    let out = tokio::time::timeout(VERSION_TIMEOUT, cmd.output())
        .await
        .map_err(|_| MirrorError::ScrcpyMissing)?
        .map_err(|_| MirrorError::ScrcpyMissing)?;
    let version = parse_version(&String::from_utf8_lossy(&out.stdout)).ok_or(MirrorError::ScrcpyMissing)?;
    cache().get_or_insert_with(HashMap::new).insert(program.to_path_buf(), (modified, version.clone()));
    Ok(version)
}

fn cache() -> std::sync::MutexGuard<'static, VersionCache> {
    VERSIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `scrcpy 5.1 <https://…>` on the first line.
fn parse_version(output: &str) -> Option<String> {
    let mut words = output.lines().next()?.split_whitespace();
    if words.next()? != "scrcpy" {
        return None;
    }
    let v = words.next()?;
    (v.len() <= 32 && v.starts_with(|c: char| c.is_ascii_digit()) && !v.contains(|c: char| c.is_control()))
        .then(|| v.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_checked_releases() {
        for v in ["4.0", "4.1", "5.0", "5.0.1", "5.1", "5.2"] {
            assert!(is_supported_version(v), "{v}");
        }
        for v in ["3.3.4", "2.7", "5.3", "5.1.1", "6.0", "5.1-dev", ""] {
            assert!(!is_supported_version(v), "{v}");
        }
    }

    #[test]
    fn version_line() {
        assert_eq!(
            parse_version("scrcpy 5.1 <https://github.com/Genymobile/scrcpy>\n\nDependencies").as_deref(),
            Some("5.1")
        );
        assert_eq!(parse_version("scrcpy v5"), None);
        assert_eq!(parse_version("something 5.1"), None);
        assert_eq!(parse_version(""), None);
    }

    #[test]
    fn unsupported_is_typed() {
        let e = ServerInstall::new("3.3.4", "/usr/share/scrcpy/scrcpy-server").unwrap_err();
        assert!(matches!(&e, MirrorError::Unsupported { version } if version == "3.3.4"));
        assert!(e.should_use_external_window());
    }

    #[tokio::test]
    async fn conduits_own_server_fills_in() {
        let dir = std::env::temp_dir().join(format!("conduit-own-server-{}", std::process::id()));
        let own = [PathBuf::from("/nonexistent"), dir.join("conduit")];
        std::fs::create_dir_all(&own[1]).unwrap();
        let program = |version: &str| {
            use std::os::unix::fs::PermissionsExt;
            let bin = dir.join(version).join("bin");
            let jar = dir.join(version).join("share/scrcpy/scrcpy-server");
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::create_dir_all(jar.parent().unwrap()).unwrap();
            std::fs::write(&jar, "jar").unwrap();
            let p = bin.join("scrcpy");
            std::fs::write(&p, format!("#!/bin/sh\necho 'scrcpy {version} <https://example.invalid>'\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        let (known, newer) = (program("5.1"), program("5.3"));

        // Without the file the reason stays what it was.
        let e = ServerInstall::find_in(None, &own).await.unwrap_err();
        assert!(matches!(e, MirrorError::ScrcpyMissing), "{e:?}");
        let e = ServerInstall::find_in(Some(&newer), &own).await.unwrap_err();
        assert!(matches!(&e, MirrorError::Unsupported { version } if version == "5.3"), "{e:?}");

        let jar = own[1].join("scrcpy-server-5.0.1");
        std::fs::write(&jar, "jar").unwrap();
        for scrcpy in [None, Some(newer.as_path()), Some(Path::new("/nonexistent/scrcpy"))] {
            let found = ServerInstall::find_in(scrcpy, &own).await.unwrap();
            assert_eq!((found.version(), found.jar()), ("5.0.1", jar.as_path()));
        }
        // A scrcpy the engine knows comes first.
        assert_eq!(ServerInstall::find_in(Some(&known), &own).await.unwrap().version(), "5.1");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn own_files_are_the_users_first() {
        let dirs = |data: Option<&str>, home: Option<&str>| own_dirs(data.map(Into::into), home.map(Into::into));
        assert_eq!(dirs(Some("/d"), Some("/h"))[0], Path::new("/d/conduit"));
        assert_eq!(dirs(Some("relative"), Some("/h"))[0], Path::new("/h/.local/share/conduit"));
        assert_eq!(dirs(None, None), [Path::new("/usr/local/share/conduit"), Path::new("/usr/share/conduit")]);
        assert!(is_supported_version(OWN));
    }

    #[test]
    fn programs_are_never_taken_from_the_working_directory() {
        assert_eq!(resolve_program(Path::new("./scrcpy"), Some(OsStr::new("/usr/bin"))), None);
        assert_eq!(resolve_program(Path::new("bin/scrcpy"), Some(OsStr::new("."))), None);
        assert_eq!(resolve_program(Path::new("/nonexistent/scrcpy"), None), None);
    }

    #[test]
    fn a_wrong_explicit_server_is_not_replaced() {
        let missing = OsStr::new("/nonexistent/scrcpy-server");
        assert_eq!(find_jar(Some(missing), Path::new("/usr/bin/scrcpy")), None);
    }
}
