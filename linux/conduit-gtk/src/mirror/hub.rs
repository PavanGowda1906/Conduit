//! The Mirror & Camera page (the Mac's `MirrorCameraView.swift`): a card each for the phone's screen,
//! PC Mode, the camera and the full view over Wi-Fi, in two columns where there is room. The phone
//! itself is in the pane beside every page (`page.rs`), not in here.

use super::cards::{CameraCard, Links, ScreenCard};
use super::model::*;
use super::no_adb::NoAdbRow;
use super::page;
use super::parts;
use super::popovers::{ConnectionPanel, Panel};
use super::rail::set_class;
use crate::design::icon::sym;
use crate::design::tokens::PAGE_BOTTOM;
use crate::design::widgets::pixel::{self, PageHead, PillButton, Role};
use crate::design::widgets::shell::clear_of_fade;
use crate::design::widgets::text;
use crate::design::{demo, snapshot, GlassSurface};
use crate::ui::{Ctx, Section};
use adw::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

const MARGIN: i32 = 28;
const NARROW_MARGIN: i32 = 16;
/// Two columns need this much inside the margins.
const TWO_COLUMNS: i32 = 860;

/// A card of the page that something else in the app leads to.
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

fn advice(m: &StageModel) -> Option<Advice> {
    let new = |symbol, text: String, step| Some(Advice { symbol, text, step });
    if m.phase == Phase::NoPhone {
        let text = m.note.clone().unwrap_or_else(|| "Connect your phone by USB or paired Wi-Fi to start.".into());
        return new(sym::LINK_OFF, text, Some(("Connect".into(), Step::Connect)));
    }
    let r = m.route.as_ref()?;
    match &r.limit {
        Some(limit) => new(sym::INFO, limit.clone(), r.step.clone().map(|s| (s, Step::Improve))),
        // The camera goes over Wi-Fi without the full view as well.
        None if r.kind == RouteKind::Wifi && m.mode == StageMode::Screen => new(
            sym::LOCK,
            format!("No cable needed: Mirror, PC Mode, App Windows, Camera, sound and keyboard all run over the encrypted {} connection.", r.link),
            None,
        ),
        None => None,
    }
}

struct Hub {
    root: adw::BreakpointBin,
    scroll: gtk::ScrolledWindow,
    links: Links,
    dot: gtk::Box,
    status: gtk::Label,
    advice_box: gtk::Box,
    advice: RefCell<Option<Advice>>,
    no_adb: NoAdbRow,
    screen: ScreenCard,
    pcmode: GlassSurface,
    camera: CameraCard,
    wifi: ConnectionPanel,
    wifi_card: GlassSurface,
    stale: Cell<bool>,
    /// The page was just opened, and what for.
    opened: Cell<bool>,
    target: Cell<Option<Part>>,
    waiting: Cell<bool>,
}

thread_local!(static HUB: RefCell<Weak<Hub>> = const { RefCell::new(Weak::new()) });

