//! The Mirror section's page: start the phone's screen or its camera, and their settings. The phone
//! itself is in the pane beside every page (`page.rs`), not in here.

use super::controller::Controller;
use super::model::*;
use super::popovers::{wrapped, ConnectionPanel, OptionsPanel, Panel, WebcamPanel, PANEL_W};
use super::quality::QualityPanel;
use super::rail::set_class;
use super::{glyph, page};
use crate::design::tokens::shape;
use crate::design::widgets::lens::{action_pill, PillKind};
use crate::design::widgets::text;
use crate::design::{GlassSurface, GlassVariant};
use crate::ui::Ctx;
use adw::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The settings shown, and the mode they were built for.
type Panels = Option<(StageMode, Vec<Box<dyn Panel>>)>;

struct Card {
    mode: StageMode,
    root: GlassSurface,
    state: gtk::Label,
    button: gtk::Button,
}

struct Hub {
    root: gtk::ScrolledWindow,
    controller: Rc<Controller>,
    actions: StageActions,
    dot: gtk::Box,
    status: gtk::Label,
    limit: gtk::Label,
    step: gtk::Button,
    cards: [Card; 2],
    settings: gtk::FlowBox,
    panels: RefCell<Panels>,
    stale: Cell<bool>,
}

fn glass(child: &impl IsA<gtk::Widget>) -> GlassSurface {
    let g = GlassSurface::with_child(child);
    g.set_variant(GlassVariant::Tinted);
    g.set_radius(shape::XL);
    g.set_padding(16, 18, 16, 18);
    g
}

fn label_of(b: &gtk::Button, s: &str) {
    if let Some(l) = b.child().and_then(|c| c.last_child()).and_downcast::<gtk::Label>() {
        l.set_text(s);
    }
}

/// Builds the page; the mirror itself outlives it.
pub fn build(ctx: &Ctx) -> gtk::Widget {
    let mirror = super::get(ctx);
    let controller = Rc::clone(&mirror.controller);
    let Some(actions) = page::existing().map(|p| p.actions()) else {
        return gtk::Box::new(gtk::Orientation::Vertical, 0).upcast();
    };

    let column = gtk::Box::new(gtk::Orientation::Vertical, 16);
    column.set_margin_start(20);
    column.set_margin_end(20);
    column.set_margin_top(12);
    column.set_margin_bottom(24);

    let head = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("cm-dot");
    dot.set_valign(gtk::Align::Center);
    let status = text("", &["cg-label", "cg-ink-body"]);
    line.append(&dot);
    line.append(&status);
    head.append(&line);
    let limit = wrapped("", &["cg-caption", "cg-ink-muted"]);
    head.append(&limit);
    let step = gtk::Button::with_label("");
    step.add_css_class("cm-step");
    step.set_halign(gtk::Align::Start);
    head.append(&step);
    column.append(&head);

    let card = |mode: StageMode, symbol: &str, title: &str| {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        row.append(&glyph(symbol, 26, false));
        let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
        words.set_valign(gtk::Align::Center);
        words.set_hexpand(true);
        words.append(&text(title, &["cg-section-title", "cg-ink-strong"]));
        let state = text("", &["cg-caption", "cg-ink-muted"]);
        state.set_ellipsize(gtk::pango::EllipsizeMode::End);
        words.append(&state);
        row.append(&words);
        let button = action_pill(None, "Start", PillKind::Primary);
        button.set_valign(gtk::Align::Center);
        row.append(&button);
        let root = glass(&row);
        root.set_hexpand(true);
        let c = Rc::clone(&controller);
        button.connect_clicked(move |_| {
            let here = c.mode() == mode;
            if here && (c.phase().is_running() || matches!(c.phase(), Phase::Elsewhere(_))) {
                c.stop();
            } else {
                c.start(mode);
            }
        });
        Card { mode, root, state, button }
    };
    let cards = [card(StageMode::Screen, "smartphone", "Phone screen"), card(StageMode::Camera, "videocam", "Phone camera")];
    let starts = gtk::FlowBox::new();
    starts.set_selection_mode(gtk::SelectionMode::None);
    starts.set_homogeneous(true);
    starts.set_max_children_per_line(2);
    starts.set_row_spacing(16);
    starts.set_column_spacing(16);
    for c in &cards {
        let slot = gtk::FlowBoxChild::new();
        slot.set_focusable(false);
        slot.set_child(Some(&c.root));
        starts.append(&slot);
    }
    column.append(&starts);

    let settings = gtk::FlowBox::new();
    settings.set_selection_mode(gtk::SelectionMode::None);
    settings.set_homogeneous(false);
    settings.set_max_children_per_line(3);
    settings.set_min_children_per_line(1);
    settings.set_row_spacing(16);
    settings.set_column_spacing(16);
    column.append(&settings);

    let clamp = adw::Clamp::builder().maximum_size(1120).child(&column).build();
    let root = gtk::ScrolledWindow::new();
    root.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    root.set_child(Some(&clamp));
    root.set_vexpand(true);

    let hub = Rc::new(Hub {
        root: root.clone(),
        controller,
        actions,
        dot,
        status,
        limit,
        step,
        cards,
        settings,
        panels: RefCell::new(None),
        stale: Cell::new(true),
    });
    let weak = Rc::downgrade(&hub);
    hub.step.connect_clicked(move |_| {
        if let Some(h) = weak.upgrade() {
            // Without a step of its own the connection card below has it.
            h.controller.improve_route();
        }
    });
    let weak = Rc::downgrade(&hub);
    hub.controller.connect_changed(move || {
        if let Some(h) = weak.upgrade() {
            h.follow();
        }
    });
    root.connect_map(move |_| {
        hub.follow();
        hub.controller.opened();
    });
    root.upcast()
}

