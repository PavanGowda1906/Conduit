//! The shell's look: one stylesheet (`pc-*`) resolved from the Lens tokens, and small builders the
//! parts share. The shell is dark in every theme, like a full-screen desktop over live pictures;
//! its accent and neutrals follow the app's.

use super::model::monogram;
use crate::design::glass::GlassLevel;
use crate::design::tokens::{LensTokens, Rgba};
use crate::theme::color::Rgb;
use crate::theme::roles::{roles_from_seed, MonetPreset};
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};

/// The taskbar's height (logical). A multiple of 4 is a whole number of pixels at every quarter scale.
pub const BAR_HEIGHT: i32 = 48;
/// The title bar's height in a window (the stylesheet has it too).
#[cfg(test)]
pub const TITLE_HEIGHT: i32 = 36;
/// Space between a panel and the edges of the display.
pub const EDGE: i32 = 8;

#[derive(Clone, Copy)]
struct Palette {
    bar: Rgb,
    panel: Rgb,
    t_ink: Rgb,
    ink: Rgb,
    muted: Rgb,
    faint: Rgb,
    accent: Rgb,
    on_accent: Rgb,
    error: Rgb,
    base: Rgb,
}

fn palette() -> Palette {
    let roles = crate::design::store().map(|s| s.roles()).unwrap_or_else(|| MonetPreset::PixelBlue.roles(true));
    let dark = if roles.is_dark { roles } else { roles_from_seed(roles.seed, true) };
    let t = LensTokens::new(&dark, GlassLevel::Solid);
    Palette {
        bar: t.base.mix(Rgb::WHITE, 0.025),
        panel: t.base.mix(Rgb::WHITE, 0.062),
        t_ink: t.ink_strong,
        ink: t.ink_body,
        muted: t.ink_muted,
        faint: t.ink_faint,
        accent: t.accent,
        on_accent: t.on_accent,
        error: t.error,
        base: t.base,
    }
}

thread_local! {
    static PROVIDER: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
    static BAR: Cell<Option<gdk::RGBA>> = const { Cell::new(None) };
}

fn rgba(c: Rgb) -> gdk::RGBA {
    gdk::RGBA::new(c.r as f32, c.g as f32, c.b as f32, 1.0)
}

/// The taskbar's colour.
pub fn bar_rgba() -> gdk::RGBA {
    BAR.with(|b| b.get()).unwrap_or_else(|| rgba(palette().bar))
}

/// Installs the stylesheet (once) and keeps it on the current theme.
pub fn install() {
    if PROVIDER.with(|p| p.borrow().is_some()) {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 6);
    PROVIDER.with(|p| *p.borrow_mut() = Some(provider));
    load();
    if let Some(s) = crate::design::store() {
        s.connect_changed(load);
    }
}

fn load() {
    let p = palette();
    BAR.with(|b| b.set(Some(rgba(p.bar))));
    PROVIDER.with(|cell| {
        if let Some(provider) = &*cell.borrow() {
            provider.load_from_string(&stylesheet(&p));
        }
    });
}

fn stylesheet(p: &Palette) -> String {
    let w = |a: f64| Rgba::new(Rgb::WHITE, a).css();
    let vars = [
        ("bar", p.bar.hex()),
        ("panel", p.panel.hex()),
        ("base", p.base.hex()),
        ("strong", p.t_ink.hex()),
        ("ink", p.ink.hex()),
        ("muted", p.muted.hex()),
        ("faint", p.faint.hex()),
        ("on_accent", p.on_accent.hex()),
        ("accent_soft", Rgba::new(p.accent, 0.18).css()),
        ("accent_hover", p.accent.mix(Rgb::WHITE, 0.18).hex()),
        ("accent_line", Rgba::new(p.accent, 0.75).css()),
        ("accent", p.accent.hex()),
        ("error_soft", Rgba::new(p.error, 0.16).css()),
        ("error", p.error.hex()),
        ("w04", w(0.045)),
        ("w08", w(0.08)),
        ("w12", w(0.12)),
        ("w16", w(0.17)),
        ("w30", w(0.34)),
        ("font", crate::design::fonts::ui_stack()),
    ];
    let mut css = [CSS, super::shortcut_sheet::CSS, super::osd::CSS].concat();
    for (k, v) in vars {
        css = css.replace(&format!("${k}$"), &v);
    }
    css
}

