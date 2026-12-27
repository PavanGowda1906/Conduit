//! Pure PC Mode state (port of Helpers/PcModeCore.swift and Helpers/DesktopDisplayPlanner.swift):
//! lifecycle phases, the reversible phone-settings journal model, the saved user options and the
//! virtual display planner. No I/O; [`crate::guard`] reads and writes the journal file and talks
//! to the phone.
//!
//! Linux differences: the planner works in logical pixels with a top-left origin (GDK monitor
//! geometry) instead of AppKit points, so there is no y flip; the chosen screen is a GDK monitor
//! connector name (`DP-1`) instead of an `NSScreenNumber`. Wayland compositors ignore the window
//! position scrcpy asks for; the size still applies.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

use crate::config::{MOUSE_BIND_BACK, MOUSE_BIND_FORWARD_ALL};
use crate::names;
use crate::output::VirtualDisplayInfo;
use crate::shell::GlobalSetting;

/// PC Mode lifecycle. [`PcModePhase::handling`] ignores events that do not apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PcModePhase {
    #[default]
    Idle,
    /// Making sure the phone allows freeform windows, before scrcpy starts.
    Preparing,
    /// scrcpy is starting; waiting for its virtual display id.
    Launching,
    Running(VirtualDisplayInfo),
    Stopping,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PcModeEvent {
    Start,
    Prepared,
    DisplayReady(VirtualDisplayInfo),
    /// The running display took another size (engines that can resize it).
    Resized(VirtualDisplayInfo),
    Stop,
    /// The launch failed before the display came up.
    Failed,
    /// scrcpy is gone and the phone settings were handed back.
    Ended,
}

impl PcModePhase {
    pub fn handling(self, event: PcModeEvent) -> PcModePhase {
        use PcModeEvent as E;
        use PcModePhase as P;
        match (self, event) {
            (P::Idle, E::Start) => P::Preparing,
            (P::Preparing, E::Prepared) => P::Launching,
            // Running: the connection came back with a new display.
            (P::Launching | P::Running(_), E::DisplayReady(d)) => P::Running(d),
            (P::Running(old), E::Resized(d)) if old.display_id == d.display_id => P::Running(d),
            (P::Preparing | P::Launching | P::Running(_), E::Stop) => P::Stopping,
            (P::Preparing | P::Launching, E::Failed) => P::Idle,
            (_, E::Ended) => P::Idle,
            (p, _) => p,
        }
    }

    pub fn is_active(self) -> bool {
        self != PcModePhase::Idle
    }

    pub fn display(self) -> Option<VirtualDisplayInfo> {
        match self {
            PcModePhase::Running(d) => Some(d),
            _ => None,
        }
    }
}

/// A global setting's value as `settings get` prints it. Serialized as `null` (unset) or a number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Option<i64>", into = "Option<i64>")]
pub enum SettingValue {
    Unset,
    Int(i64),
}

impl From<Option<i64>> for SettingValue {
    fn from(v: Option<i64>) -> Self {
        v.map_or(SettingValue::Unset, SettingValue::Int)
    }
}

impl From<SettingValue> for Option<i64> {
    fn from(v: SettingValue) -> Self {
        match v {
            SettingValue::Unset => None,
            SettingValue::Int(n) => Some(n),
        }
    }
}

impl SettingValue {
    /// `null` is unset, up to 9 ASCII digits are a value; anything else is refused.
    pub fn parse(output: &str) -> Option<SettingValue> {
        let s = output.trim();
        if s == "null" {
            return Some(SettingValue::Unset);
        }
        if s.is_empty() || s.len() > 9 || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse().ok().map(SettingValue::Int)
    }
}

/// The phone's global settings before PC Mode changed them, so they can be put back after PC Mode
/// ends or on the next launch after a crash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FreeformSettingsJournal {
    /// `ro.serialno`, so a journal is only ever replayed on the phone it came from.
    pub phone_serial_no: String,
    /// Original value of each setting PC Mode changed.
    pub originals: BTreeMap<GlobalSetting, SettingValue>,
    /// Screen Off powered the phone's own display off; it must be powered back on even after a crash.
    pub display_powered_off: bool,
    /// The brightness was set by hand from here, which turned adaptive brightness off.
    pub adaptive_brightness_off: bool,
}

impl FreeformSettingsJournal {
    pub fn new(
        phone_serial_no: impl Into<String>,
        originals: BTreeMap<GlobalSetting, SettingValue>,
    ) -> Self {
        FreeformSettingsJournal {
            phone_serial_no: phone_serial_no.into(),
            originals,
            display_powered_off: false,
            adaptive_brightness_off: false,
        }
    }

    /// Nothing left to undo on that phone.
    pub fn is_empty(&self) -> bool {
        self.originals.is_empty() && !self.display_powered_off && !self.adaptive_brightness_off
    }
}

/// On-disk form. Unknown settings are dropped on load, so a tampered journal cannot name others.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JournalRecord {
    phone_serial_no: String,
    #[serde(default, deserialize_with = "lenient_map")]
    originals: BTreeMap<String, Option<SettingValue>>,
    #[serde(default, deserialize_with = "lenient_bool")]
    display_powered_off: bool,
    #[serde(default, deserialize_with = "lenient_bool")]
    adaptive_brightness_off: bool,
}

/// A malformed `originals` map reads as empty (the journal itself is kept).
fn lenient_map<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<String, Option<SettingValue>>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    let serde_json::Value::Object(map) = v else {
        return Ok(BTreeMap::new());
    };
    Ok(map
        .into_iter()
        .map(|(k, v)| {
            let value = match v {
                serde_json::Value::Null => Some(SettingValue::Unset),
                serde_json::Value::Number(n) => n
                    .as_i64()
                    .filter(|n| (0..=1_000_000).contains(n))
                    .map(SettingValue::Int),
                _ => None,
            };
            (k, value)
        })
        .collect())
}

