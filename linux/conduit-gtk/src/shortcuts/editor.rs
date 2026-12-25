//! Settings › Keyboard Shortcuts (port of `UI/KeyboardShortcutsSection.swift`): every bindable
//! action by scope, search, in-place recording, clear and per-row reset, conflict warnings with a
//! Reassign dialog, Reset All, and the Global Shortcuts portal status (with a Hyprland hint).
//!
//! Recording uses a capture-phase key controller on the window, so modifier chords, arrows,
//! function keys and Space all arrive before any accelerator; the coordinator pauses every
//! shortcut meanwhile. Esc cancels, Backspace / Delete clears, leaving the window cancels. Key
//! events are never logged or stored beyond the chosen combo.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};

use super::catalog::{ShortcutAction, ShortcutScope};
use super::checker::all_conflicts;
use super::coordinator::ShortcutCoordinator;
use super::model::{Key, KeyCombo, Modifiers};
use super::store::Assignment;
use crate::design::icon::sym;
use crate::design::mac;
use crate::design::tokens::space;
use crate::design::widgets::lens::{chip, glass_list_lens, link_button};
use crate::design::widgets::set_accessible_label;
use crate::ui::settings::{ensure_css, panel, wrap_label, SettingRow};

struct Row {
    action: ShortcutAction,
    row: SettingRow,
    key_button: gtk::Button,
    label: gtk::ShortcutLabel,
    clear: gtk::Button,
    reset: gtk::Button,
}

struct Recording {
    action: ShortcutAction,
    window: gtk::Window,
    controller: gtk::EventControllerKey,
    active_handler: Option<glib::SignalHandlerId>,
}

/// One scope's collapsible section.
struct Scope {
    scope: ShortcutScope,
    root: gtk::Box,
    /// Folds it; only in the old look.
    toggle: Option<gtk::ToggleButton>,
    count: gtk::Label,
}

/// The editor's widgets, before anything is connected.
struct Parts {
    root: gtk::Widget,
    rows: Vec<Row>,
    scopes: Vec<Scope>,
    status: gtk::Label,
    hint: gtk::Widget,
    copy: gtk::Button,
    search: gtk::SearchEntry,
    reset_all: gtk::Button,
}

struct Editor {
    coord: Rc<ShortcutCoordinator>,
    rows: Vec<Row>,
    scopes: Vec<Scope>,
    status: gtk::Label,
    hint: gtk::Widget,
    reset_all: gtk::Button,
    query: RefCell<String>,
    errors: RefCell<HashMap<ShortcutAction, String>>,
    recording: RefCell<Option<Recording>>,
}

/// Sentence-case scope names for the Lens panel.
fn scope_title(scope: ShortcutScope) -> &'static str {
    match scope {
        ShortcutScope::AppNavigation => "App navigation",
        ShortcutScope::AppActions => "Actions and toggles",
        ShortcutScope::Phones => "Phones",
        ShortcutScope::MirrorMode => "Mirror mode",
        ShortcutScope::PcMode => "PC Mode",
    }
}

/// The editor as one preferences group (legacy entry point: wraps [`panel`]).
pub fn build(coord: &Rc<ShortcutCoordinator>) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();
    group.add(&panel_widget(coord));
    group
}

/// The new look: the status of the global shortcuts, the search, and a list for each scope.
fn mac_parts() -> Parts {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 20);
    let global = mac::List::new();
    let state = mac::Row::new("Global shortcuts").wrap();
    global.add(&state);
    let copy = mac::button("Copy binds", None, mac::Kind::Normal);
    copy.set_tooltip_text(Some("Copies bind lines for every Mirror Mode and PC Mode shortcut"));
    let hint = mac::Row::new("Hyprland ignores suggested keys")
        .subtitle("Copy the bind lines for the active scope into hyprland.conf.")
        .wrap()
        .trailing(&copy);
    global.add(&hint);
    root.append(&global.root);

    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let search = mac::search_field("Search shortcuts");
    search.set_hexpand(true);
    let reset_all = mac::button("Reset all", None, mac::Kind::Normal);
    reset_all.set_tooltip_text(Some("Every shortcut back to its default"));
    bar.append(&search);
    bar.append(&reset_all);
    let find = gtk::Box::new(gtk::Orientation::Vertical, 8);
    find.append(&bar);
    let how = mac::wrapped(mac::small("Click a shortcut to record a new one. Esc cancels, Backspace clears."));
    how.set_margin_start(4);
    find.append(&how);
    root.append(&find);

    let mut rows = Vec::new();
    let mut scopes = Vec::new();
    for scope in ShortcutScope::ALL {
        let s = mac::section(scope_title(scope));
        let count = mac::small("");
        if let Some(head) = s.title.parent().and_downcast::<gtk::Box>() {
            head.append(&count);
        }
        let list = mac::List::new();
        for action in ShortcutAction::in_scope(scope) {
            let r = make_row(action);
            list.root.append(&r.row.row);
            rows.push(r);
        }
        s.add(&list.root);
        root.append(&s.root);
        scopes.push(Scope { scope, root: s.root, toggle: None, count });
    }
    Parts { root: root.upcast(), rows, scopes, status: state.subtitle, hint: hint.root.upcast(), copy, search, reset_all }
}

