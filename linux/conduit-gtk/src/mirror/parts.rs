//! What the cards of the Mirror & Camera page are made of (the Mac's `MirrorCameraView.swift`): the
//! card with its head, captions, chips, and rows with a switch. PC Mode's card uses them too.

use super::popovers::{wrapped, Choices};
use crate::design::icon;
use crate::design::widgets::controls::pixel_switch;
use crate::design::widgets::{pixel, set_accessible_label, text};
use crate::design::GlassSurface;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A card of the page, and the column in it.
pub(crate) fn card() -> (GlassSurface, gtk::Box) {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 16);
    col.add_css_class("mp-card");
    (pixel::card(&col, 28.0), col)
}

/// The symbol a card begins with, in its tile.
pub(super) fn tile(symbol: &str) -> (gtk::CenterBox, gtk::Widget) {
    let tile = gtk::CenterBox::new();
    tile.add_css_class("mp-tile");
    tile.set_size_request(44, 44);
    tile.set_valign(gtk::Align::Start);
    let icon = icon::icon(symbol, 22, false);
    icon.set_halign(gtk::Align::Center);
    icon.set_valign(gtk::Align::Center);
    tile.set_center_widget(Some(&icon));
    (tile, icon)
}

/// The head of a card: a symbol, the name, how it stands, and a word while it runs.
pub(crate) struct Head {
    pub root: gtk::Box,
    icon: gtk::Widget,
    words: gtk::Box,
    line: gtk::Label,
    badge: gtk::Label,
}

impl Head {
    pub fn new(symbol: &str, title: &str) -> Head {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let (tile, icon) = tile(symbol);
        let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
        words.set_valign(gtk::Align::Center);
        let name = wrapped(title, &["cg-title", "cg-ink"]);
        name.set_accessible_role(gtk::AccessibleRole::Heading);
        let line = wrapped("", &["cg-caption", "cg-ink-muted", "cm-tnum"]);
        words.append(&name);
        words.append(&line);
        let badge = text("", &["px-route"]);
        badge.set_valign(gtk::Align::Center);
        badge.set_visible(false);
        root.append(&tile);
        root.append(&words);
        root.append(&badge);
        Head { root, icon, words, line, badge }
    }

    /// One more line under the others.
    pub fn append(&self, line: &impl IsA<gtk::Widget>) {
        self.words.append(line);
    }

    /// `badge`: what it is doing, while it runs. `problem`: the line says what went wrong.
    pub fn set(&self, line: &str, badge: Option<&str>, problem: bool) {
        self.line.set_text(line);
        pixel::toggle_class(&self.line, "px-warn", problem);
        self.badge.set_text(badge.unwrap_or(""));
        self.badge.set_visible(badge.is_some());
        icon::set_fill(&self.icon, if badge.is_some() { 1.0 } else { 0.0 });
    }
}

/// A small heading, and what it is about under it.
pub(crate) fn section(name: &str, content: &impl IsA<gtk::Widget>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 8);
    b.append(&caption(name));
    b.append(content);
    b
}

pub(crate) fn caption(name: &str) -> gtk::Label {
    wrapped(name, &["cg-caption", "mp-caption"])
}

/// A quiet line that explains.
pub(crate) fn hint(s: &str) -> gtk::Label {
    wrapped(s, &["cg-caption", "cg-ink-muted"])
}

/// A box within a card.
pub(crate) fn well(content: &impl IsA<gtk::Widget>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    b.add_css_class("mp-well");
    b.append(content);
    b
}

/// Chips to pick one from. The list may change.
pub(crate) struct ChipList {
    pub root: gtk::Box,
    name: &'static str,
    now: RefCell<Option<(Vec<String>, Choices)>>,
    changed: Rc<dyn Fn(usize)>,
}

impl ChipList {
    pub fn new(name: &'static str, changed: impl Fn(usize) + 'static) -> ChipList {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        ChipList { root, name, now: RefCell::new(None), changed: Rc::new(changed) }
    }

