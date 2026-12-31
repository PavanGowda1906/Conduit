//! Material Symbols Rounded icons as ligature labels, with variable-font axes set through Pango
//! attributes (`FILL`, `wght`, `opsz`, `GRAD`), so an icon can morph outlined -> filled.
//! When the font is not usable the same call returns an Adwaita symbolic [`gtk::Image`]
//! ([`fallback_name`]), so callers never render a raw ligature word.
//!
//! ```ignore
//! let w = design::icon(sym::HOME, 20, true);            // gtk::Widget
//! design::icon::set_fill(&w, 0.0);                       // outlined (no-op on the fallback)
//! ```

use super::fonts;
use gtk::pango;
use gtk::prelude::*;

/// Ligature names used across the app (see fonts.google.com/icons, Rounded style).
pub mod sym {
    pub const HOME: &str = "home";
    pub const FILES: &str = "folder";
    pub const APPS: &str = "apps";
    pub const ALERTS: &str = "notifications";
    pub const ALERTS_OFF: &str = "notifications_off";
    pub const MIRROR: &str = "cast";
    pub const SCREEN: &str = "screen_share";
    pub const SETTINGS: &str = "settings";
    pub const USB: &str = "usb";
    pub const WIFI: &str = "wifi";
    pub const WIFI_OFF: &str = "wifi_off";
    pub const PLAY: &str = "play_arrow";
    pub const PAUSE: &str = "pause";
    pub const NEXT: &str = "skip_next";
    pub const PREVIOUS: &str = "skip_previous";
    pub const MUSIC: &str = "music_note";
    pub const CHECK: &str = "check";
    pub const CLOSE: &str = "close";
    pub const ADD: &str = "add";
    pub const COPY: &str = "content_copy";
    pub const CLIPBOARD: &str = "content_paste";
    pub const SEND: &str = "send";
    pub const SEARCH: &str = "search";
    pub const DESKTOP: &str = "desktop_windows";
    pub const CAMERA: &str = "photo_camera";
    pub const VIDEOCAM: &str = "videocam";
    pub const PHONE: &str = "smartphone";
    pub const INFO: &str = "info";
    pub const BATTERY: &str = "battery_full";
    pub const RING: &str = "ring_volume";
    pub const LOCK: &str = "lock";
    pub const KEYBOARD: &str = "keyboard";
    pub const LINK: &str = "link";
    pub const UPLOAD: &str = "upload";
    pub const DOWNLOAD: &str = "download";
    pub const DELETE: &str = "delete";
    pub const MORE: &str = "more_vert";
    pub const PALETTE: &str = "palette";
    pub const DEVICES: &str = "devices";
    pub const LINK_OFF: &str = "link_off";
    pub const LAN: &str = "lan";
    pub const FLASHLIGHT: &str = "flashlight_on";
    pub const BANK: &str = "account_balance";
    pub const CHAT: &str = "chat_bubble";
    pub const CALENDAR: &str = "calendar_today";
    pub const BOLT: &str = "bolt";
    pub const SPEED: &str = "speed";
    pub const SHIELD: &str = "shield_lock";
    pub const STORAGE: &str = "hard_drive";
    pub const COMMAND: &str = "keyboard_command_key";
    pub const ARROW_FORWARD: &str = "arrow_forward";
    pub const DEVELOPER: &str = "developer_mode";
    pub const DARK_MODE: &str = "dark_mode";
    pub const HUB: &str = "hub";
    pub const REPLAY_10: &str = "replay_10";
    pub const FORWARD_10: &str = "forward_10";
    pub const FAVORITE: &str = "favorite";
    pub const THUMB_UP: &str = "thumb_up";
    pub const THUMB_DOWN: &str = "thumb_down";
    pub const MORE_ACROSS: &str = "more_horiz";
    pub const VOLUME_DOWN: &str = "volume_down";
    pub const VOLUME_UP: &str = "volume_up";
    pub const VOLUME_OFF: &str = "volume_off";

    /// Every name above (the gallery shows them all).
    pub const ALL: [&str; 62] = [
        HOME, FILES, APPS, ALERTS, ALERTS_OFF, MIRROR, SCREEN, SETTINGS, USB, WIFI, WIFI_OFF, PLAY,
        PAUSE, NEXT, PREVIOUS, MUSIC, CHECK, CLOSE, ADD, COPY, CLIPBOARD, SEND, SEARCH, DESKTOP,
        CAMERA, VIDEOCAM, PHONE, INFO, BATTERY, RING, LOCK, KEYBOARD, LINK, UPLOAD, DOWNLOAD,
        DELETE, MORE, PALETTE, DEVICES, LINK_OFF, FLASHLIGHT, BANK, CHAT, CALENDAR, BOLT, SPEED,
        SHIELD, STORAGE, COMMAND, ARROW_FORWARD, DEVELOPER, DARK_MODE, HUB, REPLAY_10, FORWARD_10,
        FAVORITE, THUMB_UP, THUMB_DOWN, MORE_ACROSS, VOLUME_DOWN, VOLUME_UP, VOLUME_OFF,
    ];
}