fn lenient_bool<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(serde_json::Value::deserialize(d)?
        .as_bool()
        .unwrap_or(false))
}

/// What PC Mode needs while it runs, and the journal list operations.
pub mod plan {
    use super::*;

    /// So nobody has to open Developer options: freeform windows on, every app resizable, and no forced
    /// desktop decorations (vivo's crash-looping launcher).
    pub const TARGETS: [(GlobalSetting, i64); 3] = [
        (GlobalSetting::EnableFreeformSupport, 1),
        (GlobalSetting::ForceDesktopModeOnExternalDisplays, 0),
        (GlobalSetting::ForceResizableActivities, 1),
    ];

    pub fn needs_change(current: SettingValue, target: i64) -> bool {
        current != SettingValue::Int(target)
    }

    /// Valid journals from the file's bytes; anything unreadable is an empty list.
    pub fn decode_journals(data: &[u8]) -> Vec<FreeformSettingsJournal> {
        let Ok(records) = serde_json::from_slice::<Vec<JournalRecord>>(data) else {
            return Vec::new();
        };
        records
            .into_iter()
            .map(|r| FreeformSettingsJournal {
                phone_serial_no: r.phone_serial_no,
                originals: r
                    .originals
                    .iter()
                    .filter_map(|(k, v)| Some((GlobalSetting::from_key(k)?, (*v)?)))
                    .collect(),
                display_powered_off: r.display_powered_off,
                adaptive_brightness_off: r.adaptive_brightness_off,
            })
            .filter(|j| names::is_valid_serial_no(&j.phone_serial_no) && !j.is_empty())
            .collect()
    }

    pub fn encode_journals(list: &[FreeformSettingsJournal]) -> Result<Vec<u8>, serde_json::Error> {
        let records: Vec<JournalRecord> = list
            .iter()
            .map(|j| JournalRecord {
                phone_serial_no: j.phone_serial_no.clone(),
                originals: j
                    .originals
                    .iter()
                    .map(|(k, v)| (k.key().to_string(), Some(*v)))
                    .collect(),
                display_powered_off: j.display_powered_off,
                adaptive_brightness_off: j.adaptive_brightness_off,
            })
            .collect();
        serde_json::to_vec_pretty(&records)
    }

    /// Adds `journal`'s originals for settings that phone has no record of yet (the oldest record
    /// holds the true original). A Screen Off flag on record is kept.
    pub fn adding(
        journal: FreeformSettingsJournal,
        list: &[FreeformSettingsJournal],
    ) -> Vec<FreeformSettingsJournal> {
        let mut out = list.to_vec();
        match out
            .iter_mut()
            .find(|j| j.phone_serial_no == journal.phone_serial_no)
        {
            None => out.push(journal),
            Some(existing) => {
                for (k, v) in journal.originals {
                    existing.originals.entry(k).or_insert(v);
                }
                existing.display_powered_off |= journal.display_powered_off;
                existing.adaptive_brightness_off |= journal.adaptive_brightness_off;
            }
        }
        out
    }

    /// Records that the phone's display was powered off.
    pub fn marking_display_powered_off(
        serial_no: &str,
        list: &[FreeformSettingsJournal],
    ) -> Vec<FreeformSettingsJournal> {
        let mut j = FreeformSettingsJournal::new(serial_no, BTreeMap::new());
        j.display_powered_off = true;
        adding(j, list)
    }

    /// The phone's display is on again. A journal with nothing else to undo is removed.
    pub fn clearing_display_powered_off(
        serial_no: &str,
        list: &[FreeformSettingsJournal],
    ) -> Vec<FreeformSettingsJournal> {
        updating(serial_no, list, |j| j.display_powered_off = false)
    }

    /// Records that adaptive brightness is about to go off.
    pub fn marking_adaptive_brightness_off(
        serial_no: &str,
        list: &[FreeformSettingsJournal],
    ) -> Vec<FreeformSettingsJournal> {
        let mut j = FreeformSettingsJournal::new(serial_no, BTreeMap::new());
        j.adaptive_brightness_off = true;
        adding(j, list)
    }

    /// Adaptive brightness is on again. A journal with nothing else to undo is removed.
    pub fn clearing_adaptive_brightness_off(
        serial_no: &str,
        list: &[FreeformSettingsJournal],
    ) -> Vec<FreeformSettingsJournal> {
        updating(serial_no, list, |j| j.adaptive_brightness_off = false)
    }

    /// The phone's settings were put back. A pending Screen Off flag keeps the journal.
    pub fn removing_originals(
        serial_no: &str,
        list: &[FreeformSettingsJournal],
    ) -> Vec<FreeformSettingsJournal> {
        updating(serial_no, list, |j| j.originals.clear())
    }

    fn updating(
        serial_no: &str,
        list: &[FreeformSettingsJournal],
        change: impl Fn(&mut FreeformSettingsJournal),
    ) -> Vec<FreeformSettingsJournal> {
        let mut out = list.to_vec();
        for j in out.iter_mut().filter(|j| j.phone_serial_no == serial_no) {
            change(j);
        }
        out.retain(|j| !(j.phone_serial_no == serial_no && j.is_empty()));
        out
    }
}

/// Android UI size on the PC Mode display.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DesktopDensity {
    Compact,
    #[default]
    Standard,
    Large,
}