const CSS: &str = r#"
@keyframes pc-rise { from { opacity: 0; transform: translateY(10px); } to { opacity: 1; transform: none; } }
@keyframes pc-fade { from { opacity: 0; } to { opacity: 1; } }
@keyframes pc-pulse { 0% { opacity: 1; } 50% { opacity: 0.35; } 100% { opacity: 1; } }

window.pc-window { background-color: $base$; color: $ink$; font-family: $font$; font-size: 13px; font-weight: 450; }
window.pc-window tooltip, .pc-window tooltip.background { background-color: $panel$; color: $strong$; border-radius: 8px; }

/* Buttons share one reset; each kind adds only what differs. */
button.pc-b, .pc-panel button, .pc-menu button { background: none; background-image: none; border: none; box-shadow: none; outline: none; min-height: 0; min-width: 0; padding: 0; margin: 0; color: inherit; font-weight: inherit; border-radius: 8px; transition: background-color 90ms ease-out; -gtk-icon-shadow: none; text-shadow: none; }
button.pc-b:hover { background-color: $w08$; }
button.pc-b:active, button.pc-b.pc-open { background-color: $w16$; }
button.pc-b:focus-visible, .pc-panel button:focus-visible, .pc-menu button:focus-visible { box-shadow: inset 0 0 0 2px $accent$; }
button.pc-b:disabled { opacity: 0.4; }

.pc-title { background-color: $bar$; min-height: 36px; padding: 0 6px 0 14px; color: $muted$; font-size: 12.5px; font-weight: 600; }
.pc-title:backdrop { color: $faint$; }
.pc-title windowcontrols button { min-width: 28px; min-height: 28px; padding: 0; margin: 0 1px; color: $ink$; border-radius: 8px; background: none; }
.pc-title windowcontrols button:hover { background-color: $w12$; }
.pc-title windowcontrols button > image { background: none; padding: 0; min-width: 16px; min-height: 16px; box-shadow: none; }

.pc-bar { background-color: $bar$; color: $ink$; min-height: 48px; padding: 0 6px; }
.pc-bar button.pc-icon { min-width: 38px; min-height: 38px; }
.pc-bar button.pc-start { color: $accent$; }
.pc-bar button.pc-tray { padding: 0 9px; min-height: 38px; }
.pc-bar .pc-layouts { background-color: $w08$; border-radius: 999px; padding: 4px; }
.pc-bar .pc-layouts button { min-width: 28px; min-height: 24px; border-radius: 999px; color: $muted$; }
.pc-bar .pc-layouts button.pc-on { background-color: $accent$; color: $on_accent$; }
.pc-bar .pc-num { font-weight: 600; font-size: 13px; color: $strong$; font-feature-settings: "tnum"; }
.pc-bar .pc-date { font-size: 11px; color: $muted$; font-feature-settings: "tnum"; }
.pc-bar .pc-lost { color: $error$; }
.pc-bar button.pc-released { color: $on_accent$; background-color: $accent$; padding: 0 10px; font-weight: 600; font-size: 12px; }
.pc-bar button.pc-released:hover { background-color: $accent_hover$; }
.pc-badge { background-color: $accent$; color: $on_accent$; border-radius: 999px; font-size: 10px; font-weight: 700; min-width: 9px; min-height: 15px; padding: 0 3px; box-shadow: 0 0 0 2px $bar$; font-feature-settings: "tnum"; }
button.pc-dock { min-width: 44px; min-height: 42px; border-radius: 10px; }
button.pc-dock.pc-focused { background-color: $w12$; }
button.pc-dock.pc-focused:hover { background-color: $w16$; }
button.pc-dock.pc-min .pc-face { opacity: 0.68; }
button.pc-dock.pc-starting .pc-face { animation: pc-pulse 900ms ease-in-out infinite; }
.pc-ind { min-height: 3px; min-width: 0; border-radius: 2px; background-color: transparent; transition: min-width 140ms ease-out, background-color 140ms ease-out; }
.pc-ind.pc-running { min-width: 5px; background-color: $w30$; }
.pc-ind.pc-focused { min-width: 16px; background-color: $accent$; }
.pc-ind.pc-many { min-width: 10px; }
.pc-ind.pc-many.pc-focused { min-width: 16px; }

