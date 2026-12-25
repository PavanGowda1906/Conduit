//! Phone quick actions (port of PhoneQuickActions.swift and PhoneScreenPower.swift): Back / Home /
//! Recents and volume keys, a screenshot as PNG bytes, the phone's own screen off and on, and the
//! Quick Settings toggles.
//!
//! Every command is a vetted [`crate::shell`] builder sent with `-s <serial>`. Commands run one at
//! a time, in call order (one async lock), like the macOS serial queue. Screenshot bytes are
//! returned to the caller (for the clipboard) and never logged or written to disk. Results come
//! back as [`QuickMessage`] for a toast; the UI decides how to show them.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use conduit_adb::{Adb, Serial};
use tokio::sync::Mutex;

use crate::error::PhoneError;
use crate::guard::FreeformSettingsGuard;
use crate::keyboard_layout::{self, PhoneLayout};
use crate::phone::{self, RefusalCheck};
use crate::shell::{self, NavigationKey};
use crate::system::{RingerMode, SystemState, SystemToggle};
use crate::tasks::{parse_surface_flinger_displays, MediaVolume};

/// Largest screenshot accepted (the clipboard's own cap).
pub const MAX_SCREENSHOT_BYTES: usize = 16 * 1024 * 1024;
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// A toast: a Material Symbols icon name, a title and an optional detail line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickMessage {
    pub icon: &'static str,
    pub title: String,
    pub detail: String,
}

impl QuickMessage {
    fn new(icon: &'static str, title: impl Into<String>) -> QuickMessage {
        QuickMessage {
            icon,
            title: title.into(),
            detail: String::new(),
        }
    }

    fn with_detail(mut self, detail: impl Into<String>) -> QuickMessage {
        self.detail = detail.into();
        self
    }
}

/// How the computer currently reaches the phone, for the Wi-Fi / airplane safety rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct LinkContext {
    /// The tunnel or a scrcpy session runs over Wi-Fi.
    pub wireless_session: bool,
    /// The computer is on the phone's own Mobile Hotspot.
    pub phone_hotspot: bool,
}

/// Shared quick-action runner. Clone the `Arc` into every UI handler.
pub struct PhoneQuickActions {
    adb: Adb,
    guard: Arc<FreeformSettingsGuard>,
    queue: Mutex<()>,
    /// The phone's own screen was turned off by Conduit and not yet back on (shared with PC Mode).
    screen_off: AtomicBool,
    /// Turned off while mirroring: it comes back on when the mirror stops.
    screen_off_with_mirror: AtomicBool,
    /// Powered off by command, whatever a mirror did to its panel.
    powered_off: AtomicBool,
    screenshot_in_flight: AtomicBool,
}

impl PhoneQuickActions {
    pub fn new(adb: Adb, guard: Arc<FreeformSettingsGuard>) -> PhoneQuickActions {
        PhoneQuickActions {
            adb,
            guard,
            queue: Mutex::new(()),
            screen_off: AtomicBool::new(false),
            screen_off_with_mirror: AtomicBool::new(false),
            powered_off: AtomicBool::new(false),
            screenshot_in_flight: AtomicBool::new(false),
        }
    }

    pub fn is_screen_off(&self) -> bool {
        self.screen_off.load(Ordering::SeqCst)
    }

    /// Off by a display power command, not by the mirror's own panel switch.
    pub fn is_powered_off(&self) -> bool {
        self.powered_off.load(Ordering::SeqCst)
    }

    /// The running mirror switched the panel itself: PC Mode and the shortcut share this one flag.
    pub fn note_screen_off(&self, off: bool) {
        self.screen_off.store(off, Ordering::SeqCst);
    }

    /// The phone's screen was powered back on by someone else (the PC Mode restore replays the
    /// journal's display flag): forget the off state, so the next toggle turns it off again.
    pub fn forget_screen_off(&self) {
        self.screen_off.store(false, Ordering::SeqCst);
        self.screen_off_with_mirror.store(false, Ordering::SeqCst);
        self.powered_off.store(false, Ordering::SeqCst);
    }