impl DesktopDensity {
    /// Multiplies the pixel-per-logical-pixel DPI (160 x scale). 0.75 gives desktop-sized UI.
    pub fn factor(self) -> f64 {
        match self {
            DesktopDensity::Compact => 0.65,
            DesktopDensity::Standard => 0.75,
            DesktopDensity::Large => 0.9,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DesktopWindowStyle {
    /// Borderless, filling the screen above the taskbar strip.
    #[default]
    FullScreen,
    /// A normal titled window of the same size.
    Windowed,
}

/// What the right mouse button does on the PC Mode display.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PcModeRightClick {
    /// Every button reaches Android (context menus); Shift+click keeps Back / Home / ...
    #[default]
    ContextMenu,
    /// Touch-first: right-click is Back; Shift+click sends the button to Android.
    Back,
}

impl PcModeRightClick {
    pub fn mouse_bind(self) -> &'static str {
        match self {
            PcModeRightClick::ContextMenu => MOUSE_BIND_FORWARD_ALL,
            PcModeRightClick::Back => MOUSE_BIND_BACK,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            PcModeRightClick::ContextMenu => "Context Menu",
            PcModeRightClick::Back => "Back",
        }
    }
}

/// How much of the link the picture may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PictureQuality {
    /// Half the usual rate, for a slow link.
    Light,
    #[default]
    Standard,
    /// Half as much again, for small text.
    Sharp,
    /// Least delay: twice the pictures per second on a cable, smaller ones on Wi-Fi.
    Game,
}

impl PictureQuality {
    /// Pictures per second to ask for.
    pub fn fps(self, route: crate::config::route::Route) -> u32 {
        match (self, route) {
            (PictureQuality::Game, crate::config::route::Route::Usb) => 120,
            _ => 60,
        }
    }

    /// `rate` for this quality, within the route's `max`.
    pub fn apply(self, rate: u32, max: u32) -> u32 {
        let wanted = match self {
            PictureQuality::Light => rate / 2,
            PictureQuality::Standard => rate,
            PictureQuality::Sharp => rate.saturating_add(rate / 2),
            PictureQuality::Game => rate / 4 * 3,
        };
        wanted.min(max).max(crate::pcmode_rate::MIN_BIT_RATE)
    }
}

/// Virtual display size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Resolution {
    /// Sized from the chosen screen, one Android pixel per device pixel.
    #[default]
    MatchScreen,
    Fixed {
        width: u32,
        height: u32,
        dpi: u32,
    },
}

pub const SIDE_RANGE: std::ops::RangeInclusive<u32> = 320..=7680;
pub const DPI_RANGE: std::ops::RangeInclusive<u32> = 72..=640;

/// PC Mode options the user picks, saved as JSON by the settings store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PcModeSettings {
    pub resolution: Resolution,
    pub density: DesktopDensity,
    pub style: DesktopWindowStyle,
    /// GDK monitor connector (`DP-1`); `None` uses the primary / current monitor.
    pub monitor: Option<String>,
    pub audio_enabled: bool,
    /// `--no-vd-destroy-content`: apps move to the phone screen instead of closing.
    pub move_apps_to_phone_on_close: bool,
    pub right_click: PcModeRightClick,
    pub quality: PictureQuality,
}

impl Default for PcModeSettings {
    fn default() -> Self {
        PcModeSettings {
            resolution: Resolution::MatchScreen,
            density: DesktopDensity::Standard,
            style: DesktopWindowStyle::FullScreen,
            monitor: None,
            audio_enabled: true,
            move_apps_to_phone_on_close: false,
            right_click: PcModeRightClick::ContextMenu,
            quality: PictureQuality::Standard,
        }
    }
}

/// Any value that does not decode becomes `None` instead of failing the whole record.
fn lenient<'de, D: Deserializer<'de>, T: DeserializeOwned>(d: D) -> Result<Option<T>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(v).ok())
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct SettingsRecord {
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    fixed_width: Option<u32>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    fixed_height: Option<u32>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    fixed_dpi: Option<u32>,
    #[serde(default, deserialize_with = "lenient")]
    density: Option<DesktopDensity>,
    #[serde(default, deserialize_with = "lenient")]
    style: Option<DesktopWindowStyle>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    monitor: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    audio_enabled: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    move_apps_to_phone_on_close: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    right_click: Option<PcModeRightClick>,
    #[serde(default, deserialize_with = "lenient")]
    quality: Option<PictureQuality>,
}

impl Serialize for PcModeSettings {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let (fixed_width, fixed_height, fixed_dpi) = match self.resolution {
            Resolution::Fixed { width, height, dpi } => (Some(width), Some(height), Some(dpi)),
            Resolution::MatchScreen => (None, None, None),
        };
        SettingsRecord {
            fixed_width,
            fixed_height,
            fixed_dpi,
            density: Some(self.density),
            style: Some(self.style),
            monitor: self.monitor.clone(),
            audio_enabled: Some(self.audio_enabled),
            move_apps_to_phone_on_close: Some(self.move_apps_to_phone_on_close),
            right_click: Some(self.right_click),
            quality: Some(self.quality),
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for PcModeSettings {
    /// Unknown or invalid values fall back to the defaults one by one.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let r = SettingsRecord::deserialize(d)?;
        let def = PcModeSettings::default();
        let resolution = match (r.fixed_width, r.fixed_height, r.fixed_dpi) {
            (Some(w), Some(h), Some(dpi))
                if SIDE_RANGE.contains(&w)
                    && SIDE_RANGE.contains(&h)
                    && DPI_RANGE.contains(&dpi) =>
            {
                Resolution::Fixed {
                    width: w,
                    height: h,
                    dpi,
                }
            }
            _ => Resolution::MatchScreen,
        };
        Ok(PcModeSettings {
            resolution,
            density: r.density.unwrap_or(def.density),
            style: r.style.unwrap_or(def.style),
            monitor: r
                .monitor
                .filter(|m| !m.is_empty() && m.len() <= 64 && !m.chars().any(char::is_control)),
            audio_enabled: r.audio_enabled.unwrap_or(def.audio_enabled),
            move_apps_to_phone_on_close: r
                .move_apps_to_phone_on_close
                .unwrap_or(def.move_apps_to_phone_on_close),
            right_click: r.right_click.unwrap_or(def.right_click),
            quality: r.quality.unwrap_or(def.quality),
        })
    }
}

/// What putting the phone's PC Mode settings back achieved. Shown to the user, never discarded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsRestoreOutcome {
    /// Nothing is left to undo for that phone.
    Clean,
    /// The phone could not be reached or identified; the journal is kept.
    Unreachable,
    /// Some of it is still pending.
    Partial {
        display_still_off: bool,
        settings_left: usize,
    },
}

