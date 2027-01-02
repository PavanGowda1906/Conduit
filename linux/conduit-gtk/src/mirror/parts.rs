//! What the cards of the Mirror page are made of (the Mac's `MirrorCameraView.swift`): the card with
//! its head and its closed options, captions, chips, and rows with a switch. Settings use some of them.

use super::popovers::{wrapped, Choices};
use crate::design::icon;
use crate::design::icon::sym;
use crate::design::widgets::pixel::{PillButton, Role};
use crate::design::widgets::controls::pixel_switch;
use crate::design::widgets::{pixel, set_accessible_label, text};
use crate::design::GlassSurface;
use crate::ui::Ctx;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A card of the page, and the column in it.
pub(crate) fn card() -> (GlassSurface, gtk::Box) {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 10);
    col.add_css_class("mp-card");
    (pixel::card(&col, 28.0), col)
}

/// The head of a card: a symbol, the name, how it stands, and the button that starts and stops it.
pub(crate) struct Head {
    pub root: gtk::Box,
    pub go: PillButton,
    title: &'static str,
    icon: gtk::Widget,
    words: gtk::Box,
    line: gtk::Label,
}

impl Head {
    pub fn new(symbol: &str, title: &'static str) -> Head {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let tile = gtk::CenterBox::new();
        tile.add_css_class("mp-tile");
        tile.set_size_request(44, 44);
        tile.set_valign(gtk::Align::Center);
        let icon = icon::icon(symbol, 22, false);
        icon.set_halign(gtk::Align::Center);
        icon.set_valign(gtk::Align::Center);
        tile.set_center_widget(Some(&icon));
        let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
        words.set_valign(gtk::Align::Center);
        words.set_hexpand(true);
        let name = wrapped(title, &["cg-title", "cg-ink"]);
        name.set_accessible_role(gtk::AccessibleRole::Heading);
        let line = wrapped("", &["cg-body", "cg-ink-muted", "cm-tnum"]);
        words.append(&name);
        words.append(&line);
        let go = PillButton::new(sym::PLAY, "Start", Role::Primary);
        go.button.add_css_class("mp-go");
        root.append(&tile);
        root.append(&words);
        root.append(&go.button);
        Head { root, go, title, icon, words, line }
    }

    /// One more line under the others.
    pub fn append(&self, line: &impl IsA<gtk::Widget>) {
        self.words.append(line);
    }

    /// `problem`: the line says what went wrong.
    pub fn set(&self, line: &str, on: bool, problem: bool) {
        self.line.set_text(line);
        pixel::toggle_class(&self.line, "px-warn", problem);
        icon::set_fill(&self.icon, if on { 1.0 } else { 0.0 });
    }

    /// What the button does now, or that it can't do it. Three cards have one: read out, it says which.
    pub fn offer(&self, (symbol, words, role): (&str, &str, Role), can: bool) {
        self.go.set(symbol, words, role);
        self.go.button.set_sensitive(can);
        set_accessible_label(&self.go.button, &format!("{words} {}", self.title), false);
    }
}

/// `content` behind a button that shows and hides it. It starts closed; what the user leaves open stays open.
/// `words`: what the button says while closed and while open; `name`: the same for a screen reader.
pub(crate) fn fold(ctx: &Ctx, id: &str, words: [&'static str; 2], name: &str, content: &impl IsA<gtk::Widget>) -> gtk::Box {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let label = text(words[0], &["cg-label"]);
    let arrow = icon::icon("expand_more", 18, false);
    line.append(&label);
    line.append(&arrow);
    let button = gtk::Button::builder().child(&line).halign(gtk::Align::Start).build();
    button.add_css_class("mp-fold");
    set_accessible_label(&button, name, false);
    content.set_margin_top(12);
    let rev = gtk::Revealer::new();
    rev.set_transition_type(gtk::RevealerTransitionType::SlideDown);
    rev.set_transition_duration(FOLD_MS);
    rev.set_child(Some(content));
    let show = {
        let button = button.downgrade();
        move |r: &gtk::Revealer| {
            let open = r.reveals_child();
            label.set_text(words[usize::from(open)]);
            icon::set_symbol(&arrow, if open { "expand_less" } else { "expand_more" });
            if let Some(b) = button.upgrade() {
                b.update_state(&[gtk::accessible::State::Expanded(Some(open))]);
            }
        }
    };
    let key = format!("open_{id}");
    rev.set_reveal_child(ctx.settings.borrow().extra.get(&key).and_then(serde_json::Value::as_bool).unwrap_or(false));
    show(&rev);
    rev.connect_reveal_child_notify(show);
    let (ctx, r) = (ctx.clone(), rev.clone());
    button.connect_clicked(move |_| {
        let open = !r.reveals_child();
        r.set_reveal_child(open);
        ctx.update_settings(|s| {
            s.extra.insert(key.clone(), open.into());
        });
    });
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&button);
    root.append(&rev);
    root
}

const FOLD_MS: u32 = 220;

/// Opens every [`fold`] that `w` is in, at once: something in the app leads to it.
pub(crate) fn unfold(w: &impl IsA<gtk::Widget>) {
    let mut up = w.as_ref().parent();
    while let Some(p) = up {
        if let Some(r) = p.downcast_ref::<gtk::Revealer>().filter(|r| !r.reveals_child()) {
            r.set_transition_duration(0);
            r.set_reveal_child(true);
            r.set_transition_duration(FOLD_MS);
        }
        up = p.parent();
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

/// A card's options, `right` beside `left` where there is room, else under it.
pub(crate) fn options(left: &[&gtk::Widget], right: &[&gtk::Widget]) -> gtk::Box {
    let columns = gtk::Box::new(gtk::Orientation::Horizontal, 20);
    columns.set_homogeneous(true);
    for side in [left, right] {
        let c = gtk::Box::new(gtk::Orientation::Vertical, 16);
        c.set_hexpand(true);
        for w in side {
            c.append(*w);
        }
        columns.append(&c);
    }
    columns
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
.mp-card { padding: 18px; }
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
button.mp-go { min-height: 40px; }
button.mp-fold { min-height: 32px; padding: 0 8px 0 12px; border: none; border-radius: 999px; background: none; box-shadow: none; color: @cg_ink_body; }
button.mp-fold:hover { background-color: @cg_tile; }
"#;
