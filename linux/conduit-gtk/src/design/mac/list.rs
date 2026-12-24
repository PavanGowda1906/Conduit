//! [`List`]: rows on one card with hairlines between them. For very long lists use a `gtk::ListView`
//! (or `GridView`) with the class `mac-list` (`mac-grid`), which looks the same.

use super::icon::{ic, icon, tinted, Tint};
use crate::design::widgets::text;
use gtk::glib;
use gtk::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

type Run = Rc<dyn Fn()>;
type Runs = Rc<RefCell<Vec<(glib::WeakRef<gtk::ListBoxRow>, Run)>>>;

#[derive(Clone)]
pub struct List {
    pub root: gtk::ListBox,
    runs: Runs,
}

impl Default for List {
    fn default() -> List {
        List::new()
    }
}

impl List {
    pub fn new() -> List {
        let root = gtk::ListBox::new();
        root.add_css_class("mac-list");
        root.set_selection_mode(gtk::SelectionMode::None);
        root.set_overflow(gtk::Overflow::Hidden);
        let runs: Runs = Rc::default();
        // The closures live as long as the list. They must not hold it.
        let r = Rc::clone(&runs);
        root.connect_row_activated(move |_, row| {
            let run = r.borrow().iter().find(|(w, _)| w.upgrade().as_ref() == Some(row)).map(|(_, f)| Rc::clone(f));
            if let Some(f) = run {
                f();
            }
        });
        List { root, runs }
    }

    pub fn add(&self, r: &Row) {
        self.insert(r, -1);
    }

    pub fn insert(&self, r: &Row, at: i32) {
        if let Some(f) = r.run.borrow().clone() {
            self.runs.borrow_mut().push((r.root.downgrade(), f));
        }
        self.root.insert(&r.root, at);
    }

    pub fn remove(&self, r: &Row) {
        self.root.remove(&r.root);
        self.runs.borrow_mut().retain(|(w, _)| w.upgrade().is_some_and(|w| w != r.root));
    }

    pub fn clear(&self) {
        self.root.remove_all();
        self.runs.borrow_mut().clear();
    }
}

/// A row, at least 52 high: leading, title and subtitle, detail, trailing, chevron.
///
/// ```ignore
/// list.add(&Row::new("Rental agreement.pdf").subtitle("Documents, 1.2 MB").icon(ic::DOC, Tint::Link)
///     .detail("20:12").on_activate(move || open()));
/// ```
#[derive(Clone)]
pub struct Row {
    pub root: gtk::ListBoxRow,
    pub line: gtk::Box,
    pub title: gtk::Label,
    pub subtitle: gtk::Label,
    pub detail: gtk::Label,
    lead: gtk::Box,
    trail: gtk::Box,
    run: Rc<RefCell<Option<Run>>>,
}

impl Row {
    pub fn new(title: &str) -> Row {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let lead = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        lead.set_valign(gtk::Align::Center);
        lead.set_visible(false);
        let words = gtk::Box::new(gtk::Orientation::Vertical, 1);
        words.set_valign(gtk::Align::Center);
        words.set_hexpand(true);
        let t = text(title, &["mac-row-title"]);
        t.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let s = text("", &["mac-small"]);
        s.set_ellipsize(gtk::pango::EllipsizeMode::End);
        s.set_visible(false);
        words.append(&t);
        words.append(&s);
        let detail = text("", &["mac-tiny", "mac-tnum"]);
        detail.set_visible(false);
        let trail = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        trail.set_valign(gtk::Align::Center);
        trail.set_visible(false);
        line.append(&lead);
        line.append(&words);
        line.append(&detail);
        line.append(&trail);
        let root = gtk::ListBoxRow::new();
        root.set_child(Some(&line));
        root.set_activatable(false);
        // A row without its own action leaves the keyboard to the controls in it.
        root.set_focusable(false);
        root.update_property(&[gtk::accessible::Property::Label(title)]);
        Row { root, line, title: t, subtitle: s, detail, lead, trail, run: Rc::default() }
    }

    pub fn subtitle(self, s: &str) -> Row {
        self.set_subtitle(s);
        self
    }

    /// Semibold title, for people and apps.
    pub fn strong(self) -> Row {
        self.title.remove_css_class("mac-row-title");
        self.title.add_css_class("mac-strong");
        self
    }

    /// Long texts wrap instead of ending in "...".
    pub fn wrap(self) -> Row {
        for l in [&self.title, &self.subtitle] {
            l.set_ellipsize(gtk::pango::EllipsizeMode::None);
            l.set_wrap(true);
            l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        }
        self
    }

    pub fn icon(self, path: &'static str, tint: Tint) -> Row {
        let i = tinted(path, 22, tint).weight(1.6);
        self.leading(&i)
    }

    pub fn leading(self, w: &impl IsA<gtk::Widget>) -> Row {
        self.lead.append(w);
        self.lead.set_visible(true);
        self
    }

    /// A short text at the right: a time, a value.
    pub fn detail(self, s: &str) -> Row {
        self.set_detail(s);
        self
    }

    /// A control at the right.
    pub fn trailing(self, w: &impl IsA<gtk::Widget>) -> Row {
        w.as_ref().set_valign(gtk::Align::Center);
        self.trail.append(w);
        self.trail.set_visible(true);
        self
    }

    pub fn chevron(self) -> Row {
        let i = icon(ic::CHEVRON, 14).weight(2.0);
        i.add_css_class("mac-mut");
        self.trailing(&i)
    }

    /// Makes the row a button (click, Enter, Space). Set it before the row is added.
    pub fn on_activate(self, f: impl Fn() + 'static) -> Row {
        self.run.replace(Some(Rc::new(f)));
        self.root.set_activatable(true);
        self.root.set_focusable(true);
        self.root.add_css_class("go");
        self
    }

    pub fn set_title(&self, s: &str) {
        self.title.set_text(s);
        self.root.update_property(&[gtk::accessible::Property::Label(s)]);
    }

    pub fn set_subtitle(&self, s: &str) {
        self.subtitle.set_text(s);
        self.subtitle.set_visible(!s.is_empty());
    }

    pub fn set_detail(&self, s: &str) {
        self.detail.set_text(s);
        self.detail.set_visible(!s.is_empty());
    }
}