impl SettingsRestoreOutcome {
    pub fn is_clean(self) -> bool {
        self == SettingsRestoreOutcome::Clean
    }

    pub fn make(
        phone_reached: bool,
        display_still_off: bool,
        settings_left: usize,
    ) -> SettingsRestoreOutcome {
        if !phone_reached {
            return SettingsRestoreOutcome::Unreachable;
        }
        if !display_still_off && settings_left == 0 {
            return SettingsRestoreOutcome::Clean;
        }
        SettingsRestoreOutcome::Partial {
            display_still_off,
            settings_left,
        }
    }

    /// The PC Mode card's message, or `None` when nothing is pending.
    pub fn message(self) -> Option<String> {
        match self {
            SettingsRestoreOutcome::Clean => None,
            SettingsRestoreOutcome::Unreachable => Some(
                "Your phone's window settings were not put back yet. Reconnect the phone; Conduit will retry, or use Restore Now."
                    .into(),
            ),
            SettingsRestoreOutcome::Partial { display_still_off, settings_left } => {
                let mut parts = Vec::new();
                if display_still_off {
                    parts.push("the phone's screen may still be off".to_string());
                }
                if settings_left > 0 {
                    let verb = if settings_left == 1 { " was" } else { "s were" };
                    parts.push(format!("{settings_left} setting{verb} not put back"));
                }
                Some(format!(
                    "PC Mode could not fully restore your phone: {}. Use Restore Now to try again.",
                    parts.join(" and ")
                ))
            }
        }
    }
}

// MARK: Display planner

/// A rectangle in logical pixels, origin at the top-left of the desktop.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct LogicalRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl LogicalRect {
    pub fn max_y(&self) -> f64 {
        self.y + self.height
    }
}

/// One monitor: full geometry, the work area (without panels; equal to `frame` when unknown, as
/// on most Wayland compositors), and device pixels per logical pixel.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct ScreenGeometry {
    pub frame: LogicalRect,
    pub work_area: LogicalRect,
    pub scale: f64,
}

/// The PC Mode virtual display and where its window and taskbar strip go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DesktopDisplayPlan {
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    /// One Android pixel per device pixel (false when scaled to fit or capped by the encoder).
    pub is_pixel_exact: bool,
    pub window_x: i32,
    pub window_y: i32,
    pub window_width: i32,
    pub window_height: i32,
    pub borderless: bool,
    /// Strip under the window kept free for the PC Mode taskbar.
    pub taskbar_frame: LogicalRect,
}

/// A Fixed resolution with more pixels than its window can show (see [`planner::oversize`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Oversize {
    /// The chosen size.
    pub width: u32,
    pub height: u32,
    /// Device pixels the window has.
    pub available_width: u32,
    pub available_height: u32,
    /// How large the picture is shown, 1.0 being one display pixel per screen pixel. Below 1.
    pub shown_scale: f64,
    /// Pixels rendered, encoded and streamed for every pixel shown. Above 1.
    pub pixel_ratio: f64,
}

/// Size and density of a virtual display that fills an area pixel for pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplaySize {
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
}

pub mod planner {
    use super::*;

    pub const TASKBAR_HEIGHT: f64 = 48.0;
    /// Title bar of a `windowed` scrcpy window (client-side decorations differ; an estimate).
    pub const TITLE_BAR_HEIGHT: f64 = 28.0;
    /// scrcpy rounds the video down to a multiple of 8 on both sides. A display off that grid is
    /// scaled by a fraction of a percent before it is encoded, which blurs all text.
    pub const ALIGNMENT: u32 = 8;
    /// Largest size verified with H.265 on the V2437, long side first: 3840x2160 and 3024x1964
    /// work, 3456x2234 (short side above 2160) is refused.
    pub const ENCODER_LIMIT: (u32, u32) = (3840, 2160);
    pub const MIN_SIDE: u32 = 320;
    pub const BASE_DPI: f64 = 160.0;

    /// The session is kept after a monitor change only when its screen is still attached with the
    /// same frame and scale.
    pub fn still_matches(
        session_screen: Option<&ScreenGeometry>,
        current: &[ScreenGeometry],
    ) -> bool {
        match session_screen {
            None => false,
            Some(s) => current
                .iter()
                .any(|c| c.frame == s.frame && c.scale == s.scale),
        }
    }