.pc-mono { border-radius: 24%; background-color: $accent_soft$; color: $accent$; font-weight: 700; }

/* Panels */
.pc-panel { background-color: $panel$; color: $ink$; border-radius: 16px; box-shadow: 0 0 0 1px $w08$, 0 2px 6px rgba(0, 0, 0, 0.30), 0 18px 44px rgba(0, 0, 0, 0.46); animation: pc-rise 130ms cubic-bezier(0.2, 0.9, 0.3, 1); }
.pc-panel button:hover { background-color: $w08$; }
.pc-panel button:active { background-color: $w12$; }
.pc-h { font-size: 15px; font-weight: 650; color: $strong$; }
.pc-strong { color: $strong$; font-weight: 600; }
.pc-section { font-size: 12px; font-weight: 600; color: $muted$; }
.pc-muted { color: $muted$; }
.pc-small { font-size: 12px; }
.pc-line { min-height: 1px; min-width: 1px; background-color: $w08$; }
.pc-panel button.pc-pill, button.pc-b.pc-pill { border-radius: 999px; padding: 6px 14px; background-color: $w08$; color: $strong$; font-weight: 600; font-size: 12.5px; }
.pc-panel button.pc-pill:hover, button.pc-b.pc-pill:hover { background-color: $w16$; }
.pc-panel button.pc-pill.pc-main, button.pc-b.pc-pill.pc-main { background-color: $accent$; color: $on_accent$; }
.pc-panel button.pc-pill.pc-main:hover, button.pc-b.pc-pill.pc-main:hover { background-color: $accent_hover$; }
.pc-panel button.pc-pill.pc-warn { background-color: $error_soft$; color: $error$; }
.pc-panel button.pc-icon { min-width: 32px; min-height: 32px; border-radius: 9px; color: $ink$; }
.pc-panel button.pc-icon.pc-warn { color: $error$; }

/* Launcher */
.pc-search { min-height: 40px; border-radius: 10px; background-color: $w04$; background-image: none; color: $strong$; border: none; box-shadow: inset 0 0 0 1px $w08$; outline: none; padding: 0 12px; font-size: 14px; caret-color: $accent$; }
.pc-search:focus-within { box-shadow: inset 0 0 0 2px $accent_line$; }
.pc-search text > placeholder { color: $faint$; }
.pc-search image { color: $muted$; }
.pc-nav button { padding: 0 10px; min-height: 30px; border-radius: 8px; font-size: 12.5px; color: $ink$; }
.pc-nav button.pc-on { background-color: $accent_soft$; color: $accent$; font-weight: 600; }
.pc-panel gridview, .pc-panel listview { background: none; color: inherit; }
.pc-panel gridview > child, .pc-panel listview > row { background: none; border-radius: 12px; padding: 0; margin: 0; outline: none; transition: background-color 90ms ease-out; }
.pc-panel gridview > child:hover, .pc-panel listview > row:hover { background-color: $w08$; }
.pc-panel gridview > child:active, .pc-panel listview > row:active { background-color: $w12$; }
.pc-panel gridview > child:focus-visible { box-shadow: inset 0 0 0 2px $accent$; background-color: $w04$; }
.pc-panel gridview > child:selected { color: inherit; }
.pc-panel listview > row:selected { background-color: $accent_soft$; color: inherit; }
.pc-app { padding: 12px 6px 10px 6px; }
.pc-app label.pc-name { font-size: 12.5px; color: $ink$; }
.pc-panel button.pc-recent { padding: 0; border-radius: 12px; }
.pc-hit { padding: 7px 10px; }
.pc-hit label.pc-name { font-size: 14px; color: $strong$; }
.pc-panel scrollbar { background: none; border: none; }
.pc-panel scrollbar slider { background-color: $w30$; min-width: 5px; min-height: 40px; margin: 2px; border: none; border-radius: 99px; }

