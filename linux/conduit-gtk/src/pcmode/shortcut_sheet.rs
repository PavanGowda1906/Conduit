//! The list of shortcuts (Super+/). It shows [`keys::SHORTCUTS`], which is also what the shell acts on.

use super::keys::{self, Group};
use super::model::ShellAction;
use super::shell::Cx;
use super::style::{self, column, label, line, pill, row};
use crate::embed::touchpad;
use adw::prelude::*;

pub const WIDTH: i32 = 940;
pub const HEIGHT: i32 = 720;

pub const CSS: &str = r#"
.pc-sheet { padding: 20px 8px 14px 24px; }
.pc-sheet .pc-key { font-size: 11.5px; padding: 2px 7px; }
.pc-sheet .pc-group { font-weight: 650; color: $accent$; }
"#;

pub struct Sheet {
    pub root: gtk::Box,
    scroll: gtk::ScrolledWindow,
    columns: gtk::Box,
    /// Why three fingers may do nothing.
    swipes: gtk::Label,
}

/// The user's own keys, or that there are none: so it can be found out that Settings has it.
fn own_keys(b: &gtk::Box, a: crate::shortcuts::ShortcutAction) {
    match keys::own_keys(a) {
        Some(k) => fill(b, &[k]),
        None => {
            fill(b, &[]);
            let none = line("Not set", &["pc-muted", "pc-small"]);
            none.set_tooltip_text(Some("Settings › Keyboard Shortcuts"));
            b.append(&none);
        }
    }
}

/// Keys of one or two chords.
fn chords(all: &[Vec<String>]) -> gtk::Box {
    let b = row(4);
    b.set_halign(gtk::Align::End);
    b.set_valign(gtk::Align::Center);
    fill(&b, all);
    b
}

fn fill(b: &gtk::Box, all: &[Vec<String>]) {
    while let Some(w) = b.first_child() {
        b.remove(&w);
    }
    for (i, chord) in all.iter().enumerate() {
        if i > 0 {
            b.append(&line("or", &["pc-muted", "pc-small"]));
        }
        for k in chord {
            b.append(&line(k, &["pc-key"]));
        }
    }
}

fn entry(text: &str, right: &gtk::Box) -> gtk::Box {
    let r = row(12);
    r.set_size_request(-1, 26);
    let t = line(text, &[]);
    t.set_hexpand(true);
    r.append(&t);
    r.append(right);
    r
}

fn group(title: &str) -> gtk::Box {
    let b = column(1);
    let t = line(title, &["pc-group"]);
    t.set_margin_bottom(4);
    b.append(&t);
    b
}

/// Words instead of keys, for the pointer.
fn words(b: &gtk::Box, list: &[(&str, &str)]) {
    for (how, what) in list {
        let r = row(4);
        r.append(&line(how, &["pc-muted"]));
        b.append(&entry(what, &r));
    }
}

impl Sheet {
    pub fn new(cx: &Cx) -> Sheet {
        let root = column(12);
        root.add_css_class("pc-panel");
        root.add_css_class("pc-sheet");
        root.set_halign(gtk::Align::Center);
        root.set_valign(gtk::Align::Center);

        let head = row(8);
        head.set_margin_end(12);
        let title = label("Keyboard and touchpad", &["pc-h"]);
        title.set_hexpand(true);
        head.append(&title);
        let layout = pill("Keyboard layout on the phone", &[]);
        layout.set_tooltip_text(Some("Opens Android's keyboard settings on the phone's screen"));
        let c = cx.clone();
        layout.connect_clicked(move |_| {
            c.close_panels();
            c.send(ShellAction::KeyboardLayout);
        });
        head.append(&layout);
        let close = style::icon_button("close", "Close (Esc)", 18);
        let c = cx.clone();
        close.connect_clicked(move |_| c.close_panels());
        head.append(&close);
        root.append(&head);

        let columns = row(36);
        columns.set_homogeneous(true);
        columns.set_margin_end(16);
        let sides = [column(18), column(18)];
        for g in Group::ALL {
            let b = group(g.title());
            for s in keys::rows(g) {
                let right = chords(&keys::shown(s));
                if let Some(a) = keys::editable(s.combo) {
                    crate::shortcuts::follow(&right, a, |b, _| fill(b, &keys::shown(s)));
                }
                b.append(&entry(s.text, &right));
            }
            for (_, a, text) in keys::OWN_ONLY.into_iter().filter(|(o, ..)| *o == g) {
                let right = chords(&[]);
                crate::shortcuts::follow(&right, a, move |b, _| own_keys(b, a));
                b.append(&entry(text, &right));
            }
            sides[usize::from(matches!(g, Group::Phone | Group::Computer))].append(&b);
        }
        let swipes = label("", &["pc-muted", "pc-small"]);
        swipes.set_wrap(true);
        swipes.set_max_width_chars(48);
        swipes.set_margin_top(4);
        let b = group("Mouse and touchpad");
        let game = line("", &["pc-muted"]);
        crate::shortcuts::follow(&game, crate::shortcuts::ShortcutAction::MirrorGameMode, |l, _| {
            l.set_text(&crate::embed::game::shortcut_text());
        });
        let right = row(4);
        right.append(&game);
        b.append(&entry("Game mode, or free the mouse", &right));
        words(&b, &keys::POINTER);
        words(&b, &keys::SWIPES);
        b.append(&swipes);
        sides[1].append(&b);
        let b = group("Everything else goes to the app");
        words(&b, &keys::ON_THE_PHONE);
        sides[1].append(&b);
        for s in &sides {
            columns.append(s);
        }
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroll.set_propagate_natural_height(true);
        scroll.set_child(Some(&columns));
        root.append(&scroll);
        Sheet { root, scroll, columns, swipes }
    }

    pub fn prepare(&self) {
        let why = touchpad::why_no_swipes(touchpad::owner_for(&self.columns));
        self.swipes.set_visible(why.is_some());
        self.swipes.set_text(why.unwrap_or_default());
        self.scroll.vadjustment().set_value(0.0);
    }

    pub fn focus(&self) {
        // Arrow keys and Page Down scroll it.
        self.scroll.set_focusable(true);
        self.scroll.grab_focus();
    }

    pub fn set_space(&self, width: i32, height: i32) {
        self.root.set_size_request(width, -1);
        self.scroll.set_max_content_height((height - 90).max(120));
        self.columns.set_orientation(if width < 720 { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal });
        self.columns.set_homogeneous(width >= 720);
        self.columns.set_spacing(if width < 720 { 18 } else { 36 });
    }
}