    /// Where the window may go: left, top, width, height (logical px, taskbar and title bar off).
    fn available(style: DesktopWindowStyle, screen: &ScreenGeometry) -> LogicalRect {
        let title = match style {
            DesktopWindowStyle::Windowed => TITLE_BAR_HEIGHT,
            DesktopWindowStyle::FullScreen => 0.0,
        };
        let v = screen.work_area;
        LogicalRect {
            x: v.x,
            y: v.y + title,
            width: v.width,
            height: v.height - title - TASKBAR_HEIGHT,
        }
    }

    fn device(logical: f64, scale: f64) -> u32 {
        // The nudge keeps 1536 x 1.25 at 1920 when the scale is not exactly representable.
        (logical * scale + 1e-6).floor().max(0.0) as u32
    }

    /// The largest size on the video grid inside `w` x `h` device pixels. Above the encoder limit
    /// (turned for a portrait area) it is scaled down in proportion and `true` is returned.
    fn grid_size(w: u32, h: u32, limit: (u32, u32)) -> (u32, u32, bool) {
        let limit = if h > w { (limit.1, limit.0) } else { limit };
        let (mut w, mut h, mut capped) = (w, h, false);
        if w > limit.0 || h > limit.1 {
            let f = (f64::from(limit.0) / f64::from(w)).min(f64::from(limit.1) / f64::from(h));
            w = (f64::from(w) * f + 1e-6) as u32;
            h = (f64::from(h) * f + 1e-6) as u32;
            capped = true;
        }
        (w - w % ALIGNMENT, h - h % ALIGNMENT, capped)
    }

    /// The smallest logical length whose buffer holds `px` device pixels.
    fn covering(px: u32, scale: f64) -> f64 {
        (f64::from(px) / scale - 1e-6).ceil()
    }

    /// A `win` logical px window draws a `px` picture without resampling: its buffer (the scaled
    /// size, rounded) is at least that large and equal on one side, so the fit factor is 1.
    fn unscaled(px: (u32, u32), win: (f64, f64), scale: f64) -> bool {
        let buffer = |l: f64| (l * scale).round() as i64;
        let (bw, bh) = (buffer(win.0), buffer(win.1));
        let (w, h) = (i64::from(px.0), i64::from(px.1));
        bw >= w && bh >= h && (bw == w || bh == h)
    }

    fn density_dpi(pixels_per_point: f64, density: DesktopDensity) -> u32 {
        let d = (BASE_DPI * pixels_per_point * density.factor()).round() as u32;
        d.clamp(*DPI_RANGE.start(), *DPI_RANGE.end())
    }

    /// The display that fills `width` x `height` device pixels of a view, pixel for pixel. For an
    /// engine that draws PC Mode in Conduit's own window, at start and on every resize (settle
    /// the size first). `None` for an area too small for a desktop.
    pub fn fit_area(
        width: u32,
        height: u32,
        scale: f64,
        density: DesktopDensity,
        encoder_limit: (u32, u32),
    ) -> Option<DisplaySize> {
        let (w, h, _) = grid_size(width, height, encoder_limit);
        if w < MIN_SIDE || h < MIN_SIDE {
            return None;
        }
        let points = f64::from(width) / scale.max(1.0);
        Some(DisplaySize {
            width: w,
            height: h,
            dpi: density_dpi(f64::from(w) / points, density),
        })
    }

    /// `Some` when a Fixed resolution is larger than what its window can show, so the picture is
    /// scaled down: text gets smaller and softer while the phone renders pixels nobody sees. The
    /// choice stays the user's; the UI offers Match screen.
    pub fn oversize(
        resolution: Resolution,
        style: DesktopWindowStyle,
        screen: &ScreenGeometry,
    ) -> Option<Oversize> {
        let Resolution::Fixed { width, height, .. } = resolution else {
            return None;
        };
        let area = available(style, screen);
        let scale = screen.scale.max(1.0);
        let (aw, ah) = (device(area.width, scale), device(area.height, scale));
        if width == 0 || height == 0 || aw == 0 || ah == 0 || (width <= aw && height <= ah) {
            return None;
        }
        let shown = (f64::from(aw) / f64::from(width)).min(f64::from(ah) / f64::from(height));
        Some(Oversize {
            width,
            height,
            available_width: aw,
            available_height: ah,
            shown_scale: shown,
            pixel_ratio: 1.0 / (shown * shown),
        })
    }

