//! The scrcpy installed on this computer: its version, whether the engine speaks that version's protocol, and
//! its server file.
//!
//! scrcpy's protocol is internal and changes between releases, and the server refuses any client whose
//! version string differs from its own. So the engine only runs with releases whose reader, writer and option
//! parser were compared source against source; anything else is [`MirrorError::Unsupported`].

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use crate::error::MirrorError;

/// Releases checked against their source. 4.0 introduced session packets and flexible displays; 4.1 to 5.1
/// kept the video, audio, control and device-message formats and every option the engine sends. 3.x and older
/// use other packet flags and send the picture size only once.
const SUPPORTED: [&str; 5] = ["4.0", "4.1", "5.0", "5.0.1", "5.1"];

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
        for v in ["4.0", "4.1", "5.0", "5.0.1", "5.1"] {
            assert!(is_supported_version(v), "{v}");
        }
        for v in ["3.3.4", "2.7", "5.2", "5.1.1", "6.0", "5.1-dev", ""] {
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
