//! The [`Adb`] runner: every invocation is an argument vector, a device command always carries `-s <serial>`,
//! and a few guards refuse what CLAUDE.md forbids before anything is spawned:
//!
//! - without a serial only host-level commands run (`devices`, `version`, `start-server`, and `connect` /
//!   `disconnect` of Conduit's own `127.0.0.1:<port>` bridge). The phone's own encrypted Wireless debugging port has
//!   its own door, [`Adb::wireless_debugging`];
//! - the arguments can't carry their own selector or global option (`-s`, `-t`, `-H`, …);
//! - `tcpip` only arms the shared port 5555 (Shizuku uses it too), and nothing else addresses that port;
//! - `shell` / `exec-out` arguments passed through [`Adb::run`] or [`Adb::spawn`] must be plain words (no
//!   whitespace or shell metacharacters); anything richer goes through [`Adb::shell`] with a [`ShellLine`] from
//!   the vetted builders.

use std::fmt;
use std::net::Ipv4Addr;
use std::process::Stdio;
use std::time::Duration;

use crate::devices::{self, candidate_serials, pick, pm_path_found, SHIZUKU_PORT};
use crate::process::{adb_command, run_captured};
use crate::{AdbError, AdbPath, DeviceEntry, Serial, COMPANION_PACKAGE};

/// Deadline for `adb devices -l`.
const DEVICES_TIMEOUT: Duration = Duration::from_secs(5);
/// Deadline for each `pm path` companion check.
const PM_PATH_TIMEOUT: Duration = Duration::from_secs(5);

/// One finished adb invocation. Every chunk of stdout and stderr is kept, in memory only. `Debug` prints sizes,
/// never content (phone output may hold clipboard or notification text).
#[derive(Clone, PartialEq, Eq, Default)]
pub struct AdbOutput {
    /// Exit code, or `128 + signal` when adb was killed by a signal.
    pub status: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl AdbOutput {
    pub fn success(&self) -> bool {
        self.status == 0
    }

    /// stdout as text (lossy UTF-8).
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    /// `Ok(self)` on exit status 0, else [`AdbError::Failed`] with a capped stderr excerpt (adb's own error
    /// text, falling back to stdout, which is where `adb connect` reports failures).
    pub fn check(self) -> Result<AdbOutput, AdbError> {
        if self.success() {
            return Ok(self);
        }
        let source = if self.stderr.iter().any(|b| !b.is_ascii_whitespace()) { &self.stderr } else { &self.stdout };
        Err(AdbError::Failed { status: self.status, stderr: crate::error::stderr_excerpt(source) })
    }
}

impl fmt::Debug for AdbOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdbOutput")
            .field("status", &self.status)
            .field("stdout_len", &self.stdout.len())
            .field("stderr_len", &self.stderr.len())
            .finish()
    }
}

/// A command line for `adb shell`, run by the phone's `sh`. Only the vetted `PhoneShellCommand` builders in
/// `conduit-scrcpy` (and this crate's own constants) create one; it is never assembled from untrusted text.
#[derive(Clone, PartialEq, Eq)]
pub struct ShellLine(String);

impl ShellLine {
    /// For vetted builders only: the caller guarantees every interpolated value was validated or POSIX
    /// single-quoted (CLAUDE.md rule 7). Do not call this with user or phone supplied text.
    #[doc(hidden)]
    pub fn vetted(line: String) -> ShellLine {
        ShellLine(line)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ShellLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The line may embed quoted user data (a typed text, a file name): show its size only.
        write!(f, "ShellLine({} bytes)", self.0.len())
    }
}

/// The adb runner. Cheap to clone; every method takes `&self`.
#[derive(Debug, Clone)]
pub struct Adb {
    path: AdbPath,
}

impl Adb {
    pub fn new(path: AdbPath) -> Adb {
        Adb { path }
    }

    /// [`AdbPath::discover`] then [`Adb::new`].
    pub fn discover() -> Result<Adb, AdbError> {
        AdbPath::discover().map(Adb::new).ok_or(AdbError::NotFound)
    }

