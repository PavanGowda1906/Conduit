//! The Mirror page (the Mac's `MirrorCameraView.swift`): a card each for the phone's screen, PC Mode and
//! the camera, with Start in its head and the rest under Options. The phone itself is in the pane beside
//! every page (`page.rs`), not in here.

use super::cards::{CameraCard, Links, ScreenCard};
use super::model::*;
use super::page;
use super::parts;
use super::popovers::Panel;
use crate::design::icon::sym;
use crate::design::tokens::PAGE_BOTTOM;
use crate::design::widgets::pixel::{self, PageHead, PillButton, Role};
use crate::design::widgets::shell::clear_of_fade;
use crate::design::{demo, snapshot, GlassSurface};
use crate::ui::{Ctx, Section};
use adw::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

const MARGIN: i32 = 28;
const NARROW_MARGIN: i32 = 16;
/// Options in two columns need this much inside the margins.
const TWO_COLUMNS: i32 = 860;

/// What something else in the app leads to: a card, or the way over Wi-Fi among the screen's options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Screen,
    PcMode,
    Camera,
    Wifi,
}

impl Part {
    fn named(s: &str) -> Part {
        match s {
            "pcmode" => Part::PcMode,
            "camera" => Part::Camera,
            "wifi" => Part::Wifi,
            _ => Part::Screen,
        }
    }
}

/// "Start when I open Mirror" is about the phone's screen: who comes for another card doesn't want it.
fn comes_for_the_screen(just_opened: bool, part: Option<Part>) -> bool {
    just_opened && matches!(part, None | Some(Part::Screen))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Connect,
    Improve,
}

/// The one thing to know before starting.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Advice {
    symbol: &'static str,
    text: String,
    step: Option<(String, Step)>,
}

fn advice(m: &StageModel, paired: bool) -> Option<Advice> {
    if m.phase == Phase::NoPhone {
        let words = match (&m.note, paired) {
            (Some(note), _) => note.as_str(),
            (None, true) => "Your phone isn't connected. Plug in the cable, or bring it onto the same Wi-Fi.",
            (None, false) => "Set up your phone once, then its screen, apps and camera open here.",
        };
        let step = if paired { "Connect" } else { "Set up your phone" };
        return Some(Advice { symbol: sym::LINK_OFF, text: words.into(), step: Some((step.into(), Step::Connect)) });
    }
    let r = m.route.as_ref()?;
    let step = r.step.clone().map(|s| (s, Step::Improve));
    r.limit.clone().map(|text| Advice { symbol: sym::INFO, text, step })
}

struct Hub {
    root: adw::BreakpointBin,
    scroll: gtk::ScrolledWindow,
    links: Links,
    sample: gtk::Label,
    advice_box: gtk::Box,
    advice: RefCell<Option<Advice>>,
    screen: ScreenCard,
    pcmode: GlassSurface,
    camera: CameraCard,
    stale: Cell<bool>,
    /// The page was just opened, and what for.
    opened: Cell<bool>,
    target: Cell<Option<Part>>,
    waiting: Cell<bool>,
}

thread_local!(static HUB: RefCell<Weak<Hub>> = const { RefCell::new(Weak::new()) });

/// Brings a part of the open page into view: `"pcmode"`, `"camera"`, `"wifi"`, else the first card.
pub fn show_part(name: &str) {
    if let Some(h) = HUB.with(|h| h.borrow().upgrade()) {
        h.target.set(Some(Part::named(name)));
        h.arrive();
    }
}

