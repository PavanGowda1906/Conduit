//! Finding adb and the paired phone on USB, and the few adb calls this app makes itself.
//!
//! Paired-phone-only rule (same as the Mac app): device commands always pass `-s <serial>`;
//! serials come only from `adb devices -l` lines in state `device` with `usb:` and `model:`
//! fields, never TCP/mDNS/bridge serials; never plain `adb <cmd>`; never port 5555.

use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

pub const COMPANION_PACKAGE: &str = "com.conduit.companion";

/// An attached Android phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbPhone {
    pub serial: String,
    pub model: String,
}

/// `[A-Za-z0-9._-]`, 1 to 64 characters (no `:`, so never `host:port`).
pub fn is_valid_usb_serial(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Parses `adb devices -l`: USB phones in state `device` that report a `model:`.
pub fn parse_devices(output: &str) -> Vec<UsbPhone> {
    let mut out = Vec::new();
    for line in output.lines() {
        let mut parts = line.split_whitespace();
        let (Some(serial), Some(state)) = (parts.next(), parts.next()) else { continue };
        if state != "device" || serial.contains("._tcp") || !is_valid_usb_serial(serial) {
            continue;
        }
        let fields: Vec<&str> = parts.collect();
        if !fields.iter().any(|f| f.starts_with("usb:")) {
            continue;
        }
        let Some(model) = fields.iter().find_map(|f| f.strip_prefix("model:")) else { continue };
        if model.is_empty() {
            continue;
        }
        out.push(UsbPhone { serial: serial.to_string(), model: model.replace('_', " ") });
    }
    out
}

/// adb candidates in priority order: `CONDUIT_ADB`, next to the app, the Android SDK, `PATH`, then
/// the adb that ships inside the bundled scrcpy folder (last, so an installed SDK's adb server wins).
pub fn adb_candidates(exe_dir: Option<&Path>) -> Vec<PathBuf> {
    let name = if cfg!(windows) { "adb.exe" } else { "adb" };
    let mut c = Vec::new();
    if let Some(p) = std::env::var_os("CONDUIT_ADB") {
        c.push(PathBuf::from(p));
    }
    if let Some(dir) = exe_dir {
        c.push(dir.join("platform-tools").join(name));
        c.push(dir.join(name));
    }
    if cfg!(windows) {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            c.push(PathBuf::from(local).join("Android").join("Sdk").join("platform-tools").join(name));
        }
    } else if cfg!(target_os = "linux") {
        for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
            if let Some(sdk) = std::env::var_os(var).filter(|v| !v.is_empty()) {
                c.push(PathBuf::from(sdk).join("platform-tools").join(name));
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            c.push(PathBuf::from(home).join("Android/Sdk/platform-tools/adb"));
        }
    } else {
        c.push(PathBuf::from("/opt/homebrew/bin/adb"));
        c.push(PathBuf::from("/usr/local/bin/adb"));
        if let Some(home) = std::env::var_os("HOME") {
            c.push(PathBuf::from(home).join("Library/Android/sdk/platform-tools/adb"));
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            c.push(dir.join(name));
        }
    }
    if let Some(dir) = exe_dir {
        c.push(dir.join("scrcpy").join(name));
    }
    c
}

/// The first existing adb, or `None`.
pub fn locate_adb() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    adb_candidates(exe_dir.as_deref()).into_iter().find(|p| p.is_file())
}

/// An adb command that opens no console window on Windows.
pub fn command(adb: &Path) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(adb);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.stdin(std::process::Stdio::null()).kill_on_drop(true);
    cmd
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AdbError {
    #[error("adb not found")]
    NotFound,
    #[error("invalid phone serial")]
    InvalidSerial,
    #[error("adb timed out")]
    Timeout,
    #[error("adb failed: {0}")]
    Failed(String),
}

async fn output(adb: &Path, args: &[&str], timeout: Duration) -> Result<std::process::Output, AdbError> {
    let mut cmd = command(adb);
    cmd.args(args).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    match tokio::time::timeout(timeout, cmd.output()).await {
        Err(_) => Err(AdbError::Timeout),
        Ok(Err(e)) => Err(AdbError::Failed(e.to_string())),
        Ok(Ok(o)) => Ok(o),
    }
}

/// `adb devices -l` (a host query: no `-s` needed).
pub async fn list_phones(adb: &Path) -> Result<Vec<UsbPhone>, AdbError> {
    let o = output(adb, &["devices", "-l"], Duration::from_secs(5)).await?;
    Ok(parse_devices(&String::from_utf8_lossy(&o.stdout)))
}