    /// Back, Home or Recents on `display` (0 is the phone's own screen), or a volume key.
    pub async fn send_key(
        &self,
        serial: &Serial,
        key: NavigationKey,
        display: u32,
    ) -> Result<(), PhoneError> {
        let _q = self.queue.lock().await;
        phone::exec(&self.adb, serial, &shell::key(key, display)?)
            .await
            .map(|_| ())
    }

    /// Media volume key on the phone (works on every audio route).
    pub async fn volume(&self, serial: &Serial, up: bool) -> Result<(), PhoneError> {
        let _q = self.queue.lock().await;
        phone::exec(&self.adb, serial, &shell::volume_key(up))
            .await
            .map(|_| ())
    }

    pub async fn media_volume(&self, serial: &Serial) -> Result<Option<MediaVolume>, PhoneError> {
        let _q = self.queue.lock().await;
        let out = phone::exec(&self.adb, serial, &shell::media_volume_get()).await?;
        Ok(MediaVolume::parse(&out))
    }

    /// The layout the phone uses for the attached keyboard `device`.
    pub async fn keyboard_layout(&self, serial: &Serial, device: &str) -> Result<Option<PhoneLayout>, PhoneError> {
        let _q = self.queue.lock().await;
        let out =
            phone::run(&self.adb, serial, &shell::input_state(), phone::DEFAULT_TIMEOUT, RefusalCheck::Off).await?;
        Ok(keyboard_layout::parse(&out, device))
    }

    /// A PNG of `display` (`None`: the phone's own screen). `Ok(None)` when a capture is already
    /// running. The bytes go to the caller only.
    pub async fn screenshot(
        &self,
        serial: &Serial,
        display: Option<u32>,
    ) -> Result<Option<Vec<u8>>, PhoneError> {
        if self.screenshot_in_flight.swap(true, Ordering::SeqCst) {
            return Ok(None);
        }
        let result = self.capture(serial, display).await;
        self.screenshot_in_flight.store(false, Ordering::SeqCst);
        result.map(Some)
    }

    async fn capture(&self, serial: &Serial, display: Option<u32>) -> Result<Vec<u8>, PhoneError> {
        let args = match display {
            None | Some(0) => shell::screencap_main_display_exec_out(),
            Some(d) => {
                let out = phone::run(
                    &self.adb,
                    serial,
                    &shell::surface_flinger_displays(),
                    phone::DEFAULT_TIMEOUT,
                    RefusalCheck::Off,
                )
                .await?;
                let id = parse_surface_flinger_displays(&out)
                    .get(&d)
                    .copied()
                    .ok_or_else(|| PhoneError::Failed("the display is gone".into()))?;
                shell::screencap_exec_out(id)
            }
        };
        let out = phone::exec_raw(&self.adb, serial, &args, Duration::from_secs(10)).await?;
        let mut png = out.stdout;
        if png.len() > MAX_SCREENSHOT_BYTES {
            png.fill(0);
            return Err(PhoneError::TooLarge);
        }
        if !png.starts_with(&PNG_SIGNATURE) {
            png.fill(0);
            return Err(PhoneError::Failed("the phone did not return a PNG".into()));
        }
        Ok(png)
    }

