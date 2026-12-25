//! [`CommandBar`]: the Ctrl+K palette. A tinted glass panel over a dim scrim with a search
//! field and a filtered list of commands the caller registers. Keyboard first: Up/Down move,
//! Enter runs, Escape (or a click on the scrim) closes and focus returns where it was.
//!
//! ```ignore
//! let bar = CommandBar::new();
//! bar.add_command(sym::SCREEN, "Mirror screen", "Open the phone screen in a window", "scrcpy", move || ...);
//! bar.attach(&overlay);           // a gtk::Overlay covering the window content
//! bar.install_shortcut(&window);  // Ctrl+K
//! ```

use super::set_accessible_label;
use crate::design::material::{GlassSurface, GlassVariant};
use crate::design::{icon, mac, tokens::shape};
use adw::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

struct Command {
    /// The title the command was registered with: its stable key for [`CommandBar::retitle`].
    key: String,
    title: String,
    keywords: String,
    haystack: String,
    action: Rc<dyn Fn()>,
    row: gtk::ListBoxRow,
    title_label: gtk::Label,
    subtitle_label: Option<gtk::Label>,
    /// Listed only once something is typed (the many single settings).
    quiet: bool,
}

impl Command {
    fn found(&self, query: &str) -> bool {
        !(self.quiet && query.trim().is_empty()) && matches(query, &self.haystack)
    }
}

/// Whether `query` (space-separated words, case-insensitive) matches `haystack`.
pub fn matches(query: &str, haystack: &str) -> bool {
    let h = haystack.to_lowercase();
    query.split_whitespace().all(|w| h.contains(&w.to_lowercase()))
}

/// The palette (see the module docs).
pub struct CommandBar {
    /// The full-size layer to put in an overlay (hidden until opened).
    pub layer: gtk::Box,
    pub panel: gtk::Widget,
    pub entry: gtk::SearchEntry,
    list: gtk::ListBox,
    empty: gtk::Label,
    commands: RefCell<Vec<Command>>,
    return_focus: RefCell<Option<glib::WeakRef<gtk::Widget>>>,
}

use gtk::glib;

