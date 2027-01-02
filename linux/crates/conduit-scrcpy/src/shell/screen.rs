//! The phone's screen: powered off and on, woken, lit again (port of the display part of
//! PhoneShellCommand.swift, word for word).
//!
//! Display power commands: a running sleep or wake deadlocks with them inside vivo's display code
//! and the watchdog restarts Android's system process (V2437, 2026-12-23). Each one waits until the
//! last sleep and wake are 5 s old, and refuses if that never happens. Only PC Mode and the shortcut
//! without the full view use them; a mirror's panel is lit by [`light_screen`]. All of these, and
//! every wake, go through the one lane in [`crate::screen_power`].

use std::time::Duration;

use super::ShellCommand;

/// Longest a display power command may take, its wait included.
pub const DISPLAY_POWER_TIMEOUT: Duration = Duration::from_secs(12);
/// Longest [`light_screen`] may take, its wait for the panel included.
pub const LIGHT_SCREEN_TIMEOUT: Duration = Duration::from_secs(8);

macro_rules! settled {
    ($verb:literal) => {
        concat!(
            "n=0; while dumpsys power | grep -E 'mLast(Wake|Sleep)Time=[0-9]+ [(][1-4]?[0-9]{1,3} ms ago' >/dev/null; do ",
            "n=$((n+1)); [ $n -ge 25 ] && { echo 'Error: the phone screen is still changing'; exit 0; }; ",
            "sleep 0.2; done; cmd display ",
            $verb,
            " 0"
        )
    };
}

pub fn display_power_off() -> ShellCommand {
    ShellCommand::raw(settled!("power-off"))
}

/// Android 16 replaced `power-on` with `power-reset`.
pub fn display_power_reset() -> ShellCommand {
    ShellCommand::raw(settled!("power-reset"))
}

pub fn display_power_on_legacy() -> ShellCommand {
    ShellCommand::raw(settled!("power-on"))
}

macro_rules! light {
    ($asleep:literal) => {
        concat!(
            "if ! dumpsys power | grep 'mWakefulness=Awake' >/dev/null; then ",
            $asleep,
            "; exit 0; fi; ",
            // A phone that folds has two panels, and one of them is always off: only all of them off is dark.
            "P=$(dumpsys SurfaceFlinger --display-id | grep -c '(HWC display '); [ $P -ge 1 ] || P=1; ",
            "n=0; while [ $(dumpsys SurfaceFlinger | grep -cE 'powerMode=(Off|0)') -ge $P ]; do ",
            "n=$((n+1)); [ $n -ge 10 ] && { echo 'Error: the phone panel is still off'; exit 0; }; sleep 0.2; done; ",
            "L=$(settings get system screen_brightness); ",
            "case $L in ''|*[!0-9]*) echo 'Error: unknown brightness'; exit 0;; esac; ",
            "if [ $L -ge 128 ]; then N=$((L-1)); else N=$((L+1)); fi; ",
            "settings put system screen_brightness $N; sleep 0.4; ",
            "[ \"$(settings get system screen_brightness)\" = $N ] && settings put system screen_brightness $L; exit 0"
        )
    };
}

/// Makes sure the phone's glass is lit after a mirror, without any display power command.
///
/// Asleep: the wake key and nothing else (or nothing at all). Awake: once the panel has power, a
/// brightness step of 1, held for 0.4 s, then the user's level again. scrcpy's "on" leaves the V2437
/// powered but black, and only a held change lights it. The level is put back only if nobody changed
/// it meanwhile.
pub fn light_screen(wake_if_asleep: bool) -> ShellCommand {
    ShellCommand::raw(if wake_if_asleep { light!("input keyevent 224") } else { light!(":") })
}

/// KEYCODE_WAKEUP: wakes a sleeping phone (to its lock screen); nothing happens on one that is awake.
pub fn wake_up() -> ShellCommand {
    ShellCommand::words(["input", "keyevent", "224"])
}

/// Runs the scripts in a local shell against a fake phone and records what they did.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::refusal;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Phone {
        awake: bool,
        /// Polls of SurfaceFlinger that still answer `powerMode=Off`.
        off_polls: u32,
        /// 2: it folds, and the other panel is always off. 0: Android 9, which can't list them.
        panels: u32,
        /// How it writes a dark panel; Android 9 and 10: 0.
        off: &'static str,
        brightness: &'static str,
        /// `dumpsys power` answers, one per call; the last one repeats.
        since_wake: &'static [&'static str],
    }

    const PHONE: Phone = Phone { awake: true, off_polls: 0, panels: 1, off: "Off", brightness: "94", since_wake: &["437522"] };

    const FAKE: &str = r#"
