//! The new look of everything about the phone ([`crate::design::mac`]): the pane's parts (`layout.rs`,
//! `chrome.rs`), and the pages Phone (`phone.rs`) and Camera (`camera.rs`) with what they share
//! (`parts.rs`).

pub mod camera;
pub mod chrome;
pub mod layout;
mod parts;
pub mod phone;

use crate::design::mac::tokens;

/// Loads the few rules the phone's own parts need besides [`crate::design::mac`]'s.
pub(super) fn install_css() {
    thread_local!(static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let Some(display) = gtk::gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(&css());
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 7);
}

/// Radii and colours are the design's own ([`tokens`], `@mac_*`).
fn css() -> String {
    let (card, field) = (tokens::RADIUS_CARD, tokens::RADIUS_FIELD);
    format!(
        r#"
button.mac-shot {{ padding: 0; border: none; border-radius: {field}px; background: none; box-shadow: none; color: @mac_ink; font-weight: 400; }}
button.mac-shot:hover .mac-thumb {{ box-shadow: 0 0 0 2px alpha(@mac_link, 0.7); }}
button.mac-shot:focus-visible, button.mac-pick:focus-visible {{ outline: 3px solid alpha(@mac_blue, 0.65); outline-offset: 2px; }}
button.mac-pick {{ min-height: 38px; padding: 6px 10px; border: none; border-radius: {field}px; background: none; box-shadow: none; color: @mac_ink; font-weight: 400; }}
button.mac-pick:hover {{ background-color: @mac_hover; }}
button.mac-pick.on {{ background-color: @mac_sel; }}
.mac-group.mac-phone-bar {{ min-height: 48px; padding: 0 6px; }}
.mac-phone-bar button.mac-ib.phone {{ min-width: 42px; min-height: 42px; margin: 3px 0; }}
.cm-on-picture button.mac-btn label {{ color: inherit; }}
.mac-pane .cm-drop {{ border-radius: {card}px; }}
"#
    )
}