impl CommandBar {
    pub fn new() -> Rc<CommandBar> {
        let layer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        layer.add_css_class("cg-cmd-scrim");
        layer.set_visible(false);
        layer.set_hexpand(true);
        layer.set_vexpand(true);

        let new = mac::enabled();
        let col = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let entry = gtk::SearchEntry::new();
        entry.add_css_class(if new { "mc-entry" } else { "cg-cmd-entry" });
        entry.set_placeholder_text(Some(if new { "Search pages, settings and commands" } else { "Type a command" }));
        set_accessible_label(&entry, "Command", false);
        let list = gtk::ListBox::new();
        list.add_css_class(if new { "ms-list" } else { "cg-cmd-list" });
        list.set_selection_mode(gtk::SelectionMode::Browse);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(380);
        scroll.set_child(Some(&list));
        let empty = gtk::Label::new(Some(if new { "Nothing found" } else { "No matching command" }));
        empty.add_css_class(if new { "mac-small" } else { "cg-ink-muted" });
        empty.set_margin_top(14);
        empty.set_margin_bottom(18);
        empty.set_visible(false);
        col.append(&entry);
        col.append(&scroll);
        col.append(&empty);
        let panel = if new {
            crate::ui::mac::style::install();
            col.add_css_class("mc-panel");
            col.set_size_request(320, -1);
            col.set_valign(gtk::Align::Start);
            col.set_margin_top(110);
            let clamp = adw::Clamp::builder().maximum_size(600).tightening_threshold(600).child(&col).build();
            clamp.set_margin_start(16);
            clamp.set_margin_end(16);
            layer.append(&clamp);
            col.upcast::<gtk::Widget>()
        } else {
            let panel = GlassSurface::with_child(&col);
            panel.set_variant(GlassVariant::Tinted);
            panel.set_elevation(3);
            panel.set_radius(shape::XL);
            panel.set_padding(8, 10, 10, 10);
            panel.set_size_request(560, -1);
            panel.set_halign(gtk::Align::Center);
            panel.set_valign(gtk::Align::Start);
            panel.set_margin_top(96);
            panel.set_margin_start(16);
            panel.set_margin_end(16);
            layer.append(&panel);
            panel.upcast()
        };
        panel.set_accessible_role(gtk::AccessibleRole::Dialog);
        set_accessible_label(&panel, "Command palette", false);

        let bar = Rc::new(CommandBar {
            layer,
            panel,
            entry,
            list,
            empty,
            commands: RefCell::new(Vec::new()),
            return_focus: RefCell::new(None),
        });

        let weak = Rc::downgrade(&bar);
        bar.entry.connect_search_changed(move |_| {
            if let Some(b) = weak.upgrade() {
                b.refilter();
            }
        });
        let weak = Rc::downgrade(&bar);
        bar.entry.connect_activate(move |_| {
            if let Some(b) = weak.upgrade() {
                b.run_selected();
            }
        });
        let weak = Rc::downgrade(&bar);
        bar.entry.connect_stop_search(move |_| {
            if let Some(b) = weak.upgrade() {
                b.close();
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&bar);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(b) = weak.upgrade() else { return glib::Propagation::Proceed };
            match key {
                gtk::gdk::Key::Down => {
                    b.move_selection(1);
                    glib::Propagation::Stop
                }
                gtk::gdk::Key::Up => {
                    b.move_selection(-1);
                    glib::Propagation::Stop
                }
                gtk::gdk::Key::Escape => {
                    b.close();
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        bar.layer.add_controller(keys);
        let weak = Rc::downgrade(&bar);
        bar.list.connect_row_activated(move |_, row| {
            if let Some(b) = weak.upgrade() {
                b.run_index(row.index());
            }
        });
        // Clicking the scrim (outside the panel) closes.
        let click = gtk::GestureClick::new();
        let weak = Rc::downgrade(&bar);
        click.connect_pressed(move |g, _, x, y| {
            let Some(b) = weak.upgrade() else { return };
            let inside = b
                .panel
                .compute_bounds(&b.layer)
                .is_some_and(|r| r.contains_point(&gtk::graphene::Point::new(x as f32, y as f32)));
            if !inside {
                g.set_state(gtk::EventSequenceState::Claimed);
                b.close();
            }
        });
        bar.layer.add_controller(click);
        let weak = Rc::downgrade(&bar);
        bar.list.set_filter_func(move |row| {
            let Some(b) = weak.upgrade() else { return true };
            let q = b.entry.text();
            let ok = b
                .commands
                .borrow()
                .get(usize::try_from(row.index()).unwrap_or(usize::MAX))
                .is_some_and(|c| c.found(&q));
            ok
        });
        bar
    }

    /// Registers a command. `keywords` are extra search words (never shown).
    pub fn add_command(&self, symbol: &str, title: &str, subtitle: &str, keywords: &str, action: impl Fn() + 'static) {
        self.add(symbol, title, subtitle, keywords, false, action);
    }

    /// The same, but it is listed only once something is typed.
    pub fn add_quiet(&self, symbol: &str, title: &str, subtitle: &str, keywords: &str, action: impl Fn() + 'static) {
        self.add(symbol, title, subtitle, keywords, true, action);
    }

    fn add(&self, symbol: &str, title: &str, subtitle: &str, keywords: &str, quiet: bool, action: impl Fn() + 'static) {
        let row = gtk::ListBoxRow::new();
        let (b, t, sub) = if mac::enabled() { mac_line(symbol, title, subtitle) } else { line(symbol, title, subtitle) };
        row.set_child(Some(&b));
        if !mac::enabled() {
            row.add_css_class("cg-cmd-row");
        }
        set_accessible_label(&row, title, false);
        self.list.append(&row);
        self.commands.borrow_mut().push(Command {
            key: title.to_owned(),
            title: title.to_owned(),
            keywords: keywords.to_owned(),
            haystack: format!("{title} {subtitle} {keywords}"),
            action: Rc::new(action),
            row,
            title_label: t,
            subtitle_label: sub,
            quiet,
        });
    }

    /// Takes the command registered as `key` out again.
    pub fn remove_command(&self, key: &str) {
        let mut cmds = self.commands.borrow_mut();
        let Some(i) = cmds.iter().position(|c| c.key == key) else { return };
        // Rows are looked up by position, so both lists change together.
        let gone = cmds.remove(i);
        drop(cmds);
        self.list.remove(&gone.row);
    }

    /// Changes the shown title and subtitle of the command registered as `key` (its first
    /// title), e.g. "Ring phone" -> "Stop ringing". The search words follow the new text.
    pub fn retitle(&self, key: &str, title: &str, subtitle: &str) {
        let mut cmds = self.commands.borrow_mut();
        let Some(c) = cmds.iter_mut().find(|c| c.key == key) else { return };
        if c.title == title {
            return;
        }
        c.title = title.to_owned();
        c.haystack = format!("{title} {subtitle} {}", c.keywords);
        c.title_label.set_text(title);
        if let Some(s) = &c.subtitle_label {
            s.set_text(subtitle);
        }
        set_accessible_label(&c.row, title, false);
        drop(cmds);
        if self.is_open() {
            self.list.invalidate_filter();
        }
    }

    /// Adds the layer to `overlay` (which should cover the window content).
    pub fn attach(&self, overlay: &gtk::Overlay) {
        overlay.add_overlay(&self.layer);
    }

    /// Ctrl+K opens the palette anywhere in `window`.
    pub fn install_shortcut(self: &Rc<Self>, window: &impl IsA<gtk::Widget>) {
        let ctl = gtk::ShortcutController::new();
        ctl.set_scope(gtk::ShortcutScope::Global);
        let weak = Rc::downgrade(self);
        let action = gtk::CallbackAction::new(move |_, _| {
            if let Some(b) = weak.upgrade() {
                if b.is_open() {
                    b.close();
                } else {
                    b.open();
                }
            }
            glib::Propagation::Stop
        });
        ctl.add_shortcut(gtk::Shortcut::new(gtk::ShortcutTrigger::parse_string("<Control>k"), Some(action)));
        window.add_controller(ctl);
    }

    pub fn is_open(&self) -> bool {
        self.layer.is_visible()
    }

    pub fn open(&self) {
        if let Some(root) = self.layer.root() {
            self.return_focus.replace(root.focus().map(|w| w.downgrade()));
        }
        self.entry.set_text("");
        self.layer.set_visible(true);
        self.refilter();
        self.entry.grab_focus();
    }

    pub fn close(&self) {
        self.layer.set_visible(false);
        if let Some(w) = self.return_focus.take().and_then(|w| w.upgrade()) {
            w.grab_focus();
        }
    }

    fn refilter(&self) {
        self.list.invalidate_filter();
        let q = self.entry.text();
        let any = self.commands.borrow().iter().any(|c| c.found(&q));
        self.empty.set_visible(!any);
        self.select_first_visible();
    }

    fn visible_rows(&self) -> Vec<gtk::ListBoxRow> {
        let mut out = Vec::new();
        let mut i = 0;
        while let Some(r) = self.list.row_at_index(i) {
            if r.is_child_visible() && r.is_visible() {
                let q = self.entry.text();
                let ok = self
                    .commands
                    .borrow()
                    .get(usize::try_from(i).unwrap_or(usize::MAX))
                    .is_some_and(|c| c.found(&q));
                if ok {
                    out.push(r);
                }
            }
            i += 1;
        }
        out
    }

    fn select_first_visible(&self) {
        let rows = self.visible_rows();
        self.list.select_row(rows.first());
    }

    fn move_selection(&self, delta: i32) {
        let rows = self.visible_rows();
        if rows.is_empty() {
            return;
        }
        let cur = self
            .list
            .selected_row()
            .and_then(|s| rows.iter().position(|r| r == &s))
            .unwrap_or(0) as i32;
        let next = (cur + delta).rem_euclid(rows.len() as i32) as usize;
        self.list.select_row(rows.get(next));
    }

    fn run_selected(&self) {
        if let Some(r) = self.list.selected_row() {
            self.run_index(r.index());
        }
    }

    fn run_index(&self, i: i32) {
        let action = self
            .commands
            .borrow()
            .get(usize::try_from(i).unwrap_or(usize::MAX))
            .map(|c| (Rc::clone(&c.action), c.title.clone()));
        self.close();
        if let Some((f, _title)) = action {
            f();
        }
    }
}

/// A row of the old look: icon tile, title over subtitle.
fn line(symbol: &str, title: &str, subtitle: &str) -> (gtk::Box, gtk::Label, Option<gtk::Label>) {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tile.add_css_class("cg-icon-tile");
    tile.set_size_request(36, 36);
    tile.set_valign(gtk::Align::Center);
    let i = icon(symbol, 18, false);
    tile.append(&i);
    super::lens::centre_in_tile(&tile, &i);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.set_valign(gtk::Align::Center);
    col.set_hexpand(true);
    let t = super::text(title, &["cg-row-title", "cg-ink-strong"]);
    col.append(&t);
    let sub = (!subtitle.is_empty()).then(|| {
        let s = super::text(subtitle, &["cg-caption", "cg-ink-muted"]);
        s.set_ellipsize(gtk::pango::EllipsizeMode::End);
        col.append(&s);
        s
    });
    b.append(&tile);
    b.append(&col);
    (b, t, sub)
}

/// A row of the new look: icon, title, and what it does in grey at the right.
fn mac_line(symbol: &str, title: &str, subtitle: &str) -> (gtk::Box, gtk::Label, Option<gtk::Label>) {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 11);
    b.append(&crate::ui::mac::glyph::icon(symbol, 18, false));
    let t = super::text(title, &["mac-text"]);
    b.append(&t);
    let sub = (!subtitle.is_empty()).then(|| {
        let s = super::text(subtitle, &["mac-small"]);
        s.set_ellipsize(gtk::pango::EllipsizeMode::End);
        s.set_xalign(1.0);
        s.set_hexpand(true);
        b.append(&s);
        s
    });
    (b, t, sub)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_is_word_and_case_insensitive() {
        assert!(matches("", "Mirror screen"));
        assert!(matches("mir scr", "Mirror screen scrcpy"));
        assert!(matches("SCRCPY", "Mirror screen scrcpy"));
        assert!(!matches("camera", "Mirror screen"));
    }
}
