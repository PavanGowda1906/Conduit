//! Finding adb and the paired phone on USB, and the few adb calls this app makes itself.
//!
//! Paired-phone-only rule (same as the Mac app): device commands always pass `-s <serial>`;
//! serials come only from `adb devices -l` lines in state `device` with `usb:` and `model:`
//! fields, never TCP/mDNS/bridge serials; never plain `adb <cmd>`; never port 5555.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};

pub const COMPANION_PACKAGE: &str = "com.conduit.companion";

/// An attached Android phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbPhone {
    pub serial: String,
    pub model: String,
}

/// `[A-Za-z0-9._-]`, 1 to 64 characters (no `:`, so never `host:port`), no mDNS name, nothing adb would take for
/// an option.
pub fn is_valid_usb_serial(s: &str) -> bool {
    !s.starts_with('-') && !s.contains("._adb") && !s.ends_with("._tcp") && !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Parses `adb devices -l`: USB phones in state `device` that report a `model:`. adb on Windows may leave out `usb:`; then
/// `plugged_in` has to confirm that a USB device with exactly this serial number is there.
pub fn parse_devices(output: &str, plugged_in: impl Fn(&str) -> bool) -> Vec<UsbPhone> {
    let mut out = Vec::new();
    for line in output.lines() {
        let mut parts = line.split_whitespace();
        let (Some(serial), Some(state)) = (parts.next(), parts.next()) else { continue };
        if state != "device" || serial.contains("._tcp") || !is_valid_usb_serial(serial) {
            continue;
        }
        let fields: Vec<&str> = parts.collect();
        let Some(model) = fields.iter().find_map(|f| f.strip_prefix("model:")) else { continue };
        if model.is_empty() {
            continue;
        }
        if !fields.iter().any(|f| f.starts_with("usb:")) && !plugged_in(serial) {
            continue;
        }
        out.push(UsbPhone { serial: serial.to_string(), model: model.replace('_', " ") });
    }
    out
}

/// The environment that decides where adb is looked for.
#[derive(Debug, Default, Clone)]
pub struct AdbEnv {
    pub conduit_adb: Option<OsString>,
    pub path: Option<OsString>,
    pub android_home: Option<OsString>,
    pub android_sdk_root: Option<OsString>,
    pub local_app_data: Option<OsString>,
    pub home: Option<OsString>,
}

impl AdbEnv {
    pub fn current() -> Self {
        let var = std::env::var_os;
        Self {
            conduit_adb: var("CONDUIT_ADB"),
            path: var("PATH"),
            android_home: var("ANDROID_HOME"),
            android_sdk_root: var("ANDROID_SDK_ROOT"),
            local_app_data: var("LOCALAPPDATA"),
            home: var("HOME"),
        }
    }
}

/// An absolute folder on a local drive letter: a relative one would depend on the current folder,
/// and a network one on another computer.
fn is_trusted_place(p: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        p.is_absolute() && matches!(p.components().next(), Some(Component::Prefix(x)) if matches!(x.kind(), Prefix::Disk(_)))
    }
    #[cfg(not(windows))]
    p.is_absolute()
}

/// adb candidates in priority order: `CONDUIT_ADB` (developers), the copies that ship with the
/// app, `PATH`, then the Android SDK. Empty, relative and network folders are skipped.
pub fn adb_candidates(exe_dir: Option<&Path>, env: &AdbEnv) -> Vec<PathBuf> {
    let name = if cfg!(windows) { "adb.exe" } else { "adb" };
    let mut c: Vec<PathBuf> = env.conduit_adb.iter().map(PathBuf::from).collect();
    if let Some(dir) = exe_dir {
        c.extend([dir.join(name), dir.join("platform-tools").join(name), dir.join("scrcpy").join(name)]);
    }
    if let Some(paths) = &env.path {
        c.extend(std::env::split_paths(paths).map(|dir| dir.join(name)));
    }
    for sdk in [&env.android_home, &env.android_sdk_root].into_iter().flatten() {
        c.push(Path::new(sdk).join("platform-tools").join(name));
    }
    if cfg!(windows) {
        c.extend(env.local_app_data.iter().map(|d| Path::new(d).join("Android").join("Sdk").join("platform-tools").join(name)));
    } else {
        c.extend(["/opt/homebrew/bin/adb", "/usr/local/bin/adb"].map(PathBuf::from));
        c.extend(env.home.iter().map(|h| Path::new(h).join("Library/Android/sdk/platform-tools/adb")));
    }
    c.retain(|p| is_trusted_place(p));
    c
}

