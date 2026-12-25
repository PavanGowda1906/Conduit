//! A new phone screenshot as a card in the corner of Conduit's window, a port of the Mac's
//! `ScreenshotPreviewPanel.swift` with its numbers and words.
//!
//! On the Mac it is a window of its own that never takes the focus. Linux has none that works everywhere: the card is
//! shown while Conduit's window is in front, else a desktop notification with the same buttons stands in for it
//! ([`Handoff`]).

use crate::client::HubEvent;
use crate::design::widgets::pixel::{self, PillButton, Role};
use crate::design::widgets::{set_accessible_label, text};
use crate::features::handoff::{said, Handoff};
use crate::features::transfers::placement::{self, Rect};
use crate::state::Changes;
use crate::ui::transfers::parts::name_label;
use crate::ui::Ctx;
use adw::prelude::*;
use conduit_ffi::ScreenshotInfo;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

const WIDTH: f64 = 356.0;
const PICTURE_H: i32 = 238;
const MARGIN: f64 = 14.0;
const GAP: f64 = 10.0;
/// What the card needs besides the picture, with the window's bar and the dock.
const OTHERS_H: i32 = 300;

/// What restarts or stops the countdown.
enum Event {
    Shown,
    /// The line under the buttons says something new.
    Said,
    Busy(bool),
    Hover(bool),
}

/// How long the card stays: the countdown runs only while the pointer is elsewhere and nothing is being copied.
#[derive(Default)]
struct Life {
    hovering: bool,
    busy: bool,
}

impl Life {
    /// Ends the countdown there was; `Some` is the new one.
    fn after(&mut self, ev: Event) -> Option<Duration> {
        let seconds = match ev {
            Event::Shown => 8,
            Event::Said => 4,
            Event::Busy(on) => {
                self.busy = on;
                4
            }
            Event::Hover(on) => {
                self.hovering = on;
                3
            }
        };
        (!self.hovering && !self.busy).then(|| Duration::from_secs(seconds))
    }
}

struct Card {
    ctx: Ctx,
    handoff: Rc<Handoff>,
    overlay: gtk::Overlay,
    /// The card keeps clear of it.
    dock: glib::WeakRef<gtk::Widget>,
    root: gtk::Box,
    name: gtk::Label,
    picture: gtk::Picture,
    frame: adw::Clamp,
    size: gtk::Label,
    copy: gtk::Button,
    save: gtk::Button,
    status: gtk::Label,
    shot: RefCell<Option<ScreenshotInfo>>,
    /// Counts the screenshots, so that a late answer is not written on the next one.
    which: Cell<u64>,
    life: RefCell<Life>,
    /// Counts the countdowns, so that an older one ends.
    countdown: Cell<u64>,
}

thread_local!(static CARD: RefCell<Weak<Card>> = const { RefCell::new(Weak::new()) });

/// Where the card is on `overlay`, for what has to step aside.
pub(crate) fn place_on(overlay: &gtk::Overlay) -> Option<Rect> {
    let card = CARD.with(|c| c.borrow().upgrade()).filter(|c| c.overlay == *overlay && c.root.is_visible())?;
    Some(card.rect())
}

/// Puts the card over the window's pages, clear of the dock.
pub fn install(ctx: &Ctx, overlay: &gtk::Overlay, dock: &impl IsA<gtk::Widget>) {
    let card = Card::new(ctx, overlay, dock.upcast_ref());
    CARD.with(|c| c.replace(Rc::downgrade(&card)));
    if crate::design::demo::enabled() {
        samples(&card);
    }
}