/// The editor for the Settings page of the look that runs.
pub fn panel_widget(coord: &Rc<ShortcutCoordinator>) -> gtk::Widget {
    let parts = if mac::enabled() { mac_parts() } else { glass_parts() };
    connect(coord, parts)
}

/// The "Keyboard shortcuts" glass panel for the Settings dashboard.
fn glass_parts() -> Parts {
    ensure_css();
    let p = panel(
        "Keyboard shortcuts",
        Some("Click a shortcut to record a new one. Esc cancels, Backspace clears."),
    );
    let reset_all = link_button("Reset all");
    reset_all.set_tooltip_text(Some("Every shortcut back to its default"));
    p.trailing.append(&reset_all);

    // The global-shortcuts status, then search.
    let status_line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    status_line.add_css_class("cs-row");
    status_line.set_margin_top(space::S);
    let status_icon = crate::ui::settings::icon_tile(sym::KEYBOARD, true);
    let status_col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    status_col.set_valign(gtk::Align::Center);
    status_col.set_hexpand(true);
    status_col.append(&wrap_label("Global shortcuts", &["cg-row-title", "cg-ink-strong"]));
    let status = wrap_label("", &["cg-caption", "cg-ink-muted"]);
    status.set_lines(3);
    status.set_ellipsize(gtk::pango::EllipsizeMode::End);
    status_col.append(&status);
    status_line.append(&status_icon);
    status_line.append(&status_col);
    p.body.append(&status_line);
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search shortcuts"));
    search.add_css_class("cs-entry");
    search.set_hexpand(true);
    search.set_margin_top(space::S);
    search.set_margin_bottom(space::XS);
    set_accessible_label(&search, "Search shortcuts", false);
    p.body.append(&search);

    let hint = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    hint.add_css_class("cs-row");
    hint.set_margin_top(space::S);
    let hint_text = wrap_label(
        "Hyprland ignores suggested keys. Copy the bind lines for the active scope into hyprland.conf.",
        &["cg-caption", "cg-ink-body"],
    );
    hint_text.set_hexpand(true);
    let copy = chip("Copy binds", true);
    copy.set_tooltip_text(Some("Copies bind lines for every Mirror Mode and PC Mode shortcut"));
    hint.append(&hint_text);
    hint.append(&copy);
    hint.set_visible(is_hyprland());
    p.body.append(&hint);

    let mut rows = Vec::new();
    let mut scopes = Vec::new();
    for (i, scope) in ShortcutScope::ALL.into_iter().enumerate() {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_margin_top(if i == 0 { space::S } else { 2 });
        let toggle = gtk::ToggleButton::new();
        toggle.add_css_class("cs-disclosure");
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
        col.set_hexpand(true);
        col.set_valign(gtk::Align::Center);
        col.append(&wrap_label(scope_title(scope), &["cg-row-title", "cg-ink-strong"]));
        col.append(&wrap_label(scope.subtitle(), &["cg-caption", "cg-ink-muted"]));
        let count = gtk::Label::new(None);
        count.add_css_class("cg-section-meta");
        count.set_valign(gtk::Align::Center);
        let chevron = gtk::Image::from_icon_name("pan-end-symbolic");
        chevron.set_valign(gtk::Align::Center);
        line.append(&col);
        line.append(&count);
        line.append(&chevron);
        toggle.set_child(Some(&line));
        set_accessible_label(&toggle, scope_title(scope), false);
        let list = glass_list_lens();
        let revealer = gtk::Revealer::new();
        revealer.set_transition_type(gtk::RevealerTransitionType::SlideDown);
        revealer.set_child(Some(&list));
        root.append(&toggle);
        root.append(&revealer);
        toggle.connect_toggled(move |b| {
            let open = b.is_active();
            revealer.set_reveal_child(open);
            chevron.set_icon_name(Some(if open { "pan-down-symbolic" } else { "pan-end-symbolic" }));
            b.update_state(&[gtk::accessible::State::Expanded(Some(open))]);
        });
        for action in ShortcutAction::in_scope(scope) {
            let r = make_row(action);
            list.append(&r.row.row);
            rows.push(r);
        }
        p.body.append(&root);
        scopes.push(Scope { scope, root, toggle: Some(toggle), count });
    }
    Parts { root: p.root.upcast(), rows, scopes, status, hint: hint.upcast(), copy, search, reset_all }
}

