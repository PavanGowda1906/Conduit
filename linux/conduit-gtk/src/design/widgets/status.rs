//! HeroHeader, StatusPill (route dot + label) and the battery ring. Every value comes from the
//! caller (live state); nothing here invents a reading.

use super::{set_accessible_label, text};
use gtk::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

/// The link to the phone, as the status pill shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Usb,
    Wifi,
    Connecting,
    Offline,
}

impl Route {
    fn dot_class(self) -> &'static str {
        match self {
            Route::Usb => "cg-route-usb",
            Route::Wifi => "cg-route-wifi",
            Route::Connecting => "cg-connecting",
            Route::Offline => "cg-offline",
        }
    }
}

/// `USB · 88%`, `Wi-Fi · 88%`, `USB` (no battery reading yet), `Connecting…`, `Offline`.
pub fn status_text(route: Route, battery: Option<u8>) -> String {
    let name = match route {
        Route::Usb => "USB",
        Route::Wifi => "Wi-Fi",
        Route::Connecting => return "Connecting…".to_owned(),
        Route::Offline => return "Offline".to_owned(),
    };
    match battery {
        Some(b) => format!("{name} · {}%", b.min(100)),
        None => name.to_owned(),
    }
}

/// Screen-reader text for the pill.
pub fn status_description(route: Route, battery: Option<u8>) -> String {
    match (route, battery) {
        (Route::Usb, Some(b)) => format!("Connected over USB, phone battery {}%", b.min(100)),
        (Route::Wifi, Some(b)) => format!("Connected over Wi-Fi, phone battery {}%", b.min(100)),
        (Route::Usb, None) => "Connected over USB".to_owned(),
        (Route::Wifi, None) => "Connected over Wi-Fi".to_owned(),
        (Route::Connecting, _) => "Connecting to the phone".to_owned(),
        (Route::Offline, _) => "Phone offline".to_owned(),
    }
}

/// A clickable stadium with a route dot and a short label.
pub struct StatusPill {
    pub root: gtk::Button,
    dot: gtk::Box,
    label: gtk::Label,
}

impl StatusPill {
    pub fn new() -> StatusPill {
        let root = gtk::Button::new();
        root.add_css_class("cg-status-pill");
        root.set_valign(gtk::Align::Center);
        root.set_halign(gtk::Align::Start);
        let b = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.add_css_class("cg-dot");
        dot.set_valign(gtk::Align::Center);
        let label = text("", &["cg-label", "cg-numeric"]);
        b.append(&dot);
        b.append(&label);
        root.set_child(Some(&b));
        let pill = StatusPill { root, dot, label };
        pill.set(Route::Offline, None);
        pill
    }

    pub fn set(&self, route: Route, battery: Option<u8>) {
        for r in [Route::Usb, Route::Wifi, Route::Connecting, Route::Offline] {
            self.dot.remove_css_class(r.dot_class());
        }
        self.dot.add_css_class(route.dot_class());
        self.label.set_text(&status_text(route, battery));
        set_accessible_label(&self.root, &status_description(route, battery), false);
    }
}

impl Default for StatusPill {
    fn default() -> Self {
        Self::new()
    }
}

/// At or below this level the ring turns to the error colour.
pub const BATTERY_LOW: u8 = 15;

pub fn battery_text(level: Option<u8>) -> String {
    level.map_or_else(|| "–".to_owned(), |l| format!("{}%", l.min(100)))
}

/// A 64px ring that fills with the battery level (primary colour, error colour when low).
pub struct BatteryRing {
    pub root: gtk::Overlay,
    area: gtk::DrawingArea,
    label: gtk::Label,
    level: Rc<Cell<Option<u8>>>,
}

