//! The adb steps of a native scrcpy-server session (used by `conduit-mirror`): push the jar, open the
//! loopback tunnel, start the server, and take all of it away again. Kept here so every argument vector that
//! reaches the phone is built and guarded in this crate:
//!
//! - every step carries `-s <serial>` and only a USB serial or Conduit's own `127.0.0.1:<port>` bridge is
//!   accepted (the Wireless debugging entry is for arming only);
//! - the only device paths touched are `/data/local/tmp/conduit-scrcpy-<scid>.jar`, one per session;
//! - the only forward opened is `tcp:0` (adb picks a free loopback port) to `localabstract:scrcpy_<scid>`;
//! - server parameters must be `key=value` words the phone's `sh` can't read as anything else.

use std::fmt;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Child;

use crate::adb::build_argv;
use crate::devices::SHIZUKU_PORT;
use crate::process::{adb_command, run_captured};
use crate::{Adb, AdbError, Serial, ShellLine};

/// Deadline for pushing the server jar (about 0.7 MB, possibly over Wi-Fi).
const PUSH_TIMEOUT: Duration = Duration::from_secs(20);
/// Deadline for opening or removing the forward.
const FORWARD_TIMEOUT: Duration = Duration::from_secs(5);
/// Deadline for the phone-side cleanup line.
const CLEAN_TIMEOUT: Duration = Duration::from_secs(5);

/// scrcpy's session id: 31 random bits naming the phone's abstract socket, so sessions never collide.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Scid(u32);

impl Scid {
    /// Keeps the low 31 bits (the server refuses negative ids).
    pub fn from_random(bits: u32) -> Scid {
        Scid(bits & 0x7fff_ffff)
    }

    /// Eight lowercase hex digits, as the server prints and parses them.
    pub fn hex(self) -> String {
        format!("{:08x}", self.0)
    }

    /// The jar's path on the phone for this session.
    pub fn device_jar(self) -> String {
        format!("/data/local/tmp/conduit-scrcpy-{}.jar", self.hex())
    }

    /// adb's name for the server's socket.
    pub fn socket_spec(self) -> String {
        format!("localabstract:scrcpy_{}", self.hex())
    }
}

impl fmt::Debug for Scid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Scid({})", self.hex())
    }
}

impl Adb {
    /// Pushes the scrcpy server jar to this session's own path on the phone.
    pub async fn push_mirror_server(&self, serial: &Serial, jar: &Path, scid: Scid) -> Result<(), AdbError> {
        let argv = push_argv(serial, jar, scid)?;
        run_captured(self.path().as_ref(), &argv, PUSH_TIMEOUT).await?.check().map(drop)
    }

    /// `adb forward tcp:0 localabstract:scrcpy_<scid>`: returns the loopback port adb chose.
    pub async fn open_mirror_tunnel(&self, serial: &Serial, scid: Scid) -> Result<u16, AdbError> {
        let argv = forward_argv(serial, scid)?;
        let out = run_captured(self.path().as_ref(), &argv, FORWARD_TIMEOUT).await?.check()?;
        parse_forward_port(&out.stdout)
    }

    /// Removes the forward opened by [`Adb::open_mirror_tunnel`]. Connections already made through it stay up.
    pub async fn close_mirror_tunnel(&self, serial: &Serial, port: u16) -> Result<(), AdbError> {
        let argv = remove_forward_argv(serial, port)?;
        run_captured(self.path().as_ref(), &argv, FORWARD_TIMEOUT).await?.check().map(drop)
    }

    /// [`Adb::close_mirror_tunnel`] without waiting, for a `Drop` that runs after the async runtime is gone.
    pub fn close_mirror_tunnel_detached(&self, serial: &Serial, port: u16) {
        if let Ok(argv) = remove_forward_argv(serial, port) {
            let _ = std::process::Command::new(self.path().as_path())
                .args(argv)
                .env_remove("ANDROID_SERIAL")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
    }

    /// Starts the pushed server with `app_process`. stdout and stderr are both piped (the server writes its
    /// errors to stderr); the child is killed when dropped, which makes adbd end the phone side too.
    pub fn spawn_mirror_server(
        &self,
        serial: &Serial,
        scid: Scid,
        version: &str,
        params: &[String],
    ) -> Result<Child, AdbError> {
        let argv = server_argv(serial, scid, version, params)?;
        let mut cmd = adb_command(self.path().as_ref(), &argv);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        cmd.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => AdbError::NotFound,
            _ => AdbError::Spawn(e.to_string()),
        })
    }

    /// Removes this session's jar and ends this session's server if either is still there. Nothing else on the
    /// phone matches: the pattern holds the session's own random id. scrcpy's separate cleanup process does not
    /// carry the id, so it still restores what the server changed (stay awake, display power).
    pub async fn clean_mirror_server(&self, serial: &Serial, scid: Scid) -> Result<(), AdbError> {
        check_serial(serial)?;
        self.shell(serial, &clean_line(scid), CLEAN_TIMEOUT).await.map(drop)
    }
}

