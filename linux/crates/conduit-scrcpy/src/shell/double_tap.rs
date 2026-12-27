//! vivo's double-tap on the home screen (port of the double-tap part of PhoneShellCommand.swift, word
//! for word). It puts the phone to sleep, which locks it and freezes a mirror; while the full view runs
//! Conduit holds the setting off and switches only the panel.

use super::{ShellCommand, ShellError, Token};
use crate::names::is_valid_serial_no;

/// 1: a double-tap on the home screen puts the phone to sleep. The launcher obeys a shell write at once.
/// Other brands do not have it (`null`).
macro_rules! setting {
    () => {
        "vivo_dblclick_to_off_screen"
    };
}

/// Holds the process id of the watcher that owns the setting; gone after a restart.
macro_rules! owner {
    () => {
        "debug.conduit.tap"
    };
}

/// `at_home`: the launcher is in front, with nothing over it (the shade takes the focus).
/// `still_home`: also a moment later, so the tap opened nothing; the phone is awake, and the setting is
/// really off. With the setting on the launcher is putting the phone to sleep: leave the panel be. vivo
/// prints `Window{... com.bbk.launcher2.Launcher type=1 }`.
macro_rules! home_checks {
    () => {
        concat!(
            "at_home() { [ \"$(dumpsys window displays | grep -cE '(mCurrentFocus=Window|mFocusedApp=ActivityRecord)[{][^}]* ",
            "com[.]android[.]launcher3/com[.]bbk[.]launcher2[.]Launcher[ }]')\" -ge 2 ]; }; ",
            "still_home() { sleep 0.3 & W=$!; [ \"$(settings get system ",
            setting!(),
            ")\" = 0 ] && ",
            "dumpsys power | grep 'mWakefulness=Awake' >/dev/null && wait $W && at_home; }; "
        )
    };
}

/// `getevent -lt` lines in; out: `DOWN` when a finger lands that may begin a double-tap, `TAP2` when its
/// second tap lifts, `WAKE`. Timed by the kernel's stamps, because lines can arrive late. An axis is only
/// sent when it changed. x0, y0: where the finger came down; px, py: the same for the first tap. A contact
/// that moves, lasts, or reports beside another finger is not a tap. Limits: 0.3 s per tap, 0.35 s between
/// two, positions at a tenth of a pixel. Only a touch after a 0.35 s rest can be the first: `DOWN` costs a
/// `dumpsys`, too much for every key typed.
macro_rules! tap_filter {
    () => {
        r#"function h(s,i,v){v=0;for(i=1;i<=length(s);i++)v=v*16+index("0123456789abcdef",substr(s,i,1))-1;return v}
function far(a,b,m){return a-b>m||b-a>m}
function say(w){print w;fflush()}
{gsub(/[\[\]]/,"")}
$3=="KEY_WAKEUP"&&$4=="DOWN"{say("WAKE");next}
$3=="ABS_MT_SLOT"{slot=h($4);if(slot){ok=0;last=0};next}
slot{next}
$3=="ABS_MT_TRACKING_ID"&&$4!="ffffffff"{t=$1;ok=1;fresh=1;first=0;second=0;next}
$3=="ABS_MT_TRACKING_ID"{tap=ok&&$1-t<=0.3;last=0;if(tap&&second)say("TAP2");if(tap&&first){last=$1;px=x0;py=y0};ok=0;end=$1;next}
$3=="ABS_MT_POSITION_X"{x=h($4)}
$3=="ABS_MT_POSITION_Y"{y=h($4)}
$3=="SYN_REPORT"&&ok{if(!fresh){if(far(x,x0,400)||far(y,y0,400))ok=0;next}
x0=x;y0=y;fresh=0;if(last&&t-last<=0.35&&!far(x0,px,1500)&&!far(y0,py,1500))second=1;else if(t-end>0.35){first=1;say("DOWN")}}"#
    };
}

/// The phone's serial number, then the setting.
pub fn read_double_tap() -> ShellCommand {
    ShellCommand::raw(concat!("getprop ro.serialno; settings get system ", setting!()))
}

