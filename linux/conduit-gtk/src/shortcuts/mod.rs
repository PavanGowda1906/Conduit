//! Keyboard shortcuts for Conduit on Linux (port of the macOS `KeyboardShortcuts`,
//! `ShortcutStore`, `HotkeyBindings`, `ShortcutCoordinator` and `KeyboardShortcutsSection`).
//!
//! - [`catalog`]: every bindable action, its scope and default (Ctrl for Cmd, Ctrl+Alt for the
//!   Mirror Mode and PC Mode scopes). Ids match the macOS ones.
//! - [`model`]: modifiers, keys and combos; GTK accelerator, portal trigger and display forms.
//! - [`checker`]: validation, reserved combos and conflict detection.
//! - [`store`]: defaults plus overrides-only persistence (`$XDG_CONFIG_HOME/conduit/shortcuts.json`).
//! - [`cycle`]: PC Mode Focus Next / Previous Window order.
//! - [`portal`]: `org.freedesktop.portal.GlobalShortcuts` client (zbus on tokio).
//! - [`coordinator`]: in-app accelerators (`app.shortcut('<id>')`) plus global hot keys for the
//!   active scope, and the action registry features plug into.
//! - [`editor`]: the Settings group with the recorder rows.
//! - [`handlers`]: what each action does (the action -> feature table) and the Mirror / PC Mode
//!   scope tracking.
//!
//! Entry points: [`install`] once at startup (it also wires [`handlers`]), [`editor::panel_widget`]
//! in Settings.

// Public API for features wired after this module (PC Mode, Mirror, Settings); not all of it is
// called yet.
#![allow(dead_code)]

pub mod catalog;
pub mod checker;
pub mod coordinator;
pub mod cycle;
pub mod editor;
pub mod handlers;
pub mod model;
pub mod portal;
pub mod store;

#[allow(unused_imports)]
pub use catalog::{ShortcutAction, ShortcutScope};
pub use coordinator::ShortcutCoordinator;
#[allow(unused_imports)]
pub use model::{Key, KeyCombo, Modifiers};

use gtk::gdk;
use gtk::prelude::*;
use std::rc::Rc;

/// Installs the shortcut system on `ctx.app`: registers `app.shortcut`, applies accelerators,
/// loads the overrides and starts the GlobalShortcuts portal worker. Keep the returned handle
/// (features call `on_action` / `set_active_scope` on it; Settings builds its editor from it).
pub fn install(ctx: &crate::ui::Ctx) -> Rc<ShortcutCoordinator> {
    if let Some(c) = coordinator() {
        return c;
    }
    let c = ShortcutCoordinator::install(ctx);
    COORDINATOR.with(|slot| *slot.borrow_mut() = Some(Rc::clone(&c)));
    handlers::install(ctx, &c);
    c
}

thread_local! {
    static COORDINATOR: std::cell::RefCell<Option<Rc<ShortcutCoordinator>>> =
        const { std::cell::RefCell::new(None) };
}

/// The installed coordinator, if [`install`] ran (main thread only).
pub fn coordinator() -> Option<Rc<ShortcutCoordinator>> {
    COORDINATOR.with(|slot| slot.borrow().clone())
}

/// The user's keys for `action` now: the shipped ones until the store is there, `None` when unassigned.
pub fn combo(action: ShortcutAction) -> Option<KeyCombo> {
    match coordinator() {
        Some(c) => c.combo(action),
        None => action.default_combo(),
    }
}

/// Shows the keys of `action` (`Ctrl+K`) with `f`: now, and again whenever the user changes them.
pub fn follow<W: IsA<gtk::Widget>>(w: &W, action: ShortcutAction, f: impl Fn(&W, Option<&str>) + 'static) {
    let text = move || combo(action).map(|c| c.display());
    f(w, text().as_deref());
    if let Some(c) = coordinator() {
        let weak = w.downgrade();
        let id = c.subscribe(move || {
            if let Some(w) = weak.upgrade() {
                f(&w, text().as_deref());
            }
        });
        let c = Rc::downgrade(&c);
        w.connect_destroy(move |_| {
            if let Some(c) = c.upgrade() {
                c.unsubscribe(id);
            }
        });
    }
}

/// `Search (Ctrl+K)`.
pub fn with_keys(text: &str, keys: Option<&str>) -> String {
    match keys {
        Some(k) => format!("{text} ({k})"),
        None => text.to_owned(),
    }
}

/// `combo` as GTK names the key and the modifiers of a key event.
pub fn chord(combo: KeyCombo) -> Option<(gdk::Key, gdk::ModifierType)> {
    let mods = [
        (Modifiers::CTRL, gdk::ModifierType::CONTROL_MASK),
        (Modifiers::ALT, gdk::ModifierType::ALT_MASK),
        (Modifiers::SHIFT, gdk::ModifierType::SHIFT_MASK),
        (Modifiers::SUPER, gdk::ModifierType::SUPER_MASK),
    ];
    let mask = mods.into_iter().filter(|(m, _)| combo.mods.contains(*m)).fold(gdk::ModifierType::empty(), |all, (_, g)| all | g);
    gdk::Key::from_name(combo.key.name()).map(|k| (k.to_lower(), mask))
}

/// Closes the GlobalShortcuts portal session. App shutdown.
pub fn shutdown() {
    if let Some(c) = COORDINATOR.with(|slot| slot.borrow_mut().take()) {
        c.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_default_is_a_key_gtk_knows() {
        for a in ShortcutAction::ALL {
            if let Some(c) = a.default_combo() {
                let (key, _) = chord(c).unwrap_or_else(|| panic!("{}", a.id()));
                assert_ne!(key, gdk::Key::VoidSymbol, "{}", a.id());
            }
        }
        let both = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK;
        assert_eq!(ShortcutAction::MirrorGameMode.default_combo().and_then(chord), Some((gdk::Key::g, both)));
        assert_eq!(ShortcutAction::PcSnapLeft.default_combo().and_then(chord), Some((gdk::Key::Left, both)));
    }

    #[test]
    fn a_text_names_its_keys_while_there_are_some() {
        assert_eq!(with_keys("Search", Some("Ctrl+K")), "Search (Ctrl+K)");
        assert_eq!(with_keys("Search", None), "Search");
    }
}
