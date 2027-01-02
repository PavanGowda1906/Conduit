//! The bundled scrcpy: which one, its arguments, its environment, and how a run of it went.
//!
//! Its output may name apps and files of the phone: it is read for a few known words and then thrown away.

use crate::adb::{is_valid_usb_serial, AdbError};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const VERSION: &str = "5.0.1";

/// The official win64 release that `scripts/fetch-scrcpy-windows.ps1` fetches. Compiled in, so a changed file in the
/// app's folder is not run.
const HASHES: [(&str, &str); 2] = [
    ("scrcpy.exe", "64bcee493d9243dab1e84093928014348738e31f3225e67558210e6b6cfb9cd6"),
    ("scrcpy-server", "764eb6f79811d5211fe9df341120882ba9994c7a61b897d7bf3fb662e53bc536"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    pub exe: PathBuf,
    pub server: PathBuf,
    /// The files are the ones this build was made for. Always true for a developer's own (`CONDUIT_SCRCPY`).
    pub genuine: bool,
}

/// `scrcpy\` next to the app, or the developer's `CONDUIT_SCRCPY`. Never `PATH`: another version has another server.
pub fn locate() -> Option<Bundle> {
    let own = std::env::var_os("CONDUIT_SCRCPY").map(PathBuf::from).filter(|p| p.is_absolute() && p.is_file());
    if let Some(exe) = own {
        let server = exe.with_file_name("scrcpy-server");
        return Some(Bundle { exe, server, genuine: true });
    }
    bundle_in(&std::env::current_exe().ok()?.parent()?.join("scrcpy"))
}

fn bundle_in(dir: &Path) -> Option<Bundle> {
    let (exe, server) = (dir.join(HASHES[0].0), dir.join(HASHES[1].0));
    if !exe.is_file() || !server.is_file() {
        return None;
    }
    let genuine = HASHES.iter().all(|(name, want)| std::fs::read(dir.join(name)).is_ok_and(|b| hex(&Sha256::digest(b)) == *want));
    Some(Bundle { exe, server, genuine })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The encrypted bridge as adb names it: `127.0.0.1:<port>`, never adb's own port nor the range it probes for emulators
/// (5555 included).
pub fn is_bridge_serial(s: &str) -> bool {
    s.strip_prefix("127.0.0.1:")
        .filter(|p| !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|p| p.parse::<u16>().ok())
        .is_some_and(|p| p != 0 && p != 5037 && !(5554..=5585).contains(&p))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Facing {
    Front,
    Back,
    External,
}

impl Facing {
    const fn name(self) -> &'static str {
        match self {
            Self::Front => "front",
            Self::Back => "back",
            Self::External => "external",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Screen,
    /// By id, else by facing, else the phone's first.
    Camera { id: Option<String>, facing: Option<Facing> },
    /// A second display on the phone for PC Mode, empty at first, in a window at this place.
    Desktop(crate::pcmode::Plan),
    /// One app on a display of its own.
    App(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub serial: String,
    pub source: Source,
    pub max_size: Option<u32>,
    pub bit_rate: Option<u32>,
    pub max_fps: Option<u32>,
    /// Held at 0, 90, 180 or 270 degrees; `None` turns with the phone.
    pub rotation: Option<u32>,
    pub screen_off: bool,
    pub stay_awake: bool,
    pub show_touches: bool,
    pub record: Option<PathBuf>,
    /// The window's name. Any program can read it: the phone's name at most.
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{0} is out of range")]
pub struct BadSpec(pub &'static str);

/// Over the bridge a little buffer hides the Wi-Fi's jitter, and a smaller picture arrives in time.
const BRIDGE_SIZE: u32 = 1600;
const BRIDGE_BIT_RATE: u32 = 6_000_000;

/// Without a limit a 120 Hz phone encodes every picture it draws. Many encoders can't keep up at full size, and the
/// pictures queue up: seen as lag. The Mac app has the same limit.
const FRAME_RATE: u32 = 60;

pub fn arguments(s: &Spec) -> Result<Vec<OsString>, BadSpec> {
    let wifi = is_bridge_serial(&s.serial);
    if !wifi && !is_valid_usb_serial(&s.serial) {
        return Err(BadSpec("serial"));
    }
    let mut a = vec![format!("--serial={}", s.serial)];
    let mut number = |name: &'static str, flag: &str, v: Option<u32>, range: std::ops::RangeInclusive<u32>| match v {
        Some(v) if !range.contains(&v) => Err(BadSpec(name)),
        Some(v) => {
            a.push(format!("--{flag}={v}"));
            Ok(())
        }
        None => Ok(()),
    };
    // A display made for this PC is never scaled down: its text would blur.
    let own_display = matches!(s.source, Source::Desktop(_) | Source::App(_));
    number("size", "max-size", s.max_size.or((wifi && !own_display).then_some(BRIDGE_SIZE)), 64..=8192)?;
    // A camera has frame rates of its own.
    let fps = s.max_fps.or((!matches!(s.source, Source::Camera { .. })).then_some(FRAME_RATE));
    number("frame rate", "max-fps", fps, 1..=240)?;
    number("bit rate", "video-bit-rate", s.bit_rate.or(wifi.then_some(BRIDGE_BIT_RATE)), 100_000..=200_000_000)?;
    if s.rotation.is_some_and(|r| !matches!(r, 0 | 90 | 180 | 270)) {
        return Err(BadSpec("rotation"));
    }
    match &s.source {
        Source::Screen => {
            if let Some(r) = s.rotation {
                // "@": relative to how the phone is built, whichever way it is held.
                a.push(format!("--capture-orientation=@{r}"));
            }
            for (on, flag) in [(s.screen_off, "--turn-screen-off"), (s.stay_awake, "--stay-awake"), (s.show_touches, "--show-touches")] {
                if on {
                    a.push(flag.into());
                }
            }
        }
        Source::Camera { id, facing } => {
            a.push("--video-source=camera".into());
            match (id, facing) {
                (Some(id), _) if is_camera_id(id) => a.push(format!("--camera-id={id}")),
                (Some(_), _) => return Err(BadSpec("camera")),
                (None, Some(f)) => a.push(format!("--camera-facing={}", f.name())),
                (None, None) => {}
            }
            if let Some(r) = s.rotation {
                a.push(format!("--capture-orientation={r}"));
            }
            if s.record.is_some() {
                // Recorded, not played: the PC's speakers would echo in it.
                a.extend(["--audio-source=mic".into(), "--no-audio-playback".into()]);
            } else {
                a.push("--no-audio".into());
            }
        }
        Source::Desktop(p) => {
            if [p.width, p.height, p.frame.width, p.frame.height].iter().any(|v| !(1..=8192).contains(v)) || !(72..=640).contains(&p.dpi) {
                return Err(BadSpec("display"));
            }
            let f = p.frame;
            a.extend([
                format!("--new-display={}x{}/{}", p.width, p.height, p.dpi),
                // The phone maker's own desktop is blank or crashes on some phones: Conduit's is shown.
                "--no-vd-system-decorations".into(),
                "--keep-active".into(),
                format!("--window-x={}", f.x),
                format!("--window-y={}", f.y),
                format!("--window-width={}", f.width),
                format!("--window-height={}", f.height),
            ]);
        }
        Source::App(package) => {
            if !crate::adb::is_valid_package(package) {
                return Err(BadSpec("app"));
            }
            a.extend(["--new-display".into(), format!("--start-app={package}")]);
        }
    }
    if own_display {
        // The keyboard shows in that window; the right mouse button opens menus.
        a.extend(["--display-ime-policy=local".into(), "--mouse-bind=++++:bhsn".into()]);
    }
    if wifi {
        a.extend(["--video-buffer=50".into(), "--audio-buffer=120".into()]);
    }
    let title: String = s.title.chars().filter(|c| !c.is_control()).take(128).collect();
    a.push(format!("--window-title={}", if title.trim().is_empty() { "Conduit" } else { &title }));
    let mut a: Vec<OsString> = a.into_iter().map(OsString::from).collect();
    if let Some(path) = &s.record {
        if !path.is_absolute() || path.extension() != Some("mp4".as_ref()) {
            return Err(BadSpec("recording"));
        }
        // Every MP4 player knows AAC, not every one Opus.
        a.extend(["--record-format=mp4".into(), "--audio-codec=aac".into()]);
        let mut record = OsString::from("--record=");
        record.push(path);
        a.push(record);
    }
    Ok(a)
}

fn is_camera_id(s: &str) -> bool {
    (1..=16).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// What must not reach scrcpy: another adb server, another phone, and the switch that hides its windows.
const REMOVED: [&str; 7] = [
    "SDL_MAC_BACKGROUND_APP", "ADB_SERVER_SOCKET", "ANDROID_ADB_SERVER_ADDRESS", "ANDROID_SERIAL", "ADB", "SCRCPY_SERVER_PATH", "SCRCPY_ICON_DIR",
];

fn command(bundle: &Bundle, adb: &Path, args: &[OsString]) -> tokio::process::Command {
    let mut c = crate::proc::command(&bundle.exe);
    for name in REMOVED {
        c.env_remove(name);
    }
    c.args(args).env("ADB", adb).env("SCRCPY_SERVER_PATH", &bundle.server);
    c.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    c
}

/// Why a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// Its window was closed, here or there.
    Closed,
    PhoneGone,
    /// The phone asks whether this PC may use adb, or refused.
    NotAllowed,
    CameraBusy,
    /// Android 11 and older have no camera for scrcpy; some phones no such display.
    NotSupported,
    Failed,
}

/// From the exit code and scrcpy's last words (in English only).
pub fn end_of(code: Option<i32>, output: &str) -> End {
    let has = |words: &[&str]| words.iter().any(|w| output.contains(w));
    match code {
        Some(0) => End::Closed,
        Some(2) => End::PhoneGone,
        _ if has(&["unauthorized"]) => End::NotAllowed,
        _ if has(&["Could not find", "not found", "offline", "disconnected", "no devices"]) && !has(&["camera"]) => End::PhoneGone,
        _ if has(&["CAMERA_IN_USE", "MAX_CAMERAS_IN_USE", "CAMERA_DISABLED", "already in use"]) => End::CameraBusy,
        _ if has(&["not supported", "requires Android", "before Android"]) => End::NotSupported,
        _ => End::Failed,
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error(transparent)]
    Spec(#[from] BadSpec),
    #[error("scrcpy could not be started")]
    Spawn,
}

/// A running scrcpy. Ended when dropped.
pub struct Run {
    child: tokio::process::Child,
    pub pid: u32,
    output: tokio::task::JoinHandle<String>,
    display: tokio::sync::watch::Receiver<Option<u32>>,
}

const TAIL: usize = 8 * 1024;

/// Keeps reading, so scrcpy never waits for us, and remembers the end only.
async fn tail(a: impl tokio::io::AsyncRead + Unpin, b: impl tokio::io::AsyncRead + Unpin, display: tokio::sync::watch::Sender<Option<u32>>) -> String {
    async fn one(mut from: impl tokio::io::AsyncRead + Unpin, display: &tokio::sync::watch::Sender<Option<u32>>) -> Vec<u8> {
        use tokio::io::AsyncReadExt;
        let (mut kept, mut chunk) = (Vec::new(), [0u8; 2048]);
        while let Ok(n) = from.read(&mut chunk).await {
            if n == 0 {
                break;
            }
            kept.extend_from_slice(&chunk[..n]);
            if display.borrow().is_none() {
                if let Some(id) = crate::pcmode::display_id(&String::from_utf8_lossy(&kept)) {
                    display.send_replace(Some(id));
                }
            }
            if kept.len() > 2 * TAIL {
                kept.drain(..kept.len() - TAIL);
            }
        }
        kept
    }
    let (mut a, b) = tokio::join!(one(a, &display), one(b, &display));
    a.extend(b);
    String::from_utf8_lossy(&a).into_owned()
}

pub fn start(bundle: &Bundle, adb: &Path, spec: &Spec) -> Result<Run, StartError> {
    spawn(command(bundle, adb, &arguments(spec)?))
}

fn spawn(mut command: tokio::process::Command) -> Result<Run, StartError> {
    let mut child = command.spawn().map_err(|_| StartError::Spawn)?;
    if crate::proc::attach(&child).is_err() && matches!(child.try_wait(), Ok(None)) {
        let _ = child.start_kill();
        return Err(StartError::Spawn);
    }
    let (Some(pid), Some(out), Some(err)) = (child.id(), child.stdout.take(), child.stderr.take()) else {
        return Err(StartError::Spawn);
    };
    let (found, display) = tokio::sync::watch::channel(None);
    Ok(Run { child, pid, output: tokio::spawn(tail(out, err, found)), display })
}

impl Run {
    /// The phone's new display, once scrcpy names it. `None`: it ended before.
    pub fn display(&self) -> impl std::future::Future<Output = Option<u32>> + Send + 'static {
        let mut d = self.display.clone();
        async move { d.wait_for(Option::is_some).await.ok().and_then(|id| *id) }
    }

    /// Waits for the end; `shown` is called once its window is there.
    pub async fn finish(mut self, shown: impl FnOnce()) -> End {
        let mut shown = Some(shown);
        let mut look = tokio::time::interval(Duration::from_millis(200));
        let status = loop {
            tokio::select! {
                s = self.child.wait() => break s,
                _ = look.tick(), if shown.is_some() => {
                    if has_window(self.pid) {
                        if let Some(f) = shown.take() {
                            f();
                        }
                    }
                }
            }
        };
        // Something scrcpy started may hold the pipe open.
        let words = tokio::time::timeout(Duration::from_secs(1), self.output).await.ok().and_then(Result::ok).unwrap_or_default();
        end_of(status.ok().and_then(|s| s.code()), &words)
    }
}

fn has_window(pid: u32) -> bool {
    #[cfg(windows)]
    return !crate::winmgmt::windows_of(&[pid]).is_empty();
    #[cfg(not(windows))]
    {
        let _ = pid;
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Camera {
    pub id: String,
    pub facing: Facing,
}

/// The phone's cameras, asked through scrcpy (`--list-cameras`).
pub async fn cameras(bundle: &Bundle, adb: &Path, serial: &str) -> Result<Vec<Camera>, AdbError> {
    if !is_bridge_serial(serial) && !is_valid_usb_serial(serial) {
        return Err(AdbError::InvalidSerial);
    }
    let run = spawn(command(bundle, adb, &[format!("--serial={serial}").into(), "--list-cameras".into()])).map_err(|_| AdbError::NotFound)?;
    let Run { mut child, output, .. } = run;
    let all = async { (child.wait().await, output.await.unwrap_or_default()) };
    let (status, text) = tokio::time::timeout(Duration::from_secs(20), all).await.map_err(|_| AdbError::Timeout)?;
    let found = parse_cameras(&text);
    if found.is_empty() && !status.is_ok_and(|s| s.success()) {
        return Err(match end_of(Some(1), &text) {
            End::PhoneGone => AdbError::NoPhone,
            _ => AdbError::Failed("no camera list".into()),
        });
    }
    Ok(found)
}

/// `    --camera-id=0    (back, 4080x3060, fps=[15, 30])`
pub fn parse_cameras(text: &str) -> Vec<Camera> {
    text.lines()
        .filter_map(|l| {
            let (id, rest) = l.trim().strip_prefix("--camera-id=")?.split_once(char::is_whitespace)?;
            let facing = match rest.trim().strip_prefix('(')?.split([',', ')']).next()? {
                "front" => Facing::Front,
                "back" => Facing::Back,
                "external" => Facing::External,
                _ => return None,
            };
            is_camera_id(id).then(|| Camera { id: id.into(), facing })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> Spec {
        Spec {
            serial: "TESTSERIAL00001".into(),
            source: Source::Screen,
            max_size: None,
            bit_rate: None,
            max_fps: None,
            rotation: None,
            screen_off: false,
            stay_awake: false,
            show_touches: false,
            record: None,
            title: "Phone".into(),
        }
    }

    fn args(s: &Spec) -> Vec<String> {
        arguments(s).expect("valid").into_iter().map(|a| a.into_string().expect("text")).collect()
    }

    #[test]
    fn always_names_the_phone_and_only_what_was_asked() {
        assert_eq!(args(&spec()), ["--serial=TESTSERIAL00001", "--max-fps=60", "--window-title=Phone"]);
        assert!(args(&Spec { max_fps: Some(120), ..spec() }).contains(&"--max-fps=120".into()), "the user's choice wins");
        let camera = Source::Camera { id: None, facing: None };
        assert!(!args(&Spec { source: camera, ..spec() }).iter().any(|a| a.starts_with("--max-fps")));
        let all = Spec { max_size: Some(1920), bit_rate: Some(8_000_000), max_fps: Some(60), rotation: Some(90), screen_off: true, stay_awake: true, show_touches: true, ..spec() };
        assert_eq!(
            args(&all)[1..],
            ["--max-size=1920", "--max-fps=60", "--video-bit-rate=8000000", "--capture-orientation=@90", "--turn-screen-off", "--stay-awake", "--show-touches", "--window-title=Phone"]
        );
    }

    #[test]
    fn refuses_other_devices_and_values_out_of_range() {
        for serial in ["", "192.0.2.5:5555", "127.0.0.1:5555", "127.0.0.1:5037", "127.0.0.1:0", "127.0.0.1:99999", "a b", "-d", "adb-X._adb-tls-connect._tcp", "x;y"] {
            let r = arguments(&Spec { serial: serial.into(), ..spec() });
            assert!(r.is_err(), "{serial}");
        }
        for bad in [
            Spec { max_size: Some(1), ..spec() },
            Spec { bit_rate: Some(1), ..spec() },
            Spec { max_fps: Some(0), ..spec() },
            Spec { rotation: Some(45), ..spec() },
            Spec { record: Some("x.mp4".into()), ..spec() },
            Spec { source: Source::Camera { id: Some("0 --tcpip".into()), facing: None }, ..spec() },
        ] {
            assert!(arguments(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_camera_records_with_sound_but_never_plays_it() {
        let cam = |id: Option<&str>, facing| Source::Camera { id: id.map(Into::into), facing };
        let a = args(&Spec { source: cam(Some("2"), Some(Facing::Back)), ..spec() });
        assert!(a.contains(&"--camera-id=2".into()) && a.contains(&"--no-audio".into()) && !a.iter().any(|x| x.contains("facing")));
        let path = std::env::temp_dir().join("x y.mp4");
        let a = args(&Spec { source: cam(None, Some(Facing::Front)), record: Some(path.clone()), ..spec() });
        assert!(a.contains(&"--camera-facing=front".into()) && a.contains(&"--no-audio-playback".into()) && a.contains(&format!("--record={}", path.display())));
    }

    #[test]
    fn a_display_of_its_own() {
        let frame = crate::pcmode::Frame { x: -1912, y: 32, width: 1904, height: 992 };
        let desktop = |dpi| Source::Desktop(crate::pcmode::Plan { width: 1904, height: 992, dpi, frame });
        let a = args(&Spec { serial: "127.0.0.1:51234".into(), source: desktop(120), ..spec() });
        for want in ["--new-display=1904x992/120", "--no-vd-system-decorations", "--window-x=-1912", "--window-width=1904", "--display-ime-policy=local"] {
            assert!(a.contains(&want.to_owned()), "{want}");
        }
        assert!(!a.iter().any(|x| x.starts_with("--max-size")));
        let a = args(&Spec { source: Source::App("com.chat".into()), ..spec() });
        assert!(a.contains(&"--new-display".into()) && a.contains(&"--start-app=com.chat".into()));
        assert!(arguments(&Spec { source: desktop(1), ..spec() }).is_err());
        assert!(arguments(&Spec { source: Source::App("com.chat --record=x".into()), ..spec() }).is_err());
    }

    #[test]
    fn the_bridge_gets_a_buffer_and_keeps_what_the_user_chose() {
        let a = args(&Spec { serial: "127.0.0.1:51234".into(), max_size: Some(2400), ..spec() });
        assert!(a.contains(&"--max-size=2400".into()) && a.contains(&"--video-bit-rate=6000000".into()) && a.contains(&"--video-buffer=50".into()));
    }

    #[test]
    fn the_title_cannot_break_out() {
        let a = args(&Spec { title: "A\n--tcpip\u{7}".into(), ..spec() });
        assert_eq!(a.last().map(String::as_str), Some("--window-title=A--tcpip"));
    }

    #[test]
    fn the_environment_names_our_adb_only() {
        let b = Bundle { exe: "scrcpy.exe".into(), server: "srv".into(), genuine: true };
        let c = command(&b, Path::new("our-adb"), &[]);
        let env: Vec<(String, Option<String>)> =
            c.as_std().get_envs().map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned()))).collect();
        let of = |n: &str| env.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
        assert_eq!(of("ADB"), Some(Some("our-adb".into())));
        for gone in ["SDL_MAC_BACKGROUND_APP", "ANDROID_SERIAL", "ADB_SERVER_SOCKET", "ANDROID_ADB_SERVER_ADDRESS"] {
            assert_eq!(of(gone), Some(None), "{gone}");
        }
    }

    #[test]
    fn reads_the_camera_list_and_why_it_ended() {
        let text = "[server] INFO: List of cameras:\n    --camera-id=0    (back, 4080x3060, fps=[15, 30])\n    --camera-id=1    (front, 3264x2448, fps=[30])\n    --camera-id=9    (odd)\n";
        assert_eq!(parse_cameras(text), [Camera { id: "0".into(), facing: Facing::Back }, Camera { id: "1".into(), facing: Facing::Front }]);
        for (code, words, want) in [
            (Some(0), "", End::Closed),
            (Some(2), "WARN: Device disconnected", End::PhoneGone),
            (Some(1), "ERROR: Could not find ADB device", End::PhoneGone),
            (Some(1), "ERROR: Device is unauthorized:", End::NotAllowed),
            (Some(1), "ERROR: Camera error: CAMERA_IN_USE", End::CameraBusy),
            (Some(1), "ERROR: Camera mirroring is not supported before Android 12", End::NotSupported),
            (None, "", End::Failed),
        ] {
            assert_eq!(end_of(code, words), want, "{words}");
        }
    }

    #[test]
    fn a_changed_bundle_is_not_genuine() {
        let d = crate::testdir::TestDir::new("scrcpy");
        assert_eq!(bundle_in(d.path()), None);
        for (name, _) in HASHES {
            std::fs::write(d.path().join(name), "x").expect("write");
        }
        assert!(bundle_in(d.path()).is_some_and(|b| !b.genuine));
    }

    /// The fetched bundle, when it is there: its files are the pinned ones and it knows every flag used here.
    #[cfg(windows)]
    #[tokio::test]
    async fn the_fetched_bundle_is_the_pinned_one() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\..\windows\scrcpy");
        let Some(b) = bundle_in(&dir) else { return };
        assert!(b.genuine);
        let help = crate::proc::command(&b.exe).arg("--help").output().await.expect("runs");
        let help = String::from_utf8_lossy(&help.stdout).into_owned();
        let camera = Source::Camera { id: Some("0".into()), facing: None };
        let many = Spec { max_size: Some(800), bit_rate: Some(8_000_000), max_fps: Some(60), rotation: Some(0), screen_off: true, stay_awake: true, show_touches: true, serial: "127.0.0.1:51234".into(), ..spec() };
        let record = Some(std::env::temp_dir().join("x.mp4"));
        for flag in args(&many).into_iter().chain(args(&Spec { source: camera, record, ..spec() })) {
            let name = flag.split('=').next().unwrap_or_default().to_owned();
            assert!(help.contains(&name), "{name}");
        }
    }
}
