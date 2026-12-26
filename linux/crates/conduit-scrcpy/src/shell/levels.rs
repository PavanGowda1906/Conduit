//! Media volume and the phone's own brightness (the macOS `PhoneLevels.swift`).

use super::{ShellCommand, ShellError, Token};

/// The highest brightness value any phone stores.
pub const MAX_BRIGHTNESS: u32 = 65_535;

/// The media volume of the output in use. Unlike `media_session volume --set` this also works on OriginOS,
/// which ignores volume changes by apps in the background.
pub fn set_media_volume(level: u32) -> Result<ShellCommand, ShellError> {
    let level = volume_arg(level)?;
    Ok(ShellCommand::words(["cmd", "audio", "set-volume", "3", &level]))
}

/// For Android versions whose `cmd audio` has no `set-volume`.
pub fn set_media_volume_legacy(level: u32) -> Result<ShellCommand, ShellError> {
    let level = volume_arg(level)?;
    Ok(ShellCommand::words(["cmd", "media_session", "volume", "--stream", "3", "--set", &level]))
}

fn volume_arg(level: u32) -> Result<String, ShellError> {
    if level > 1_000 {
        return Err(ShellError::InvalidArgument("volume"));
    }
    Ok(level.to_string())
}

/// The level, whether it is adaptive (1), then the top of the phone's range where it tells it.
pub fn brightness_get() -> ShellCommand {
    ShellCommand::raw(concat!(
        "settings get system screen_brightness; settings get system screen_brightness_mode; ",
        "M=$(cmd overlay lookup android android:integer/config_screenBrightnessSettingMaximum 2>/dev/null); ",
        "case $M in ''|*[!0-9]*) ;; *) echo $M;; esac"
    ))
}

/// Brightness set by hand: adaptive brightness goes off first, or it would take the level back. The answer
/// says when it was on ([`adaptive_was_on`]).
/// OriginOS 7 ignores `settings put` (see [`super::insert_global`]).
pub fn set_brightness(level: u32) -> Result<ShellCommand, ShellError> {
    if !(1..=MAX_BRIGHTNESS).contains(&level) {
        return Err(ShellError::InvalidArgument("brightness"));
    }
    let mut c = ShellCommand::raw("set --");
    c.push(level.to_string());
    c.tokens.push(Token::Sep);
    c.tokens.push(Token::Raw(concat!(
        "[ \"$(settings get system screen_brightness_mode)\" = 1 ] && echo adaptive; ",
        "settings put system screen_brightness_mode 0; settings put system screen_brightness $1; ",
        "if [ \"$(settings get system screen_brightness)\" != $1 ]; then ",
        "content insert --uri content://settings/system --bind name:s:screen_brightness_mode --bind value:s:0; ",
        "content insert --uri content://settings/system --bind name:s:screen_brightness --bind value:s:$1; ",
        "[ \"$(settings get system screen_brightness)\" = $1 ] || echo 'Error: the phone kept its own brightness'; fi"
    )));
    Ok(c)
}

pub fn adaptive_was_on(output: &str) -> bool {
    output.lines().any(|l| l.trim() == "adaptive")
}

/// Adaptive brightness on again.
pub fn adaptive_brightness_on() -> ShellCommand {
    ShellCommand::raw(concat!(
        "settings put system screen_brightness_mode 1; ",
        "[ \"$(settings get system screen_brightness_mode)\" = 1 ] || ",
        "content insert --uri content://settings/system --bind name:s:screen_brightness_mode --bind value:s:1; ",
        "[ \"$(settings get system screen_brightness_mode)\" = 1 ] || echo 'Error: adaptive brightness stayed off'"
    ))
}