/// Builds the page; the mirror itself outlives it.
pub fn build(ctx: &Ctx) -> gtk::Widget {
    parts::install_css();
    let mirror = super::get(ctx);
    let Some(actions) = page::existing().map(|p| p.actions()) else {
        return gtk::Box::new(gtk::Orientation::Vertical, 0).upcast();
    };
    let links = Links { env: mirror.env, scrcpy: mirror.scrcpy, controller: mirror.controller, actions };
    let m = links.controller.model();

    let head = PageHead::new("Mirror", "See and use the phone here, its apps on a desktop of their own, and its camera as a webcam.");
    let screen = ScreenCard::new(&links, &m);
    let (pcmode, pc_columns) = crate::ui::pcmode::card(ctx);
    let camera = CameraCard::new(&links, &m);
    let advice_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    advice_box.set_visible(false);
    let page = gtk::Box::new(gtk::Orientation::Vertical, 16);
    page.set_margin_start(MARGIN);
    page.set_margin_end(MARGIN);
    page.set_margin_top(12);
    page.set_margin_bottom(PAGE_BOTTOM);
    page.append(&head.root);
    page.append(&advice_box);
    for card in [&screen.root, &pcmode, &camera.root] {
        page.append(card);
    }
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&page));

    // With the phone beside it the page is narrow in a wide window too, so it asks its own width.
    let root = adw::BreakpointBin::new();
    root.set_size_request(360, 320);
    root.set_child(Some(&scroll));
    for (width, narrow, tiny) in [(TWO_COLUMNS + 2 * MARGIN - 1, false, false), (640, true, false), (400, true, true)] {
        let b = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            f64::from(width),
            adw::LengthUnit::Px,
        ));
        for columns in [&screen.columns, &pc_columns, &camera.columns] {
            b.add_setter(columns, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
            b.add_setter(columns, "homogeneous", Some(&false.to_value()));
        }
        if narrow {
            b.add_setter(&page, "margin-start", Some(&NARROW_MARGIN.to_value()));
            b.add_setter(&page, "margin-end", Some(&NARROW_MARGIN.to_value()));
        }
        for check in screen.preset_checks().iter().filter(|_| tiny) {
            b.add_setter(check, "visible", Some(&false.to_value()));
        }
        root.add_breakpoint(b);
    }

    let hub = Rc::new(Hub {
        root: root.clone(),
        scroll,
        links,
        sample: head.count,
        advice_box,
        advice: RefCell::default(),
        screen,
        pcmode,
        camera,
        stale: Cell::new(true),
        opened: Cell::new(false),
        target: Cell::new(None),
        waiting: Cell::new(false),
    });
    HUB.with(|h| h.replace(Rc::downgrade(&hub)));
    let weak = Rc::downgrade(&hub);
    hub.links.controller.connect_changed(move || {
        if let Some(h) = weak.upgrade() {
            h.follow();
        }
    });
    // The last one leaves the page as it was.
    for part in ["pcmode", "camera", "wifi", "top"] {
        snapshot::scene(Section::Mirror, part, move || show_part(part));
    }
    root.connect_map(move |_| {
        hub.follow();
        hub.opened.set(true);
        hub.arrive();
    });
    root.upcast()
}