    /// Follows the model without reporting a change. `None` selects nothing.
    pub fn set<S: AsRef<str>>(&self, labels: &[S], at: Option<usize>) {
        let mut now = self.now.borrow_mut();
        let same = now.as_ref().is_some_and(|(l, _)| l.iter().map(String::as_str).eq(labels.iter().map(AsRef::as_ref)));
        if !same {
            while let Some(w) = self.root.first_child() {
                self.root.remove(&w);
            }
            let labels: Vec<String> = labels.iter().map(|l| l.as_ref().to_owned()).collect();
            let f = Rc::clone(&self.changed);
            let chips = Choices::chips(&labels, self.name, move |i| f(i));
            self.root.append(&chips.root);
            *now = Some((labels, chips));
        }
        if let Some((_, chips)) = &*now {
            chips.set(at);
        }
    }
}

/// Symbol, title and a second line, for a row of a [`pixel::group`]; the label is that line.
pub(crate) fn row_line(symbol: &str, title: &str, detail: &str) -> (gtk::Box, gtk::Label) {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let (circle, _) = pixel::circle(symbol, 36, 18, false);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    col.set_valign(gtk::Align::Center);
    col.append(&wrapped(title, &["cg-row-title", "cg-ink"]));
    let d = hint(detail);
    d.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    d.set_visible(!detail.is_empty());
    col.append(&d);
    line.append(&circle);
    line.append(&col);
    (line, d)
}

/// A row with a switch. `changed` hears of the user's changes only.
pub(crate) struct SwitchRow {
    pub root: gtk::Box,
    switch: gtk::Switch,
    detail: gtk::Label,
    quiet: Rc<Cell<bool>>,
}

impl SwitchRow {
    pub fn new(symbol: &str, title: &str, detail: &str, changed: impl Fn(bool) + 'static) -> SwitchRow {
        let (root, detail) = row_line(symbol, title, detail);
        root.add_css_class("px-row");
        let switch = pixel_switch();
        switch.set_valign(gtk::Align::Center);
        set_accessible_label(&switch, title, false);
        root.append(&switch);
        let quiet = Rc::new(Cell::new(false));
        let q = Rc::clone(&quiet);
        switch.connect_active_notify(move |s| {
            if !q.get() {
                changed(s.is_active());
            }
        });
        SwitchRow { root, switch, detail, quiet }
    }

    pub fn set(&self, on: bool) {
        self.quiet.set(true);
        self.switch.set_active(on);
        self.quiet.set(false);
    }

    pub fn set_detail(&self, s: &str) {
        self.detail.set_text(s);
        self.detail.set_visible(!s.is_empty());
    }
}

/// The page's stylesheet, once per process.
pub(crate) fn install_css() {
    super::install_css();
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let Some(display) = gtk::gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3);
}

/// This sheet comes after the shared one and wins over its states too, so those are here as well.
const CSS: &str = r#"
.mp-card { padding: 22px; }
.mp-tile { border-radius: 14px; background-color: @cg_tile; color: @cg_accent_ink; }
.mp-caption { text-transform: uppercase; color: @cg_ink_muted; }
.mp-well { padding: 14px; border-radius: 18px; background-color: @cg_tile; }
.mp-card .px-row { padding: 10px 14px; background-color: @cg_tile; }
.mp-card .px-row .px-circle, .mp-well .px-circle { background-color: @cg_card; }
.mp-card button.px-row:hover { background-color: @cg_raised; }
.mp-card .px-banner.px-note { background-color: @cg_tile; }
.mp-card button.cg-chip:not(:checked) { background-color: @cg_tile; }
.mp-card button.cg-chip:not(:checked):hover { background-color: @cg_raised; }
.mp-card button.cg-tile:not(.px-on) { background-color: @cg_tile; }
.mp-card button.cg-tile:not(.px-on):hover { background-color: @cg_raised; }
.mp-card button.cg-tile:not(.px-on) .cg-tile-icon { background-color: @cg_card; }
.mp-card .cm-choices { padding: 4px; background-color: @cg_tile; }
.mp-card .mp-well .cm-choices { background-color: @cg_card; }
.mp-card button.cm-choice { min-height: 36px; font-size: 12px; font-weight: 500; }
button.mp-go { min-height: 44px; }
.mp-state { padding: 6px 12px; border-radius: 999px; background-color: @cg_card; }
"#;