/// CSS class on every symbol label.
pub const CLASS: &str = "cg-symbol";
/// Weight used for icons (DESIGN.md: 500 for icons next to 600 labels).
pub const WEIGHT: u32 = 500;

/// The Adwaita symbolic icon used when the font is missing.
pub fn fallback_name(symbol: &str) -> &'static str {
    match symbol {
        "home" => "go-home-symbolic",
        "history" => "document-open-recent-symbolic",
        "folder_shared" => "folder-remote-symbolic",
        "upload_file" => "document-send-symbolic",
        "arrow_upward" => "go-up-symbolic",
        "arrow_downward" => "go-down-symbolic",
        "open_in_new" => "window-new-symbolic",
        "storage" => "drive-harddisk-symbolic",
        "screenshot" => "camera-photo-symbolic",
        "warning" => "dialog-warning-symbolic",
        "qr_code_2" => "view-app-grid-symbolic",
        "expand_more" => "pan-down-symbolic",
        "expand_less" => "pan-up-symbolic",
        "check_circle" => "object-select-symbolic",
        "refresh" => "view-refresh-symbolic",
        "restart_alt" => "edit-undo-symbolic",
        "sync_alt" | "swap_vert" => "object-flip-horizontal-symbolic",
        "key" => "dialog-password-symbolic",
        "folder_open" => "folder-open-symbolic",
        "folder" => "folder-symbolic",
        "apps" => "view-app-grid-symbolic",
        "notifications" => "preferences-system-notifications-symbolic",
        "notifications_off" => "notifications-disabled-symbolic",
        "notifications_active" => "preferences-system-notifications-symbolic",
        "clear_all" => "edit-clear-all-symbolic",
        "flip_to_front" => "focus-windows-symbolic",
        "visibility_off" => "view-conceal-symbolic",
        "reply" => "mail-reply-sender-symbolic",
        "security" => "security-high-symbolic",
        "cast" | "screen_share" | "videocam" => "camera-video-symbolic",
        "settings" => "emblem-system-symbolic",
        "usb" => "drive-harddisk-usb-symbolic",
        "router" | "lan" => "network-wired-symbolic",
        "wifi" => "network-wireless-symbolic",
        "wifi_off" => "network-wireless-offline-symbolic",
        "play_arrow" => "media-playback-start-symbolic",
        "pause" => "media-playback-pause-symbolic",
        "skip_next" => "media-skip-forward-symbolic",
        "skip_previous" => "media-skip-backward-symbolic",
        "music_note" => "audio-x-generic-symbolic",
        "check" => "object-select-symbolic",
        "close" => "window-close-symbolic",
        "add" => "list-add-symbolic",
        "content_copy" | "content_paste" => "edit-copy-symbolic",
        "send" | "upload" => "document-send-symbolic",
        "download" => "folder-download-symbolic",
        "search" => "system-search-symbolic",
        "desktop_windows" => "video-display-symbolic",
        "photo_camera" => "camera-photo-symbolic",
        "cameraswitch" => "camera-switch-symbolic",
        "smartphone" => "phone-symbolic",
        "info" => "dialog-information-symbolic",
        "help" => "help-about-symbolic",
        "battery_full" => "battery-full-symbolic",
        "ring_volume" => "audio-volume-high-symbolic",
        "lock" => "system-lock-screen-symbolic",
        "keyboard" => "input-keyboard-symbolic",
        "link" => "insert-link-symbolic",
        "hub" => "network-workgroup-symbolic",
        "delete" => "user-trash-symbolic",
        "more_vert" => "view-more-symbolic",
        "palette" => "applications-graphics-symbolic",
        "devices" => "computer-symbolic",
        "link_off" => "network-offline-symbolic",
        "flashlight_on" => "display-brightness-symbolic",
        "account_balance" => "bank-symbolic",
        "chat_bubble" => "chat-bubble-text-symbolic",
        "calendar_today" => "x-office-calendar-symbolic",
        "bolt" => "battery-level-100-charging-symbolic",
        "speed" => "speedometer-symbolic",
        "shield_lock" => "security-high-symbolic",
        "hard_drive" => "drive-harddisk-symbolic",
        "keyboard_command_key" => "input-keyboard-symbolic",
        "arrow_forward" => "go-next-symbolic",
        "developer_mode" => "utilities-terminal-symbolic",
        "dark_mode" => "weather-clear-night-symbolic",
        "replay_10" => "media-seek-backward-symbolic",
        "forward_10" => "media-seek-forward-symbolic",
        "favorite" => "emblem-favorite-symbolic",
        "thumb_up" => "go-up-symbolic",
        "thumb_down" => "go-down-symbolic",
        "more_horiz" => "view-more-horizontal-symbolic",
        "volume_down" => "audio-volume-low-symbolic",
        "volume_up" => "audio-volume-high-symbolic",
        "mic" => "audio-input-microphone-symbolic",
        "mic_off" => "microphone-disabled-symbolic",
        "dialpad" => "input-dialpad-symbolic",
        "headphones" => "audio-headphones-symbolic",
        "bluetooth" => "bluetooth-active-symbolic",
        "volume_off" => "audio-volume-muted-symbolic",
        "airplay" => "audio-speakers-symbolic",
        "laptop_mac" => "computer-symbolic",
        "fiber_manual_record" => "media-record-symbolic",
        "stop_circle" => "media-playback-stop-symbolic",
        "tune" => "preferences-other-symbolic",
        "sports_esports" => "input-gaming-symbolic",
        "mouse" | "touch_app" => "input-mouse-symbolic",
        "star" => "starred-symbolic",
        "person" => "avatar-default-symbolic",
        "contacts" => "x-office-address-book-symbolic",
        "auto_awesome" => "starred-symbolic",
        _ => "image-missing-symbolic",
    }
}

