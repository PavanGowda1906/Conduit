//! The small line of numbers over a running picture, and in the head of its card: pictures per second, delay, bit
//! rate and route. Off until the user turns it on in Settings. A label, written once a second while it is on screen.

use super::Session;
use crate::scrcpy_ui::StreamRoute;
use crate::ui::Ctx;
use gtk::prelude::*;
use serde_json::{Map, Value};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const KEY: &str = "conduit.stream.meter";

pub fn wanted(extra: &Map<String, Value>) -> bool {
    extra.get(KEY).and_then(Value::as_bool).unwrap_or(false)
}

pub fn set_wanted(extra: &mut Map<String, Value>, on: bool) {
    extra.insert(KEY.into(), on.into());
}

/// Measured numbers; what isn't known isn't shown.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Reading {
    pub fps: Option<f64>,
    /// What this computer needs for a picture, plus how late the link brings it.
    pub delay_ms: Option<f64>,
    pub mbps: Option<f64>,
    pub route: Option<StreamRoute>,
}

impl Reading {
    /// `None` until the first second is over.
    pub fn of(s: &Session) -> Option<Reading> {
        let v = s.stats();
        v.live_for.filter(|t| *t >= Duration::from_millis(1500))?;
        // A still picture sends nothing: no delay to speak of.
        let moving = v.video.presented_fps > 0.0;
        Some(Reading {
            fps: Some(v.video.presented_fps.into()),
            delay_ms: moving.then(|| f64::from(v.video.shown_ms) + f64::from(v.late_ms)),
            mbps: Some(f64::from(v.video.kbps) / 1000.0),
            route: v.route,
        })
    }

    fn line(&self) -> String {
        let mut parts = Vec::new();
        parts.extend(self.fps.map(|f| format!("{f:.0} fps")));
        parts.extend(self.delay_ms.map(|d| format!("{d:.0} ms")));
        parts.extend(self.mbps.map(|m| format!("{m:.1} Mbit/s")));
        parts.extend(self.route.map(|r| match r {
            StreamRoute::Usb => "USB".to_owned(),
            StreamRoute::Bridge => "Wi-Fi".to_owned(),
            StreamRoute::Tunnel => "Conduit link".to_owned(),
        }));
        parts.join("  ·  ")
    }
}

/// The line for the top left corner of a `gtk::Overlay`; hidden while it is off or has nothing to say.
pub fn new(ctx: &Ctx, read: impl Fn() -> Option<Reading> + 'static) -> gtk::Label {
    let label = gtk::Label::new(None);
    label.add_css_class("osd");
    label.add_css_class("cg-caption");
    label.add_css_class("cg-numeric");
    label.set_halign(gtk::Align::Start);
    label.set_valign(gtk::Align::Start);
    label.set_margin_start(12);
    label.set_margin_top(12);
    label.set_can_target(false);
    follow(&label, ctx, read);
    label
}

/// The same numbers as a line under a card's words (the Mac's `StreamNumbersLine`).
pub fn on_card(ctx: &Ctx, read: impl Fn() -> Option<Reading> + 'static) -> gtk::Label {
    let label = gtk::Label::new(None);
    for c in ["cg-caption", "cg-numeric", "cg-accent-ink"] {
        label.add_css_class(c);
    }
    label.set_xalign(0.0);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_tooltip_text(Some("Pictures per second, delay, bit rate and route, measured on this computer"));
    follow(&label, ctx, read);
    label
}

fn follow(label: &gtk::Label, ctx: &Ctx, read: impl Fn() -> Option<Reading> + 'static) {
    label.set_visible(false);
    let (ctx, read, running) = (ctx.clone(), Rc::new(read), Rc::new(Cell::new(false)));
    label.connect_parent_notify(move |label| {
        let Some(over) = label.parent() else { return };
        let (weak, ctx, read, running) = (label.downgrade(), ctx.clone(), Rc::clone(&read), Rc::clone(&running));
        // Nothing ticks while the view is not on screen.
        over.connect_map(move |_| {
            if running.replace(true) {
                return;
            }
            let (weak, ctx, read, running) = (weak.clone(), ctx.clone(), Rc::clone(&read), Rc::clone(&running));
            gtk::glib::timeout_add_seconds_local(1, move || {
                let Some(label) = weak.upgrade().filter(|l| l.parent().is_some_and(|p| p.is_mapped())) else {
                    running.set(false);
                    return gtk::glib::ControlFlow::Break;
                };
                let on = wanted(&ctx.settings.borrow().extra);
                let line = on.then(&*read).flatten().map(|r: Reading| r.line()).unwrap_or_default();
                if label.text() != line {
                    label.set_text(&line);
                }
                label.set_visible(!line.is_empty());
                gtk::glib::ControlFlow::Continue
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_until_asked_for() {
        let mut m = Map::new();
        assert!(!wanted(&m));
        set_wanted(&mut m, true);
        assert!(wanted(&m));
    }

    #[test]
    fn says_only_what_it_knows() {
        let r = Reading { fps: Some(59.7), delay_ms: Some(13.6), mbps: Some(7.84), route: Some(StreamRoute::Bridge) };
        assert_eq!(r.line(), "60 fps  ·  14 ms  ·  7.8 Mbit/s  ·  Wi-Fi");
        assert_eq!(Reading { delay_ms: None, route: None, ..r }.line(), "60 fps  ·  7.8 Mbit/s");
        assert_eq!(Reading::default().line(), "");
    }
}