    /// Powers the phone's own screen off or back on. `mirroring`: the Mirror window is open, so
    /// the screen comes back on when it closes.
    pub async fn toggle_screen_off(
        &self,
        serial: &Serial,
        mirroring: bool,
    ) -> Result<QuickMessage, PhoneError> {
        let turn_off = !self.is_screen_off();
        self.screen_off.store(turn_off, Ordering::SeqCst);
        self.screen_off_with_mirror
            .store(turn_off && mirroring, Ordering::SeqCst);
        match self.apply_screen_power(serial, !turn_off).await {
            Ok(()) if turn_off => Ok(QuickMessage::new("mobile_off", "Phone screen off")
                .with_detail(
                    "Mirroring keeps streaming. Press the shortcut again to turn it back on.",
                )),
            Ok(()) => Ok(QuickMessage::new("smartphone", "Phone screen on")),
            Err(e) => {
                // A refused change leaves the screen as it was.
                self.screen_off.store(!turn_off, Ordering::SeqCst);
                Err(e)
            }
        }
    }

    /// The Mirror session ended: a screen turned off during it comes back on.
    pub async fn mirror_session_changed(
        &self,
        serial: &Serial,
        running: bool,
    ) -> Result<(), PhoneError> {
        if running || !self.is_screen_off() || !self.screen_off_with_mirror.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.screen_off.store(false, Ordering::SeqCst);
        self.screen_off_with_mirror.store(false, Ordering::SeqCst);
        let r = self.apply_screen_power(serial, true).await;
        if r.is_err() {
            self.screen_off.store(true, Ordering::SeqCst);
        }
        r
    }

    /// Journaled, so a crash still gets the display back on.
    async fn apply_screen_power(&self, serial: &Serial, screen_on: bool) -> Result<(), PhoneError> {
        let _q = self.queue.lock().await;
        if screen_on {
            self.guard.power_on_display(serial).await?;
        } else {
            self.powered_off.store(true, Ordering::SeqCst);
            self.guard.power_off_display(serial).await?;
        }
        self.powered_off.store(!screen_on, Ordering::SeqCst);
        Ok(())
    }

    /// Reads the Quick Settings state in one round trip.
    pub async fn system_state(&self, serial: &Serial) -> Result<SystemState, PhoneError> {
        let _q = self.queue.lock().await;
        self.read_state(serial).await
    }

    async fn read_state(&self, serial: &Serial) -> Result<SystemState, PhoneError> {
        let out = phone::run(
            &self.adb,
            serial,
            &shell::system_state_read(),
            phone::DEFAULT_TIMEOUT,
            RefusalCheck::Off,
        )
        .await?;
        Ok(SystemState::parse(&out))
    }

    /// Flips a toggle after reading its state. A Wi-Fi change that would cut the link Conduit (or
    /// this computer, on the phone's hotspot) depends on is refused with an explanation.
    pub async fn toggle_system(
        &self,
        serial: &Serial,
        toggle: SystemToggle,
        link: LinkContext,
    ) -> Result<QuickMessage, PhoneError> {
        let _q = self.queue.lock().await;
        let state = self.read_state(serial).await?;
        let current = state.get(toggle).ok_or_else(|| {
            PhoneError::Failed(format!("The phone did not report {}", toggle.title()))
        })?;
        let on = !current;
        if decision(toggle, on, link) == ToggleDecision::Refuse {
            return Ok(if on {
                QuickMessage::new("wifi", "Wi-Fi stays off")
                    .with_detail("This computer is on the phone's Mobile Hotspot; turning Wi-Fi on can stop the hotspot.")
            } else {
                QuickMessage::new("wifi", "Wi-Fi stays on").with_detail(
                    "Conduit reaches the phone over Wi-Fi; turning it off would disconnect it.",
                )
            });
        }
        if decision(toggle, on, link) == ToggleDecision::Confirm {
            return Err(PhoneError::Failed(format!(
                "Turning {} {} can disconnect the phone; confirm it on the phone instead.",
                toggle.title(),
                if on { "on" } else { "off" }
            )));
        }
        phone::exec(&self.adb, serial, &shell::system_set(toggle, on)).await?;
        Ok(QuickMessage::new(
            toggle_icon(toggle, on),
            format!("{} {}", toggle.title(), if on { "on" } else { "off" }),
        ))
    }