fn connect(coord: &Rc<ShortcutCoordinator>, parts: Parts) -> gtk::Widget {
    let Parts { root, rows, scopes, status, hint, copy, search, reset_all } = parts;

    let ed = Rc::new(Editor {
        coord: Rc::clone(coord),
        rows,
        scopes,
        status,
        hint,
        reset_all: reset_all.clone(),
        query: RefCell::new(String::new()),
        errors: RefCell::new(HashMap::new()),
        recording: RefCell::new(None),
    });

    for (i, r) in ed.rows.iter().enumerate() {
        let w = Rc::downgrade(&ed);
        r.key_button.connect_clicked(move |b| {
            if let Some(ed) = w.upgrade() {
                ed.toggle_recording(i, b);
            }
        });
        let w = Rc::downgrade(&ed);
        let action = r.action;
        r.clear.connect_clicked(move |_| {
            if let Some(ed) = w.upgrade() {
                ed.stop_recording();
                ed.errors.borrow_mut().remove(&action);
                ed.coord.unassign(action);
            }
        });
        let w = Rc::downgrade(&ed);
        r.reset.connect_clicked(move |_| {
            if let Some(ed) = w.upgrade() {
                ed.stop_recording();
                ed.errors.borrow_mut().remove(&action);
                ed.coord.reset(action);
            }
        });
    }
    {
        let w = Rc::downgrade(&ed);
        search.connect_search_changed(move |e| {
            if let Some(ed) = w.upgrade() {
                *ed.query.borrow_mut() = e.text().to_string();
                ed.refresh();
            }
        });
    }
    {
        let w = Rc::downgrade(&ed);
        reset_all.connect_clicked(move |b| {
            if let Some(ed) = w.upgrade() {
                ed.confirm_reset_all(b);
            }
        });
    }
    {
        let w = Rc::downgrade(&ed);
        copy.connect_clicked(move |b| {
            if let Some(ed) = w.upgrade() {
                b.clipboard().set_text(&ed.hyprland_binds());
                ed.coord.toast("Bind lines copied");
            }
        });
    }
    {
        let w = Rc::downgrade(&ed);
        coord.subscribe(move || {
            if let Some(ed) = w.upgrade() {
                ed.refresh();
            }
        });
    }
    {
        // Leaving Settings (the panel unmapped) ends a recording.
        let w = Rc::downgrade(&ed);
        root.connect_unmap(move |_| {
            if let Some(ed) = w.upgrade() {
                ed.stop_recording();
            }
        });
    }
    // The first scope starts open so the panel shows real rows; the rest stay folded.
    if let Some(first) = ed.scopes.first().and_then(|s| s.toggle.as_ref()) {
        first.set_active(true);
    }
    ed.refresh();
    // The rows hold the only strong reference through their closures' upgrades; keep it alive
    // for the panel's lifetime.
    let keep = RefCell::new(Some(ed));
    root.connect_destroy(move |_| {
        if let Some(ed) = keep.borrow_mut().take() {
            ed.stop_recording();
        }
    });
    root
}