/// 1 while adaptive brightness is on.
pub fn adaptive_brightness_get() -> ShellCommand {
    ShellCommand::raw("settings get system screen_brightness_mode")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::refusal;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// What `settings put` and the settings provider do on the phone.
    #[derive(Clone, Copy, PartialEq)]
    enum Phone {
        Stores,
        /// `settings put` says nothing and stores nothing, as on OriginOS 7.
        OnlyProvider,
        Refuses,
    }

    /// Runs the line in a real shell with stand-ins for the phone's commands: output, level, mode.
    fn run(command: &ShellCommand, mode: u8, phone: Phone, top: &str) -> (String, String, String) {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("conduit-level-script-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("screen_brightness"), "77\n").unwrap();
        std::fs::write(dir.join("screen_brightness_mode"), format!("{mode}\n")).unwrap();
        const FAKE: &str = r#"
settings() { if [ "$1" = get ]; then cat "$3"; elif [ "$PUT" = 1 ]; then echo "$4" > "$3"; fi; }
content() { n=${5#name:s:}; if [ "$INSERT" = 1 ]; then echo "${7#value:s:}" > "$n"; fi; }
cmd() { if [ -n "$TOP" ]; then echo "$TOP"; else echo "Error: no such resource" >&2; return 1; fi; }
"#;
        let on = |yes: bool| if yes { "1" } else { "0" };
        let out = std::process::Command::new("/bin/sh")
            .args(["-c", &format!("{FAKE}\n{}", command.render())])
            .env("PUT", on(phone == Phone::Stores))
            .env("INSERT", on(phone != Phone::Refuses))
            .env("TOP", top)
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(out.status.success());
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap().trim().to_owned();
        let (level, mode) = (read("screen_brightness"), read("screen_brightness_mode"));
        std::fs::remove_dir_all(&dir).unwrap();
        (String::from_utf8([out.stdout, out.stderr].concat()).unwrap(), level, mode)
    }

    #[test]
    fn brightness_reaches_the_phone_or_says_so() {
        let set = set_brightness(40).unwrap();
        for phone in [Phone::Stores, Phone::OnlyProvider] {
            let (out, level, mode) = run(&set, 1, phone, "");
            assert_eq!((level.as_str(), mode.as_str()), ("40", "0"));
            assert!(adaptive_was_on(&out) && refusal(&out).is_none());
            assert_eq!(run(&set, 0, phone, ""), (String::new(), "40".into(), "0".into()));
        }
        let (out, level, _) = run(&set, 0, Phone::Refuses, "");
        assert_eq!(level, "77");
        assert!(refusal(&out).is_some(), "never shown as done");
        assert!(set_brightness(0).is_err());
        assert!(set_brightness(MAX_BRIGHTNESS + 1).is_err());
    }

    #[test]
    fn adaptive_brightness_comes_back() {
        assert_eq!(run(&adaptive_brightness_on(), 0, Phone::Stores, "").2, "1");
        assert_eq!(run(&adaptive_brightness_on(), 0, Phone::OnlyProvider, "").2, "1");
        assert!(refusal(&run(&adaptive_brightness_on(), 0, Phone::Stores, "").0).is_none());
        assert!(refusal(&run(&adaptive_brightness_on(), 0, Phone::Refuses, "").0).is_some());
        assert_eq!(run(&adaptive_brightness_get(), 1, Phone::Stores, "").0.trim(), "1");
    }

    #[test]
    fn the_phone_tells_its_range_or_not() {
        assert_eq!(run(&brightness_get(), 1, Phone::Stores, "2047").0, "77\n1\n2047\n");
        assert_eq!(run(&brightness_get(), 0, Phone::Stores, "").0, "77\n0\n");
    }

    #[test]
    fn volume_commands() {
        assert_eq!(set_media_volume(7).map(|c| c.render()), Ok("cmd audio set-volume 3 7".into()));
        assert_eq!(
            set_media_volume_legacy(7).map(|c| c.render()),
            Ok("cmd media_session volume --stream 3 --set 7".into())
        );
        assert!(set_media_volume(1_001).is_err());
    }
}