/// Brings a card of the open page into view: `"pcmode"`, `"camera"`, `"wifi"`, else the first one.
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

    let head = PageHead::new("Mirror & Camera", "See and use the phone here, its apps on a desktop of their own, and its camera as a webcam.");
    let state = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    state.add_css_class("mp-state");
    state.set_halign(gtk::Align::Start);
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("cm-dot");
    dot.set_valign(gtk::Align::Center);
    let status = text("", &["cg-label", "cg-ink"]);
    status.set_ellipsize(gtk::pango::EllipsizeMode::End);
    status.set_max_width_chars(40);
    state.append(&dot);
    state.append(&status);
    head.actions.append(&state);

    let screen = ScreenCard::new(&links, &m.quality);
    let pcmode = crate::ui::pcmode::card(ctx);
    let camera = CameraCard::new(&links, &m);
    let (wifi_card, wifi_box) = parts::card();
    let wifi = ConnectionPanel::new(&m, &links.actions);
    let panel = wifi.root();
    // As wide as the card, not as a popover.
    panel.set_size_request(-1, -1);
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    line.append(&parts::tile(sym::WIFI).0);
    line.append(&panel);
    wifi_box.append(&line);

    // Below each other in one column this is the Mac's order.
    let columns = gtk::Box::new(gtk::Orientation::Horizontal, 20);
    columns.set_homogeneous(true);
    for pair in [[&screen.root, &pcmode], [&camera.root, &wifi_card]] {
        let c = gtk::Box::new(gtk::Orientation::Vertical, 20);
        c.set_hexpand(true);
        for w in pair {
            c.append(w);
        }
        columns.append(&c);
    }
    let advice_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    advice_box.set_visible(false);
    let page = gtk::Box::new(gtk::Orientation::Vertical, 20);
    page.set_margin_start(MARGIN);
    page.set_margin_end(MARGIN);
    page.set_margin_top(12);
    page.set_margin_bottom(PAGE_BOTTOM);
    page.append(&head.root);
    page.append(&advice_box);
    let no_adb = NoAdbRow::new(&links.controller);
    page.append(&no_adb.root);
    page.append(&columns);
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
        b.add_setter(&columns, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
        b.add_setter(&columns, "homogeneous", Some(&false.to_value()));
        if narrow {
            b.add_setter(&page, "margin-start", Some(&NARROW_MARGIN.to_value()));
            b.add_setter(&page, "margin-end", Some(&NARROW_MARGIN.to_value()));
            b.add_setter(&head.root, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
            b.add_setter(&no_adb.root, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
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
        dot,
        status,
        advice_box,
        advice: RefCell::default(),
        no_adb,
        screen,
        pcmode,
        camera,
        wifi,
        wifi_card,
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
        if self.scroll.vadjustment().page_size() > 1.0 {
            return self.scroll_to(part);
        }
        // A new page has its sizes after its first frame.
        let (weak, first) = (Rc::downgrade(self), Cell::new(true));
        self.scroll.add_tick_callback(move |_, _| {
            if first.replace(false) {
                return glib::ControlFlow::Continue;
            }
            if let Some(h) = weak.upgrade() {
                h.scroll_to(part);
            }
            glib::ControlFlow::Break
        });
    }

    fn scroll_to(&self, part: Part) {
        let view = self.scroll.vadjustment();
        let card = match part {
            Part::Screen => return view.set_value(0.0),
            Part::PcMode => &self.pcmode,
            Part::Camera => &self.camera.root,
            Part::Wifi => &self.wifi_card,
        };
        let Some(b) = card.compute_bounds(&self.scroll) else { return };
        let (top, bottom) = (f64::from(b.y()), f64::from(b.y() + b.height()));
        view.set_value(view.value() + clear_of_fade(top, bottom, view.page_size()));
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
        let (tone, line) = m.status();
        let line = match &m.phone {
            Some(p) => format!("{p} · {line}"),
            None => line,
        };
        let line = if m.sample { format!("{line} · sample data") } else { line };
        self.status.set_text(&line);
        self.status.set_tooltip_text(Some(&line));
        for (class, t) in [("live", Tone::Live), ("busy", Tone::Busy), ("problem", Tone::Problem)] {
            set_class(&self.dot, class, tone == t);
        }
        self.advise(advice(&m));
        self.links.env.ctx().state.with(|d| self.no_adb.update(d, c));
        self.screen.update(&m, &phases[0]);
        self.camera.update(&m, &phases[1]);
        self.wifi.update(&m);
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

    fn take(&self, step: Step) {
        match step {
            Step::Connect => (self.links.actions.connect_phone)(()),
            // Without a step of its own it is up to the connection.
            Step::Improve => {
                if !self.links.controller.improve_route() {
                    self.scroll_to(Part::Wifi);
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
        let m = StageModel::default();
        assert_eq!(advice(&m).and_then(|a| a.step), Some(("Connect".into(), Step::Connect)));
        let paused = StageModel { note: Some("Paused on the phone.".into()), ..m };
        assert_eq!(advice(&paused).map(|a| a.text), Some("Paused on the phone.".into()));
        let on = |route, mode| advice(&StageModel { phase: Phase::Idle, route: Some(route), mode, ..StageModel::default() });
        assert_eq!(on(Route::usb(), StageMode::Screen), None);
        let basic = on(Route::companion(), StageMode::Screen).and_then(|a| a.step);
        assert_eq!(basic, Some(("Set up the full view".into(), Step::Improve)));
        // Only the screen's route knows that everything works.
        assert_eq!(on(Route::wifi(), StageMode::Screen).map(|a| a.symbol), Some(sym::LOCK));
        assert_eq!(on(Route::wifi(), StageMode::Camera), None);
    }
}
