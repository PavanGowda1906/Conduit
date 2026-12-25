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

/// Closes the GlobalShortcuts portal session. App shutdown.
pub fn shutdown() {
    if let Some(c) = COORDINATOR.with(|slot| slot.borrow_mut().take()) {
        c.shutdown();
    }
}