sleep() { echo "sleep $1" >> calls; }
input() { echo "input $*" >> calls; }
cmd() { echo "cmd $*" >> calls; }
settings() {
  if [ "$1" = put ]; then echo "$4" > level; echo "put $3 $4" >> calls; else cat level; fi
}
dumpsys() {
  case $1 in
  power) echo "  mWakefulness=$AWAKE"
    w=$(head -1 wake); [ $(wc -l < wake) -gt 1 ] && { tail -n +2 wake > w2; mv w2 wake; }
    echo "  mLastWakeTime=1000 ($w ms ago)"; echo "  mLastSleepTime=900 (999999 ms ago)";;
  SurfaceFlinger) if [ "$2" = --display-id ]; then
      # Android 9 doesn't know the word and answers with everything.
      if [ $PANELS -ge 1 ]; then for i in $(seq $PANELS); do echo "Display 46$i (HWC display $i): port=$i"; done; else echo "powerMode=On"; fi; return; fi
    [ $PANELS = 2 ] && echo "powerMode=Off"
    o=$(cat off)
    if [ $o -gt 0 ]; then echo $((o-1)) > off; echo "powerMode=$OFF"; else echo "powerMode=On"; fi;;
  esac
}
"#;

    /// The phone's calls in order, then the script's own output.
    fn run(command: ShellCommand, phone: &Phone) -> (Vec<String>, String) {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("conduit-screen-script-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("calls"), "").unwrap();
        std::fs::write(dir.join("level"), phone.brightness).unwrap();
        std::fs::write(dir.join("off"), phone.off_polls.to_string()).unwrap();
        std::fs::write(dir.join("wake"), phone.since_wake.join("\n") + "\n").unwrap();
        let out = std::process::Command::new("/bin/sh")
            .args(["-c", &format!("{FAKE}\n{}", command.render())])
            .env("AWAKE", if phone.awake { "Awake" } else { "Asleep" })
            .env("PANELS", phone.panels.to_string())
            .env("OFF", phone.off)
            .current_dir(&dir)
            .output()
            .unwrap();
        let calls = std::fs::read_to_string(dir.join("calls")).unwrap().lines().map(str::to_owned).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        let text = [out.stdout, out.stderr].concat();
        (calls, String::from_utf8(text).unwrap())
    }

    // V2437: only a brightness step held for a moment lights the glass again.
    #[test]
    fn an_awake_phone_gets_a_held_brightness_step_and_its_level_back() {
        let (calls, output) = run(light_screen(true), &PHONE);
        assert_eq!(calls, ["put screen_brightness 95", "sleep 0.4", "put screen_brightness 94"]);
        assert_eq!(output, "");
        let (bright, _) = run(light_screen(true), &Phone { brightness: "255", ..PHONE });
        assert_eq!(bright[0], "put screen_brightness 254");
    }

    // The freeze of 2026-12-23: quitting the mirror on a sleeping phone. Wake it, nothing else.
    #[test]
    fn a_sleeping_phone_is_only_woken() {
        let asleep = Phone { awake: false, off_polls: 99, ..PHONE };
        assert_eq!(run(light_screen(true), &asleep).0, ["input keyevent 224"]);
        assert!(run(light_screen(false), &asleep).0.is_empty());
    }

    #[test]
    fn lighting_the_screen_never_uses_a_display_power_command() {
        assert!([true, false].iter().all(|w| !light_screen(*w).render().contains("cmd display")));
    }

    // scrcpy's "on" and the script travel separately, so the step waits for the panel's power.
    #[test]
    fn the_step_waits_for_the_panel_to_have_power() {
        let (calls, _) = run(light_screen(true), &Phone { off_polls: 2, ..PHONE });
        assert_eq!(
            calls,
            ["sleep 0.2", "sleep 0.2", "put screen_brightness 95", "sleep 0.4", "put screen_brightness 94"]
        );
    }

    #[test]
    fn android_9_and_10_write_a_dark_panel_as_a_number() {
        let (calls, output) = run(light_screen(true), &Phone { off_polls: 99, panels: 0, off: "0", ..PHONE });
        assert!(refusal(&output).is_some() && !calls.iter().any(|c| c.starts_with("put")));
        assert_eq!(run(light_screen(true), &Phone { off_polls: 1, off: "0", ..PHONE }).0.len(), 4);
    }

    #[test]
    fn a_phone_that_folds_has_a_panel_that_is_always_off() {
        let lit = ["put screen_brightness 95", "sleep 0.4", "put screen_brightness 94"];
        assert_eq!(run(light_screen(true), &Phone { panels: 2, ..PHONE }).0, lit);
        for panels in [0, 2] {
            let (calls, _) = run(light_screen(true), &Phone { off_polls: 1, panels, ..PHONE });
            assert_eq!(calls, [&["sleep 0.2"], &lit[..]].concat());
        }
    }

    #[test]
    fn a_panel_that_stays_off_or_an_odd_level_is_a_failure() {
        let (calls, output) = run(light_screen(true), &Phone { off_polls: 99, ..PHONE });
        assert!(refusal(&output).is_some());
        assert!(!calls.iter().any(|c| c.starts_with("put")));
        for level in ["null", "", "-1", "1;2"] {
            let (calls, output) = run(light_screen(true), &Phone { brightness: level, ..PHONE });
            assert!(refusal(&output).is_some() && calls.is_empty(), "{level:?}");
        }
    }

    // Display power commands deadlock with a running sleep or wake, so they wait it out.
    #[test]
    fn display_power_commands_wait_out_a_sleep_or_wake() {
        assert_eq!(run(display_power_reset(), &PHONE).0, ["cmd display power-reset 0"]);
        let waking = Phone { since_wake: &["187", "1891", "4999", "5000"], ..PHONE };
        let (calls, _) = run(display_power_reset(), &waking);
        assert_eq!(calls, ["sleep 0.2", "sleep 0.2", "sleep 0.2", "cmd display power-reset 0"]);
        assert_eq!(run(display_power_off(), &PHONE).0, ["cmd display power-off 0"]);
        assert_eq!(run(display_power_on_legacy(), &PHONE).0, ["cmd display power-on 0"]);
        // Never settles: refuse rather than risk the hang, and not like a phone without the command.
        let (calls, output) = run(display_power_reset(), &Phone { since_wake: &["10"], ..PHONE });
        assert!(!calls.iter().any(|c| c.starts_with("cmd")));
        assert!(!refusal(&output).unwrap().starts_with("Unknown command"));
    }

    #[test]
    fn the_wait_is_shorter_than_the_time_limit() {
        // 25 polls of 0.2 s; each `dumpsys power` takes some more.
        assert!(DISPLAY_POWER_TIMEOUT > 2 * Duration::from_millis(25 * 200));
        assert_eq!(wake_up().render(), "input keyevent 224");
    }
}