impl Card {
    fn new(ctx: &Ctx, overlay: &gtk::Overlay, dock: &gtk::Widget) -> Rc<Card> {
        install_css();
        let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
        root.add_css_class("sc-card");
        root.set_visible(false);
        root.set_accessible_role(gtk::AccessibleRole::Group);
        set_accessible_label(&root, "Screenshot from phone", false);

        let (badge, _) = pixel::circle("screenshot", 24, 14, true);
        badge.add_css_class("px-lit");
        let name = name_label("", &["sc-name", "cg-ink"]);
        // A long name must not widen the card.
        name.set_max_width_chars(1);
        name.set_hexpand(true);
        let close = pixel::round_button("close", 14, "Dismiss");
        close.add_css_class("sc-close");
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.append(&badge);
        head.append(&name);
        head.append(&close);
        root.append(&head);

        let picture = gtk::Picture::new();
        picture.add_css_class("sc-picture");
        picture.set_can_shrink(true);
        picture.set_overflow(gtk::Overflow::Hidden);
        picture.set_alternative_text(Some("Screenshot preview"));
        // A tall screenshot would ask for more than its place.
        let frame = adw::Clamp::builder().orientation(gtk::Orientation::Vertical).child(&picture).build();
        root.append(&frame);
        let size = text("", &["sc-small", "cg-numeric", "cg-ink-muted"]);
        root.append(&size);

        let copy = PillButton::new("", "Copy", Role::Primary).button;
        let save = PillButton::new("", "Save to Desktop", Role::Surface).button;
        let dismiss = PillButton::new("", "Dismiss", Role::Surface).button;
        dismiss.set_hexpand(true);
        dismiss.set_halign(gtk::Align::End);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        for b in [&copy, &save, &dismiss] {
            buttons.append(b);
        }
        root.append(&buttons);
        let status = text("", &["sc-small", "cg-ink-muted"]);
        status.set_wrap(true);
        status.set_visible(false);
        root.append(&status);

        let c = Rc::new(Card {
            ctx: ctx.clone(),
            handoff: Rc::clone(&crate::features::start(ctx).handoff),
            overlay: overlay.clone(),
            dock: dock.downgrade(),
            root,
            name,
            picture,
            frame,
            size,
            copy,
            save,
            status,
            shot: RefCell::default(),
            which: Cell::new(0),
            life: RefCell::default(),
            countdown: Cell::new(0),
        });
        let on = |b: &gtk::Button, f: fn(&Rc<Card>)| {
            // What is typed elsewhere in the window goes on after a click here.
            b.set_focus_on_click(false);
            let me = Rc::downgrade(&c);
            b.connect_clicked(move |_| {
                if let Some(c) = me.upgrade() {
                    f(&c);
                }
            });
        };
        on(&c.copy, Card::copy);
        on(&c.save, Card::save);
        on(&dismiss, |c| c.hide());
        on(&close, |c| c.hide());

        let motion = gtk::EventControllerMotion::new();
        let me = Rc::downgrade(&c);
        motion.connect_enter(move |_, _, _| {
            if let Some(c) = me.upgrade() {
                c.on(Event::Hover(true));
            }
        });
        let me = Rc::downgrade(&c);
        motion.connect_leave(move |_| {
            if let Some(c) = me.upgrade() {
                c.on(Event::Hover(false));
            }
        });
        c.root.add_controller(motion);

        let me = Rc::downgrade(&c);
        overlay.connect_get_child_position(move |o, w| {
            let c = me.upgrade().filter(|c| w == c.root.upcast_ref::<gtk::Widget>())?;
            let r = c.rect();
            Some(gdk::Rectangle::new(
                r.x.round() as i32,
                (f64::from(o.height()) - r.top()).round() as i32,
                r.w as i32,
                r.h as i32,
            ))
        });
        overlay.add_overlay(&c.root);
        // The card lives as long as the window does.
        let keep = Rc::clone(&c);
        overlay.connect_destroy(move |_| {
            let _ = &keep;
        });

        let me = Rc::downgrade(&c);
        c.handoff.set_shot_card(move |shot, copy| me.upgrade().is_some_and(|c| c.offer(shot, copy)));
        // The phone is gone, or the previews were turned off.
        let me = Rc::downgrade(&c);
        ctx.state.listen(move |d, ch| {
            let Some(c) = me.upgrade().filter(|_| ch.contains(Changes::SESSION | Changes::SETTINGS)) else { return };
            if !d.is_active() || !c.ctx.settings.borrow().screenshot_popups {
                c.hide();
            }
        });
        let me = Rc::downgrade(&c);
        ctx.hub.subscribe(move |ev| {
            if let (HubEvent::PhoneChanged, Some(c)) = (ev, me.upgrade()) {
                c.hide();
            }
        });
        c
    }