pub(crate) fn check_serial(serial: &Serial) -> Result<(), AdbError> {
    if serial.is_wifi_adb() {
        return Err(AdbError::Refused("mirroring needs the cable or Conduit's own bridge"));
    }
    Ok(())
}

fn push_argv(serial: &Serial, jar: &Path, scid: Scid) -> Result<Vec<String>, AdbError> {
    check_serial(serial)?;
    if !jar.is_absolute() {
        return Err(AdbError::Refused("the server jar needs an absolute path"));
    }
    let local = jar.to_str().ok_or(AdbError::Refused("the server jar path is not UTF-8"))?;
    build_argv(Some(serial), &["push", local, &scid.device_jar()])
}

fn forward_argv(serial: &Serial, scid: Scid) -> Result<Vec<String>, AdbError> {
    check_serial(serial)?;
    build_argv(Some(serial), &["forward", "tcp:0", &scid.socket_spec()])
}

fn remove_forward_argv(serial: &Serial, port: u16) -> Result<Vec<String>, AdbError> {
    check_serial(serial)?;
    if port == 0 {
        return Err(AdbError::Refused("no forward port"));
    }
    build_argv(Some(serial), &["forward", "--remove", &format!("tcp:{port}")])
}

fn server_argv(serial: &Serial, scid: Scid, version: &str, params: &[String]) -> Result<Vec<String>, AdbError> {
    check_serial(serial)?;
    if version.is_empty() || version.len() > 16 || !version.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return Err(AdbError::Refused("malformed scrcpy version"));
    }
    if !params.iter().all(|p| server_param(p)) {
        return Err(AdbError::Refused("malformed scrcpy server parameter"));
    }
    let classpath = format!("CLASSPATH={}", scid.device_jar());
    let id = format!("scid={}", scid.hex());
    let mut args = vec!["shell", &classpath, "app_process", "/", "com.genymobile.scrcpy.Server", version, &id];
    args.extend(params.iter().map(String::as_str));
    build_argv(Some(serial), &args)
}