/// Switches the setting off, prints `HELD`, then prints `TAP2` for a double-tap on the home screen and
/// `WAKE` for one on the dark glass, until its input closes. Then it switches the setting back on, unless a
/// newer watcher owns it. That also happens when the link or this computer is gone: adbd closes the input
/// and sends SIGHUP, which is ignored so the last step still runs. `HELD` is written by a child, because
/// writing to a lost link kills the writer; and only SIGKILL ends a `getevent` that is still being started
/// (mksh loses a SIGTERM then).
///
/// The touches never leave the phone: `getevent` is read there and only those two words are sent. Whether
/// home is in front is asked there too, when the first tap lands and again after the second: two quick taps
/// can close an app or open one.
pub fn hold_double_tap(serial_no: &str) -> Result<ShellCommand, ShellError> {
    only_on(
        serial_no,
        concat!(
            home_checks!(),
            "trap '' HUP; exec 3<&0; K=",
            setting!(),
            "; O=",
            owner!(),
            "; ",
            "setprop $O $$; settings put system $K 0; ",
            "[ \"$(settings get system $K)\" = 0 ] || { echo 'Error: the setting did not change'; exit 0; }; (echo HELD); ",
            "D=$(getevent -pl 2>/dev/null | awk '/^add device/{d=$4} /name:/&&/\"vivo_ts\"/{print d}'); ",
            "if [ -n \"$D\" ]; then ",
            "{ getevent -lt $D & G=$!; (read x <&3; kill -9 $G) >/dev/null 2>&1 & R=$!; wait $G; kill -9 $R; } 2>/dev/null",
            " | awk '",
            tap_filter!(),
            "' | ",
            "while read w; do case $w in DOWN) H=; at_home </dev/null && H=1;; ",
            "TAP2) [ \"$H\" ] && still_home </dev/null && echo TAP2; H=;; WAKE) echo WAKE;; esac; done",
            "; else read x <&3; fi; ",
            "if [ \"$(getprop $O)\" = $$ ]; then settings put system $K 1; setprop $O ''; fi; exit 0"
        ),
    )
}

/// Switches the setting back on; for a watcher that could not do it itself.
pub fn give_back_double_tap(serial_no: &str) -> Result<ShellCommand, ShellError> {
    only_on(
        serial_no,
        concat!(
            "settings put system ",
            setting!(),
            " 1; [ \"$(settings get system ",
            setting!(),
            ")\" = 1 ] || echo 'Error: the setting did not change'; exit 0"
        ),
    )
}

/// Prints `HOME` if a double-click in the mirror just now was one on the home screen.
pub fn home_in_front() -> ShellCommand {
    ShellCommand::raw(concat!(home_checks!(), "at_home && still_home && echo HOME; exit 0"))
}

fn only_on(serial_no: &str, script: &'static str) -> Result<ShellCommand, ShellError> {
    if !is_valid_serial_no(serial_no) {
        return Err(ShellError::InvalidArgument("serial number"));
    }
    Ok(ShellCommand {
        tokens: vec![
            Token::Raw("[ \"$(getprop ro.serialno)\" ="),
            Token::Word(serial_no.to_owned()),
            Token::Raw("] || { echo 'Error: another phone'; exit 0; };"),
            Token::Raw(script),
        ],
    })
}

/// The scripts, run in a local shell against a fake phone whose state lives in files.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::double_tap::{is_home, Reading};
    use std::io::Read;
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    const DEVICES: &str = r#"add device 1: /dev/input/event5
  name:     "vivo_fp"
    ABS (0003): ABS_MT_TRACKING_ID    : value 0
add device 2: /dev/input/event4
  name:     "vivo_ts"
    ABS (0003): ABS_MT_TRACKING_ID    : value 0
add device 3: /dev/input/event3
  name:     "vivo_ts_fp"
    ABS (0003): ABS_MT_TRACKING_ID    : value 0