impl BatteryRing {
    pub fn new(size: i32) -> BatteryRing {
        let level: Rc<Cell<Option<u8>>> = Rc::new(Cell::new(None));
        let area = gtk::DrawingArea::new();
        area.set_content_width(size);
        area.set_content_height(size);
        area.add_css_class("cg-battery-ring");
        let lv = Rc::clone(&level);
        area.set_draw_func(move |a, cr, w, h| {
            let c = a.color();
            let (r, g, b) = (
                f64::from(c.red()),
                f64::from(c.green()),
                f64::from(c.blue()),
            );
            let stroke = 6.0;
            let cx = f64::from(w) / 2.0;
            let cy = f64::from(h) / 2.0;
            let radius = (cx.min(cy) - stroke / 2.0).max(1.0);
            let start = -std::f64::consts::FRAC_PI_2;
            cr.set_line_width(stroke);
            cr.set_line_cap(gtk::cairo::LineCap::Round);
            cr.set_source_rgba(r, g, b, 0.22);
            cr.arc(cx, cy, radius, 0.0, std::f64::consts::TAU);
            let _ = cr.stroke();
            if let Some(l) = lv.get() {
                let frac = f64::from(l.min(100)) / 100.0;
                if frac > 0.0 {
                    cr.set_source_rgba(r, g, b, 1.0);
                    cr.arc(cx, cy, radius, start, start + frac * std::f64::consts::TAU);
                    let _ = cr.stroke();
                }
            }
        });
        let label = gtk::Label::new(Some(&battery_text(None)));
        label.add_css_class("cg-label");
        label.add_css_class("cg-numeric");
        label.set_halign(gtk::Align::Center);
        label.set_valign(gtk::Align::Center);
        let root = gtk::Overlay::new();
        root.set_child(Some(&area));
        root.add_overlay(&label);
        root.set_valign(gtk::Align::Center);
        let ring = BatteryRing {
            root,
            area,
            label,
            level,
        };
        ring.set(None, false);
        ring
    }

    pub fn set(&self, level: Option<u8>, charging: bool) {
        self.level.set(level);
        self.label.set_text(&battery_text(level));
        if level.is_some_and(|l| l <= BATTERY_LOW) && !charging {
            self.area.add_css_class("cg-low");
        } else {
            self.area.remove_css_class("cg-low");
        }
        let desc = match (level, charging) {
            (Some(l), true) => format!("Phone battery {}%, charging", l.min(100)),
            (Some(l), false) => format!("Phone battery {}%", l.min(100)),
            (None, _) => "Phone battery unknown".to_owned(),
        };
        set_accessible_label(&self.root, &desc, true);
        self.area.queue_draw();
    }
}

/// The Home hero: overline, device name (display type), status pill, a detail line and the
/// battery ring. 28px radius.
pub struct HeroHeader {
    pub root: gtk::Box,
    pub name: gtk::Label,
    pub detail: gtk::Label,
    pub status: StatusPill,
    pub battery: BatteryRing,
}

impl HeroHeader {
    pub fn new() -> HeroHeader {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 18);
        root.add_css_class("cg-hero");
        let col = gtk::Box::new(gtk::Orientation::Vertical, 8);
        col.set_hexpand(true);
        let overline = text("Your phone", &["cg-label", "cg-variant"]);
        let name = text("", &["cg-display"]);
        name.set_wrap(true);
        let status = StatusPill::new();
        let detail = text("", &["cg-body", "cg-variant"]);
        detail.set_wrap(true);
        col.append(&overline);
        col.append(&name);
        col.append(&status.root);
        col.append(&detail);
        let battery = BatteryRing::new(72);
        root.append(&col);
        root.append(&battery.root);
        let hero = HeroHeader {
            root,
            name,
            detail,
            status,
            battery,
        };
        hero.set_device_name(None);
        hero
    }

    /// `None` shows "No phone paired".
    pub fn set_device_name(&self, name: Option<&str>) {
        self.name.set_text(name.unwrap_or("No phone paired"));
    }

    pub fn set_status(&self, route: Route, battery: Option<u8>, charging: bool) {
        self.status.set(route, battery);
        let live = matches!(route, Route::Usb | Route::Wifi);
        self.battery.set(if live { battery } else { None }, charging);
    }

    /// Detail line (empty hides it).
    pub fn set_detail(&self, s: &str) {
        self.detail.set_text(s);
        self.detail.set_visible(!s.is_empty());
    }
}

impl Default for HeroHeader {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_text_is_short_and_honest() {
        assert_eq!(status_text(Route::Usb, Some(88)), "USB · 88%");
        assert_eq!(status_text(Route::Wifi, Some(150)), "Wi-Fi · 100%");
        assert_eq!(status_text(Route::Usb, None), "USB");
        assert_eq!(status_text(Route::Connecting, Some(50)), "Connecting…");
        assert_eq!(status_text(Route::Offline, Some(50)), "Offline");
        assert_eq!(battery_text(None), "–");
        assert!(status_description(Route::Offline, Some(5)).contains("offline"));
    }
}