fn make_row(action: ShortcutAction) -> Row {
    let row = SettingRow::new(None, action.title(), "");
    row.row.set_activatable(false);
    let new = mac::enabled();
    let icon = gtk::Image::from_icon_name(action.icon());
    icon.set_pixel_size(18);
    icon.add_css_class("cg-ink-muted");
    icon.set_valign(gtk::Align::Center);
    icon.set_size_request(24, -1);
    if let Some(line) = row.row.child().and_downcast::<gtk::Box>().filter(|_| !new) {
        line.prepend(&icon);
    }
    let label = gtk::ShortcutLabel::builder().disabled_text("Unassigned").build();
    let key_button = gtk::Button::builder()
        .child(&label)
        .valign(gtk::Align::Center)
        .tooltip_text("Record a new shortcut")
        .css_classes(["cs-keycap"])
        .build();
    set_accessible_label(&key_button, &format!("{}: record a new shortcut", action.title()), false);
    let small = |old_icon: &str, path: &'static str, tip: &str, name: &str| {
        let b = if new {
            let b = mac::icon_button(path, tip);
            b.add_css_class("mac-mut");
            b
        } else {
            gtk::Button::builder().icon_name(old_icon).valign(gtk::Align::Center).css_classes(["cg-ibtn"]).tooltip_text(tip).build()
        };
        set_accessible_label(&b, name, false);
        b
    };
    let clear = small("edit-clear-symbolic", mac::ic::CLOSE, "Clear", &format!("Clear {}", action.title()));
    let reset =
        small("edit-undo-symbolic", mac::ic::ROTATE, "Reset to default", &format!("Reset {} to its default", action.title()));
    row.set_trailing(&key_button);
    row.append_trailing(&clear);
    row.append_trailing(&reset);
    Row { action, row, key_button, label, clear, reset }
}

/// GTK reserves 50 px for each modifier's name.
fn tighten(label: &gtk::ShortcutLabel) {
    let mut c = label.first_child();
    while let Some(k) = c {
        k.set_size_request(-1, -1);
        c = k.next_sibling();
    }
}

fn is_hyprland() -> bool {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
        || std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_ascii_lowercase().contains("hyprland"))
}

impl Editor {
    fn refresh(&self) {
        let store = self.coord.store();
        let bindings = store.bindings();
        let conflicts = all_conflicts(&bindings);
        let query = self.query.borrow().clone();
        let errors = self.errors.borrow();
        let recording = self.recording.borrow().as_ref().map(|r| r.action);
        let status = self.coord.portal_status();
        let active = self.coord.active_scope();

        for r in &self.rows {
            let combo = bindings.get(&r.action).copied();
            r.row.row.set_visible(r.action.matches(&query, combo));
            if recording != Some(r.action) {
                r.label.set_accelerator(&combo.map(KeyCombo::to_accel).unwrap_or_default());
                if mac::enabled() {
                    tighten(&r.label);
                }
                r.key_button.set_child(Some(&r.label));
                r.key_button.remove_css_class("cs-recording");
            }
            r.clear.set_sensitive(combo.is_some());
            r.reset.set_visible(store.is_customized(r.action));
            let subtitle = if let Some(e) = errors.get(&r.action) {
                e.clone()
            } else if let Some(others) = conflicts.get(&r.action) {
                let names: Vec<&str> = others.iter().map(|a| a.title()).collect();
                format!("Also used by {}", names.join(", "))
            } else if r.action.scope().uses_global_hotkeys() && active == Some(r.action.scope()) {
                match self.coord.portal_trigger(r.action) {
                    Some(t) if !t.is_empty() => format!("Desktop binding: {t}"),
                    _ => String::new(),
                }
            } else {
                String::new()
            };
            r.row.set_subtitle(&subtitle);
            if errors.contains_key(&r.action) || conflicts.contains_key(&r.action) {
                r.row.subtitle.add_css_class("cs-warn-text");
            } else {
                r.row.subtitle.remove_css_class("cs-warn-text");
            }
        }
        for s in &self.scopes {
            let total = self.rows.iter().filter(|r| r.action.scope() == s.scope).count();
            let shown = self
                .rows
                .iter()
                .filter(|r| r.action.scope() == s.scope && r.row.row.is_visible())
                .count();
            s.root.set_visible(shown > 0);
            s.count.set_text(&if query.trim().is_empty() {
                format!("{total}")
            } else {
                format!("{shown} of {total}")
            });
            if let Some(t) = s.toggle.as_ref().filter(|_| !query.trim().is_empty() && shown > 0) {
                t.set_active(true);
            }
        }
        self.reset_all.set_sensitive(store.has_customizations());
        self.status.set_text(&status.message());
        self.status.set_visible(!status.message().is_empty());
        self.status.set_tooltip_text(Some(&status.message()));
        self.hint.set_visible(is_hyprland() && status.is_usable());
    }