/// Whether the companion is installed on `serial` (`pm path`).
pub async fn has_companion(adb: &Path, serial: &str) -> Result<bool, AdbError> {
    if !is_valid_usb_serial(serial) {
        return Err(AdbError::InvalidSerial);
    }
    let o = output(adb, &["-s", serial, "shell", "pm", "path", COMPANION_PACKAGE], Duration::from_secs(5)).await?;
    Ok(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("package:"))
}

/// `adb -s <serial> forward tcp:<local> tcp:<remote>`.
pub async fn forward(adb: &Path, serial: &str, local: u16, remote: u16) -> Result<(), AdbError> {
    if !is_valid_usb_serial(serial) {
        return Err(AdbError::InvalidSerial);
    }
    if local == 0 || remote == 0 || local == 5555 || remote == 5555 {
        return Err(AdbError::Failed("refusing port".into()));
    }
    let (l, r) = (format!("tcp:{local}"), format!("tcp:{remote}"));
    let o = output(adb, &["-s", serial, "forward", &l, &r], Duration::from_secs(5)).await?;
    if o.status.success() { Ok(()) } else { Err(AdbError::Failed(String::from_utf8_lossy(&o.stderr).trim().chars().take(160).collect())) }
}

/// `adb -s <serial> forward --remove tcp:<local>`; errors are ignored by callers on cleanup.
pub async fn remove_forward(adb: &Path, serial: &str, local: u16) -> Result<(), AdbError> {
    if !is_valid_usb_serial(serial) {
        return Err(AdbError::InvalidSerial);
    }
    let l = format!("tcp:{local}");
    output(adb, &["-s", serial, "forward", "--remove", &l], Duration::from_secs(5)).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The V2437 + V2503 + an Arduino + TCP/mDNS/bridge serials, as seen on the dev Mac.
    const FIXTURE: &str = "List of devices attached
TESTSERIAL00001        device usb:17825792X product:V2437i model:V2437 device:V2437 transport_id:1300
10BF910GQJ0046D        device usb:17825793X product:V2503i model:V2503 device:V2503 transport_id:1307
9000000001             device usb:1048576X transport_id:1293
192.168.1.20:5555      device product:V2437i model:V2437 device:V2437 transport_id:4
127.0.0.1:52344        device product:V2437i model:V2437 device:V2437 transport_id:5
adb-TESTSERIAL00001-abc._adb-tls-connect._tcp device product:V2437i model:V2437 device:V2437 transport_id:6
ZY22ABC                unauthorized usb:1-1 transport_id:7
OFFLINE1               offline usb:1-2 model:Pixel_8 transport_id:8
";

    #[test]
    fn keeps_only_authorised_usb_phones_with_a_model() {
        let phones = parse_devices(FIXTURE);
        assert_eq!(
            phones,
            vec![
                UsbPhone { serial: "TESTSERIAL00001".into(), model: "V2437".into() },
                UsbPhone { serial: "10BF910GQJ0046D".into(), model: "V2503".into() },
            ]
        );
        // The Arduino (no model:) is never a candidate.
        assert!(!phones.iter().any(|p| p.serial == "9000000001"));
    }

    #[test]
    fn serial_rules() {
        assert!(is_valid_usb_serial("10BF910GQJ0046D"));
        assert!(!is_valid_usb_serial("192.168.1.20:5555"));
        assert!(!is_valid_usb_serial("a;b"));
        assert!(!is_valid_usb_serial(""));
        assert!(!is_valid_usb_serial(&"x".repeat(65)));
    }

    #[test]
    fn candidates_prefer_the_override_then_the_app_folder() {
        let c = adb_candidates(Some(Path::new("/app")));
        let name = if cfg!(windows) { "adb.exe" } else { "adb" };
        assert!(c.iter().any(|p| p == &Path::new("/app").join("platform-tools").join(name)));
        let app = c.iter().position(|p| p.starts_with("/app")).expect("app dir");
        if let Some(path_pos) = c.iter().position(|p| p.starts_with("/usr/bin")) {
            assert!(app < path_pos);
        }
    }

    #[tokio::test]
    async fn refuses_bad_serials_and_shizuku_port_without_spawning() {
        let adb = Path::new("/nonexistent/adb");
        assert_eq!(has_companion(adb, "1.2.3.4:5555").await, Err(AdbError::InvalidSerial));
        assert_eq!(forward(adb, "ABC", 5555, 27777).await, Err(AdbError::Failed("refusing port".into())));
        assert_eq!(forward(adb, "x;y", 1, 2).await, Err(AdbError::InvalidSerial));
    }
}