/// The first existing adb, or `None`.
pub fn locate_adb() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    adb_candidates(exe_dir.as_deref(), &AdbEnv::current()).into_iter().find(|p| p.is_file())
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AdbError {
    #[error("adb not found")]
    NotFound,
    #[error("invalid phone serial")]
    InvalidSerial,
    #[error("invalid app or file")]
    InvalidArgument,
    #[error("the paired phone is not on USB")]
    NoPhone,
    #[error("adb timed out")]
    Timeout,
    #[error("adb failed: {0}")]
    Failed(String),
}

const MAX_STDOUT: usize = 8 * 1024 * 1024;
const MAX_STDERR: usize = 64 * 1024;

struct Output {
    ok: bool,
    stdout: String,
    stderr: String,
}

/// Reads to the end but keeps at most `cap` bytes, so a full pipe never blocks the program.
/// The flag tells whether something was left out.
async fn read_capped(mut from: impl AsyncRead + Unpin, cap: usize) -> (Vec<u8>, bool) {
    let (mut kept, mut chunk, mut cut) = (Vec::new(), [0u8; 8192], false);
    while let Ok(n) = from.read(&mut chunk).await {
        if n == 0 {
            break;
        }
        let take = n.min(cap - kept.len());
        kept.extend_from_slice(&chunk[..take]);
        cut |= take < n;
    }
    (kept, cut)
}

/// Runs adb without a window, tied to this app, ended after `timeout`.
async fn output(adb: &Path, args: &[&str], timeout: Duration, max_stdout: usize) -> Result<Output, AdbError> {
    let failed = |e: std::io::Error| AdbError::Failed(e.to_string());
    let mut cmd = crate::proc::command(adb);
    cmd.args(args).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().map_err(failed)?;
    if crate::proc::attach(&child).is_err() && matches!(child.try_wait(), Ok(None)) {
        let _ = child.kill().await;
        return Err(AdbError::Failed("could not tie adb to the app".into()));
    }
    let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(AdbError::Failed("no adb output".into()));
    };
    let all = async { tokio::join!(child.wait(), read_capped(out, max_stdout), read_capped(err, MAX_STDERR)) };
    // On a timeout the child is dropped, which ends it (kill_on_drop).
    let (status, (stdout, cut), (stderr, _)) = tokio::time::timeout(timeout, all).await.map_err(|_| AdbError::Timeout)?;
    if cut {
        return Err(AdbError::Failed("adb sent too much output".into()));
    }
    Ok(Output {
        ok: status.map_err(failed)?.success(),
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    })
}

/// A device command: always `-s <serial>`, never for a bad serial.
async fn on_phone(adb: &Path, serial: &str, args: &[&str], timeout: Duration) -> Result<Output, AdbError> {
    if !is_valid_usb_serial(serial) {
        return Err(AdbError::InvalidSerial);
    }
    let mut full = vec!["-s", serial];
    full.extend_from_slice(args);
    output(adb, &full, timeout, MAX_STDOUT).await
}

/// For [`crate::wireless`], which builds and checks its own arguments. stdout and stderr, whatever the exit code.
pub(crate) async fn host(adb: &Path, args: &[&str], timeout: Duration) -> Result<String, AdbError> {
    let o = output(adb, args, timeout, MAX_STDERR).await?;
    Ok(o.stdout + &o.stderr)
}

/// `adb devices -l` (a host query: no `-s` needed).
pub async fn list_phones(adb: &Path) -> Result<Vec<UsbPhone>, AdbError> {
    let o = output(adb, &["devices", "-l"], Duration::from_secs(5), MAX_STDOUT).await?;
    Ok(parse_devices(&o.stdout, crate::usb_bus::has_serial))
}

