//! [`CommandBar`]: the Ctrl+K palette. A tinted glass panel over a dim scrim with a search
//! field and the list of what matches: from the caller's [`Finder`] (the app's search,
//! `ui::commands`), or of the commands it registers. Keyboard first: Up/Down move, Enter runs,
//! Escape (or a click on the scrim) closes and focus returns where it was.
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
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// One line of the list.
#[derive(Clone)]
pub struct Line {
    pub symbol: String,
    pub title: String,
    pub subtitle: String,
    /// The shortcut that does the same, at the end of the row.
    pub keys: Option<String>,
    /// Off: dimmed, and picking it does nothing but beep.
    pub enabled: bool,
    pub run: Rc<dyn Fn()>,
}

/// What the text in the field finds, best first.
#[derive(Clone, Default)]
pub struct Found {
    pub lines: Vec<Line>,
    /// Nothing has every word; these come closest.
    pub guessed: bool,
}

pub type Finder = Rc<dyn Fn(&str) -> Found>;

struct Command {
    /// The title the command was registered with: its stable key for [`CommandBar::retitle`].
    key: String,
    keywords: String,
    haystack: String,
    line: Line,
    /// Listed only once something is typed (the many single settings).
    quiet: bool,
}

impl Command {
    fn found(&self, query: &str) -> bool {
        !(self.quiet && query.trim().is_empty()) && matches(query, &self.haystack)
    }
}