/// The `font-variation-settings` string for a fill level (0 outlined .. 1 filled) and size.
/// `opsz` follows the pixel size within the font's 20..48 range.
pub fn variations(fill: f64, size_px: i32) -> String {
    let fill = fill.clamp(0.0, 1.0);
    let opsz = size_px.clamp(20, 48);
    format!("FILL={fill:.3},wght={WEIGHT},GRAD=0,opsz={opsz}")
}

/// Pango attributes for a symbol label.
fn attributes(fill: f64, size_px: i32) -> pango::AttrList {
    let mut desc = pango::FontDescription::new();
    desc.set_family(fonts::SYMBOLS_FAMILY);
    desc.set_absolute_size(f64::from(size_px.max(1)) * f64::from(pango::SCALE));
    desc.set_variations(Some(&variations(fill, size_px)));
    let attrs = pango::AttrList::new();
    attrs.insert(pango::AttrFontDesc::new(&desc));
    attrs.insert(pango::AttrFontFeatures::new("liga 1"));
    // Ligatures only resolve when the whole word shapes in this font.
    attrs.insert(pango::AttrInt::new_fallback(false));
    attrs
}

/// A decorative icon (hidden from screen readers): a ligature label when Material Symbols is
/// usable, else the Adwaita symbolic fallback. Name the control, not the icon, for a11y.
pub fn icon(name: &str, size_px: i32, filled: bool) -> gtk::Widget {
    if !fonts::status().symbols {
        let img = gtk::Image::builder()
            .icon_name(fallback_name(name))
            .pixel_size(size_px)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        img.add_css_class(CLASS);
        return img.upcast();
    }
    let l = gtk::Label::builder()
        .label(name)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .xalign(0.5)
        .yalign(0.5)
        .width_request(size_px)
        .height_request(size_px)
        .build();
    l.add_css_class(CLASS);
    l.set_attributes(Some(&attributes(if filled { 1.0 } else { 0.0 }, size_px)));
    l.upcast()
}

/// Sets the fill axis (0.0 outlined .. 1.0 filled); animate it with [`super::motion`] for the
/// outlined -> filled morph. No-op on the Adwaita fallback.
pub fn set_fill(w: &gtk::Widget, fill: f64) {
    if let Some(l) = w.downcast_ref::<gtk::Label>() {
        if l.has_css_class(CLASS) {
            l.set_attributes(Some(&attributes(fill, size_of(l))));
        }
    }
}

/// Swaps the symbol, keeping size and fill.
pub fn set_symbol(w: &gtk::Widget, name: &str) {
    if let Some(l) = w.downcast_ref::<gtk::Label>() {
        l.set_label(name);
    } else if let Some(img) = w.downcast_ref::<gtk::Image>() {
        img.set_icon_name(Some(fallback_name(name)));
    }
}

/// The pixel size stored in the label's font attribute.
fn size_of(l: &gtk::Label) -> i32 {
    l.attributes()
        .and_then(|list| {
            list.attributes().into_iter().find_map(|a| {
                a.downcast_ref::<pango::AttrFontDesc>()
                    .map(|fd| fd.desc().size() / pango::SCALE)
            })
        })
        .filter(|s| *s > 0)
        .unwrap_or(super::tokens::ICON as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variation_string() {
        assert_eq!(variations(1.0, 20), "FILL=1.000,wght=500,GRAD=0,opsz=20");
        assert_eq!(variations(-3.0, 12), "FILL=0.000,wght=500,GRAD=0,opsz=20");
        assert_eq!(variations(0.5, 64), "FILL=0.500,wght=500,GRAD=0,opsz=48");
    }

    #[test]
    fn every_symbol_has_a_real_fallback() {
        for s in sym::ALL {
            assert_ne!(fallback_name(s), "image-missing-symbolic", "{s}");
            assert!(fallback_name(s).ends_with("-symbolic"));
            assert!(s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'), "{s}");
        }
    }
}