/* Quick Settings */
.pc-panel button.pc-tile { border-radius: 12px; background-color: $w08$; padding: 0 12px; min-height: 54px; }
.pc-panel button.pc-tile:hover { background-color: $w12$; }
.pc-panel button.pc-tile.pc-on { background-color: $accent$; color: $on_accent$; }
.pc-panel button.pc-tile.pc-on:hover { background-color: $accent_hover$; }
.pc-panel button.pc-tile:disabled { opacity: 0.8; }
.pc-panel button.pc-tile.pc-busy .pc-face { animation: pc-pulse 900ms ease-in-out infinite; }
.pc-tile .pc-tt { font-weight: 600; font-size: 13px; }
.pc-tile .pc-ts { font-size: 11.5px; opacity: 0.76; }
.pc-panel button.pc-act { border-radius: 12px; background-color: $w04$; min-height: 58px; font-size: 12px; font-weight: 550; }
.pc-panel button.pc-act:hover { background-color: $w12$; }
.pc-panel button.pc-act:disabled { opacity: 0.5; }
.pc-panel button.pc-act.pc-busy .pc-face { animation: pc-pulse 900ms ease-in-out infinite; }
.pc-playing { border-radius: 999px; background-color: $w08$; padding: 5px 8px 5px 5px; }
.pc-playing button.pc-play { border-radius: 999px; background-color: $accent$; color: $on_accent$; min-width: 38px; min-height: 38px; }
.pc-playing button.pc-play:disabled { background-color: $w08$; color: $muted$; }
.pc-panel button.pc-act.pc-on { background-color: $accent_soft$; color: $accent$; }
.pc-panel scale { padding: 0; min-height: 28px; }
.pc-panel scale > trough { background-color: $w12$; min-height: 6px; border-radius: 3px; border: none; outline: none; box-shadow: none; }
.pc-panel scale > trough > highlight { background-color: $accent$; border-radius: 3px; min-height: 6px; border: none; }
.pc-panel scale > trough > slider { background-color: $strong$; background-image: none; border: none; min-width: 16px; min-height: 16px; margin: -5px; border-radius: 999px; box-shadow: 0 1px 3px rgba(0, 0, 0, 0.4); }
.pc-panel scale:focus-visible > trough > slider { box-shadow: 0 0 0 3px $accent_line$; }
.pc-panel scale:disabled { opacity: 0.35; }
.pc-panel button.pc-swatch, .pc-menu button.pc-swatch { min-width: 36px; min-height: 24px; border-radius: 8px; padding: 2px; }
.pc-panel button.pc-swatch.pc-on, .pc-menu button.pc-swatch.pc-on { box-shadow: 0 0 0 2px $accent$; }
.pc-panel switch { min-width: 42px; min-height: 24px; background-color: $w16$; border: none; border-radius: 99px; outline: none; }
.pc-panel switch:checked { background-color: $accent$; }
.pc-panel switch:focus-visible { box-shadow: 0 0 0 2px $panel$, 0 0 0 4px $accent$; }
.pc-panel switch > slider { min-width: 18px; min-height: 18px; margin: 3px; background-color: $strong$; border-radius: 99px; box-shadow: none; }
.pc-panel switch:checked > slider { background-color: $on_accent$; }