    fn hyprland_binds(&self) -> String {
        let app_id = self.coord.app_id().unwrap_or_default();
        let store = self.coord.store();
        let mut out = String::from("# Conduit global shortcuts (bound while Mirror or PC Mode runs)\n");
        for scope in [ShortcutScope::MirrorMode, ShortcutScope::PcMode] {
            for (action, combo) in store.bindings_in(scope) {
                let (mods, key) = combo.hyprland_bind();
                out.push_str(&format!("bind = {mods}, {key}, global, {app_id}:{}\n", action.id()));
            }
        }
        out
    }

    fn confirm_reset_all(self: &Rc<Self>, anchor: &gtk::Button) {
        self.stop_recording();
        let dialog = adw::AlertDialog::new(
            Some("Reset all shortcuts?"),
            Some("Every action goes back to its default shortcut."),
        );
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("reset", "Reset All");
        dialog.set_response_appearance("reset", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let w = Rc::downgrade(self);
        dialog.connect_response(None, move |_, resp| {
            if resp == "reset" {
                if let Some(ed) = w.upgrade() {
                    ed.errors.borrow_mut().clear();
                    ed.coord.reset_all();
                }
            }
        });
        dialog.present(Some(anchor));
    }

    // ---- Recording ----

    fn toggle_recording(self: &Rc<Self>, index: usize, button: &gtk::Button) {
        let Some(action) = self.rows.get(index).map(|r| r.action) else { return };
        let was = self.recording.borrow().as_ref().map(|r| r.action);
        self.stop_recording();
        if was == Some(action) {
            return;
        }
        let Some(window) = button.root().and_downcast::<gtk::Window>() else { return };
        let controller = gtk::EventControllerKey::new();
        controller.set_propagation_phase(gtk::PropagationPhase::Capture);
        let w = Rc::downgrade(self);
        controller.connect_key_pressed(move |ctrl, keyval, keycode, state| {
            match w.upgrade() {
                Some(ed) => ed.on_key(ctrl, keyval, keycode, state),
                None => glib::Propagation::Proceed,
            }
        });
        window.add_controller(controller.clone());
        let w = Rc::downgrade(self);
        let active_handler = window.connect_is_active_notify(move |win| {
            if !win.is_active() {
                if let Some(ed) = w.upgrade() {
                    ed.stop_recording();
                }
            }
        });
        self.errors.borrow_mut().remove(&action);
        *self.recording.borrow_mut() =
            Some(Recording { action, window, controller, active_handler: Some(active_handler) });
        self.coord.set_recording(true);
        self.show_prompt(action, Modifiers::NONE);
        self.refresh();
    }

    fn stop_recording(&self) {
        let rec = self.recording.borrow_mut().take();
        if let Some(mut rec) = rec {
            rec.window.remove_controller(&rec.controller);
            if let Some(id) = rec.active_handler.take() {
                rec.window.disconnect(id);
            }
            self.coord.set_recording(false);
            self.refresh();
        }
    }

    fn show_prompt(&self, action: ShortcutAction, held: Modifiers) {
        let Some(r) = self.rows.iter().find(|r| r.action == action) else { return };
        let text = if held.is_empty() { "Press a shortcut…".to_owned() } else { format!("{}…", held.display_prefix()) };
        let label = gtk::Label::builder().label(text).build();
        r.key_button.set_child(Some(&label));
        r.key_button.add_css_class("cs-recording");
    }

    fn on_key(
        self: &Rc<Self>,
        ctrl: &gtk::EventControllerKey,
        keyval: gdk::Key,
        keycode: u32,
        state: gdk::ModifierType,
    ) -> glib::Propagation {
        let Some(action) = self.recording.borrow().as_ref().map(|r| r.action) else {
            return glib::Propagation::Proceed;
        };
        let mods = modifiers_from_state(state);
        let name = keyval.name().map(|n| n.to_string()).unwrap_or_default();
        if Key::is_modifier_keysym(&name) {
            self.show_prompt(action, mods | modifier_of_keysym(&name));
            return glib::Propagation::Stop;
        }
        // The unshifted key (Shift+1 arrives as `exclam`), lowercased.
        let display = self.recording.borrow().as_ref().map(|r| WidgetExt::display(&r.window));
        let base = display
            .and_then(|d| d.translate_key(keycode, gdk::ModifierType::empty(), ctrl.group() as i32))
            .map(|(k, ..)| k)
            .unwrap_or(keyval)
            .to_lower();
        let base_name = base.name().map(|n| n.to_string()).unwrap_or_default();
        if mods.is_empty() && base_name == "Escape" {
            self.stop_recording();
            return glib::Propagation::Stop;
        }
        if mods.is_empty() && (base_name == "BackSpace" || base_name == "Delete") {
            self.stop_recording();
            self.coord.unassign(action);
            return glib::Propagation::Stop;
        }
        let Some(key) = Key::from_name(&base_name) else {
            self.errors.borrow_mut().insert(action, "Conduit can't use this key; pick another".to_owned());
            self.refresh();
            self.show_prompt(action, Modifiers::NONE);
            return glib::Propagation::Stop;
        };
        let combo = KeyCombo::new(key, mods);
        match self.coord.assign(combo, action) {
            Assignment::Saved | Assignment::Unchanged => {
                self.errors.borrow_mut().remove(&action);
                self.stop_recording();
            }
            Assignment::Invalid(e) => {
                // Keep recording: the next chord may be fine.
                self.errors.borrow_mut().insert(action, e.message());
                self.refresh();
                self.show_prompt(action, Modifiers::NONE);
            }
            Assignment::Conflict(others) => {
                self.stop_recording();
                self.ask_reassign(action, combo, &others);
            }
        }
        glib::Propagation::Stop
    }

    fn ask_reassign(self: &Rc<Self>, action: ShortcutAction, combo: KeyCombo, others: &[ShortcutAction]) {
        let Some(anchor) = self.rows.iter().find(|r| r.action == action).map(|r| r.key_button.clone()) else { return };
        let names: Vec<&str> = others.iter().map(|a| a.title()).collect();
        let dialog = adw::AlertDialog::new(
            Some(&format!("{} is already in use", combo.display())),
            Some(&format!(
                "It is assigned to {}. Reassign it to {}? The other action becomes unassigned.",
                names.join(", "),
                action.title()
            )),
        );
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("reassign", "Reassign");
        dialog.set_response_appearance("reassign", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("reassign"));
        dialog.set_close_response("cancel");
        let w = Rc::downgrade(self);
        dialog.connect_response(None, move |_, resp| {
            if resp == "reassign" {
                if let Some(ed) = w.upgrade() {
                    if let Assignment::Invalid(e) = ed.coord.reassign(combo, action) {
                        ed.errors.borrow_mut().insert(action, e.message());
                        ed.refresh();
                    }
                }
            }
        });
        dialog.present(Some(&anchor));
    }
}

fn modifiers_from_state(state: gdk::ModifierType) -> Modifiers {
    let mut m = Modifiers::NONE;
    if state.contains(gdk::ModifierType::CONTROL_MASK) {
        m |= Modifiers::CTRL;
    }
    if state.contains(gdk::ModifierType::ALT_MASK) {
        m |= Modifiers::ALT;
    }
    if state.contains(gdk::ModifierType::SHIFT_MASK) {
        m |= Modifiers::SHIFT;
    }
    if state.intersects(gdk::ModifierType::SUPER_MASK | gdk::ModifierType::META_MASK) {
        m |= Modifiers::SUPER;
    }
    m
}

/// The modifier a modifier key adds (its own press is not yet in the event state).
fn modifier_of_keysym(name: &str) -> Modifiers {
    if name.starts_with("Control") {
        Modifiers::CTRL
    } else if name.starts_with("Alt") {
        Modifiers::ALT
    } else if name.starts_with("Shift") {
        Modifiers::SHIFT
    } else if name.starts_with("Super") || name.starts_with("Meta") {
        Modifiers::SUPER
    } else {
        Modifiers::NONE
    }
}