impl Hub {
    /// Once whoever opened the page has said what for.
    fn arrive(self: &Rc<Self>) {
        if self.waiting.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            let Some(h) = weak.upgrade() else { return };
            h.waiting.set(false);
            // Not on screen yet: the map brings it here again.
            if !h.root.is_mapped() {
                return;
            }
            let part = h.target.take();
            if comes_for_the_screen(h.opened.take(), part) {
                h.links.controller.opened();
            }
            if let Some(p) = part {
                h.reveal(p);
            }
        });
    }

    fn reveal(self: &Rc<Self>, part: Part) {
        let to: gtk::Widget = match part {
            Part::Screen => return self.scroll.vadjustment().set_value(0.0),
            Part::PcMode => self.pcmode.clone().upcast(),
            Part::Camera => self.camera.root.clone().upcast(),
            Part::Wifi => self.screen.wifi.root(),
        };
        parts::unfold(&to);
        // A new page, and options that just opened, have their sizes after the next frame.
        let first = Cell::new(true);
        self.scroll.add_tick_callback(move |scroll, _| {
            if first.replace(false) {
                return glib::ControlFlow::Continue;
            }
            let view = scroll.vadjustment();
            if let Some(b) = to.compute_bounds(scroll) {
                let (top, bottom) = (f64::from(b.y()), f64::from(b.y() + b.height()));
                view.set_value(view.value() + clear_of_fade(top, bottom, view.page_size()));
            }
            glib::ControlFlow::Break
        });
    }

    fn follow(self: &Rc<Self>) {
        // Nobody sees it: catch up when it is opened.
        if !self.root.is_mapped() && !self.stale.replace(false) {
            return;
        }
        let c = &self.links.controller;
        let mut m = c.model();
        m.webcam = self.links.env.webcam();
        let mut phases = [c.phase_of(StageMode::Screen), c.phase_of(StageMode::Camera)];
        if demo::enabled() && m.phase == Phase::NoPhone {
            // Labelled sample content for screenshots; the controller is left alone.
            m.phase = Phase::Idle;
            m.route = Some(Route::usb());
            m.sample = true;
            phases = [Phase::Idle, Phase::Idle];
        }
        self.sample.set_text(if m.sample { "Sample data" } else { "" });
        self.sample.set_visible(m.sample);
        let paired = self.links.env.ctx().state.with(|d| d.is_paired());
        self.advise(advice(&m, paired));
        self.screen.update(&m, &phases[0]);
        self.camera.update(&m, &phases[1]);
    }

    fn advise(self: &Rc<Self>, now: Option<Advice>) {
        if *self.advice.borrow() == now {
            return;
        }
        while let Some(w) = self.advice_box.first_child() {
            self.advice_box.remove(&w);
        }
        self.advice_box.set_visible(now.is_some());
        if let Some(a) = &now {
            let row = pixel::banner(a.symbol, &a.text);
            row.add_css_class("px-note");
            if let Some((words, step)) = &a.step {
                let b = PillButton::new("", words, Role::Primary).button;
                let (weak, step) = (Rc::downgrade(self), *step);
                b.connect_clicked(move |_| {
                    if let Some(h) = weak.upgrade() {
                        h.take(step);
                    }
                });
                row.append(&b);
            }
            self.advice_box.append(&row);
        }
        self.advice.replace(now);
    }

    fn take(self: &Rc<Self>, step: Step) {
        match step {
            Step::Connect => (self.links.actions.connect_phone)(()),
            // Without a step of its own it is up to the connection.
            Step::Improve => {
                if !self.links.controller.improve_route() {
                    self.reveal(Part::Wifi);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_another_card_does_not_start_the_mirror() {
        assert!(comes_for_the_screen(true, None));
        assert!(comes_for_the_screen(true, Some(Part::named("mirror"))));
        for name in ["pcmode", "camera", "wifi"] {
            assert!(!comes_for_the_screen(true, Some(Part::named(name))), "{name}");
        }
        // It was open already.
        assert!(!comes_for_the_screen(false, Some(Part::Screen)));
    }

    #[test]
    fn the_page_says_what_holds_the_phone_back() {
        let step = |m: &StageModel, paired| advice(m, paired).and_then(|a| a.step);
        let m = StageModel::default();
        assert_eq!(step(&m, true), Some(("Connect".into(), Step::Connect)));
        assert_eq!(step(&m, false), Some(("Set up your phone".into(), Step::Connect)));
        let paused = StageModel { note: Some("Paused on the phone.".into()), ..m };
        assert_eq!(advice(&paused, true).map(|a| a.text), Some("Paused on the phone.".into()));
        let on = |route| advice(&StageModel { phase: Phase::Idle, route: Some(route), ..StageModel::default() }, true);
        assert_eq!(on(Route::companion()).and_then(|a| a.step), Some(("Set up the full view".into(), Step::Improve)));
        // Nothing holds these back, so there is nothing to say.
        assert_eq!(on(Route::usb()), None);
        assert_eq!(on(Route::wifi()), None);
    }
}