    /// Shows a new screenshot in place of the last one; `false` when nobody would see it here.
    fn offer(self: &Rc<Self>, shot: &ScreenshotInfo, copy: bool) -> bool {
        self.hide();
        let front = self.ctx.window().is_some_and(|w| w.is_active() && w.visible_dialog().is_none());
        let Some(picture) = front.then(|| gdk::Texture::from_bytes(&glib::Bytes::from(&shot.preview_jpeg)).ok()).flatten() else {
            return false;
        };
        self.show(shot.clone(), &picture);
        if copy {
            self.copy();
        }
        true
    }

    fn show(self: &Rc<Self>, shot: ScreenshotInfo, picture: &gdk::Texture) {
        self.name.set_text(&shot.name);
        self.size.set_text(&format!("{} × {}", shot.width, shot.height));
        self.picture.set_paintable(Some(picture));
        let h = (self.overlay.height() - OTHERS_H).clamp(80, PICTURE_H);
        self.picture.set_size_request(-1, h);
        self.frame.set_maximum_size(h);
        self.frame.set_tightening_threshold(h);
        self.shot.replace(Some(shot));
        self.which.set(self.which.get() + 1);
        self.life.replace(Life::default());
        self.status.set_visible(false);
        self.set_buttons(true);
        self.root.set_visible(true);
        crate::design::motion::enter(self.root.upcast_ref(), Duration::ZERO);
        self.on(Event::Shown);
    }

    fn hide(&self) {
        self.countdown.set(self.countdown.get() + 1);
        self.which.set(self.which.get() + 1);
        self.shot.replace(None);
        self.root.set_visible(false);
        self.picture.set_paintable(None::<&gdk::Paintable>);
    }

    fn on(self: &Rc<Self>, ev: Event) {
        let wait = self.life.borrow_mut().after(ev);
        let run = self.countdown.get() + 1;
        self.countdown.set(run);
        let Some(wait) = wait else { return };
        let me = Rc::downgrade(self);
        glib::timeout_add_local_once(wait, move || {
            if let Some(c) = me.upgrade().filter(|c| c.countdown.get() == run) {
                c.hide();
            }
        });
    }

    fn say(self: &Rc<Self>, words: &str) {
        self.status.set_text(words);
        self.status.set_visible(true);
        self.on(Event::Said);
    }

    fn set_buttons(&self, on: bool) {
        self.copy.set_sensitive(on);
        self.save.set_sensitive(on);
    }