    pub fn path(&self) -> &AdbPath {
        &self.path
    }

    /// Runs adb to completion or `timeout` (the child is killed at the deadline). With `Some(serial)` the argv
    /// is `-s <serial> args…`; with `None` only host-level commands are allowed. A non-zero exit is still `Ok`:
    /// inspect [`AdbOutput::status`] or call [`AdbOutput::check`].
    pub async fn run(&self, serial: Option<&Serial>, args: &[&str], timeout: Duration) -> Result<AdbOutput, AdbError> {
        let argv = build_argv(serial, args)?;
        run_captured(self.path.as_ref(), &argv, timeout).await
    }

    /// `adb connect` (or `disconnect`) to the phone's paired, TLS Wireless debugging at a private `<ipv4>:<port>`:
    /// the one direct network connection the rules allow, only to arm the shared port with no cable. The caller
    /// found it by the phone's serial number, checks `ro.serialno` and disconnects right after.
    pub async fn wireless_debugging(&self, target: &Serial, connect: bool) -> Result<AdbOutput, AdbError> {
        let private = target.wifi_adb_host().and_then(|h| h.parse::<Ipv4Addr>().ok()).is_some_and(|ip| ip.is_private());
        if !private {
            return Err(AdbError::InvalidSerial);
        }
        let argv = [if connect { "connect" } else { "disconnect" }.to_owned(), target.as_str().to_owned()];
        run_captured(self.path.as_ref(), &argv, Duration::from_secs(10)).await
    }

    /// `adb devices -l`, parsed. Host-level, so no serial.
    pub async fn devices(&self) -> Result<Vec<DeviceEntry>, AdbError> {
        let out = self.run(None, &["devices", "-l"], DEVICES_TIMEOUT).await?.check()?;
        Ok(devices::parse_devices_l(&String::from_utf8_lossy(&out.stdout)))
    }

    /// The Conduit phone: `CONDUIT_PHONE_SERIAL` or `ANDROID_SERIAL` when set (still required to be a listed
    /// USB candidate with the companion installed), otherwise the one USB candidate whose
    /// `pm path com.conduit.companion` succeeds. Zero matches is [`AdbError::NoPhone`] (or `InvalidSerial` for
    /// a bad override), several are [`AdbError::AmbiguousPhone`]. Never falls back to plain `adb`.
    pub async fn resolve_phone(&self) -> Result<Serial, AdbError> {
        let wanted = devices::override_from(
            std::env::var("CONDUIT_PHONE_SERIAL").ok(),
            std::env::var("ANDROID_SERIAL").ok(),
        );
        self.resolve_phone_with(wanted.as_deref()).await
    }

    /// [`Adb::resolve_phone`] with the override passed in.
    pub(crate) async fn resolve_phone_with(&self, wanted: Option<&str>) -> Result<Serial, AdbError> {
        let entries = self.devices().await?;
        let candidates = candidate_serials(&entries, wanted)?;
        let mut with_companion = Vec::new();
        for serial in candidates {
            if self.has_companion(&serial).await {
                with_companion.push(serial);
            }
        }
        pick(with_companion, wanted.is_some())
    }

    /// Whether `pm path com.conduit.companion` succeeds on `serial`. Errors and timeouts count as "no".
    pub async fn has_companion(&self, serial: &Serial) -> bool {
        let line = ShellLine::vetted(format!("pm path {COMPANION_PACKAGE}"));
        match self.shell(serial, &line, PM_PATH_TIMEOUT).await {
            Ok(out) => pm_path_found(out.status, &out.stdout),
            Err(_) => false,
        }
    }

    /// `adb -s <serial> shell <line>`: the vetted line is passed as one argument, so the host never involves
    /// a shell.
    pub async fn shell(&self, serial: &Serial, cmd: &ShellLine, timeout: Duration) -> Result<AdbOutput, AdbError> {
        let argv = vec!["-s".to_owned(), serial.as_str().to_owned(), "shell".to_owned(), cmd.0.clone()];
        run_captured(self.path.as_ref(), &argv, timeout).await
    }

