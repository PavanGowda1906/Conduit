//! The new look: Pixel OS (Material 3 Expressive) colours and shapes on a quiet desktop layout, Inter,
//! solid surfaces. The module keeps its first name, `mac`; nothing in it looks like a Mac. Everything a page needs is here; the window around it is
//! [`crate::ui::mac`].
//!
//! | File | Contents |
//! |---|---|
//! | `tokens.rs` | [`Palette`] for dark and light, sizes, the CSS colour names `@mac_*` |
//! | `css.rs` | the one stylesheet, classes `mac-*` |
//! | `icon.rs` | [`icon()`]: line icons that take the CSS `color`, names in [`ic`] |
//! | `page.rs` | [`Page`], [`ToolGroup`], [`Section`] |
//! | `list.rs` | [`List`], [`Row`] |
//! | `controls.rs` | buttons, [`Segmented`], [`switch`], [`Slider`], fields, menus, dialogs |
//! | `cards.rs` | [`card`], [`Tile`], [`Stat`], [`Bar`], [`AppTile`], [`Thumb`], [`DropZone`], [`empty`], [`Notice`], [`PictureChoice`] |
//! | `lights.rs` | [`WindowButtons`] |
//!
//! The switch is [`enabled`]: `CONDUIT_UI=mac` or `CONDUIT_UI=old`, else [`DEFAULT_ON`].

// Shared by pages that are written at the same time: not every builder has a caller yet.
#![allow(dead_code, unused_imports)]

mod cards;
mod controls;
pub mod css;
mod icon;
mod lights;
mod list;
mod page;
pub mod tokens;

pub use cards::{
    app_label, caption, card, card_padded, empty, phone_art, plate, AppTile, Bar, DropZone, Fill, Plate, Notice, NoticeKind,
    PhoneArt, PictureChoice, Stat, Thumb, Tile,
};
pub use controls::{
    button, confirm, destructive, dialog, icon_button, link, menu, menu_popover, muted, popover, primary, search_field, set_button,
    small, strong, switch, text_field, title, tool_popover, value, wrapped, Kind, MenuItem, Segmented, Slider,
};
pub use icon::{ic, icon, tinted, Icon, Tint};
pub use lights::{Side, WindowButtons};
pub use list::{List, Row};
pub use page::{section, section_link, Columns, Page, Section, ToolGroup};
pub use tokens::Palette;

use crate::theme::color::Rgb;
use crate::theme::roles::ThemeRoles;
use crate::ui::Ctx;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::OnceLock;

/// The look without `CONDUIT_UI`. Flip it when the pages are done.
pub const DEFAULT_ON: bool = false;
/// `mac` or `old`: overrides [`DEFAULT_ON`] for one run.
pub const ENV_UI: &str = "CONDUIT_UI";
fn chosen(value: Option<&str>) -> bool {
    match value.map(str::trim) {
        Some("mac") => true,
        Some("old") => false,
        _ => DEFAULT_ON,
    }
}

/// The new look is on for this process.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| chosen(std::env::var(ENV_UI).ok().as_deref()))
}

/// The palette's colours in the shape the older widgets (dialogs, search, alerts) are coloured by.
pub fn roles(dark: bool) -> ThemeRoles {
    let p = Palette::of(dark);
    let c = Rgb::from_u32;
    ThemeRoles {
        is_dark: dark,
        seed: c(p.blue),
        surface: c(p.bg),
        surface_container_lowest: c(p.bg),
        surface_container_low: c(p.side),
        surface_container: c(p.card),
        surface_container_high: c(p.raised),
        surface_container_highest: c(p.ctl),
        primary: c(p.link),
        on_primary: c(p.on_blue),
        primary_container: c(p.blue),
        on_primary_container: c(p.on_blue),
        secondary_container: c(p.seg),
        on_secondary_container: c(p.on_seg),
        on_surface: c(p.ink),
        on_surface_variant: c(p.mut_ink),
        outline: c(p.mut_ink),
        outline_variant: c(p.track),
        error: c(p.red),
        error_container: c(if dark { 0x93000A } else { 0xFFDAD6 }),
        on_error_container: c(if dark { 0xFFDAD6 } else { 0x410002 }),
    }
}

struct Style {
    provider: gtk::CssProvider,
    loaded: RefCell<String>,
}

impl Style {
    fn refresh(&self) {
        let sheet = css::stylesheet(&Palette::of(adw::StyleManager::default().is_dark()));
        if *self.loaded.borrow() != sheet {
            self.provider.load_from_string(&sheet);
            self.loaded.replace(sheet);
        }
    }
}

thread_local!(static STYLE: RefCell<Option<Rc<Style>>> = const { RefCell::new(None) });

/// Loads the stylesheet and follows light and dark. Does nothing in the old look.
pub fn install(_ctx: Option<&Ctx>) {
    if !enabled() || STYLE.with(|s| s.borrow().is_some()) {
        return;
    }
    let Some(display) = gtk::gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 6);
    let s = Rc::new(Style { provider, loaded: RefCell::default() });
    s.refresh();
    let me = Rc::clone(&s);
    adw::StyleManager::default().connect_dark_notify(move |_| me.refresh());
    STYLE.with(|slot| *slot.borrow_mut() = Some(s));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_decides_and_the_constant_is_the_default() {
        assert!(chosen(Some("mac")) && chosen(Some(" mac ")));
        assert!(!chosen(Some("old")));
        assert_eq!(chosen(None), DEFAULT_ON);
        assert_eq!(chosen(Some("x")), DEFAULT_ON);
    }

    #[test]
    fn older_widgets_get_the_same_colours() {
        for dark in [true, false] {
            let (r, p) = (roles(dark), Palette::of(dark));
            assert_eq!(r.is_dark, dark);
            assert_eq!(r.surface.to_u32(), p.bg);
            assert_eq!(r.primary_container.to_u32(), p.blue);
        }
    }
}
