//! In-app floating alert card: the look for live phone alerts shown inside the window when no
//! freedesktop notification daemon is running (`toasts.rs` decides which path is used). The
//! card only displays what it is given; it never logs or stores the text.

use super::controls::{icon_button, pill_button};
use super::{deco_icon, text};
use crate::design::tokens::icons;
use gtk::glib;
use gtk::prelude::*;
use std::time::Duration;

pub struct AlertCard {
    pub root: gtk::Box,
    pub app_icon: gtk::Image,
    app: gtk::Label,
    time: gtk::Label,
    title: gtk::Label,
    body: gtk::Label,
    actions: gtk::Box,
    pub dismiss: gtk::Button,
}

impl AlertCard {
    pub fn new() -> AlertCard {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
        root.add_css_class("cg-alert");
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let app_icon = deco_icon(icons::PHONE, Some(20));
        let app = text("", &["cg-alert-app"]);
        app.set_hexpand(true);
        app.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let time = text("", &["cg-alert-app", "cg-numeric"]);
        let dismiss = icon_button(icons::CLOSE, "Dismiss");
        dismiss.set_valign(gtk::Align::Center);
        header.append(&app_icon);
        header.append(&app);
        header.append(&time);
        header.append(&dismiss);
        let title = text("", &["cg-body", "cg-title-label"]);
        title.set_wrap(true);
        title.set_lines(2);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let body = text("", &["cg-body", "cg-variant"]);
        body.set_wrap(true);
        body.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        body.set_lines(3);
        body.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        actions.set_halign(gtk::Align::End);
        actions.set_visible(false);
        root.append(&header);
        root.append(&title);
        root.append(&body);
        root.append(&actions);
        AlertCard {
            root,
            app_icon,
            app,
            time,
            title,
            body,
            actions,
            dismiss,
        }
    }

    /// Sets the visible content. `time` is a short relative label from the caller.
    pub fn set_content(&self, app: &str, title: &str, body: &str, time: &str) {
        self.app.set_text(app);
        self.title.set_text(title);
        self.title.set_visible(!title.is_empty());
        self.body.set_text(body);
        self.body.set_visible(!body.is_empty());
        self.time.set_text(time);
    }

    /// Adds a pill action (e.g. "Reply", "Copy code") and returns it for `connect_clicked`.
    pub fn add_action(&self, label: &str, primary: bool) -> gtk::Button {
        let b = pill_button(label, primary);
        self.actions.append(&b);
        self.actions.set_visible(true);
        b
    }
}

impl Default for AlertCard {
    fn default() -> Self {
        Self::new()
    }
}

/// Floats `card` in the top-end corner of `overlay` with a slide-down revealer, removes it on
/// dismiss and, when `timeout` is set, after that long.
pub fn float_alert(overlay: &gtk::Overlay, card: &AlertCard, timeout: Option<Duration>) {
    let rev = gtk::Revealer::new();
    rev.set_transition_type(gtk::RevealerTransitionType::SlideDown);
    rev.set_transition_duration(crate::design::tokens::DURATION_MEDIUM_MS);
    rev.set_halign(gtk::Align::End);
    rev.set_valign(gtk::Align::Start);
    rev.set_margin_top(12);
    rev.set_margin_end(12);
    rev.set_margin_start(12);
    card.root.set_size_request(320, -1);
    rev.set_child(Some(&card.root));
    overlay.add_overlay(&rev);
    rev.set_reveal_child(true);

    let close = {
        let rev = rev.downgrade();
        let overlay = overlay.downgrade();
        move || {
            let (Some(rev), Some(overlay)) = (rev.upgrade(), overlay.upgrade()) else {
                return;
            };
            if rev.parent().is_none() {
                return;
            }
            rev.set_reveal_child(false);
            let delay = Duration::from_millis(u64::from(rev.transition_duration()));
            glib::timeout_add_local_once(delay, move || {
                if rev.parent().is_some() {
                    overlay.remove_overlay(&rev);
                }
            });
        }
    };
    let c = close.clone();
    card.dismiss.connect_clicked(move |_| c());
    if let Some(t) = timeout {
        glib::timeout_add_local_once(t, close);
    }
}
