//! Labelled sample content for the design gallery and screenshot runs. Never real phone data:
//! every string reads as a sample. `CONDUIT_DEMO=1` marks a demo run; the app itself does not
//! inject this into its state (that would drive real session code), only the gallery uses it.

use super::icon::sym;

/// Demo runs are requested.
pub fn enabled() -> bool {
    std::env::var("CONDUIT_DEMO").is_ok_and(|v| v == "1")
}

pub const DEVICE_NAME: &str = "Sample phone";
pub const BATTERY: u8 = 88;
pub const DETAIL: &str = "Sample detail line: route and latency appear here when live.";

/// Quick tiles: symbol, title, subtitle, active. Titles span short to long so wrapping shows.
pub const TILES: [(&str, &str, &str, bool); 6] = [
    (sym::CLIPBOARD, "Clipboard sync", "On", true),
    (sym::FILES, "Phone files", "Not mounted", false),
    (sym::DESKTOP, "PC Mode", "Off", false),
    (sym::CAMERA, "Webcam", "Off", false),
    (sym::RING, "Ring phone", "Find it nearby", false),
    (sym::SCREEN, "Mirror screen", "USB, 120 fps", true),
];

pub const CHIPS: [&str; 5] = ["All", "Messages", "Codes", "Calls", "Media"];

pub const TRACK: (&str, &str) = ("Sample track title", "Sample artist");
pub const TRACK_POSITION_MS: u64 = 83_000;
pub const TRACK_LENGTH_MS: u64 = 214_000;

/// App, title, body, time.
pub const ALERT: (&str, &str, &str, &str) = (
    "Sample app",
    "Sample alert title",
    "Sample body text, wrapped to at most three lines.",
    "now",
);

pub const UNREAD: u32 = 3;

// MARK: Lens home sample (gallery only)

/// Headline and the line above it.
pub const LENS_MODEL: &str = "Demo 7";
pub const LENS_META: &str = "Sample phone · Android 16 · demo data";
/// Lead paragraph parts: before the mount path, the path, after it.
pub const LENS_LEAD: (&str, &str, &str) = (
    "Linked over USB and end-to-end encrypted. Phone storage is mounted at ",
    "~/\u{2060}Phone",
    ", and your clipboard follows you both ways.",
);
/// Recent alerts: symbol, meta, title, inline code, trailing chip, accent.
/// (symbol, meta, title, inline code, chip label, accent).
pub type LensAlert = (&'static str, &'static str, &'static str, Option<&'static str>, &'static str, bool);

pub const LENS_ALERTS: [LensAlert; 3] = [
    (sym::BANK, "Bank · now", "Sign-in code", Some("482 913"), "Copy code", true),
    (sym::CHAT, "Chat · 4 min", "Review moved to 10:30", None, "Reply", false),
    (sym::CALENDAR, "Calendar · 12 min", "Stand-up in 15 minutes", None, "Snooze", false),
];
pub const LENS_TRACK: (&str, &str) = ("Night Drive", "Sample Artist · on phone");
pub const LENS_BATTERY: u8 = 78;
pub const LENS_LATENCY_MS: &str = "4";
pub const LENS_CLOCK: (&str, &str, &str) = ("21", "47", "Friday 18 December");
/// Latency samples (ms) for the sparkline.
pub const LENS_LATENCY_SERIES: [f64; 16] = [5.0, 4.6, 4.8, 4.2, 4.4, 6.1, 4.3, 4.0, 4.1, 3.9, 4.5, 4.2, 4.0, 3.8, 4.1, 4.0];
pub const LENS_THROUGHPUT_SERIES: [f64; 16] = [12.0, 18.0, 31.0, 36.0, 38.0, 37.5, 38.2, 22.0, 8.0, 3.0, 2.0, 14.0, 29.0, 35.0, 38.0, 38.2];

// MARK: the new look

pub const MAC_PHONE: &str = "My phone";
pub const MAC_BATTERY: u8 = 82;
pub const MAC_UNREAD: usize = 2;

/// A music app with all its controls.
pub fn player() -> conduit_ffi::PlayerInfo {
    use conduit_ffi::{PlayerButtonInfo, PlayerInfo, PlayerRating, PlayerRatingKind};
    let own = |id: &str, label: &str| PlayerButtonInfo { id: id.into(), label: label.into(), icon: 0 };
    PlayerInfo {
        available: true,
        package: PLAYER_PACKAGE.into(),
        is_advancing: true,
        position_ms: TRACK_POSITION_MS as i64,
        duration_ms: TRACK_LENGTH_MS as i64,
        speed_milli: 1000,
        can_seek: true,
        can_set_speed: true,
        rating_kind: PlayerRatingKind::None,
        rating: PlayerRating::None,
        volume: 9,
        volume_max: 15,
        buttons: vec![own("like", "Like"), own("shuffle", "Shuffle"), own("repeat", "Repeat"), own("queue", "Queue")],
    }
}
pub const PLAYER_PACKAGE: &str = "com.example.music";