"#;
    const LAUNCHER: &str = "com.android.launcher3/com.bbk.launcher2.Launcher";
    const APP: &str = "com.example/com.example.MainActivity";
    const REFUSED: &str = "Error: the setting did not change";

    /// `dumpsys window displays` as the V2437 prints it. The shade takes the focus, not the app's place.
    fn windows_with(app: &str, shade: bool) -> String {
        let window = if shade {
            "com.android.systemui:adbf67e u0 NotificationShade type=2040 ".to_owned()
        } else {
            format!("9a3c1f0 u0 {app} type=1 ")
        };
        format!(
            "echo '  mCurrentFocus=Window{{{window}}}'; echo '  mFocusedApp=ActivityRecord{{77f1c2e u0 {app} t6 d0}}'"
        )
    }

    fn windows(app: &str) -> String {
        windows_with(app, false)
    }

    /// `dumpsys` on a phone with these windows.
    fn dumpsys(windows: &str, awake: bool) -> String {
        let state = if awake { "Awake" } else { "Asleep" };
        format!(r#"case "$*" in power) echo "  mWakefulness={state}";; "window displays") {windows};; esac"#)
    }

    struct Fake<'a> {
        setting: &'a str,
        serial_no: &'a str,
        devices: &'a str,
        /// The shell lines that stand in for `getevent -lt /dev/input/event4`.
        getevent: String,
        /// The file `slept` exists once the script has waited.
        dumpsys: String,
        /// What a `settings put` does.
        put: &'a str,
    }

    impl Default for Fake<'_> {
        fn default() -> Self {
            Fake {
                setting: "1",
                serial_no: "ABC123",
                devices: DEVICES,
                getevent: ":".into(),
                dumpsys: dumpsys(&windows(LAUNCHER), true),
                put: "echo \"$4\" > setting",
            }
        }
    }

    struct Phone {
        dir: PathBuf,
        fake: String,
        child: Option<Child>,
    }

    impl Fake<'_> {
        fn phone(self) -> Phone {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("conduit-tap-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("setting"), format!("{}\n", self.setting)).unwrap();
            std::fs::write(dir.join("devices"), self.devices).unwrap();
            let Fake { serial_no, getevent, dumpsys, put, .. } = self;
            let fake = format!(
                r#"settings() {{ [ "$3" = vivo_dblclick_to_off_screen ] || return; if [ "$1" = put ]; then {put}; else cat setting; fi; }}
getprop() {{ if [ "$1" = ro.serialno ]; then echo {serial_no}; else cat "$1" 2>/dev/null; fi; }}
setprop() {{ echo "$2" > "$1"; }}
sleep() {{ : > slept; }}
dumpsys() {{ {dumpsys}
}}
getevent() {{ case "$*" in -pl) cat devices;; "-lt /dev/input/event4") {getevent}
;; esac; }}
"#
            );
            Phone { dir, fake, child: None }
        }
    }

    impl Phone {
        fn setting(&self) -> String {
            std::fs::read_to_string(self.dir.join("setting")).unwrap().trim_end().to_owned()
        }
        fn start(&mut self, c: ShellCommand) {
            let child = Command::new("/bin/sh")
                .args(["-c", &format!("{}{}", self.fake, c.render())])
                .current_dir(&self.dir)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            self.child = Some(child);
        }
        fn child(&mut self) -> &mut Child {
            self.child.as_mut().unwrap()
        }
        fn disconnect(&mut self) {
            drop(self.child().stdin.take());
        }
        fn hang_up(&mut self) {
            let pid = i32::try_from(self.child().id()).unwrap();
            // SAFETY: a plain signal to this test's own child.
            unsafe { libc::kill(pid, libc::SIGHUP) };
        }
        /// Everything it prints until it ends by itself; its input stays open meanwhile.
        fn read_all(&mut self) -> Vec<String> {
            let mut text = String::new();
            if let Some(mut out) = self.child().stdout.take() {
                out.read_to_string(&mut text).unwrap();
            }
            // `wait` closes the input: it ended already, or was disconnected.
            self.child().wait().unwrap();
            text.lines().map(str::to_owned).collect()
        }
        fn read_line(&mut self) -> String {
            let out = self.child().stdout.as_mut().unwrap();
            let (mut line, mut byte) = (Vec::new(), [0u8]);
            while out.read(&mut byte).unwrap() == 1 && byte[0] != b'\n' {
                line.push(byte[0]);
            }
            String::from_utf8(line).unwrap()
        }
        fn run(&mut self, c: ShellCommand) -> Vec<String> {
            self.start(c);
            self.read_all()
        }
        /// Starts the watcher on a silent touch screen and waits until it holds the setting.
        fn hold(&mut self) {
            self.start(hold_double_tap("ABC123").unwrap());
            assert_eq!(self.read_line(), "HELD");
            assert_eq!(self.setting(), "0");
        }
    }

    impl Drop for Phone {
        fn drop(&mut self) {
            if let Some(mut c) = self.child.take() {
                drop(c.stdin.take());
                let _ = c.kill();
                let _ = c.wait();
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn line(t: f64, k: &str, v: &str) -> String {
        format!("[ {t:.6}] EV_ABS       {k}  {v}")
    }

    #[derive(Clone, Copy)]
    struct Contact {
        at: f64,
        lasts: f64,
        x: u32,
        y: u32,
        to_x: Option<u32>,
        to_y: Option<u32>,
    }

    /// One finger contact as `getevent -lt` prints it (hex positions).
    const AT: Contact = Contact { at: 0.0, lasts: 0.06, x: 5000, y: 9000, to_x: None, to_y: None };

    impl Contact {
        fn lines(self) -> Vec<String> {
            let Contact { at: t, lasts: d, x, y, .. } = self;
            let syn = |t| line(t, "SYN_REPORT", "00000000");
            let mut out = vec![
                line(t, "ABS_MT_TRACKING_ID", "000057a1"),
                line(t, "ABS_MT_POSITION_X", &format!("{x:08x}")),
                line(t, "ABS_MT_POSITION_Y", &format!("{y:08x}")),
                syn(t),
            ];
            for (axis, to) in [("ABS_MT_POSITION_Y", self.to_y), ("ABS_MT_POSITION_X", self.to_x)] {
                if let Some(v) = to {
                    out.extend([line(t + d / 2.0, axis, &format!("{v:08x}")), syn(t + d / 2.0)]);
                }
            }
            out.extend([line(t + d, "ABS_MT_TRACKING_ID", "ffffffff"), syn(t + d)]);
            out
        }
    }

    fn tap(at: f64) -> Vec<String> {
        Contact { at, ..AT }.lines()
    }

    fn taps(at: &[f64]) -> Vec<String> {
        at.iter().flat_map(|t| tap(*t)).collect()
    }

    fn touches(lines: &[String]) -> String {
        format!("cat <<'X'\n{}\nX\n", lines.join("\n"))
    }

    /// What the watcher reports for these touches, without its first line (`HELD`).
    fn gestures_on(lines: &[String], dumpsys: String) -> Vec<String> {
        let mut phone = Fake { getevent: touches(lines), dumpsys, ..Fake::default() }.phone();
        let mut out = phone.run(hold_double_tap("ABC123").unwrap());
        assert_eq!(out.remove(0), "HELD");
        out
    }

    fn gestures(lines: &[String]) -> Vec<String> {
        gestures_on(lines, Fake::default().dumpsys)
    }

    // ---- Which touches count

    #[test]
    fn two_quick_taps_in_one_place_are_a_double_tap() {
        assert_eq!(gestures(&taps(&[100.0, 100.2])), ["TAP2"]);
        // As recorded on the V2437: 42 to 116 ms taps, pairs 0.17 to 0.23 s apart.
        let real = [
            Contact { at: 234_384.747_406, lasts: 0.116, ..AT }.lines(),
            Contact { at: 234_384.979_834, lasts: 0.058, ..AT }.lines(),
        ];
        assert_eq!(gestures(&real.concat()), ["TAP2"]);
        // A third tap does not make a second pair; two pairs are two.
        assert_eq!(gestures(&taps(&[100.0, 100.2, 100.4])), ["TAP2"]);
        assert_eq!(gestures(&taps(&[100.0, 100.2, 102.0, 102.2])), ["TAP2", "TAP2"]);
    }

    #[test]
    fn other_touches_are_not() {
        let c = |at| Contact { at, ..AT };
        let none = |what: &str, list: &[Contact]| {
            let lines: Vec<String> = list.iter().flat_map(|c| c.lines()).collect();
            assert!(gestures(&lines).is_empty(), "{what}");
        };
        none("one", &[c(100.0)]);
        none("too slow", &[c(100.0), c(100.6)]);
        none("two places", &[c(100.0), Contact { x: 9500, ..c(100.2) }]);
        none("a long press", &[Contact { lasts: 0.5, ..c(100.0) }, c(100.6)]);
        let swipe = |at| Contact { x: 9000, to_x: Some(2000), ..c(at) };
        none("page swipes", &[swipe(100.0), swipe(100.2)]);
        none("tap, then swipe", &[c(100.0), Contact { to_x: Some(9000), ..c(100.2) }]);
        none("one above the other", &[c(100.0), Contact { y: 13_000, ..c(100.2) }]);
        let up = |at| Contact { y: 18_000, to_y: Some(9000), ..c(at) };
        none("two flicks up", &[up(100.0), up(100.2)]);
    }

    // Axis values are only sent when they change, so a second tap may carry no position at all.
    #[test]
    fn an_unchanged_position_still_counts() {
        let mut lines = tap(100.0);
        lines.extend(tap(100.2).into_iter().filter(|l| !l.contains("POSITION")));
        assert_eq!(gestures(&lines), ["TAP2"]);
    }

    #[test]
    fn a_second_finger_is_not_a_double_tap() {
        let slot = |t, n| vec![line(t, "ABS_MT_SLOT", n)];
        let two = [tap(100.0), slot(100.2, "00000001"), tap(100.2)].concat();
        assert!(gestures(&two).is_empty());
        // One finger again afterwards works as before.
        let after = [two, slot(100.4, "00000000"), taps(&[101.0, 101.2])].concat();
        assert_eq!(gestures(&after), ["TAP2"]);
    }

    #[test]
    fn the_dark_glass_reports_a_wake_and_nothing_else_leaks_out() {
        let keys = [
            "[ 100.0] EV_KEY       KEY_WAKEUP           DOWN",
            "[ 100.1] EV_KEY       KEY_WAKEUP           UP",
            "[ 100.2] EV_KEY       KEY_NAV_CHART        DOWN",
        ];
        assert_eq!(gestures(&keys.map(str::to_owned)), ["WAKE"]);
    }

    // Each word must leave the phone at once, not when the watcher ends.
    #[test]
    fn gestures_are_reported_as_they_happen() {
        let start = Instant::now();
        let mut lines = taps(&[100.0, 100.2]);
        lines.push("[ 101.0] EV_KEY       KEY_WAKEUP           DOWN".into());
        let mut phone = Fake { getevent: touches(&lines) + "exec /bin/sleep 30", ..Fake::default() }.phone();
        phone.hold();
        assert_eq!((phone.read_line(), phone.read_line()), ("TAP2".into(), "WAKE".into()));
        phone.disconnect();
        phone.read_all();
        assert!(start.elapsed() < Duration::from_secs(15) && phone.setting() == "1");
    }

    // Two quick taps that leave an app (its back arrow, "press Back again") are the app's, although the
    // home screen is in front a moment later. So are two that open one.
    #[test]
    fn only_a_double_tap_that_begins_and_ends_at_home_counts() {
        let two = taps(&[100.0, 100.2]);
        let (app, home) = (windows(APP), windows(LAUNCHER));
        let on = |w: String| dumpsys(&w, true);
        assert!(gestures_on(&two, on(app.clone())).is_empty());
        let opened = format!("if [ -e slept ]; then {app}; else {home}; fi");
        assert!(gestures_on(&two, on(opened)).is_empty(), "opened an app");
        let left = format!("if [ -e asked ]; then {home}; else : > asked; {app}; fi");
        assert!(gestures_on(&two, on(left.clone())).is_empty(), "left an app");
        assert!(gestures_on(&two, dumpsys(&home, false)).is_empty(), "went to sleep");
        // The next pair is judged on its own.
        assert_eq!(gestures_on(&taps(&[100.0, 100.2, 102.0, 102.2]), on(left)), ["TAP2"]);
    }

    // The first tap may close the app before the second lands, so home counts from the first one on.
    #[test]
    fn an_app_that_closes_between_the_taps_is_not_home() {
        let getevent = [touches(&tap(100.0)), "/bin/sleep 0.3; : > closed\n".into(), touches(&tap(100.2))].concat();
        let w = format!("if [ -e closed ]; then {}; else {}; fi", windows(LAUNCHER), windows(APP));
        let mut phone = Fake { getevent, dumpsys: dumpsys(&w, true), ..Fake::default() }.phone();
        assert_eq!(phone.run(hold_double_tap("ABC123").unwrap()), ["HELD"]);
    }

    // Asking costs the phone about 40 ms, so typing and playing must not ask at every touch.
    #[test]
    fn quick_touches_in_a_row_ask_only_once() {
        let typing: Vec<String> = (0..12u32)
            .flat_map(|n| {
                let x = if n % 2 == 0 { 2000 } else { 8000 };
                Contact { at: 100.0 + 0.15 * f64::from(n), x, ..AT }.lines()
            })
            .collect();
        let asks = format!("echo x >> asked\n{}", Fake::default().dumpsys);
        let mut phone = Fake { getevent: touches(&typing), dumpsys: asks, ..Fake::default() }.phone();
        assert_eq!(phone.run(hold_double_tap("ABC123").unwrap()), ["HELD"]);
        assert_eq!(std::fs::read_to_string(phone.dir.join("asked")).unwrap(), "x\n");
    }

    // ---- The setting comes back by itself

    fn quiet() -> Fake<'static> {
        Fake { getevent: "exec /bin/sleep 30".into(), ..Fake::default() }
    }

    #[test]
    fn the_setting_comes_back_when_the_computer_goes_away() {
        // The mirror ended, or Conduit quit or crashed: the watcher's input closes.
        let mut ended = quiet().phone();
        ended.hold();
        ended.disconnect();
        assert!(ended.read_all().is_empty());
        assert_eq!(ended.setting(), "1");
        // The link was lost: adbd also hangs up on it.
        let mut lost = quiet().phone();
        lost.hold();
        lost.hang_up();
        lost.disconnect();
        assert!(lost.read_all().is_empty());
        assert_eq!(lost.setting(), "1");
    }

    // mksh loses a SIGTERM that arrives while getevent is still being started.
    #[test]
    fn a_reader_that_misses_a_term_signal_still_ends() {
        let start = Instant::now();
        let mut phone = Fake { getevent: "trap '' TERM; exec /bin/sleep 30".into(), ..Fake::default() }.phone();
        phone.hold();
        phone.disconnect();
        phone.read_all();
        assert!(phone.setting() == "1" && start.elapsed() < Duration::from_secs(15));
    }

    // Nobody is left to hear `HELD`: the write kills whoever does it, which must not be the script.
    #[test]
    fn a_link_lost_while_starting_still_gives_the_setting_back() {
        let put = "echo \"$4\" > setting; : > written; while [ ! -e go ]; do /bin/sleep 0.01; done";
        let mut phone = Fake { put, ..quiet() }.phone();
        phone.start(hold_double_tap("ABC123").unwrap());
        while !phone.dir.join("written").exists() {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(phone.setting(), "0");
        phone.hang_up();
        phone.disconnect();
        drop(phone.child().stdout.take());
        std::fs::write(phone.dir.join("go"), "").unwrap();
        phone.child().wait().unwrap();
        assert_eq!(phone.setting(), "1");
    }

    // Some phones accept a write and do not store it. Saying so keeps the record here.
    #[test]
    fn a_write_that_does_not_stick_is_reported() {
        let broken = |setting| Fake { put: ":", setting, ..Fake::default() }.phone();
        assert_eq!(broken("1").run(hold_double_tap("ABC123").unwrap()), [REFUSED]);
        assert_eq!(broken("0").run(give_back_double_tap("ABC123").unwrap()), [REFUSED]);
    }

    #[test]
    fn a_newer_watcher_keeps_the_setting() {
        let mut old = quiet().phone();
        old.hold();
        std::fs::write(old.dir.join(owner!()), "another watcher\n").unwrap();
        old.disconnect();
        old.read_all();
        assert_eq!(old.setting(), "0", "the older one must not switch it on under the newer one");
    }

    #[test]
    fn a_touch_screen_that_stops_reporting_gives_the_setting_back() {
        let mut phone = Fake::default().phone();
        assert_eq!(phone.run(hold_double_tap("ABC123").unwrap()), ["HELD"]);
        assert_eq!(phone.setting(), "1");
    }

    // Without a known touch screen the mirror's own double-click still works.
    #[test]
    fn an_unknown_touch_screen_still_holds_the_setting() {
        let devices = "add device 1: /dev/input/event5\n  name:     \"other\"\n";
        let mut phone = Fake { devices, ..Fake::default() }.phone();
        phone.hold();
        phone.disconnect();
        phone.read_all();
        assert_eq!(phone.setting(), "1");
    }

    #[test]
    fn another_phone_is_never_touched() {
        let other = |setting| Fake { serial_no: "OTHER1", setting, ..Fake::default() }.phone();
        let mut on = other("1");
        assert_eq!(on.run(hold_double_tap("ABC123").unwrap()), ["Error: another phone"]);
        assert_eq!(on.setting(), "1");
        let mut off = other("0");
        assert_eq!(off.run(give_back_double_tap("ABC123").unwrap()), ["Error: another phone"]);
        assert_eq!(off.setting(), "0");
        for bad in ["", "a; reboot", "$(reboot)", "a b", "'"] {
            assert!(hold_double_tap(bad).is_err() && give_back_double_tap(bad).is_err());
        }
    }

    #[test]
    fn this_computer_can_put_it_back_too() {
        let mut phone = Fake { setting: "0", ..Fake::default() }.phone();
        assert!(phone.run(give_back_double_tap("ABC123").unwrap()).is_empty());
        assert_eq!(phone.setting(), "1");
        let answer = Fake::default().phone().run(read_double_tap());
        assert_eq!(answer, ["ABC123", "1"]);
        assert_eq!(Reading::parse(&answer.join("\n")), Some(Reading { serial_no: "ABC123".into(), locks: true }));
    }

    // ---- The home screen check

    #[test]
    fn a_click_counts_only_on_the_awake_home_screen_with_the_setting_held() {
        let home_with = |windows: String, awake, setting| {
            let mut phone = Fake { setting, dumpsys: dumpsys(&windows, awake), ..Fake::default() }.phone();
            is_home(&phone.run(home_in_front()).join("\n"))
        };
        let home = |windows: String| home_with(windows, true, "0");
        let (launcher, app) = (windows(LAUNCHER), windows("com.whatsapp/com.whatsapp.HomeActivity"));
        assert!(home(launcher.clone()));
        assert!(!home(app.clone()));
        assert!(!home(windows_with(LAUNCHER, true)), "the shade is open over it");
        assert!(!home(windows("com.android.launcher3/com.bbk.launcher2.settings.LauncherSettings")));
        assert!(!home(windows(&format!("{LAUNCHER}Settings"))));
        assert!(!home(format!("if [ -e slept ]; then {app}; else {launcher}; fi")), "it opened an app");
        assert!(!home(format!("if [ -e slept ]; then {launcher}; else {app}; fi")), "it left an app");
        assert!(!home_with(launcher.clone(), false, "0"), "a sleeping phone");
        // Still 1: the launcher is putting the phone to sleep right now. Never touch the panel then.
        assert!(!home_with(launcher, true, "1"));
        assert!(!is_home(""));
    }
}
