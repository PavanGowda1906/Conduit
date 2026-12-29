//! PC Mode's desktop as widgets inside one window: the phone's display, a taskbar, the app
//! launcher, Quick Settings, notifications with a calendar, the task view and Alt+Tab, the start
//! and stop screens.
//!
//! [`Controller`] is the only user: it connects a [`shell::Shell`] to the phone's display
//! (`crate::embed`) and to the PC Mode session (`crate::scrcpy_ui::pcmode::PcMode`), which owns it.
//!
//! The shell knows nothing about phones. It shows a [`ShellModel`] and reports a [`ShellAction`]
//! for everything the user does:
//!
//! ```ignore
//! let weak = Rc::downgrade(&controller);
//! let shell = Shell::new(&app, model, ShellActions::new(move |a| {
//!     if let Some(c) = weak.upgrade() { c.on_shell(a) }
//! }));
//! shell.present(true, None);                             // full screen, start screen visible
//! // ShellAction::Resized(size) arrives: create the phone display with exactly this size.
//! shell.set_picture(session.paintable().as_ref());       // any gdk::Paintable
//! shell.update(model);                                   // on every change; no splash: desktop
//! shell.destroy();                                       // the phone is put back
//! ```
//!
//! **Input.** `embed::Input` sits on the display area and feeds the phone. The shell handles its own
//! combinations (`keys::SHORTCUTS`) before that sees them, keeps Super, and hands every other key
//! straight to the phone while the display has the keyboard, so Conduit's own shortcuts don't
//! fire there. With a panel open they do.
//!
//! **Desktop shortcuts.** While the window is active and `capture_keys` is set, the shell asks
//! the compositor for its shortcuts (the Wayland keyboard-shortcuts-inhibit protocol, which
//! Hyprland, KWin, Mutter and sway have). Nothing in the compositor's configuration changes and
//! nothing stays behind after a crash. Super+Esc gives them back.
//!
//! | File | Contents |
//! |---|---|
//! | `controller.rs` | PC Mode's state to the model, actions to the phone, the engine |
//! | `model.rs` | model, actions, pure rules (unit-tested) |
//! | `keys.rs` | the shortcuts and swipes, one table |
//! | `shortcut_sheet.rs`, `osd.rs` | that table as a panel; the level bar of the volume and brightness keys |
//! | `shell.rs` | window, panels, focus, keys, messages |
//! | `display.rs` | the picture, 1:1 on physical pixels |
//! | `desk.rs` | icons on the desktop, its menu, dragging windows to an edge |
//! | `taskbar.rs`, `launcher.rs`, `quick.rs`, `notifications.rs`, `taskview.rs`, `splash.rs` | the parts |
//! | `time_habits.rs` | 12 or 24 hours and the first day of the week, as this desktop has them |
//! | `phone_desktop.rs`, `wallpaper.rs`, `style.rs` | the desktop's picture, stylesheet and small builders |
//!
//! Privacy: notification text and app names are shown, never logged.

mod controller;
mod desk;
mod display;
mod keys;
mod launcher;
pub(crate) mod layouts;
mod model;
mod notifications;
mod osd;
mod phone_desktop;
mod quick;
mod quick_more;
mod shell;
mod shortcut_sheet;
mod splash;
mod style;
mod taskbar;
mod taskview;
mod time_habits;
mod wallpaper;

#[cfg(test)]
mod whole;
#[cfg(test)]
mod browser;
#[cfg(test)]
mod shots;

pub use controller::Controller;
pub use model::{AppsState, Unread};
pub use shell::Panel;
#[cfg(test)]
pub use keys::combo;
pub use keys::{of_action, shortcut_key, Combo};
#[cfg(test)]
pub use {shell::Shell, shots::{bench_shell, sample_apps}};
pub use style::BAR_HEIGHT;