/* Notifications and calendar */
.pc-note { padding: 10px 8px 12px 12px; border-radius: 12px; }
.pc-note:hover { background-color: $w04$; }
.pc-note .pc-nt { font-weight: 600; color: $strong$; }
.pc-note .pc-body { color: $ink$; }
.pc-note button.pc-chip { border-radius: 8px; padding: 4px 10px; background-color: $w08$; color: $accent$; font-size: 12.5px; font-weight: 600; }
.pc-note button.pc-chip:hover { background-color: $w16$; }
.pc-panel .pc-note button.pc-icon { min-width: 24px; min-height: 24px; border-radius: 7px; color: $muted$; }
.pc-note entry { min-height: 32px; border-radius: 8px; background-color: $w04$; color: $strong$; border: none; box-shadow: inset 0 0 0 1px $w12$; outline: none; padding: 0 10px; }
.pc-note entry:focus-within { box-shadow: inset 0 0 0 2px $accent_line$; }
.pc-note.pc-waiting button, .pc-note.pc-waiting entry { opacity: 0.55; }
.pc-panel .pc-error { color: $error$; }
.pc-old { background-color: $w08$; color: $muted$; border-radius: 10px; padding: 8px 12px; }
.pc-popup { padding: 4px; }
.pc-day { min-width: 34px; min-height: 30px; font-size: 12.5px; font-feature-settings: "tnum"; border-radius: 999px; }
.pc-day.pc-out { color: $faint$; opacity: 0.55; }
.pc-day.pc-today { background-color: $accent$; color: $on_accent$; font-weight: 700; }
.pc-weekday { font-size: 11.5px; font-weight: 600; color: $faint$; }

/* Task view */
.pc-desk { background-color: $base$; }
.pc-tasks { background-color: $base$; animation: pc-fade 110ms ease-out; }
.pc-tasks.pc-switcher { background-color: rgba(0, 0, 0, 0.34); }
.pc-switch-card { background-color: $panel$; border-radius: 18px; padding: 16px; box-shadow: 0 0 0 1px $w08$, 0 18px 44px rgba(0, 0, 0, 0.5); }
.pc-task { border-radius: 14px; padding: 8px; box-shadow: inset 0 0 0 2px transparent; transition: background-color 90ms ease-out; }
.pc-task:hover { background-color: $w08$; }
.pc-task.pc-sel { background-color: $w08$; box-shadow: inset 0 0 0 2px $accent$; }
.pc-task .pc-name { font-size: 12.5px; font-weight: 600; color: $strong$; }
.pc-shot { border-radius: 8px; background-color: $w08$; }
.pc-task.pc-min .pc-shot { opacity: 0.6; }

/* Menus */
popover.pc-menu > contents { background-color: $panel$; color: $ink$; border-radius: 12px; border: none; padding: 5px; box-shadow: 0 0 0 1px $w12$, 0 8px 24px rgba(0, 0, 0, 0.42); }
popover.pc-menu > arrow { background: none; border: none; }
.pc-menu button { padding: 0 12px 0 10px; min-height: 32px; font-size: 13px; }
.pc-menu button:hover, .pc-menu button:focus { background-color: $w08$; }
.pc-menu button.pc-warn { color: $error$; }
.pc-menu button.pc-layout { padding: 8px; border-radius: 10px; font-size: 12px; }
.pc-menu button.pc-layout.pc-on { color: $accent$; font-weight: 600; background-color: $accent_soft$; }