    /// Ring, Vibrate, Mute, Ring.
    pub async fn cycle_ringer(&self, serial: &Serial) -> Result<QuickMessage, PhoneError> {
        let _q = self.queue.lock().await;
        let state = self.read_state(serial).await?;
        let current = state
            .ringer
            .ok_or_else(|| PhoneError::Failed("The phone did not report its ringer".into()))?;
        let next = current.next();
        phone::exec(&self.adb, serial, &shell::set_ringer(next)).await?;
        let icon = match next {
            RingerMode::Normal => "ring_volume",
            RingerMode::Vibrate => "vibration",
            RingerMode::Silent => "volume_off",
        };
        Ok(QuickMessage::new(icon, format!("Ringer: {}", next.title())))
    }
}

/// The phone's screen brightness as `settings system screen_brightness` stores it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Brightness {
    pub level: u32,
    /// 255 on stock Android; a higher stored value raises it (some OEMs use a wider range).
    pub max: u32,
    /// Adaptive brightness is on (`screen_brightness_mode` 1).
    pub auto: bool,
}

/// Lowest brightness Conduit sets (0 can blank some panels).
pub const MIN_BRIGHTNESS: u32 = 1;

/// Parses the two `settings get` answers (`level`, then `mode`).
pub fn parse_brightness(level: &str, mode: &str) -> Option<Brightness> {
    let level: u32 = level.trim().parse().ok()?;
    let auto = mode.trim() == "1";
    Some(Brightness {
        level,
        max: level.max(255),
        auto,
    })
}

/// `adb shell` words for a fixed command with numeric arguments. Every word must be plain (no
/// shell metacharacters), so the remote `sh` sees exactly these words; anything else is refused.
pub fn plain_shell_args(words: &[&str]) -> Result<Vec<String>, PhoneError> {
    let plain = |w: &str| {
        !w.is_empty()
            && w
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
    };
    if words.is_empty() || !words.iter().all(|w| plain(w)) {
        return Err(PhoneError::Failed("refused an unsafe phone command".into()));
    }
    let mut out = Vec::with_capacity(words.len() + 1);
    out.push("shell".to_string());
    out.extend(words.iter().map(|w| (*w).to_string()));
    Ok(out)
}

impl PhoneQuickActions {
    async fn plain(&self, serial: &Serial, words: &[&str]) -> Result<String, PhoneError> {
        let args = plain_shell_args(words)?;
        let out = phone::exec_raw(&self.adb, serial, &args, phone::DEFAULT_TIMEOUT).await?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let err = String::from_utf8_lossy(&out.stderr);
        if let Some(line) = shell::refusal(&text).or_else(|| shell::refusal(&err)) {
            return Err(PhoneError::Refused(line.chars().take(160).collect()));
        }
        Ok(text)
    }

    /// The phone screen's brightness (`None` when the phone does not report it).
    pub async fn brightness(&self, serial: &Serial) -> Result<Option<Brightness>, PhoneError> {
        let _q = self.queue.lock().await;
        let level = self
            .plain(serial, &["settings", "get", "system", "screen_brightness"])
            .await?;
        let mode = self
            .plain(serial, &["settings", "get", "system", "screen_brightness_mode"])
            .await?;
        Ok(parse_brightness(&level, &mode))
    }

    /// Manual brightness at `level` (clamped to `MIN_BRIGHTNESS..=max`): adaptive brightness is
    /// turned off first, as the phone's own slider does.
    pub async fn set_brightness(
        &self,
        serial: &Serial,
        level: u32,
        max: u32,
    ) -> Result<(), PhoneError> {
        let _q = self.queue.lock().await;
        let value = level.clamp(MIN_BRIGHTNESS, max.max(MIN_BRIGHTNESS)).to_string();
        self.plain(serial, &["settings", "put", "system", "screen_brightness_mode", "0"])
            .await?;
        self.plain(serial, &["settings", "put", "system", "screen_brightness", &value])
            .await
            .map(|_| ())
    }