/// `key=value` with a lowercase key; [`build_argv`] checks the value for shell syntax. `scid` is ours to set.
fn server_param(p: &str) -> bool {
    p.split_once('=')
        .is_some_and(|(k, _)| k != "scid" && !k.is_empty() && k.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
}

/// `[s]cid=` keeps the pattern from matching the phone shell that runs this very line.
fn clean_line(scid: Scid) -> ShellLine {
    ShellLine::vetted(format!("rm -f {}; pkill -f '[s]cid={}'", scid.device_jar(), scid.hex()))
}

fn parse_forward_port(stdout: &[u8]) -> Result<u16, AdbError> {
    let text = String::from_utf8_lossy(stdout);
    match text.trim().parse::<u16>() {
        Ok(p) if p >= 1024 && p != SHIZUKU_PORT => Ok(p),
        _ => Err(AdbError::Refused("adb did not report a usable forward port")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use crate::AdbPath;

    fn usb() -> Serial {
        Serial::parse("10AD0B1C2D").unwrap()
    }

    const ID: Scid = Scid(0x0123_4abc);

    #[test]
    fn session_names() {
        assert_eq!(Scid::from_random(u32::MAX).hex(), "7fffffff");
        assert_eq!(Scid::from_random(1).hex(), "00000001");
        assert_eq!(ID.device_jar(), "/data/local/tmp/conduit-scrcpy-01234abc.jar");
        assert_eq!(ID.socket_spec(), "localabstract:scrcpy_01234abc");
    }

    #[test]
    fn every_step_carries_the_serial() {
        let bridge = Serial::bridge(51234).unwrap();
        for s in [usb(), bridge] {
            let steps = [
                push_argv(&s, Path::new("/usr/share/scrcpy/scrcpy-server"), ID).unwrap(),
                forward_argv(&s, ID).unwrap(),
                remove_forward_argv(&s, 40001).unwrap(),
                server_argv(&s, ID, "5.1", &["video=true".into()]).unwrap(),
            ];
            for argv in steps {
                assert_eq!(argv[..2], ["-s".to_owned(), s.as_str().to_owned()]);
            }
        }
    }

    #[test]
    fn exact_argument_vectors() {
        assert_eq!(
            push_argv(&usb(), Path::new("/opt/a b/scrcpy-server"), ID).unwrap()[2..],
            ["push", "/opt/a b/scrcpy-server", "/data/local/tmp/conduit-scrcpy-01234abc.jar"]
        );
        assert_eq!(forward_argv(&usb(), ID).unwrap()[2..], ["forward", "tcp:0", "localabstract:scrcpy_01234abc"]);
        assert_eq!(remove_forward_argv(&usb(), 40001).unwrap()[2..], ["forward", "--remove", "tcp:40001"]);
        assert_eq!(
            server_argv(&usb(), ID, "5.0.1", &["new_display=1920x1080/160".into()]).unwrap()[2..],
            [
                "shell",
                "CLASSPATH=/data/local/tmp/conduit-scrcpy-01234abc.jar",
                "app_process",
                "/",
                "com.genymobile.scrcpy.Server",
                "5.0.1",
                "scid=01234abc",
                "new_display=1920x1080/160"
            ]
        );
    }

    #[test]
    fn unsafe_input_is_refused() {
        let wifi = Serial::wifi_adb("192.168.1.20:41235").unwrap();
        assert!(forward_argv(&wifi, ID).is_err());
        assert!(server_argv(&wifi, ID, "5.1", &[]).is_err());
        assert!(push_argv(&usb(), Path::new("scrcpy-server"), ID).is_err());
        assert!(remove_forward_argv(&usb(), 5555).is_err());
        assert!(remove_forward_argv(&usb(), 0).is_err());
        for v in ["", "5.1;id", "5.1 x", "v5.1", "$(id)"] {
            assert!(server_argv(&usb(), ID, v, &[]).is_err(), "{v}");
        }
        for p in ["x", "a=b;id", "a=$(id)", "a=b c", "A=b", "=b", "scid=1", "a='b'", "a=b\nid"] {
            assert!(server_argv(&usb(), ID, "5.1", &[p.to_owned()]).is_err(), "{p:?}");
        }
    }

    #[test]
    fn cleanup_only_names_this_session() {
        assert_eq!(
            clean_line(ID).as_str(),
            "rm -f /data/local/tmp/conduit-scrcpy-01234abc.jar; pkill -f '[s]cid=01234abc'"
        );
    }

    #[test]
    fn forward_port_parsing() {
        assert_eq!(parse_forward_port(b"41235\n"), Ok(41235));
        for bad in [&b""[..], b"0\n", b"5555\n", b"80", b"error", b"70000"] {
            assert!(parse_forward_port(bad).is_err());
        }
    }

    #[tokio::test]
    async fn steps_run_against_a_fake_adb() {
        let t = TempDir::new("mirror-steps");
        let log = t.path().join("argv.log");
        let script = format!(
            r#"printf '%s\n' "$*" >> '{log}'
case "$3 $4" in
  "forward tcp:0") echo 41999 ;;
  "forward --remove") ;;
  "push "*) ;;
  "shell CLASSPATH="*) echo out; echo err >&2 ;;
esac"#,
            log = log.display()
        );
        let adb = Adb::new(AdbPath::from_path(t.script("adb", &script)).unwrap());
        adb.push_mirror_server(&usb(), Path::new("/x/scrcpy-server"), ID).await.unwrap();
        assert_eq!(adb.open_mirror_tunnel(&usb(), ID).await, Ok(41999));
        let out = adb.spawn_mirror_server(&usb(), ID, "5.1", &[]).unwrap().wait_with_output().await.unwrap();
        assert_eq!((out.stdout.as_slice(), out.stderr.as_slice()), (&b"out\n"[..], &b"err\n"[..]));
        adb.close_mirror_tunnel(&usb(), 41999).await.unwrap();
        adb.clean_mirror_server(&usb(), ID).await.unwrap();
        let lines = std::fs::read_to_string(&log).unwrap();
        assert_eq!(lines.lines().count(), 5);
        assert!(lines.lines().all(|l| l.starts_with("-s 10AD0B1C2D ")));
    }
}