/* Desktop */
.pc-app { padding: 8px 4px 6px 4px; border-radius: 12px; border: 1px solid transparent; }
.pc-app:hover { background-color: rgba(255, 255, 255, 0.10); }
.pc-app:active, .pc-app.pc-lifted { background-color: rgba(255, 255, 255, 0.18); }
.pc-app label.pc-name { color: #ffffff; font-size: 12px; font-weight: 550; text-shadow: 0 1px 3px rgba(0, 0, 0, 0.85), 0 0 1px rgba(0, 0, 0, 0.7); }
.pc-snap { background-color: $accent_soft$; border: 2px solid $accent_line$; border-radius: 14px; animation: pc-fade 90ms ease-out; }

/* Messages, hint, question */
.pc-toast { background-color: $panel$; color: $strong$; border-radius: 12px; padding: 0 6px 0 14px; min-height: 40px; font-weight: 500; box-shadow: 0 0 0 1px $w12$, 0 10px 28px rgba(0, 0, 0, 0.42); animation: pc-rise 140ms ease-out; }
.pc-toast.pc-problem .pc-face { color: $error$; }
.pc-toast .pc-face { color: $accent$; }
.pc-key { background-color: $w12$; border-radius: 6px; padding: 2px 7px; font-size: 12px; font-weight: 600; color: $strong$; }
.pc-dim { background-color: rgba(0, 0, 0, 0.52); animation: pc-fade 110ms ease-out; }

/* Start and stop */
.pc-splash.pc-splash-over { background-color: rgba(8, 9, 12, 0.66); }
.pc-splash-title { font-size: 28px; font-weight: 650; letter-spacing: -0.018em; color: #ffffff; }
.pc-splash-line { font-size: 14.5px; color: rgba(255, 255, 255, 0.80); }
.pc-splash progressbar > trough { background-color: rgba(255, 255, 255, 0.20); min-height: 4px; border-radius: 2px; border: none; }
.pc-splash progressbar > trough > progress { background-color: #ffffff; background-image: none; min-height: 4px; border-radius: 2px; border: none; }
.pc-splash button.pc-quiet { background-color: rgba(255, 255, 255, 0.14); color: #ffffff; border-radius: 999px; padding: 8px 20px; font-weight: 600; }
.pc-splash button.pc-quiet:hover { background-color: rgba(255, 255, 255, 0.24); }
.pc-splash button.pc-solid { background-color: #ffffff; color: #14161b; border-radius: 999px; padding: 8px 20px; font-weight: 600; }
.pc-splash button.pc-solid:hover { background-color: rgba(255, 255, 255, 0.88); }
"#;

// MARK: Builders

pub fn glyph(symbol: &str, px: i32) -> gtk::Widget {
    crate::ui::pcmode::glyph(symbol, px)
}

pub fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

/// A single line that ends in an ellipsis.
pub fn line(text: &str, classes: &[&str]) -> gtk::Label {
    let l = label(text, classes);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    l
}

pub fn row(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}

pub fn column(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

pub fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        w.add_css_class(class);
    } else {
        w.remove_css_class(class);
    }
}

pub fn name_for_a11y(w: &impl IsA<gtk::Accessible>, name: &str) {
    w.update_property(&[gtk::accessible::Property::Label(name)]);
}

/// A flat button around `child`. A click leaves the keyboard where it is (on the phone's display).
pub fn button(child: &impl IsA<gtk::Widget>, name: &str, classes: &[&str]) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("pc-b");
    for c in classes {
        b.add_css_class(c);
    }
    b.set_child(Some(child));
    b.set_focus_on_click(false);
    name_for_a11y(&b, name);
    b
}

/// A square icon button with a tooltip.
pub fn icon_button(symbol: &str, name: &str, px: i32) -> gtk::Button {
    let b = button(&glyph(symbol, px), name, &["pc-icon"]);
    b.set_valign(gtk::Align::Center);
    b.set_tooltip_text(Some(name));
    b
}

pub fn pill(text: &str, extra: &[&str]) -> gtk::Button {
    let b = button(&gtk::Label::new(Some(text)), text, &["pc-pill"]);
    for c in extra {
        b.add_css_class(c);
    }
    b.set_valign(gtk::Align::Center);
    b
}

/// The stand-in for a missing icon: the label's first letter.
fn monogram_tile(label: &str, px: i32) -> gtk::Label {
    let l = gtk::Label::new(Some(&monogram(label)));
    l.add_css_class("pc-mono");
    let attrs = gtk::pango::AttrList::new();
    attrs.insert(gtk::pango::AttrSize::new_size_absolute((f64::from(px) * 0.46) as i32 * gtk::pango::SCALE));
    l.set_attributes(Some(&attrs));
    l.set_size_request(px, px);
    l
}

/// An app's icon: its texture, or its first letter on a tile.
pub fn app_icon(label: &str, texture: Option<&gdk::Texture>, px: i32) -> gtk::Widget {
    let w: gtk::Widget = match texture {
        Some(t) => {
            let i = gtk::Image::from_paintable(Some(t));
            i.set_pixel_size(px);
            i.upcast()
        }
        None => monogram_tile(label, px).upcast(),
    };
    w.set_halign(gtk::Align::Center);
    w.set_valign(gtk::Align::Center);
    w.add_css_class("pc-face");
    w.set_can_target(false);
    w
}

pub fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

/// A panel without anything to focus takes the keyboard itself, or keys would go on to the phone.
pub fn hold_focus(panel: &gtk::Box) {
    panel.set_focusable(true);
    panel.grab_focus();
}

/// One line of a menu.
pub struct MenuItem {
    pub symbol: &'static str,
    pub text: String,
    pub warn: bool,
    pub run: Box<dyn Fn()>,
}

pub fn item(symbol: &'static str, text: &str, run: impl Fn() + 'static) -> MenuItem {
    MenuItem { symbol, text: text.to_owned(), warn: false, run: Box::new(run) }
}

/// An empty menu popover on `parent` that removes itself once closed, then runs `closed`.
pub fn popover(parent: &impl IsA<gtk::Widget>, at: Option<(f64, f64)>, closed: impl Fn() + 'static) -> gtk::Popover {
    let pop = gtk::Popover::new();
    pop.add_css_class("pc-menu");
    pop.set_has_arrow(false);
    pop.set_parent(parent);
    pop.set_position(gtk::PositionType::Top);
    match at {
        Some((x, y)) => {
            pop.set_position(gtk::PositionType::Bottom);
            pop.set_halign(gtk::Align::Start);
            pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        }
        None => pop.set_offset(0, -6),
    }
    pop.connect_closed(move |p| {
        closed();
        // Not inside the signal: the click that closed it may still be running.
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    // The parent (an app that just closed) may go first.
    let weak = pop.downgrade();
    parent.connect_destroy(move |_| {
        if let Some(p) = weak.upgrade() {
            p.unparent();
        }
    });
    pop
}

/// Opens a menu; `None` is a separator.
pub fn menu(parent: &impl IsA<gtk::Widget>, at: Option<(f64, f64)>, items: Vec<Option<MenuItem>>, closed: impl Fn() + 'static) {
    menu_with(parent, at, items, None, closed);
}

/// A menu that ends with `extra`.
pub fn menu_with(
    parent: &impl IsA<gtk::Widget>,
    at: Option<(f64, f64)>,
    items: Vec<Option<MenuItem>>,
    extra: Option<&gtk::Widget>,
    closed: impl Fn() + 'static,
) {
    let pop = popover(parent, at, closed);
    let col = column(0);
    for i in items {
        let Some(i) = i else {
            let s = row(0);
            s.add_css_class("pc-line");
            s.set_margin_top(4);
            s.set_margin_bottom(4);
            col.append(&s);
            continue;
        };
        let r = row(10);
        r.append(&glyph(i.symbol, 18));
        r.append(&label(&i.text, &[]));
        let b = button(&r, &i.text, &[]);
        set_class(&b, "pc-warn", i.warn);
        let weak = pop.downgrade();
        let run = i.run;
        b.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.popdown();
            }
            run();
        });
        col.append(&b);
    }
    if let Some(w) = extra {
        col.append(w);
    }
    pop.set_child(Some(&col));
    pop.popup();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_placeholder_is_filled_and_text_is_readable() {
        let p = palette();
        assert!(!stylesheet(&p).contains('$'), "an unknown placeholder is left");
        for (ink, on) in [(p.ink, p.panel), (p.muted, p.panel), (p.t_ink, p.bar), (p.muted, p.bar), (p.on_accent, p.accent)] {
            let (a, b) = (ink.luminance().max(on.luminance()), ink.luminance().min(on.luminance()));
            assert!((a + 0.05) / (b + 0.05) >= 4.5, "{} on {}", ink.hex(), on.hex());
        }
        assert_eq!(BAR_HEIGHT % 4, 0);
        assert_eq!(TITLE_HEIGHT % 4, 0);
    }
}
