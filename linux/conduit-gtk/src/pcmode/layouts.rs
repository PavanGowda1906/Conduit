//! The five window layouts side by side in the taskbar (`tilingSwitcher` of the Mac's `TaskbarView.swift`),
//! and the route in the tray. The one button with a menu stays for narrow windows.

use super::model::{Link, LinkKind, ShellAction, TileLayout};
use super::shell::Cx;
use super::style::{self, row, set_class};
use super::taskbar::draw_layout;
use gtk::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

/// The Mac's names. `None`: the windows are where the user put them.
pub fn title(l: Option<TileLayout>) -> &'static str {
    match l {
        None => "Floating",
        Some(TileLayout::Split50) => "Two, half and half",
        Some(TileLayout::Split60) => "Two, the left one larger",
        Some(TileLayout::MasterStack) => "One large, the rest beside it",
        Some(TileLayout::Grid2x2) => "Four in a square",
        Some(TileLayout::Monocle) => "One window",
    }
}

fn tip(l: TileLayout, active: bool) -> String {
    let name = title(Some(l));
    if active { format!("{name} (click again for Floating)") } else { name.to_owned() }
}

/// A click on the layout in use ends it.
fn picked(now: Option<TileLayout>, l: TileLayout) -> Option<TileLayout> {
    (now != Some(l)).then_some(l)
}

/// `Cable · 4 ms`, or the name alone. Nothing while there is no link.
pub fn route_text(l: &Link) -> Option<String> {
    let name = match l.kind {
        LinkKind::Usb => "Cable",
        LinkKind::Wifi => "Wi-Fi",
        LinkKind::Lost => return None,
    };
    Some(l.latency_ms.map_or_else(|| name.to_owned(), |ms| format!("{name} · {ms} ms")))
}

pub struct LayoutSwitcher {
    pub root: gtk::Box,
    buttons: [(TileLayout, gtk::Button); 5],
    now: Rc<Cell<Option<TileLayout>>>,
}

impl LayoutSwitcher {
    pub fn new(cx: &Cx) -> LayoutSwitcher {
        let root = row(4);
        root.add_css_class("pc-layouts");
        root.set_valign(gtk::Align::Center);
        let now: Rc<Cell<Option<TileLayout>>> = Rc::default();
        let buttons = TileLayout::ALL.map(|l| {
            let glyph = gtk::DrawingArea::new();
            glyph.set_content_width(16);
            glyph.set_content_height(12);
            glyph.set_halign(gtk::Align::Center);
            glyph.set_valign(gtk::Align::Center);
            glyph.set_draw_func(move |a, cr, w, h| draw_layout(a, cr, w, h, Some(l)));
            let b = style::button(&glyph, title(Some(l)), &[]);
            b.set_tooltip_text(Some(&tip(l, false)));
            let (cx, now) = (cx.clone(), Rc::clone(&now));
            b.connect_clicked(move |_| {
                cx.close_panels();
                cx.send(ShellAction::SetLayout(picked(now.get(), l)));
            });
            root.append(&b);
            (l, b)
        });
        LayoutSwitcher { root, buttons, now }
    }

    pub fn set(&self, now: Option<TileLayout>) {
        if self.now.replace(now) == now {
            return;
        }
        for (l, b) in &self.buttons {
            let active = now == Some(*l);
            set_class(b, "pc-on", active);
            b.set_tooltip_text(Some(&tip(*l, active)));
            style::name_for_a11y(b, &tip(*l, active));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_click_lets_the_windows_float() {
        assert_eq!(picked(None, TileLayout::Grid2x2), Some(TileLayout::Grid2x2));
        assert_eq!(picked(Some(TileLayout::Split50), TileLayout::Grid2x2), Some(TileLayout::Grid2x2));
        assert_eq!(picked(Some(TileLayout::Grid2x2), TileLayout::Grid2x2), None);
        assert_eq!(tip(TileLayout::Split50, false), "Two, half and half");
        assert_eq!(tip(TileLayout::Split50, true), "Two, half and half (click again for Floating)");
    }

    #[test]
    fn the_route_is_named_with_its_latency() {
        let link = |kind, latency_ms| Link { kind, latency_ms, ..Link::default() };
        assert_eq!(route_text(&link(LinkKind::Usb, Some(2))).as_deref(), Some("Cable · 2 ms"));
        assert_eq!(route_text(&link(LinkKind::Wifi, Some(4))).as_deref(), Some("Wi-Fi · 4 ms"));
        assert_eq!(route_text(&link(LinkKind::Wifi, None)).as_deref(), Some("Wi-Fi"));
        assert_eq!(route_text(&link(LinkKind::Lost, Some(4))), None);
    }
}