/// The selection after an arrow key; it stops at both ends.
pub fn moved(selected: usize, step: isize, count: usize) -> usize {
    selected.saturating_add_signed(step).min(count.saturating_sub(1))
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
    scroll: gtk::ScrolledWindow,
    commands: RefCell<Vec<Command>>,
    /// Makes the [`Finder`] each time the bar opens; without one it lists `commands`.
    source: RefCell<Option<Rc<dyn Fn() -> Finder>>>,
    finder: RefCell<Option<Finder>>,
    /// The lines of the rows, in their order.
    shown: RefCell<Vec<Line>>,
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
        entry.set_placeholder_text(Some(if new { "Search pages, settings and commands" } else { "Search pages, actions and settings" }));
        set_accessible_label(&entry, "Search Everything", false);
        let list = gtk::ListBox::new();
        list.add_css_class(if new { "ms-list" } else { "cg-cmd-list" });
        list.set_selection_mode(gtk::SelectionMode::Browse);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(380);
        scroll.set_child(Some(&list));
        let empty = gtk::Label::new(None);
        empty.add_css_class(if new { "mac-small" } else { "cg-ink-muted" });
        empty.set_accessible_role(gtk::AccessibleRole::Status);
        empty.set_margin_top(10);
        empty.set_margin_bottom(6);
        empty.set_visible(false);
        col.append(&entry);
        col.append(&empty);
        col.append(&scroll);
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
        set_accessible_label(&panel, "Search Everything", false);

        let bar = Rc::new(CommandBar {
            layer,
            panel,
            entry,
            list,
            empty,
            scroll,
            commands: RefCell::new(Vec::new()),
            source: RefCell::new(None),
            finder: RefCell::new(None),
            shown: RefCell::new(Vec::new()),
            return_focus: RefCell::new(None),
        });

        let weak = Rc::downgrade(&bar);
        // Not `search-changed`: that comes late, and Enter right after typing would run another line.
        bar.entry.connect_changed(move |_| {
            if let Some(b) = weak.upgrade().filter(|b| b.is_open()) {
                b.refresh();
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
        // The row under the pointer is the selected one, once the pointer moves.
        let motion = gtk::EventControllerMotion::new();
        let (weak, last) = (Rc::downgrade(&bar), Cell::new(None));
        motion.connect_motion(move |_, x, y| {
            let Some(b) = weak.upgrade() else { return };
            // On the layer: the list itself moves under a pointer that rests. The first place is where the bar opened.
            let at = b.list.compute_point(&b.layer, &gtk::graphene::Point::new(x as f32, y as f32)).map(|p| (p.x(), p.y()));
            if last.replace(at).is_some_and(|l| Some(l) != at) {
                if let Some(row) = b.list.row_at_y(y as i32) {
                    b.list.select_row(Some(&row));
                }
            }
        });
        bar.list.add_controller(motion);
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
        self.commands.borrow_mut().push(Command {
            key: title.to_owned(),
            keywords: keywords.to_owned(),
            haystack: format!("{title} {subtitle} {keywords}"),
            line: Line {
                symbol: symbol.to_owned(),
                title: title.to_owned(),
                subtitle: subtitle.to_owned(),
                keys: None,
                enabled: true,
                run: Rc::new(action),
            },
            quiet,
        });
    }

    /// Lists what `source` finds instead of registered commands. It is asked each time the bar opens,
    /// so titles and what is off are those of that moment.
    pub fn set_source(&self, source: impl Fn() -> Finder + 'static) {
        self.source.replace(Some(Rc::new(source)));
    }

    /// Takes the command registered as `key` out again.
    pub fn remove_command(&self, key: &str) {
        let mut cmds = self.commands.borrow_mut();
        let Some(i) = cmds.iter().position(|c| c.key == key) else { return };
        cmds.remove(i);
        drop(cmds);
        if self.is_open() {
            self.refresh();
        }
    }

    /// Changes the shown title and subtitle of the command registered as `key` (its first
    /// title), e.g. "Ring phone" -> "Stop ringing". The search words follow the new text.
    pub fn retitle(&self, key: &str, title: &str, subtitle: &str) {
        let mut cmds = self.commands.borrow_mut();
        let Some(c) = cmds.iter_mut().find(|c| c.key == key) else { return };
        if c.line.title == title {
            return;
        }
        c.line.title = title.to_owned();
        c.line.subtitle = subtitle.to_owned();
        c.haystack = format!("{title} {subtitle} {}", c.keywords);
        drop(cmds);
        if self.is_open() {
            self.refresh();
        }
    }

    /// Adds the layer to `overlay` (which should cover the window content).
    pub fn attach(&self, overlay: &gtk::Overlay) {
        overlay.add_overlay(&self.layer);
    }

    /// Ctrl+K opens the palette anywhere in `window` (the gallery; the app has a shortcut for it).
    pub fn install_shortcut(self: &Rc<Self>, window: &impl IsA<gtk::Widget>) {
        let ctl = gtk::ShortcutController::new();
        ctl.set_scope(gtk::ShortcutScope::Global);
        let weak = Rc::downgrade(self);
        let action = gtk::CallbackAction::new(move |_, _| {
            if let Some(b) = weak.upgrade() {
                b.toggle();
            }
            glib::Propagation::Stop
        });
        ctl.add_shortcut(gtk::Shortcut::new(gtk::ShortcutTrigger::parse_string("<Control>k"), Some(action)));
        window.add_controller(ctl);
    }

    pub fn is_open(&self) -> bool {
        self.layer.is_visible()
    }

    pub fn toggle(&self) {
        if self.is_open() {
            self.close();
        } else {
            self.open();
        }
    }

    pub fn open(&self) {
        if let Some(root) = self.layer.root() {
            self.return_focus.replace(root.focus().map(|w| w.downgrade()));
        }
        let source = self.source.borrow().clone();
        self.finder.replace(source.map(|s| s()));
        self.entry.set_text("");
        self.layer.set_visible(true);
        self.refresh();
        self.entry.grab_focus();
    }

    pub fn close(&self) {
        self.layer.set_visible(false);
        if let Some(w) = self.return_focus.take().and_then(|w| w.upgrade()) {
            w.grab_focus();
        }
    }

    fn find(&self, query: &str) -> Found {
        let finder = self.finder.borrow().clone();
        match finder {
            Some(f) => f(query),
            None => {
                let lines = self.commands.borrow().iter().filter(|c| c.found(query)).map(|c| c.line.clone()).collect();
                Found { lines, guessed: false }
            }
        }
    }

    /// Lists what matches the text now, with the first line selected.
    fn refresh(&self) {
        let Found { lines, guessed } = self.find(&self.entry.text());
        self.list.remove_all();
        for l in &lines {
            self.list.append(&row(l));
        }
        self.empty.set_label(if guessed { "Nothing by that name. Maybe one of these:" } else { "Nothing found" });
        self.empty.set_visible(guessed || lines.is_empty());
        self.shown.replace(lines);
        self.select(0);
    }

    fn select(&self, i: usize) {
        let row = i32::try_from(i).ok().and_then(|i| self.list.row_at_index(i));
        self.list.select_row(row.as_ref());
        // The field keeps the keyboard, so the list doesn't scroll by itself.
        let at = row.and_then(|r| r.compute_bounds(&self.list)).map_or((0.0, 0.0), |b| (b.y(), b.y() + b.height()));
        self.scroll.vadjustment().clamp_page(at.0.into(), at.1.into());
    }

    fn move_selection(&self, step: isize) {
        let at = self.list.selected_row().and_then(|r| usize::try_from(r.index()).ok()).unwrap_or(0);
        self.select(moved(at, step, self.shown.borrow().len()));
    }

    fn run_selected(&self) {
        if let Some(r) = self.list.selected_row() {
            self.run_index(r.index());
        }
    }

    fn run_index(&self, i: i32) {
        let line = usize::try_from(i).ok().and_then(|i| self.shown.borrow().get(i).cloned());
        match line {
            Some(l) if l.enabled => {
                self.close();
                (l.run)();
            }
            Some(_) => self.list.error_bell(),
            None => {}
        }
    }
}

fn row(l: &Line) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    let b = if mac::enabled() { mac_line(&l.symbol, &l.title, &l.subtitle) } else { line(l) };
    if !mac::enabled() {
        row.add_css_class("cg-cmd-row");
    }
    if !l.enabled {
        b.set_opacity(0.5);
        row.update_state(&[gtk::accessible::State::Disabled(true)]);
    }
    row.set_child(Some(&b));
    set_accessible_label(&row, &l.title, false);
    row.update_property(&[gtk::accessible::Property::Description(&l.subtitle)]);
    row
}

/// A row of the old look: icon tile, title over subtitle, and the shortcut at the end.
fn line(l: &Line) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tile.add_css_class("cg-icon-tile");
    tile.set_size_request(36, 36);
    tile.set_valign(gtk::Align::Center);
    let i = icon(&l.symbol, 18, false);
    tile.append(&i);
    super::lens::centre_in_tile(&tile, &i);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.set_valign(gtk::Align::Center);
    col.set_hexpand(true);
    let t = super::text(&l.title, &["cg-row-title", "cg-ink-strong"]);
    t.set_ellipsize(gtk::pango::EllipsizeMode::End);
    col.append(&t);
    if !l.subtitle.is_empty() {
        let s = super::text(&l.subtitle, &["cg-caption", "cg-ink-muted"]);
        s.set_ellipsize(gtk::pango::EllipsizeMode::End);
        col.append(&s);
    }
    b.append(&tile);
    b.append(&col);
    if let Some(k) = &l.keys {
        let k = super::text(k, &["cg-cmd-key", "cg-numeric"]);
        k.set_valign(gtk::Align::Center);
        b.append(&k);
    }
    b
}

/// A row of the new look: icon, title, and what it does in grey at the right.
fn mac_line(symbol: &str, title: &str, subtitle: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 11);
    b.append(&crate::ui::mac::glyph::icon(symbol, 18, false));
    b.append(&super::text(title, &["mac-text"]));
    if !subtitle.is_empty() {
        let s = super::text(subtitle, &["mac-small"]);
        s.set_ellipsize(gtk::pango::EllipsizeMode::End);
        s.set_xalign(1.0);
        s.set_hexpand(true);
        b.append(&s);
    }
    b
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

    #[test]
    fn arrows_stop_at_the_ends() {
        assert_eq!(moved(0, -1, 4), 0);
        assert_eq!(moved(0, 1, 4), 1);
        assert_eq!(moved(3, 1, 4), 3);
        assert_eq!(moved(5, -1, 0), 0);
    }
}
