//! PixelOS Material 3 Expressive theming for the Linux app (port of `macos/DESIGN.md`,
//! `UI/PixelTheme/*`, `Helpers/{ThemeColor,ThemeRoles,TerminalTheme}.swift` and
//! `UI/ThemeStudioCard.swift`).
//!
//! * [`tonal`]: Monet-style tonal palettes from one seed (OKLCh hue/chroma + CIELAB tone, an
//!   HCT approximation), unit-tested.
//! * [`roles`]: the 20 Material roles from the five seed presets, the phone's Material You system
//!   palettes (`PhoneThemeInfo`) and terminal themes.
//! * [`terminal`]: the bundled 819 Ghostty themes (or a packaged copy in
//!   `/usr/share/conduit/themes/terminal-themes.json`) plus user theme files, with search and a
//!   dark/light filter; [`library`] lists the user's files and follows their changes, [`theme_file`] reads
//!   one.
//! * [`css`]: the GTK stylesheet (libadwaita named colors + PixelOS shapes, Plus Jakarta Sans when
//!   installed).
//! * [`store`]: settings, `adw::StyleManager` (Light / Dark / System), the CSS provider, the
//!   phone palette feed and the `set_mac_theme` push.
//! * [`studio`]: the Theme Studio preferences group for the Settings page.
//!
//! # Wiring
//!
//! ```ignore
//! // main.rs
//! mod theme;
//! // app.rs, once the window's Ctx exists (after ui::widgets::install_css()):
//! crate::theme::install(&ctx);
//! // ui/settings.rs, inside build():
//! page.append(&crate::theme::studio::card(ctx, &crate::theme::install(ctx)));
//! ```

// Parts of the API (search helpers, tone accessors) are used only by tests or the studio.
#![allow(dead_code)]

pub mod color;
pub mod css;
pub mod library;
pub mod roles;
pub mod seed;
pub mod store;
pub mod studio;
pub mod terminal;
mod theme_list;
pub mod theme_file;
pub mod tonal;
pub mod wallpaper;

pub use store::ThemeStore;

use crate::ui::Ctx;
use std::cell::RefCell;
use std::rc::Rc;

thread_local! {
    static STORE: RefCell<Option<Rc<ThemeStore>>> = const { RefCell::new(None) };
}

/// Creates the app-wide theme store once (main thread, after `adw::init` / app startup) and
/// applies the saved theme. Later calls return the same store.
pub fn install(ctx: &Ctx) -> Rc<ThemeStore> {
    if let Some(s) = store() {
        return s;
    }
    let s = ThemeStore::new(ctx);
    STORE.with(|cell| *cell.borrow_mut() = Some(Rc::clone(&s)));
    s
}

/// The installed store, if [`install`] ran.
pub fn store() -> Option<Rc<ThemeStore>> {
    STORE.with(|cell| cell.borrow().clone())
}