impl Hub {
    fn follow(&self) {
        // Nobody sees it: catch up when it is opened.
        if !self.root.is_mapped() && !self.stale.replace(false) {
            return;
        }
        let m = self.controller.model();
        let (tone, line) = m.status();
        let line = match &m.phone {
            Some(p) => format!("{p} · {line}"),
            None => line,
        };
        self.status.set_text(&if m.sample { format!("{line} · sample data") } else { line });
        for (class, t) in [("live", Tone::Live), ("busy", Tone::Busy), ("problem", Tone::Problem)] {
            set_class(&self.dot, class, tone == t);
        }
        let route = m.route.as_ref().filter(|_| m.phase != Phase::NoPhone);
        let limit = route.and_then(|r| r.limit.as_deref());
        let step = route.and_then(|r| r.step.as_deref());
        self.limit.set_text(limit.unwrap_or(""));
        self.limit.set_visible(limit.is_some());
        self.step.set_label(step.unwrap_or(""));
        self.step.set_visible(step.is_some());

        for c in &self.cards {
            let on = c.mode == m.mode && (m.phase.is_running() || matches!(m.phase, Phase::Elsewhere(_)));
            label_of(&c.button, if on { "Stop" } else { "Start" });
            c.button.set_sensitive(on || m.phase != Phase::NoPhone);
            let what = match (&m.phase, on) {
                (Phase::Elsewhere(what), true) => what.clone(),
                (Phase::Ended(why), _) if c.mode == m.mode => why.clone(),
                (_, true) if m.toggles.popped_out => "In its own window".into(),
                (_, true) => "Beside the pages".into(),
                _ if c.mode == StageMode::Screen => "See and use your phone here".into(),
                _ => "Use it here or as a webcam".into(),
            };
            c.state.set_text(&what);
            c.state.set_tooltip_text(Some(&what));
        }
        self.panels(&m);
    }

    fn panels(&self, m: &StageModel) {
        let same = self.panels.borrow().as_ref().is_some_and(|p| p.0 == m.mode);
        if !same {
            while let Some(w) = self.settings.first_child() {
                self.settings.remove(&w);
            }
            let a = &self.actions;
            let mut list: Vec<Box<dyn Panel>> = vec![Box::new(QualityPanel::new(m, a)), Box::new(ConnectionPanel::new(m, a))];
            if m.mode == StageMode::Camera {
                list.push(Box::new(WebcamPanel::new(m, a)));
            }
            list.push(Box::new(OptionsPanel::new(m, a)));
            for p in &list {
                let w = p.root();
                w.set_valign(gtk::Align::Start);
                let g = glass(&w);
                g.set_size_request(PANEL_W + 36, -1);
                let slot = gtk::FlowBoxChild::new();
                slot.set_focusable(false);
                slot.set_child(Some(&g));
                self.settings.append(&slot);
            }
            self.panels.replace(Some((m.mode, list)));
        }
        if let Some((_, list)) = &*self.panels.borrow() {
            for p in list {
                p.update(m);
            }
        }
    }
}