    /// `None` when the screen is too small for a usable display.
    pub fn plan(
        resolution: Resolution,
        density: DesktopDensity,
        style: DesktopWindowStyle,
        screen: &ScreenGeometry,
        encoder_limit: (u32, u32),
    ) -> Option<DesktopDisplayPlan> {
        let visible = screen.work_area;
        let scale = screen.scale.max(1.0);
        let area = available(style, screen);
        let half_min = f64::from(MIN_SIDE) / 2.0;
        if area.width < half_min || area.height < half_min {
            return None;
        }

        let (mut px, dpi, must_fill) = match resolution {
            Resolution::MatchScreen => {
                let (w, h, capped) = grid_size(
                    device(area.width, scale),
                    device(area.height, scale),
                    encoder_limit,
                );
                ((w, h), None, capped)
            }
            Resolution::Fixed { width, height, dpi } => {
                if !SIDE_RANGE.contains(&width)
                    || !SIDE_RANGE.contains(&height)
                    || !DPI_RANGE.contains(&dpi)
                {
                    return None;
                }
                (
                    (width, height),
                    Some(dpi),
                    style == DesktopWindowStyle::FullScreen,
                )
            }
        };
        if px.0 < MIN_SIDE || px.1 < MIN_SIDE {
            return None;
        }

        let window = |px: (u32, u32)| (covering(px.0, scale), covering(px.1, scale));
        if resolution == Resolution::MatchScreen && !must_fill {
            // On a fractional scale both sides can round up to a buffer one pixel too large, and
            // the picture would be stretched by that pixel. A slightly lower display avoids it.
            let candidates = (0..5).map(|i| (px.0, px.1.saturating_sub(i * ALIGNMENT)));
            if let Some(c) = candidates
                .filter(|c| c.1 >= MIN_SIDE)
                .find(|c| unscaled(*c, window(*c), scale))
            {
                px = c;
            }
        }
        let exact = window(px);
        let (win_w, win_h) = if exact.0 <= area.width && exact.1 <= area.height && !must_fill {
            exact
        } else {
            let s = (area.width / f64::from(px.0)).min(area.height / f64::from(px.1));
            (
                (f64::from(px.0) * s + 1e-6).floor(),
                (f64::from(px.1) * s + 1e-6).floor(),
            )
        };
        if win_w < 1.0 || win_h < 1.0 {
            return None;
        }
        let bottom = visible.max_y() - TASKBAR_HEIGHT;
        let x = (area.x + (area.width - win_w) / 2.0).floor();
        let y = (bottom - win_h).floor();
        let is_exact = unscaled(px, (win_w, win_h), scale);
        let pixels_per_point = if is_exact {
            scale
        } else {
            f64::from(px.0) / win_w
        };
        let taskbar = match style {
            DesktopWindowStyle::FullScreen => LogicalRect {
                x: visible.x,
                y: bottom,
                width: visible.width,
                height: TASKBAR_HEIGHT,
            },
            DesktopWindowStyle::Windowed => LogicalRect {
                x,
                y: bottom,
                width: win_w,
                height: TASKBAR_HEIGHT,
            },
        };
        Some(DesktopDisplayPlan {
            width: px.0,
            height: px.1,
            dpi: dpi.unwrap_or_else(|| density_dpi(pixels_per_point, density)),
            is_pixel_exact: is_exact,
            window_x: x as i32,
            window_y: y as i32,
            window_width: win_w as i32,
            window_height: win_h as i32,
            borderless: style == DesktopWindowStyle::FullScreen,
            taskbar_frame: taskbar,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> VirtualDisplayInfo {
        VirtualDisplayInfo {
            width: 1920,
            height: 1080,
            dpi: 160,
            display_id: 4,
        }
    }

    #[test]
    fn phases() {
        let p = PcModePhase::Idle.handling(PcModeEvent::Start);
        assert_eq!(p, PcModePhase::Preparing);
        let p = p.handling(PcModeEvent::DisplayReady(info()));
        assert_eq!(p, PcModePhase::Preparing);
        let p = p
            .handling(PcModeEvent::Prepared)
            .handling(PcModeEvent::DisplayReady(info()));
        assert_eq!(p.display(), Some(info()));
        assert_eq!(p.handling(PcModeEvent::Stop), PcModePhase::Stopping);
        assert_eq!(
            PcModePhase::Launching.handling(PcModeEvent::Failed),
            PcModePhase::Idle
        );
        assert_eq!(
            PcModePhase::Stopping.handling(PcModeEvent::Ended),
            PcModePhase::Idle
        );
        assert!(!PcModePhase::Idle.is_active());
    }

    #[test]
    fn setting_values() {
        assert_eq!(SettingValue::parse("null\n"), Some(SettingValue::Unset));
        assert_eq!(SettingValue::parse(" 1 \n"), Some(SettingValue::Int(1)));
        assert_eq!(SettingValue::parse("-1"), None);
        assert_eq!(SettingValue::parse("1234567890"), None);
        assert_eq!(SettingValue::parse(""), None);
        assert_eq!(SettingValue::parse("abc"), None);
    }

    #[test]
    fn journal_round_trip_and_tamper() {
        let mut originals = BTreeMap::new();
        originals.insert(GlobalSetting::EnableFreeformSupport, SettingValue::Unset);
        originals.insert(
            GlobalSetting::ForceDesktopModeOnExternalDisplays,
            SettingValue::Int(1),
        );
        let list = vec![FreeformSettingsJournal::new("V2437ABC", originals)];
        let bytes = plan::encode_journals(&list).unwrap_or_default();
        assert_eq!(plan::decode_journals(&bytes), list);

        let tampered =
            br#"[{"phoneSerialNo":"X1","originals":{"adb_enabled":0,"enable_freeform_support":0}},
            {"phoneSerialNo":"bad serial","originals":{"enable_freeform_support":0}},
            {"phoneSerialNo":"EMPTY","originals":{}},
            {"phoneSerialNo":"OFF","displayPoweredOff":true}]"#;
        let decoded = plan::decode_journals(tampered);
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded[0].originals.len(), 1);
        assert!(decoded[1].display_powered_off);
        assert!(plan::decode_journals(b"not json").is_empty());
    }

    #[test]
    fn journal_list_operations() {
        let mut first = BTreeMap::new();
        first.insert(GlobalSetting::EnableFreeformSupport, SettingValue::Int(0));
        let list = plan::adding(FreeformSettingsJournal::new("A1", first), &[]);
        let mut second = BTreeMap::new();
        second.insert(GlobalSetting::EnableFreeformSupport, SettingValue::Int(1));
        second.insert(
            GlobalSetting::ForceDesktopModeOnExternalDisplays,
            SettingValue::Unset,
        );
        let list = plan::adding(FreeformSettingsJournal::new("A1", second), &list);
        assert_eq!(list.len(), 1);
        assert_eq!(
            list[0].originals.get(&GlobalSetting::EnableFreeformSupport),
            Some(&SettingValue::Int(0))
        );
        assert_eq!(list[0].originals.len(), 2);

        let list = plan::marking_display_powered_off("A1", &list);
        let list = plan::removing_originals("A1", &list);
        assert_eq!(list.len(), 1);
        assert!(list[0].display_powered_off);
        let list = plan::clearing_display_powered_off("A1", &list);
        assert!(list.is_empty());
        let list = plan::marking_adaptive_brightness_off("A1", &list);
        let list = plan::marking_display_powered_off("A1", &list);
        let list = plan::clearing_display_powered_off("A1", &list);
        assert_eq!(plan::decode_journals(&plan::encode_journals(&list).unwrap()), list);
        assert!(list[0].adaptive_brightness_off);
        assert!(plan::clearing_adaptive_brightness_off("A1", &list).is_empty());
        let list = plan::marking_display_powered_off("B2", &[]);
        assert_eq!(list.len(), 1);
        assert!(plan::needs_change(SettingValue::Unset, 1));
        assert!(!plan::needs_change(SettingValue::Int(0), 0));
    }

    #[test]
    fn settings_codec() {
        let s = PcModeSettings {
            resolution: Resolution::Fixed {
                width: 2560,
                height: 1440,
                dpi: 200,
            },
            density: DesktopDensity::Large,
            style: DesktopWindowStyle::Windowed,
            monitor: Some("DP-1".into()),
            audio_enabled: false,
            move_apps_to_phone_on_close: true,
            right_click: PcModeRightClick::Back,
            quality: PictureQuality::Sharp,
        };
        let json = serde_json::to_string(&s).unwrap_or_default();
        let back: PcModeSettings = serde_json::from_str(&json).unwrap_or_default();
        assert_eq!(back, s);
        let messy: PcModeSettings =
            serde_json::from_str(r#"{"fixedWidth":99999,"fixedHeight":1,"fixedDpi":1,"density":"huge","audioEnabled":"x","rightClick":"back"}"#)
                .unwrap_or_default();
        assert_eq!(messy.resolution, Resolution::MatchScreen);
        assert_eq!(messy.density, DesktopDensity::Standard);
        assert!(messy.audio_enabled);
        assert_eq!(messy.right_click, PcModeRightClick::Back);
        assert_eq!(PcModeRightClick::ContextMenu.mouse_bind(), "++++:bhsn");
    }

    #[test]
    fn restore_messages() {
        assert_eq!(
            SettingsRestoreOutcome::make(true, false, 0),
            SettingsRestoreOutcome::Clean
        );
        assert_eq!(
            SettingsRestoreOutcome::make(false, true, 3),
            SettingsRestoreOutcome::Unreachable
        );
        let m = SettingsRestoreOutcome::make(true, true, 1)
            .message()
            .unwrap_or_default();
        assert_eq!(
            m,
            "PC Mode could not fully restore your phone: the phone's screen may still be off and 1 setting was not put back. Use Restore Now to try again."
        );
        assert!(SettingsRestoreOutcome::make(true, false, 2)
            .message()
            .unwrap_or_default()
            .contains("2 settings were"));
    }

    #[test]
    fn planner_match_screen() {
        // 1920x1200 logical at scale 2 (a HiDPI laptop), no panels.
        let r = LogicalRect {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1200.0,
        };
        let screen = ScreenGeometry {
            frame: r,
            work_area: r,
            scale: 2.0,
        };
        let p = planner::plan(
            Resolution::MatchScreen,
            DesktopDensity::Standard,
            DesktopWindowStyle::FullScreen,
            &screen,
            planner::ENCODER_LIMIT,
        );
        let p = p.unwrap_or_else(|| panic!("plan"));
        // 3840x2304 exceeds the encoder: scaled to fit 3840x2160 and aligned.
        assert_eq!((p.width, p.height), (3600, 2160));
        assert!(p.width.is_multiple_of(8) && p.height.is_multiple_of(8));
        assert!(p.borderless);
        assert_eq!(p.window_y + p.window_height, 1152);
        assert_eq!(p.taskbar_frame.y, 1152.0);
        assert!((72..=640).contains(&p.dpi));

        // Scale 1, small enough to be pixel exact.
        let r = LogicalRect {
            x: 1920.0,
            y: 0.0,
            width: 1600.0,
            height: 900.0,
        };
        let screen = ScreenGeometry {
            frame: r,
            work_area: r,
            scale: 1.0,
        };
        let p = planner::plan(
            Resolution::MatchScreen,
            DesktopDensity::Standard,
            DesktopWindowStyle::Windowed,
            &screen,
            planner::ENCODER_LIMIT,
        )
        .unwrap_or_else(|| panic!("plan"));
        assert_eq!((p.width, p.height), (1600, 824), "every pixel");
        assert!(p.is_pixel_exact);
        assert_eq!(p.dpi, 120);
        assert_eq!(p.window_x, 1920);
        assert_eq!(p.window_y, 28);
        assert!(!p.borderless);

        let tiny = LogicalRect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        };
        assert!(planner::plan(
            Resolution::MatchScreen,
            DesktopDensity::Standard,
            DesktopWindowStyle::FullScreen,
            &ScreenGeometry {
                frame: tiny,
                work_area: tiny,
                scale: 1.0
            },
            planner::ENCODER_LIMIT
        )
        .is_none());
        assert!(planner::still_matches(Some(&screen), &[screen]));
        assert!(!planner::still_matches(None, &[screen]));
    }

    #[test]
    fn planner_fixed() {
        let r = LogicalRect {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        };
        let screen = ScreenGeometry {
            frame: r,
            work_area: r,
            scale: 1.0,
        };
        let p = planner::plan(
            Resolution::Fixed {
                width: 2560,
                height: 1440,
                dpi: 240,
            },
            DesktopDensity::Standard,
            DesktopWindowStyle::FullScreen,
            &screen,
            planner::ENCODER_LIMIT,
        )
        .unwrap_or_else(|| panic!("plan"));
        assert_eq!((p.width, p.height, p.dpi), (2560, 1440, 240));
        assert!(!p.is_pixel_exact);
        assert!(p.window_width <= 1920 && p.window_height <= 1032);
    }

    fn screen(w: f64, h: f64, scale: f64) -> ScreenGeometry {
        let r = LogicalRect {
            x: 0.0,
            y: 0.0,
            width: w,
            height: h,
        };
        ScreenGeometry {
            frame: r,
            work_area: r,
            scale,
        }
    }

    fn auto(s: &ScreenGeometry) -> DesktopDisplayPlan {
        planner::plan(
            Resolution::MatchScreen,
            DesktopDensity::Standard,
            DesktopWindowStyle::FullScreen,
            s,
            planner::ENCODER_LIMIT,
        )
        .unwrap_or_else(|| panic!("plan"))
    }

    #[test]
    fn automatic_is_one_display_pixel_per_screen_pixel() {
        // 1920x1080 at 1.25, with a 40 px bar: 1536 x 776 logical = 1920 x 970 device px.
        let mut s = screen(1536.0, 864.0, 1.25);
        s.work_area.y = 40.0;
        s.work_area.height = 824.0;
        let p = auto(&s);
        assert_eq!((p.width, p.height), (1920, 968));
        assert!(p.is_pixel_exact);
        assert_eq!(p.window_width, 1536);
        // 968 / 1.25 = 774.4: rounding down would lose a row and resample the whole picture.
        assert_eq!(p.window_height, 775);
        assert_eq!(p.window_y + p.window_height, 816);
        assert_eq!(p.dpi, 150);

        // Common monitors and scales: exact, inside the area, at most one grid step (and the
        // rounding correction) short of it.
        for (w, h) in [
            (1366, 768),
            (1920, 1080),
            (1920, 1200),
            (2560, 1080),
            (2560, 1440),
            (2880, 1800),
            (3440, 1440),
            (3840, 2160),
            (1440, 2560),
        ] {
            for scale in [1.0, 1.25, 4.0 / 3.0, 1.5, 1.6, 1.875, 2.0] {
                let s = screen(
                    (w as f64 / scale).round(),
                    (h as f64 / scale).round(),
                    scale,
                );
                let p = auto(&s);
                assert!(p.is_pixel_exact, "{w}x{h} at {scale}");
                assert!(f64::from(p.window_width) <= s.frame.width);
                let area_h = s.frame.height - planner::TASKBAR_HEIGHT;
                assert!(f64::from(p.window_height) <= area_h);
                assert!(f64::from(p.width) > s.frame.width * scale - 10.0);
                assert!(
                    f64::from(p.height) > area_h * scale - 42.0,
                    "{w}x{h} at {scale}"
                );
            }
        }
    }

    #[test]
    fn oversize_is_only_reported_for_a_fixed_size_that_does_not_fit() {
        let s = screen(1536.0, 864.0, 1.25);
        let style = DesktopWindowStyle::FullScreen;
        let fixed = |width, height| Resolution::Fixed {
            width,
            height,
            dpi: 160,
        };
        assert_eq!(planner::oversize(Resolution::MatchScreen, style, &s), None);
        assert_eq!(planner::oversize(fixed(1280, 720), style, &s), None);
        assert_eq!(planner::oversize(fixed(1920, 1020), style, &s), None);
        let o = planner::oversize(fixed(3840, 2160), style, &s).unwrap_or_else(|| panic!("over"));
        assert_eq!((o.available_width, o.available_height), (1920, 1020));
        assert!((o.shown_scale - 1020.0 / 2160.0).abs() < 1e-9);
        assert!(o.pixel_ratio > 4.0);
        // The choice is kept as it is.
        let p = planner::plan(
            fixed(3840, 2160),
            DesktopDensity::Standard,
            style,
            &s,
            planner::ENCODER_LIMIT,
        )
        .unwrap_or_else(|| panic!("plan"));
        assert_eq!((p.width, p.height, p.is_pixel_exact), (3840, 2160, false));
    }

    #[test]
    fn a_view_gets_a_display_of_its_own_pixels() {
        let l = planner::ENCODER_LIMIT;
        let d = planner::fit_area(1503, 903, 1.25, DesktopDensity::Standard, l);
        assert_eq!(
            d,
            Some(DisplaySize {
                width: 1496,
                height: 896,
                dpi: 149
            })
        );
        let d = planner::fit_area(5120, 2880, 2.0, DesktopDensity::Standard, l);
        assert_eq!(d.map(|d| (d.width, d.height)), Some((3840, 2160)));
        let d = planner::fit_area(1440, 2560, 1.0, DesktopDensity::Standard, l);
        assert_eq!(d.map(|d| (d.width, d.height)), Some((1440, 2560)));
        assert_eq!(
            planner::fit_area(300, 900, 1.0, DesktopDensity::Large, l),
            None
        );
    }

    #[test]
    fn a_resize_only_changes_the_display_that_runs() {
        let running = PcModePhase::Running(info());
        let mut other = info();
        other.width = 1600;
        assert_eq!(
            running.handling(PcModeEvent::Resized(other)),
            PcModePhase::Running(other)
        );
        other.display_id = 9;
        assert_eq!(running.handling(PcModeEvent::Resized(other)), running);
        assert_eq!(
            PcModePhase::Stopping.handling(PcModeEvent::Resized(info())),
            PcModePhase::Stopping
        );
    }
}