    /// Runs a copy or save: the card stays until it has ended.
    fn run(self: &Rc<Self>, words: &str, f: impl FnOnce(&Rc<Handoff>, &ScreenshotInfo, Box<dyn FnOnce(&'static str)>)) {
        let Some(shot) = self.shot.borrow().clone() else { return };
        self.set_buttons(false);
        self.on(Event::Busy(true));
        self.say(words);
        let (me, which) = (Rc::downgrade(self), self.which.get());
        f(&self.handoff, &shot, Box::new(move |words| {
            if let Some(c) = me.upgrade().filter(|c| c.which.get() == which) {
                c.say(words);
                c.set_buttons(true);
                c.on(Event::Busy(false));
            }
        }));
    }

    fn copy(self: &Rc<Self>) {
        self.run(said::COPYING, |h, shot, done| h.copy_screenshot(shot, done));
    }

    fn save(self: &Rc<Self>) {
        self.run(said::SAVING, |h, shot, done| h.save_screenshot(shot, done));
    }

    /// The bottom right corner, above the dock where they would meet. Counted from the bottom up.
    fn rect(&self) -> Rect {
        let (width, height) = (f64::from(self.overlay.width()), f64::from(self.overlay.height()));
        let bounds = Rect::new(0.0, 0.0, width, (height - f64::from(crate::design::widgets::shell::HEADER_H)).max(0.0));
        let least = f64::from(self.root.measure(gtk::Orientation::Horizontal, -1).0);
        let w = WIDTH.min(width - 2.0 * MARGIN).max(least);
        let h = f64::from(self.root.measure(gtk::Orientation::Vertical, w as i32).1);
        let base = placement::clamp(Rect::new(bounds.right() - MARGIN - w, MARGIN, w, h), &bounds);
        let dock = self.dock.upgrade().filter(|d| d.is_mapped()).and_then(|d| d.compute_bounds(&self.overlay)).map(|b| {
            let (y, h) = (f64::from(b.y()), f64::from(b.height()));
            Rect::new(f64::from(b.x()), height - y - h, f64::from(b.width()), h)
        });
        placement::avoiding(base, dock, GAP, true, &bounds)
    }
}

/// A labelled sample for design runs, on Home.
fn samples(card: &Rc<Card>) {
    use crate::design::snapshot::scene;
    let me = Rc::downgrade(card);
    scene(crate::ui::Section::Home, "screenshot", move || {
        let Some(c) = me.upgrade() else { return };
        let shot = ScreenshotInfo {
            media_id: 0,
            vfs_path: String::new(),
            name: "Sample_screenshot_20261225_101500.png".into(),
            mime: "image/png".into(),
            size_bytes: 1_800_000,
            width: 1080,
            height: 2408,
            taken_ms: 0,
            preview_jpeg: Vec::new(),
        };
        c.show(shot, &crate::design::backdrop::procedural_scene(180, 400, 0.58, true, 11).texture());
        c.say(said::COPIED);
    });
    let me = Rc::downgrade(card);
    scene(crate::ui::Section::Home, "after-screenshot", move || {
        if let Some(c) = me.upgrade() {
            c.hide();
        }
    });
}

const CSS: &str = r#"
.sc-card { padding: 16px 18px; border-radius: 28px; background-color: @cg_float; box-shadow: 0 6px 24px alpha(black, 0.28), inset 0 1px @cg_rim_soft; }
.sc-name { font-size: 13px; font-weight: 600; }
.sc-small { font-size: 11px; font-weight: 500; }
.sc-picture { border-radius: 18px; background-color: @cg_quiet; }
.sc-card .px-circle { min-width: 24px; min-height: 24px; }
.sc-card button.sc-close { min-width: 26px; min-height: 26px; color: @cg_ink_muted; }
.sc-card button.px-btn { min-height: 28px; padding: 0 11px; font-size: 12px; font-weight: 600; }
"#;

fn install_css() {
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    if DONE.replace(true) {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 4);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(life: &mut Life, ev: Event) -> Option<u64> {
        life.after(ev).map(|d| d.as_secs())
    }

    #[test]
    fn it_stays_as_long_as_on_the_mac() {
        let mut life = Life::default();
        assert_eq!(seconds(&mut life, Event::Shown), Some(8));
        assert_eq!(seconds(&mut life, Event::Said), Some(4));
        assert_eq!(seconds(&mut life, Event::Hover(true)), None);
        assert_eq!(seconds(&mut life, Event::Hover(false)), Some(3));
    }

    /// The Mac's `timerHoldsWhileHoveredOrBusy`.
    #[test]
    fn the_countdown_holds_while_hovered_or_busy() {
        let mut life = Life::default();
        assert_eq!(seconds(&mut life, Event::Busy(true)), None);
        assert_eq!(seconds(&mut life, Event::Said), None, "\"Copying…\" is not timed");
        assert_eq!(seconds(&mut life, Event::Hover(true)), None);
        assert_eq!(seconds(&mut life, Event::Hover(false)), None, "still copying");
        assert_eq!(seconds(&mut life, Event::Busy(false)), Some(4));
        life.after(Event::Hover(true));
        assert_eq!(seconds(&mut life, Event::Said), None, "the pointer rests on it");
    }
}