    /// Starts a long-lived `adb -s <serial> args…` (`exec-out screenrecord`, `logcat`, …) with stdout piped,
    /// stdin and stderr closed, and kill-on-drop. The same argument guards as [`Adb::run`] apply.
    pub fn spawn(&self, serial: &Serial, args: &[&str]) -> Result<tokio::process::Child, AdbError> {
        let argv = build_argv(Some(serial), args)?;
        let mut cmd = adb_command(self.path.as_ref(), &argv);
        cmd.stdout(Stdio::piped()).stderr(Stdio::null());
        cmd.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => AdbError::NotFound,
            _ => AdbError::Spawn(e.to_string()),
        })
    }
}

/// The full argv after the guards in the module doc.
pub(crate) fn build_argv(serial: Option<&Serial>, args: &[&str]) -> Result<Vec<String>, AdbError> {
    let Some(&first) = args.first() else { return Err(AdbError::Refused("empty command")) };
    if first.starts_with('-') {
        return Err(AdbError::Refused("adb options in the arguments; pass the serial instead"));
    }
    // The one command that may name it: it makes adbd listen there, for Shizuku and Conduit alike.
    let arms_shared_port = serial.is_some() && matches!(args, ["tcpip", _]);
    if !arms_shared_port && args.iter().any(|a| touches_shizuku_port(a)) {
        return Err(AdbError::Refused("TCP port 5555 is only reached through the bridge"));
    }
    match serial {
        None => check_host_command(args)?,
        Some(_) => check_device_command(args)?,
    }
    let mut argv = Vec::with_capacity(args.len() + 2);
    if let Some(s) = serial {
        if !(s.is_bridge() || s.is_wifi_adb() || devices::valid_usb_serial(s.as_str())) {
            return Err(AdbError::InvalidSerial);
        }
        argv.push("-s".to_owned());
        argv.push(s.as_str().to_owned());
    }
    argv.extend(args.iter().map(|a| (*a).to_owned()));
    Ok(argv)
}

fn touches_shizuku_port(arg: &str) -> bool {
    let port = SHIZUKU_PORT.to_string();
    arg == port || arg.rsplit_once(':').is_some_and(|(_, p)| p == port)
}

fn check_host_command(args: &[&str]) -> Result<(), AdbError> {
    match args {
        ["devices"] | ["devices", "-l"] | ["version"] | ["start-server"] => Ok(()),
        ["connect" | "disconnect", target] => {
            Serial::parse_bridge(target).map(|_| ()).map_err(|_| AdbError::Refused("only the 127.0.0.1 bridge"))
        }
        _ => Err(AdbError::Refused("device commands need a serial")),
    }
}

fn check_device_command(args: &[&str]) -> Result<(), AdbError> {
    match args {
        ["tcpip", port] if *port == SHIZUKU_PORT.to_string() => Ok(()),
        // adbd listens on one TCP port: any other would take it away from Shizuku.
        ["tcpip", ..] => Err(AdbError::Refused("tcpip takes only the shared port 5555")),
        ["devices", ..] | ["kill-server"] | ["connect" | "disconnect", ..] | ["start-server"] => {
            Err(AdbError::Refused("host command given a serial"))
        }
        ["shell" | "exec-out", rest @ ..] => {
            if rest.is_empty() {
                return Err(AdbError::Refused("interactive shell"));
            }
            if rest.iter().all(|a| plain_word(a)) {
                Ok(())
            } else {
                Err(AdbError::Refused("unvetted shell argument; use Adb::shell with a ShellLine"))
            }
        }
        _ => Ok(()),
    }
}