    /// Sets the media volume to `level` (clamped to the phone's range) and reads it back.
    pub async fn set_media_volume(
        &self,
        serial: &Serial,
        level: i32,
    ) -> Result<Option<MediaVolume>, PhoneError> {
        let _q = self.queue.lock().await;
        let value = level.clamp(0, 100).to_string();
        self.plain(
            serial,
            &["cmd", "media_session", "volume", "--stream", "3", "--set", &value],
        )
        .await?;
        let out = phone::exec(&self.adb, serial, &shell::media_volume_get()).await?;
        Ok(MediaVolume::parse(&out))
    }
}

/// What a toggle request may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToggleDecision {
    Apply,
    /// Wi-Fi: refused with an explanation (the macOS behaviour).
    Refuse,
    /// Airplane mode on over a wireless link: the UI must confirm first; quick actions do not.
    Confirm,
}

pub fn decision(toggle: SystemToggle, turning_on: bool, link: LinkContext) -> ToggleDecision {
    if !toggle.needs_link_confirmation(turning_on, link.phone_hotspot, link.wireless_session) {
        return ToggleDecision::Apply;
    }
    if toggle == SystemToggle::Wifi {
        ToggleDecision::Refuse
    } else {
        ToggleDecision::Confirm
    }
}

pub fn toggle_icon(toggle: SystemToggle, on: bool) -> &'static str {
    match (toggle, on) {
        (SystemToggle::Wifi, true) => "wifi",
        (SystemToggle::Wifi, false) => "wifi_off",
        (SystemToggle::MobileData, true) => "signal_cellular_alt",
        (SystemToggle::MobileData, false) => "mobiledata_off",
        (SystemToggle::Bluetooth, true) => "bluetooth",
        (SystemToggle::Bluetooth, false) => "bluetooth_disabled",
        (SystemToggle::Airplane, true) => "airplanemode_active",
        (SystemToggle::Airplane, false) => "airplanemode_inactive",
        (SystemToggle::DoNotDisturb, _) => "do_not_disturb_on",
        (SystemToggle::Location, true) => "location_on",
        (SystemToggle::Location, false) => "location_off",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_decisions() {
        let wifi_link = LinkContext {
            wireless_session: true,
            phone_hotspot: false,
        };
        let hotspot = LinkContext {
            wireless_session: false,
            phone_hotspot: true,
        };
        assert_eq!(
            decision(SystemToggle::Wifi, false, wifi_link),
            ToggleDecision::Refuse
        );
        assert_eq!(
            decision(SystemToggle::Wifi, true, hotspot),
            ToggleDecision::Refuse
        );
        assert_eq!(
            decision(SystemToggle::Wifi, false, LinkContext::default()),
            ToggleDecision::Apply
        );
        assert_eq!(
            decision(SystemToggle::Airplane, true, wifi_link),
            ToggleDecision::Confirm
        );
        assert_eq!(
            decision(SystemToggle::Bluetooth, false, hotspot),
            ToggleDecision::Apply
        );
        assert_eq!(toggle_icon(SystemToggle::Location, false), "location_off");
    }

    #[test]
    fn brightness_and_plain_args() {
        assert_eq!(
            parse_brightness("128\n", "1\n"),
            Some(Brightness {
                level: 128,
                max: 255,
                auto: true
            })
        );
        assert_eq!(parse_brightness("2047", "0").map(|b| b.max), Some(2047));
        assert_eq!(parse_brightness("null", "0"), None);
        let args = plain_shell_args(&["settings", "put", "system", "screen_brightness", "40"]);
        assert_eq!(args.ok().map(|a| a.len()), Some(6));
        assert!(plain_shell_args(&["settings", "get", "x;reboot"]).is_err());
        assert!(plain_shell_args(&["a b"]).is_err());
        assert!(plain_shell_args(&[]).is_err());
    }
}
