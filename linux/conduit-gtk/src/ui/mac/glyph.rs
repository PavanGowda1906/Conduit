//! The line icon for each symbol name of the old look, for widgets that both looks share.

use crate::design::icon::{self, sym};
use crate::design::mac::{self, ic, Tint};
use gtk::prelude::*;

/// The icon that says the same as `symbol`.
pub fn path(symbol: &str) -> &'static str {
    match symbol {
        sym::HOME => ic::HOME,
        sym::FILES => ic::FOLDER,
        sym::APPS => ic::APPS,
        sym::ALERTS | sym::ALERTS_OFF => ic::BELL,
        sym::MIRROR | sym::SCREEN | sym::PHONE | sym::DEVICES => ic::PHONE,
        sym::SETTINGS => ic::SETTINGS,
        sym::USB => ic::USB,
        sym::WIFI | sym::WIFI_OFF => ic::WIFI,
        sym::CHECK => ic::CHECK,
        sym::CLOSE => ic::CLOSE,
        sym::ADD => ic::PLUS,
        sym::COPY => ic::COPY,
        sym::CLIPBOARD => ic::CLIPBOARD,
        sym::SEND => ic::SEND,
        sym::SEARCH => ic::SEARCH,
        sym::DESKTOP => ic::DESKTOP,
        sym::CAMERA | sym::VIDEOCAM => ic::CAMERA,
        sym::RING => ic::RING,
        sym::LOCK => ic::LOCK,
        sym::KEYBOARD => ic::KEYBOARD,
        sym::LINK => ic::LINK,
        sym::LINK_OFF => ic::LOGOUT,
        sym::UPLOAD => ic::UP,
        sym::DOWNLOAD => ic::DOWNLOAD,
        sym::DELETE => ic::TRASH,
        sym::MORE => ic::MORE,
        sym::SHIELD => ic::SHIELD,
        sym::MUSIC => ic::MUSIC,
        "photo_library" => ic::PHOTO,
        "edit" => ic::EDIT,
        "refresh" => ic::ROTATE,
        "call" | "call_end" => ic::CALL,
        "person" => ic::PERSON,
        "star" => ic::STAR,
        "error" => ic::WARN,
        "timer_off" => ic::CLOCK,
        _ => ic::INFO,
    }
}

/// `symbol` in the look that runs; grey in the new one.
pub fn icon(symbol: &str, px: i32, filled: bool) -> gtk::Widget {
    if mac::enabled() {
        mac::tinted(path(symbol), px, Tint::Muted).upcast()
    } else {
        icon::icon(symbol, px, filled)
    }
}

/// The same in the colour of the text around it.
pub fn plain(symbol: &str, px: i32, filled: bool) -> gtk::Widget {
    if mac::enabled() {
        mac::icon(path(symbol), px).upcast()
    } else {
        icon::icon(symbol, px, filled)
    }
}

/// Changes an [`icon`].
pub fn set(w: &gtk::Widget, symbol: &str) {
    match w.downcast_ref::<mac::Icon>() {
        Some(i) => i.set_path(path(symbol)),
        None => icon::set_symbol(w, symbol),
    }
}
