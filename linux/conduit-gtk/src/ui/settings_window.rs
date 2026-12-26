//! Settings in a window of its own, as in the Mac app: Ctrl+comma, the gear on Home, or any "How to
//! fix". It is built once and only hidden on close, so what it shows keeps following the phone.

use crate::design::widgets::shell::HEADER_H;
use crate::design::{self, AmbientLayer};
use crate::ui::{settings, Ctx};
use adw::prelude::*;
use std::cell::RefCell;

thread_local!(static WINDOW: RefCell<Option<adw::Window>> = const { RefCell::new(None) });

/// The window, once it was opened.
pub fn existing() -> Option<adw::Window> {
    WINDOW.with(|w| w.borrow().clone())
}

pub fn present(ctx: &Ctx) {
    let win = existing().unwrap_or_else(|| {
        let w = build(ctx);
        WINDOW.with(|slot| slot.replace(Some(w.clone())));
        w
    });
    win.present();
}

fn build(ctx: &Ctx) -> adw::Window {
    let win = adw::Window::builder()
        .application(&ctx.app)
        .title("Conduit Settings")
        .default_width(980)
        .default_height(740)
        .hide_on_close(true)
        .build();
    win.set_size_request(360, 480);
    design::style_window(&win);
    crate::ui::window::follow_contrast(&win);

    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    head.add_css_class("cg-head");
    head.set_size_request(-1, HEADER_H);
    let gap = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    gap.set_hexpand(true);
    head.append(&gap);
    let controls = gtk::WindowControls::new(gtk::PackType::End);
    controls.set_valign(gtk::Align::Center);
    head.append(&controls);
    let handle = gtk::WindowHandle::new();
    handle.set_child(Some(&head));

    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&handle);
    col.append(&settings::build(ctx));
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&col));
    ctx.toasts.set_overlay(&toasts);
    win.set_content(Some(&AmbientLayer::wrap(&toasts)));

    let keys = gtk::ShortcutController::new();
    keys.set_scope(gtk::ShortcutScope::Managed);
    for k in ["Escape", "<Control>w"] {
        keys.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string(k),
            Some(gtk::NamedAction::new("window.close")),
        ));
    }
    win.add_controller(keys);
    win
}