/// `>= 2` dot-separated segments of `[A-Za-z][A-Za-z0-9_]*`, at most 255 bytes (AndroidName).
pub fn is_valid_package(name: &str) -> bool {
    if name.is_empty() || name.len() > 255 {
        return false;
    }
    let segs: Vec<&str> = name.split('.').collect();
    segs.len() >= 2
        && segs.iter().all(|s| {
            let mut c = s.chars();
            matches!(c.next(), Some(f) if f.is_ascii_alphabetic()) && c.all(|x| x.is_ascii_alphanumeric() || x == '_')
        })
}

/// An absolute `.apk` path with no control characters.
pub fn is_installable_apk(path: &str) -> bool {
    let abs = std::path::Path::new(path).is_absolute();
    abs && path.to_ascii_lowercase().ends_with(".apk") && path.len() <= 4096 && !path.chars().any(char::is_control)
}

/// `Failure [CODE...]` from adb output as a short sentence (adb uninstall exits 0 on failure).
pub fn failure_reason(output: &str) -> Option<String> {
    let start = output.find("Failure [")? + "Failure [".len();
    let code: String = output[start..].chars().take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_').collect();
    if code.is_empty() {
        return None;
    }
    Some(match code.as_str() {
        "INSTALL_FAILED_UPDATE_INCOMPATIBLE" => "A version signed with a different key is installed; uninstall it first".into(),
        "INSTALL_FAILED_VERSION_DOWNGRADE" => "The phone has a newer version of this app".into(),
        "INSTALL_FAILED_INSUFFICIENT_STORAGE" => "Not enough storage on the phone".into(),
        "INSTALL_FAILED_OLDER_SDK" => "This APK needs a newer Android version".into(),
        "INSTALL_FAILED_NO_MATCHING_ABIS" => "This APK doesn't support the phone's processor".into(),
        "INSTALL_PARSE_FAILED_NO_CERTIFICATES" | "INSTALL_PARSE_FAILED_NOT_APK" => "This file isn't a valid, signed APK".into(),
        "INSTALL_FAILED_USER_RESTRICTED" | "INSTALL_FAILED_ABORTED" => "The phone blocked the install; allow USB installs and confirm on the phone".into(),
        "DELETE_FAILED_INTERNAL_ERROR" => "The phone refused to uninstall this app".into(),
        _ => code,
    })
}

/// `adb -s <serial> <args>` with a timeout; stdout+stderr in memory (never logged).
pub async fn run(adb: &Path, serial: &str, args: &[&str], timeout: Duration) -> Result<(bool, String), AdbError> {
    if !is_valid_usb_serial(serial) {
        return Err(AdbError::InvalidSerial);
    }
    let mut full = vec!["-s", serial];
    full.extend_from_slice(args);
    let o = output(adb, &full, timeout).await?;
    let mut text = String::from_utf8_lossy(&o.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&o.stderr));
    Ok((o.status.success(), text))
}

#[cfg(test)]
mod app_tests {
    use super::*;

    #[test]
    fn package_grammar() {
        assert!(is_valid_package("com.whatsapp"));
        for bad in ["com.x;reboot", "com.x y", "com.x$(id)", "nodot", "", "com..x", "1com.x", "com.x|sh"] {
            assert!(!is_valid_package(bad), "{bad}");
        }
    }

    #[test]
    fn apk_paths() {
        let p = if cfg!(windows) { r"C:\Users\me\Downloads\My App (1).apk" } else { "/Users/me/Downloads/My App (1).apk" };
        assert!(is_installable_apk(p));
        assert!(!is_installable_apk("relative.apk"));
        assert!(!is_installable_apk("/tmp/notes.txt"));
    }

    #[test]
    fn failure_codes() {
        assert_eq!(failure_reason("adb: failed to install x: Failure [INSTALL_PARSE_FAILED_NOT_APK: Failed]").as_deref(), Some("This file isn't a valid, signed APK"));
        assert_eq!(failure_reason("Failure [DELETE_FAILED_INTERNAL_ERROR]").as_deref(), Some("The phone refused to uninstall this app"));
        assert_eq!(failure_reason("Performing Streamed Install\nSuccess"), None);
    }
}