/// A shell argument the phone's `sh` can't read as anything but one literal word.
fn plain_word(a: &str) -> bool {
    !a.is_empty() && a.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/:=@%+,".contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn usb() -> Serial {
        Serial::parse("10AD0B1C2D").unwrap()
    }

    #[test]
    fn device_commands_always_carry_the_serial() {
        let argv = build_argv(Some(&usb()), &["forward", "tcp:27777", "tcp:27777"]).unwrap();
        assert_eq!(argv, ["-s", "10AD0B1C2D", "forward", "tcp:27777", "tcp:27777"]);
        let b = Serial::bridge(51234).unwrap();
        assert_eq!(build_argv(Some(&b), &["get-state"]).unwrap(), ["-s", "127.0.0.1:51234", "get-state"]);
        let w = Serial::wifi_adb("192.168.1.20:41235").unwrap();
        assert_eq!(build_argv(Some(&w), &["tcpip", "5555"]).unwrap(), ["-s", "192.168.1.20:41235", "tcpip", "5555"]);
    }

    #[test]
    fn without_a_serial_only_host_commands() {
        assert!(build_argv(None, &["devices", "-l"]).is_ok());
        assert!(build_argv(None, &["version"]).is_ok());
        assert!(build_argv(None, &["connect", "127.0.0.1:51234"]).is_ok());
        assert!(build_argv(None, &["disconnect", "127.0.0.1:51234"]).is_ok());
        for bad in [
            &["shell", "id"][..],
            &["install", "x.apk"],
            &["forward", "tcp:1", "tcp:1"],
            &["disconnect"],
            &["connect", "192.168.1.20:41235"],
            &["kill-server"],
            &["tcpip", "5555"],
        ] {
            assert!(matches!(build_argv(None, bad), Err(AdbError::Refused(_))), "{bad:?}");
        }
    }

    #[test]
    fn selectors_and_options_are_refused() {
        for bad in [&["-s", "X", "shell", "id"][..], &["-t", "3", "shell"], &["-H", "h", "devices"], &[]] {
            assert!(matches!(build_argv(Some(&usb()), bad), Err(AdbError::Refused(_))), "{bad:?}");
            assert!(matches!(build_argv(None, bad), Err(AdbError::Refused(_))), "{bad:?}");
        }
    }

    #[test]
    fn port_5555_is_only_ever_armed() {
        for bad in [
            &["forward", "tcp:5555", "tcp:5555"][..],
            &["connect", "127.0.0.1:5555"],
            &["disconnect", "10.0.0.2:5555"],
        ] {
            assert!(matches!(build_argv(Some(&usb()), bad), Err(AdbError::Refused(_))), "{bad:?}");
            assert!(matches!(build_argv(None, bad), Err(AdbError::Refused(_))), "{bad:?}");
        }
    }

    #[test]
    fn tcpip_takes_only_the_shared_port() {
        assert!(build_argv(Some(&usb()), &["tcpip", "5555"]).is_ok());
        // Any other port would take adbd away from Shizuku.
        for bad in ["49152", "50000", "65535", "5556", "5037", "05555", "x", ""] {
            assert!(build_argv(Some(&usb()), &["tcpip", bad]).is_err(), "{bad}");
        }
    }

    #[test]
    fn shell_arguments_must_be_plain_words() {
        assert!(build_argv(Some(&usb()), &["shell", "pm", "path", COMPANION_PACKAGE]).is_ok());
        assert!(build_argv(Some(&usb()), &["exec-out", "screencap", "-p"]).is_ok());
        for bad in ["a b", "x;reboot", "$(id)", "`id`", "a|b", "a&b", "'q'", "\"q\"", "a>b", "*", "~", "\n", ""] {
            assert!(build_argv(Some(&usb()), &["shell", "echo", bad]).is_err(), "{bad:?}");
        }
        assert!(build_argv(Some(&usb()), &["shell"]).is_err());
    }

    #[test]
    fn output_debug_hides_content_and_check_maps_failure() {
        let o = AdbOutput { status: 1, stdout: b"secret".to_vec(), stderr: b"error: device offline\n".to_vec() };
        assert!(!format!("{o:?}").contains("secret"));
        assert_eq!(o.check(), Err(AdbError::Failed { status: 1, stderr: "error: device offline".into() }));
        let c = AdbOutput { status: 1, stdout: b"failed to connect".to_vec(), stderr: vec![] };
        assert_eq!(c.check(), Err(AdbError::Failed { status: 1, stderr: "failed to connect".into() }));
        assert!(AdbOutput::default().check().is_ok());
        assert!(!format!("{:?}", ShellLine::vetted("input text 'pin'".into())).contains("pin"));
    }

    // --- Process tests against a fake adb script (no real adb, no device). ---

    /// A fake adb that answers `devices -l` from $FAKE_DEVICES, `pm path` from $FAKE_PM (serials with the
    /// companion, space separated), records its argv in $FAKE_LOG, and otherwise echoes its arguments.
    fn fake_adb(t: &TempDir, devices: &str, with_companion: &str) -> Adb {
        let listing = t.path().join("devices.txt");
        std::fs::write(&listing, devices).unwrap();
        let log = t.path().join("argv.log");
        let script = format!(
            r#"printf '%s\n' "$*" >> '{log}'
if [ "$1" = devices ]; then cat '{listing}'; exit 0; fi
if [ "$1" = -s ] && [ "$3" = shell ] && [ "$4" = "pm path {pkg}" ]; then
  for s in {with}; do if [ "$s" = "$2" ]; then echo "package:/data/app/base.apk"; exit 0; fi; done
  echo "Error: not installed" >&2; exit 1
fi
if [ "$4" = sleep ] || [ "$1" = sleep ]; then exec sleep 30; fi
if [ "$4" = big ]; then head -c 300000 /dev/zero; printf 'tail'; printf 'err' >&2; exit 3; fi
printf '%s' "$*""#,
            log = log.display(),
            listing = listing.display(),
            pkg = COMPANION_PACKAGE,
            with = with_companion,
        );
        Adb::new(AdbPath::from_path(t.script("adb", &script)).unwrap())
    }

    fn log_lines(t: &TempDir) -> Vec<String> {
        std::fs::read_to_string(t.path().join("argv.log")).unwrap_or_default().lines().map(str::to_owned).collect()
    }

    #[tokio::test]
    async fn run_keeps_every_chunk_and_the_status() {
        let t = TempDir::new("run-big");
        let adb = fake_adb(&t, "", "");
        let o = adb.run(Some(&usb()), &["exec-out", "big"], Duration::from_secs(10)).await.unwrap();
        assert_eq!(o.status, 3);
        assert_eq!(o.stdout.len(), 300_004);
        assert!(o.stdout.ends_with(b"tail"));
        assert_eq!(o.stderr, b"err");
    }

    #[tokio::test]
    async fn timeout_kills_the_child() {
        let t = TempDir::new("run-timeout");
        let adb = fake_adb(&t, "", "");
        let started = std::time::Instant::now();
        let r = adb.run(Some(&usb()), &["shell", "sleep"], Duration::from_millis(300)).await;
        assert_eq!(r, Err(AdbError::Timeout));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[tokio::test]
    async fn shell_passes_the_line_as_one_argument() {
        let t = TempDir::new("run-shell");
        let adb = fake_adb(&t, "", "");
        let line = ShellLine::vetted("settings get global x".into());
        let o = adb.shell(&usb(), &line, Duration::from_secs(5)).await.unwrap();
        assert_eq!(o.stdout_text(), "-s 10AD0B1C2D shell settings get global x");
    }

    #[tokio::test]
    async fn resolve_picks_the_one_phone_with_the_companion() {
        let listing = "List of devices attached\n\
            A1 device usb:1-1 product:p model:V2437 device:d transport_id:1\n\
            ARDUINO device usb:1-2 product:unoq device:unoq transport_id:2\n\
            10.0.0.2:5555 device product:p model:V2437 device:d transport_id:3\n\
            B2 device usb:1-3 product:p model:Other device:d transport_id:4\n";
        let t = TempDir::new("resolve-one");
        let adb = fake_adb(&t, listing, "A1");
        assert_eq!(adb.resolve_phone_with(None).await, Ok(Serial::parse("A1").unwrap()));
        let log = log_lines(&t);
        assert_eq!(log[0], "devices -l");
        // Only the USB candidates were probed, each with -s; never the Arduino or the :5555 entry.
        assert!(log[1..].iter().all(|l| l.starts_with("-s A1 ") || l.starts_with("-s B2 ")), "{log:?}");
        assert_eq!(log.len(), 3);
    }

    #[tokio::test]
    async fn resolve_refuses_to_guess() {
        let listing = "A1 device usb:1 model:M\nB2 device usb:2 model:M\n";
        let t = TempDir::new("resolve-two");
        assert_eq!(fake_adb(&t, listing, "A1 B2").resolve_phone_with(None).await, Err(AdbError::AmbiguousPhone(2)));
        let t = TempDir::new("resolve-none");
        assert_eq!(fake_adb(&t, listing, "").resolve_phone_with(None).await, Err(AdbError::NoPhone));
        let t = TempDir::new("resolve-empty");
        assert_eq!(fake_adb(&t, "List of devices attached\n", "").resolve_phone_with(None).await, Err(AdbError::NoPhone));
    }

    #[tokio::test]
    async fn resolve_override_is_validated() {
        let listing = "A1 device usb:1 model:M\nB2 device usb:2 model:M\nU3 unauthorized usb:3\n";
        let t = TempDir::new("resolve-override");
        let adb = fake_adb(&t, listing, "A1 B2");
        assert_eq!(adb.resolve_phone_with(Some("B2")).await, Ok(Serial::parse("B2").unwrap()));
        assert_eq!(adb.resolve_phone_with(Some("U3")).await, Err(AdbError::InvalidSerial));
        assert_eq!(adb.resolve_phone_with(Some("10.0.0.2:5555")).await, Err(AdbError::InvalidSerial));
        let t = TempDir::new("resolve-override-nocomp");
        assert_eq!(fake_adb(&t, listing, "B2").resolve_phone_with(Some("A1")).await, Err(AdbError::InvalidSerial));
    }

    #[tokio::test]
    async fn spawn_streams_and_is_guarded() {
        let t = TempDir::new("spawn");
        let adb = fake_adb(&t, "", "");
        let child = adb.spawn(&usb(), &["logcat", "-v", "brief"]).unwrap();
        let out = child.wait_with_output().await.unwrap();
        assert_eq!(out.stdout, b"-s 10AD0B1C2D logcat -v brief");
        assert!(matches!(adb.spawn(&usb(), &["shell", "a;b"]), Err(AdbError::Refused(_))));
    }

    #[tokio::test]
    async fn only_a_private_wireless_debugging_port_is_dialled_directly() {
        let t = TempDir::new("wireless-debugging");
        let adb = fake_adb(&t, "", "");
        let phone = Serial::wifi_adb("192.168.1.20:41235").unwrap();
        for connect in [true, false] {
            assert!(adb.wireless_debugging(&phone, connect).await.is_ok());
        }
        assert_eq!(log_lines(&t), ["connect 192.168.1.20:41235", "disconnect 192.168.1.20:41235"]);
        // 5555 never even becomes such a serial; a public address, a name, the cable and the bridge are refused.
        assert!(Serial::wifi_adb("192.168.1.20:5555").is_err());
        let name = Serial::wifi_adb("adb-A1-x._adb-tls-connect._tcp").unwrap();
        for bad in [Serial::wifi_adb("8.8.8.8:41235").unwrap(), name, usb(), Serial::bridge(50123).unwrap()] {
            assert_eq!(adb.wireless_debugging(&bad, true).await, Err(AdbError::InvalidSerial), "{bad:?}");
        }
        assert_eq!(log_lines(&t).len(), 2);
    }

    #[tokio::test]
    async fn missing_binary_is_not_found() {
        let t = TempDir::new("missing");
        let p = t.script("adb", "exit 0");
        let adb = Adb::new(AdbPath::from_path(&p).unwrap());
        std::fs::remove_file(&p).unwrap();
        assert_eq!(adb.run(None, &["version"], Duration::from_secs(1)).await, Err(AdbError::NotFound));
    }
}