/// Whether the companion is installed on `serial` (`pm path`).
pub async fn has_companion(adb: &Path, serial: &str) -> Result<bool, AdbError> {
    let o = on_phone(adb, serial, &["shell", "pm", "path", COMPANION_PACKAGE], Duration::from_secs(5)).await?;
    Ok(o.ok && o.stdout.contains("package:"))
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
    let o = on_phone(adb, serial, &["forward", &l, &r], Duration::from_secs(5)).await?;
    if o.ok { Ok(()) } else { Err(AdbError::Failed(o.stderr.trim().chars().take(160).collect())) }
}

/// `adb -s <serial> forward --remove tcp:<local>`; errors are ignored by callers on cleanup.
pub async fn remove_forward(adb: &Path, serial: &str, local: u16) -> Result<(), AdbError> {
    let l = format!("tcp:{local}");
    on_phone(adb, serial, &["forward", "--remove", &l], Duration::from_secs(5)).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The V2437 + V2503 + an Arduino + TCP/mDNS/bridge serials, as seen on the dev Mac.
    const FIXTURE: &str = "List of devices attached
TESTSERIAL00001        device usb:17825792X product:V2437i model:V2437 device:V2437 transport_id:1300
TESTSERIAL00002        device usb:17825793X product:V2503i model:V2503 device:V2503 transport_id:1307
9000000001             device usb:1048576X transport_id:1293
192.0.2.20:5555      device product:V2437i model:V2437 device:V2437 transport_id:4
127.0.0.1:52344        device product:V2437i model:V2437 device:V2437 transport_id:5
adb-TESTSERIAL00001-abc._adb-tls-connect._tcp device product:V2437i model:V2437 device:V2437 transport_id:6
ZY22ABC                unauthorized usb:1-1 transport_id:7
OFFLINE1               offline usb:1-2 model:Pixel_8 transport_id:8
";

    #[test]
    fn keeps_only_authorised_usb_phones_with_a_model() {
        let phones = parse_devices(FIXTURE, |_| false);
        assert_eq!(
            phones,
            vec![
                UsbPhone { serial: "TESTSERIAL00001".into(), model: "V2437".into() },
                UsbPhone { serial: "TESTSERIAL00002".into(), model: "V2503".into() },
            ]
        );
        // The Arduino (no model:) is never a candidate.
        assert!(!phones.iter().any(|p| p.serial == "9000000001"));
    }

    /// As adb 37 writes it on Windows 11.
    #[test]
    fn without_usb_windows_has_to_confirm_the_cable() {
        let list = "List of devices attached
TESTSERIAL00001        device product:x model:RMX3867 device:x transport_id:1
TESTGADGET01           device transport_id:2
emulator-5554          device product:x model:sdk_gphone64 device:x transport_id:3
192.0.2.20:5555        device product:x model:RMX3867 device:x transport_id:4
127.0.0.1:52344        device product:x model:RMX3867 device:x transport_id:5
adb-TESTSERIAL00001-abc._adb-tls-connect._tcp device product:x model:RMX3867 device:x transport_id:6
TESTSERIAL00003        unauthorized transport_id:7
";
        let found = |plugged: &[&str]| parse_devices(list, |s| plugged.contains(&s)).into_iter().map(|p| p.serial).collect::<Vec<_>>();
        assert_eq!(found(&["TESTSERIAL00001"]), ["TESTSERIAL00001"]);
        assert!(found(&[]).is_empty());
        assert!(found(&["testserial00001", "TESTSERIAL0000"]).is_empty(), "exactly this one");
        // Whatever Windows says, the other rules stay.
        let others = ["TESTGADGET01", "192.0.2.20:5555", "127.0.0.1:52344", "adb-TESTSERIAL00001-abc._adb-tls-connect._tcp", "TESTSERIAL00003"];
        assert!(found(&others).is_empty());
    }

    #[test]
    fn serial_rules() {
        assert!(is_valid_usb_serial("TESTSERIAL00001"));
        assert!(!is_valid_usb_serial("192.0.2.20:5555"));
        assert!(!is_valid_usb_serial("a;b"));
        assert!(!is_valid_usb_serial(""));
        assert!(!is_valid_usb_serial(&"x".repeat(65)));
    }

    #[cfg(windows)]
    #[test]
    fn bundled_adb_comes_first_and_odd_folders_are_skipped() {
        let env = AdbEnv {
            path: Some(r"C:\tools;;.;bin;\\server\share;C:rel;\rooted;D:\sdk".into()),
            android_home: Some(r"C:\home".into()),
            android_sdk_root: Some("relative".into()),
            local_app_data: Some(r"C:\local".into()),
            ..Default::default()
        };
        let got = adb_candidates(Some(Path::new(r"C:\app")), &env);
        let want = [
            r"C:\app\adb.exe",
            r"C:\app\platform-tools\adb.exe",
            r"C:\app\scrcpy\adb.exe",
            r"C:\tools\adb.exe",
            r"D:\sdk\adb.exe",
            r"C:\home\platform-tools\adb.exe",
            r"C:\local\Android\Sdk\platform-tools\adb.exe",
        ];
        assert_eq!(got, want.map(PathBuf::from));
        let env = AdbEnv { conduit_adb: Some(r"C:\dev\adb.exe".into()), ..env };
        assert_eq!(adb_candidates(None, &env)[0], Path::new(r"C:\dev\adb.exe"));
    }

    #[test]
    fn a_wanted_serial_is_the_only_one_considered() {
        let one = Some("TESTSERIAL00001");
        assert_eq!(wanted_serial([None, None], None), Ok(None));
        assert_eq!(wanted_serial([None, Some(" ".into())], one), Ok(Some("TESTSERIAL00001".into())));
        assert_eq!(wanted_serial([None, Some("TESTSERIAL00002".into())], one), Ok(Some("TESTSERIAL00002".into())));
        assert_eq!(wanted_serial([Some("A1".into()), Some("B2".into())], one), Ok(Some("A1".into())));
        assert_eq!(wanted_serial([Some("192.0.2.20:5555".into()), None], one), Err(AdbError::InvalidSerial));

        let phones = parse_devices(FIXTURE, |_| false);
        assert_eq!(eligible(phones.clone(), None).len(), 2);
        assert_eq!(eligible(phones.clone(), one).len(), 1);
        // The pinned phone is not attached: the other phone must not take its place.
        assert_eq!(eligible(phones, Some("TESTSERIAL00009")), vec![]);
    }

    /// This test program stands in for adb: `--list` prints the test names.
    #[tokio::test]
    async fn output_is_read_and_capped() {
        let me = std::env::current_exe().expect("test program");
        let o = output(&me, &["--list"], Duration::from_secs(20), MAX_STDOUT).await.expect("runs");
        assert!(o.ok && o.stdout.contains("output_is_read_and_capped"));
        let cut = output(&me, &["--list"], Duration::from_secs(20), 10).await;
        assert_eq!(cut.err(), Some(AdbError::Failed("adb sent too much output".into())));
    }

    /// With a real adb and a server of its own, which must not keep the first call waiting and must
    /// end with this program: see windows/README.md, Test. Prints a count only.
    #[tokio::test]
    #[ignore = "needs adb; run with ANDROID_ADB_SERVER_PORT, ADB_USB=0 and ADB_MDNS=0"]
    async fn live_first_call_starts_the_server() {
        assert!(std::env::var_os("ANDROID_ADB_SERVER_PORT").is_some(), "never use the PC's own adb server here");
        let adb = locate_adb().expect("adb");
        let start = std::time::Instant::now();
        let phones = list_phones(&adb).await.expect("devices");
        println!("{} phones in {:?}", phones.len(), start.elapsed());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_hanging_adb_times_out() {
        let ping = Path::new(&std::env::var_os("SystemRoot").expect("SystemRoot")).join("System32").join("ping.exe");
        let start = std::time::Instant::now();
        let r = output(&ping, &["-n", "30", "127.0.0.1"], Duration::from_millis(300), MAX_STDOUT).await;
        assert_eq!(r.err(), Some(AdbError::Timeout));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn refuses_bad_serials_and_shizuku_port_without_spawning() {
        let adb = Path::new("/nonexistent/adb");
        assert_eq!(has_companion(adb, "1.2.3.4:5555").await, Err(AdbError::InvalidSerial));
        assert_eq!(forward(adb, "ABC", 5555, 27777).await, Err(AdbError::Failed("refusing port".into())));
        assert_eq!(forward(adb, "x;y", 1, 2).await, Err(AdbError::InvalidSerial));
        assert_eq!(uninstall(adb, "ABC", COMPANION_PACKAGE).await, Err(AdbError::InvalidArgument));
        assert_eq!(force_stop(adb, "ABC", "com.x;reboot").await, Err(AdbError::InvalidArgument));
        assert_eq!(install(adb, "ABC", "relative.apk").await, Err(AdbError::InvalidArgument));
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
    let o = on_phone(adb, serial, args, timeout).await?;
    Ok((o.ok, o.stdout + &o.stderr))
}

fn succeeded((ok, text): (bool, String)) -> Result<(), AdbError> {
    match failure_reason(&text) {
        Some(reason) => Err(AdbError::Failed(reason)),
        None if ok => Ok(()),
        None => Err(AdbError::Failed(text.lines().last().unwrap_or("adb failed").trim().chars().take(160).collect())),
    }
}

/// Installs or updates an app from an APK the user picked, or the bundled companion.
pub async fn install(adb: &Path, serial: &str, apk: &str) -> Result<(), AdbError> {
    if !is_installable_apk(apk) {
        return Err(AdbError::InvalidArgument);
    }
    succeeded(run(adb, serial, &["install", "-r", apk], Duration::from_secs(300)).await?)
}

/// Uninstalls an app. Never the companion: that would cut the phone off.
pub async fn uninstall(adb: &Path, serial: &str, package: &str) -> Result<(), AdbError> {
    if !is_valid_package(package) || package == COMPANION_PACKAGE {
        return Err(AdbError::InvalidArgument);
    }
    succeeded(run(adb, serial, &["uninstall", package], Duration::from_secs(60)).await?)
}

pub async fn force_stop(adb: &Path, serial: &str, package: &str) -> Result<(), AdbError> {
    if !is_valid_package(package) {
        return Err(AdbError::InvalidArgument);
    }
    succeeded(run(adb, serial, &["shell", "am", "force-stop", package], Duration::from_secs(10)).await?)
}

/// The serial device commands must use: `CONDUIT_PHONE_SERIAL`, then `ANDROID_SERIAL`, then the
/// one saved at pairing. A set but unusable value is an error, never ignored.
fn wanted_serial(overrides: [Option<String>; 2], pinned: Option<&str>) -> Result<Option<String>, AdbError> {
    let set = overrides.into_iter().flatten().map(|s| s.trim().to_string()).find(|s| !s.is_empty());
    match set.or_else(|| pinned.map(str::to_string)) {
        Some(s) if !is_valid_usb_serial(&s) => Err(AdbError::InvalidSerial),
        other => Ok(other),
    }
}

/// The attached phones that may be asked for the companion: only the wanted one when there is one.
fn eligible(phones: Vec<UsbPhone>, wanted: Option<&str>) -> Vec<UsbPhone> {
    phones.into_iter().filter(|p| wanted.is_none_or(|w| p.serial == w)).collect()
}

/// The paired phone on USB. With a wanted serial only that phone counts; without one (paired over
/// Wi-Fi) it must be the only attached phone with the companion. Anything else is "no phone".
pub async fn paired_phone(adb: &Path, pinned: Option<&str>) -> Result<String, AdbError> {
    let overrides = ["CONDUIT_PHONE_SERIAL", "ANDROID_SERIAL"].map(|k| std::env::var(k).ok());
    let wanted = wanted_serial(overrides, pinned)?;
    let mut found = Vec::new();
    for p in eligible(list_phones(adb).await?, wanted.as_deref()) {
        if has_companion(adb, &p.serial).await? {
            found.push(p.serial);
        }
    }
    match (found.pop(), found.is_empty()) {
        (Some(serial), true) => Ok(serial),
        _ => Err(AdbError::NoPhone),
    }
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
