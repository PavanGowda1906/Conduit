//! The floating transfer panel, a port of the Mac's `TransferProgressPanel.swift`: a small pill in the corner while
//! files move, which opens under the pointer and can be dragged anywhere in the window.
//!
//! On the Mac it is a window of its own that never takes the focus. Linux has no such window that works everywhere, so
//! it floats inside Conduit's window; while that is not in front, a desktop notification stands in for it
//! (`features/transfers/desktop.rs`).

#[cfg(test)]
mod click_tests;
pub mod parts;

use crate::design::icon;
use crate::design::widgets::pixel::{self, toggle_class};
use crate::design::widgets::{set_accessible_label, text};
use crate::features::transfers::monitor::FileState;
use crate::features::transfers::placement::{self, Anchor, Rect};
use crate::features::transfers::{is_private, words, Receipt, Transfers};
use crate::ui::Ctx;
use gtk::{gdk, glib, graphene, prelude::*};
use parts::{name_label, receipt_actions, FileLine, Graph, MAX_ROWS, SECRET};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const MARGIN: f64 = 14.0;
const GAP: f64 = 10.0;
const COLLAPSE: Duration = Duration::from_millis(350);
/// Less than this is a click.
const DRAG_FROM: f64 = 3.0;
const SMALL_W: i32 = 320;
const OPEN_W: i32 = 380;

struct OpenRow {
    root: gtk::Box,
    line: FileLine,
    bar: gtk::ProgressBar,
    caption: gtk::Label,
    /// Stops the copy, where this computer started it.
    cancel: gtk::Button,
    /// The file the row shows, and whether it goes to the phone.
    shows: Rc<RefCell<(String, bool)>>,
}

struct Panel {
    ctx: Ctx,
    transfers: Rc<Transfers>,
    overlay: gtk::Overlay,
    /// The panel keeps clear of it.
    dock: glib::WeakRef<gtk::Widget>,
    root: gtk::Box,
    dot: gtk::CenterBox,
    symbol: gtk::Widget,
    title: gtk::Label,
    detail: gtk::Label,
    trailing: gtk::Label,
    graph: Graph,
    list: gtk::Box,
    rows: Vec<OpenRow>,
    more: gtk::Label,
    bar: gtk::ProgressBar,
    actions: gtk::Box,
    /// What the buttons are for.
    acting_on: RefCell<Option<Receipt>>,
    open: Cell<bool>,
    motion: gtk::EventControllerMotion,
    collapse: Cell<u64>,
    /// Where it was dropped; `None` is the corner.
    anchor: Cell<Option<Anchor>>,
    /// A remembered spot is used only if it is inside this window.
    checked: Cell<bool>,
    /// While dragged: where it is, and where the pointer took hold of it.
    drag: Cell<Option<Rect>>,
}

thread_local!(static BUTTONS: glib::WeakRef<gtk::Widget> = glib::WeakRef::new());

/// A page's own floating buttons, for what comes up in their corner.
pub(crate) fn keep_clear_of(buttons: &impl IsA<gtk::Widget>) {
    BUTTONS.with(|b| b.set(Some(buttons.upcast_ref())));
}

/// Moves `f` clear of the dock and of the page's floating buttons.
pub(crate) fn step_aside(f: Rect, dock: Option<gtk::Widget>, overlay: &gtk::Overlay, above: bool, bounds: &Rect) -> Rect {
    let place = |w: Option<gtk::Widget>| {
        let b = w.filter(|w| w.is_mapped())?.compute_bounds(overlay)?;
        let (y, h) = (f64::from(b.y()), f64::from(b.height()));
        Some(Rect::new(f64::from(b.x()), f64::from(overlay.height()) - y - h, f64::from(b.width()), h))
    };
    let f = placement::avoiding(f, place(dock), GAP, above, bounds);
    // Below them is the dock.
    placement::avoiding(f, place(BUTTONS.with(glib::WeakRef::upgrade)), GAP, true, bounds)
}

/// Puts the panel over the window's pages, clear of the dock.
pub fn install(ctx: &Ctx, overlay: &gtk::Overlay, dock: &impl IsA<gtk::Widget>) {
    let transfers = Rc::clone(&crate::features::start(ctx).transfers);
    let p = Panel::new(ctx, transfers, overlay, dock.upcast_ref());
    if crate::design::demo::enabled() {
        samples(&p);
    }
    let _ = p;
}

impl Panel {
    fn new(ctx: &Ctx, transfers: Rc<Transfers>, overlay: &gtk::Overlay, dock: &gtk::Widget) -> Rc<Panel> {
        install_css();
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("tp-panel");
        root.set_visible(false);
        root.set_accessible_role(gtk::AccessibleRole::Group);
        set_accessible_label(&root, "File transfers", false);

        let (dot, symbol) = pixel::circle("sync_alt", 26, 15, true);
        let title = name_label("", &["tp-title"]);
        let detail = name_label("", &["tp-detail", "cg-numeric"]);
        let words = gtk::Box::new(gtk::Orientation::Vertical, 0);
        words.set_hexpand(true);
        words.set_valign(gtk::Align::Center);
        for l in [&title, &detail] {
            // The panel's width does not follow a long name.
            l.set_max_width_chars(1);
            l.set_hexpand(true);
            words.append(l);
        }
        let trailing = text("", &["tp-trailing", "cg-numeric"]);
        let close = pixel::round_button("close", 14, "Hide until these transfers finish");
        close.add_css_class("tp-close");
        close.set_focus_on_click(false);
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 9);
        head.append(&dot);
        head.append(&words);
        head.append(&trailing);
        head.append(&close);
        root.append(&head);

        let graph = Graph::new(64);
        root.append(&graph.root);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let rows: Vec<OpenRow> = (0..MAX_ROWS).map(|_| open_row(&transfers)).collect();
        rows.iter().for_each(|r| list.append(&r.root));
        let more = text("", &["cg-caption", "cg-ink-muted"]);
        list.append(&more);
        root.append(&list);
        let bar = bar(4);
        root.append(&bar);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.append(&actions);

        let anchor = Anchor::read(ctx.settings.borrow().extra.get(Anchor::KEY));
        let p = Rc::new(Panel {
            ctx: ctx.clone(),
            transfers,
            overlay: overlay.clone(),
            dock: dock.downgrade(),
            root,
            dot,
            symbol,
            title,
            detail,
            trailing,
            graph,
            list,
            rows,
            more,
            bar,
            actions,
            acting_on: RefCell::default(),
            open: Cell::new(false),
            motion: gtk::EventControllerMotion::new(),
            collapse: Cell::new(0),
            anchor: Cell::new(anchor),
            checked: Cell::new(false),
            drag: Cell::new(None),
        });
        let me = Rc::downgrade(&p);
        close.connect_clicked(move |_| {
            if let Some(p) = me.upgrade() {
                p.transfers.close();
            }
        });
        p.follow_pointer();
        let me = Rc::downgrade(&p);
        overlay.connect_get_child_position(move |_, w| {
            let p = me.upgrade().filter(|p| w == p.root.upcast_ref::<gtk::Widget>())?;
            Some(p.place())
        });
        overlay.add_overlay(&p.root);
        // The panel lives as long as the window does.
        let keep = Rc::clone(&p);
        overlay.connect_destroy(move |_| {
            let _ = &keep;
        });
        let me = Rc::downgrade(&p);
        p.transfers.changed.add(move || {
            if let Some(p) = me.upgrade() {
                p.render();
            }
        });
        p.render();
        p
    }

    fn follow_pointer(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        self.motion.connect_enter(move |_, _, _| {
            if let Some(p) = me.upgrade() {
                p.transfers.hold(true);
                p.collapse.set(p.collapse.get() + 1);
                p.set_open(true);
            }
        });
        let me = Rc::downgrade(self);
        self.motion.connect_leave(move |_| {
            if let Some(p) = me.upgrade() {
                p.transfers.hold(false);
                p.collapse_soon();
            }
        });
        self.root.add_controller(self.motion.clone());

        let drag = gtk::GestureDrag::new();
        // In the window's own coordinates: the panel moves under the pointer.
        let pointer = |g: &gtk::GestureDrag, p: &Panel| {
            let (x, y) = g.start_point()?;
            let (dx, dy) = g.offset()?;
            let at = graphene::Point::new((x + dx) as f32, (y + dy) as f32);
            let at = p.root.compute_point(&p.overlay, &at)?;
            // A widget's own coordinates begin inside its padding.
            let edge = p.root.compute_bounds(&p.root)?;
            let (x, y) = (x - f64::from(edge.x()), y - f64::from(edge.y()));
            Some((f64::from(at.x()), f64::from(at.y()), x, y, dx.hypot(dy)))
        };
        let me = Rc::downgrade(self);
        drag.connect_drag_update(move |g, _, _| {
            let Some(p) = me.upgrade() else { return };
            let Some((x, y, from_x, from_y, far)) = pointer(g, &p) else { return };
            if p.drag.get().is_none() {
                if far < DRAG_FROM {
                    return;
                }
                g.set_state(gtk::EventSequenceState::Claimed);
            }
            p.drag.set(Some(Rect::new(x - from_x, y - from_y, 0.0, 0.0)));
            p.overlay.queue_allocate();
        });
        let me = Rc::downgrade(self);
        drag.connect_drag_end(move |_, _, _| {
            if let Some(p) = me.upgrade() {
                p.drop_here();
            }
        });
        self.root.add_controller(drag);
    }

    fn drop_here(self: &Rc<Self>) {
        let Some(at) = self.drag.take() else { return };
        let bounds = self.bounds();
        let (w, h) = self.size();
        // The rules count from the bottom up.
        let dropped = placement::anchor_for(Rect::new(at.x, f64::from(self.overlay.height()) - at.y - h, w, h), &bounds);
        self.anchor.set(Some(dropped));
        self.checked.set(true);
        self.ctx.update_settings(|s| {
            s.extra.insert(Anchor::KEY.into(), dropped.write());
        });
        self.overlay.queue_allocate();
        if !self.motion.contains_pointer() {
            self.collapse_soon();
        }
    }

    fn collapse_soon(self: &Rc<Self>) {
        // A fast drag can outrun the panel; the drop decides then.
        if self.drag.get().is_some() {
            return;
        }
        let run = self.collapse.get() + 1;
        self.collapse.set(run);
        let me = Rc::downgrade(self);
        glib::timeout_add_local_once(COLLAPSE, move || {
            if let Some(p) = me.upgrade().filter(|p| p.collapse.get() == run && p.drag.get().is_none()) {
                p.set_open(false);
            }
        });
    }

    fn set_open(&self, on: bool) {
        if self.open.replace(on) != on {
            self.render();
        }
    }

    fn size(&self) -> (f64, f64) {
        // Not its natural width: a long file name would widen it.
        let wide = if self.open.get() { OPEN_W } else { SMALL_W };
        let w = wide.max(self.root.measure(gtk::Orientation::Horizontal, -1).0);
        (f64::from(w), f64::from(self.root.measure(gtk::Orientation::Vertical, w).1))
    }

    /// The window below its bar.
    fn bounds(&self) -> Rect {
        let (w, h) = (self.overlay.width(), self.overlay.height());
        Rect::new(0.0, 0.0, f64::from(w), f64::from((h - crate::design::widgets::shell::HEADER_H).max(0)))
    }

    /// Its place in the window, for the overlay.
    fn place(&self) -> gdk::Rectangle {
        let (w, h) = self.size();
        let height = f64::from(self.overlay.height());
        let whole = |x: f64, y: f64| gdk::Rectangle::new(x.round() as i32, y.round() as i32, w as i32, h as i32);
        if let Some(at) = self.drag.get() {
            return whole(at.x, at.y);
        }
        let bounds = self.bounds();
        if !self.checked.replace(true) {
            self.anchor.set(self.anchor.get().filter(|a| a.is_in(&bounds)));
        }
        let anchor = self.anchor.get();
        let base = match anchor {
            Some(a) => placement::frame((w, h), a, &bounds),
            // Small and open have the same right edge.
            None => placement::clamp(Rect::new(bounds.right() - MARGIN - w, MARGIN, w, h), &bounds),
        };
        let above = !anchor.is_some_and(|a| a.from_top);
        let f = step_aside(base, self.dock.upgrade(), &self.overlay, above, &bounds);
        // A new screenshot's card has the corner while it is up.
        let f = placement::avoiding(f, crate::ui::screenshot_card::place_on(&self.overlay), GAP, above, &bounds);
        whole(f.x, height - f.top())
    }

    fn render(&self) {
        let visible = self.transfers.with(|m| m.is_visible());
        if !visible {
            if self.root.is_visible() {
                self.root.set_visible(false);
                // A hidden panel hears of no pointer that leaves: the next batch starts small.
                self.open.set(false);
                self.drag.set(None);
                self.transfers.hold(false);
            }
            return;
        }
        let open = self.open.get();
        self.transfers.with(|m| {
            let h = if open { words::open_head(m) } else { words::pill(m) };
            icon::set_symbol(&self.symbol, h.symbol);
            toggle_class(&self.dot, "px-failed", h.failed);
            toggle_class(&self.dot, "px-lit", !h.failed);
            self.title.set_text(&h.title);
            toggle_class(&self.title, SECRET, h.title_is_name && is_private());
            self.detail.set_text(&h.detail);
            toggle_class(&self.detail, SECRET, h.detail_is_name && is_private());
            self.trailing.set_text(&h.trailing);
            self.trailing.set_visible(!open && !h.trailing.is_empty());
            toggle_class(&self.trailing, "tp-failed", h.failed);

            let receipt = m.receipt.as_ref().filter(|_| m.running().next().is_none());
            self.bar.set_visible(!open && receipt.is_none());
            self.bar.set_fraction(h.fraction);
            toggle_class(&self.bar, "tp-failed", h.failed);

            self.graph.root.set_visible(open && words::has_graph(m));
            self.list.set_visible(open && !m.rows.is_empty());
            if open {
                self.graph.set(&m.meter.smooth_series(), m.meter.capacity());
                for (i, r) in self.rows.iter().enumerate() {
                    let row = m.rows.get(i);
                    r.root.set_visible(row.is_some());
                    let Some(row) = row else { continue };
                    r.line.set(row, &words::row_trailing(row));
                    r.bar.set_fraction(if row.state == FileState::Done { 1.0 } else { row.file.fraction() });
                    toggle_class(&r.bar, "tp-failed", row.state == FileState::Failed);
                    toggle_class(&r.bar, "tp-stopped", row.state == FileState::Cancelled);
                    r.caption.set_text(&words::row_caption(row, &m.meter));
                    let (name, up) = (&row.file.name, !row.file.incoming);
                    r.shows.replace((name.clone(), up));
                    r.cancel.set_visible(row.state == FileState::Running && self.transfers.copies.can_cancel(name, up));
                }
                self.more.set_visible(m.rows.len() > MAX_ROWS);
                self.more.set_text(&format!("+{} more", m.rows.len().saturating_sub(MAX_ROWS)));
            }
            self.set_actions(receipt.filter(|r| !r.failed()));
        });
        toggle_class(&self.root, "tp-open", open);
        self.root.set_tooltip_text((!open).then_some("Hover for details, drag to move"));
        self.root.set_size_request(if open { OPEN_W } else { SMALL_W }, -1);
        self.root.set_visible(true);
        self.overlay.queue_allocate();
    }

    /// The buttons are built once for each result: a click must not lose its button.
    fn set_actions(&self, r: Option<&Receipt>) {
        self.actions.set_visible(r.is_some());
        if self.acting_on.borrow().as_ref() == r {
            return;
        }
        self.acting_on.replace(r.cloned());
        while let Some(c) = self.actions.first_child() {
            self.actions.remove(&c);
        }
        if let Some(r) = r {
            let t = Rc::downgrade(&self.transfers);
            self.actions.append(&receipt_actions(self.transfers.handoff(), r, move || {
                if let Some(t) = t.upgrade() {
                    t.close();
                }
            }));
        }
    }
}

fn bar(height: i32) -> gtk::ProgressBar {
    let b = gtk::ProgressBar::new();
    b.add_css_class("tp-bar");
    b.add_css_class(if height > 4 { "tp-thick" } else { "tp-thin" });
    b
}

fn open_row(transfers: &Rc<Transfers>) -> OpenRow {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 5);
    let line = FileLine::new();
    let bar = bar(6);
    let caption = text("", &["tp-detail", "cg-numeric"]);
    caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
    caption.set_hexpand(true);
    let cancel = gtk::Button::with_label("Cancel");
    cancel.add_css_class("tp-cancel");
    cancel.set_tooltip_text(Some("Stop this copy, with everything that belongs to it"));
    cancel.set_focus_on_click(false);
    cancel.set_valign(gtk::Align::Center);
    cancel.set_visible(false);
    let shows: Rc<RefCell<(String, bool)>> = Rc::default();
    let (copies, s) = (Rc::clone(&transfers.copies), Rc::clone(&shows));
    cancel.connect_clicked(move |b| {
        let (name, up) = s.borrow().clone();
        copies.cancel(&name, up);
        b.set_visible(false);
    });
    let foot = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    foot.append(&caption);
    foot.append(&cancel);
    root.append(&line.root);
    root.append(&bar);
    root.append(&foot);
    OpenRow { root, line, bar, caption, cancel, shows }
}

/// Labelled samples for design runs: small, open, and a result.
fn samples(p: &Rc<Panel>) {
    use crate::design::snapshot::scene;
    use crate::features::transfers::Monitor;
    let state = |name: &'static str, open: bool, f: fn(&mut Monitor)| {
        let me = Rc::downgrade(p);
        scene(crate::ui::Section::Activity, name, move || {
            let Some(p) = me.upgrade() else { return };
            let mut m = Monitor::default();
            f(&mut m);
            p.open.set(open);
            p.transfers.set_sample(m);
        });
    };
    state("transfer", false, |m| sample_run(m, true, &Last::default()));
    state("transfer-open", true, |m| sample_run(m, true, &Last::default()));
    let copies = Rc::clone(&p.transfers.copies);
    copies.begin(true, || "Sample album.zip".to_owned(), || ());
    state("transfer-stopped", true, |m| {
        use crate::features::transfers::meter::Snapshot;
        use crate::features::transfers::monitor::Row;
        let row = |id, name: &str, incoming, done, state| Row { file: Snapshot { id, name: name.into(), incoming, total: 61_000_000, done }, state };
        for i in 0..20 {
            let rows = vec![
                row(1, "Sample album.zip", false, i * 2_000_000, FileState::Running),
                row(2, "Sample clip 004.mp4", true, 21_000_000, FileState::Cancelled),
            ];
            m.apply(rows, i as f64 / 4.0, 1_000 + i as i64 * 250, &Last::default());
        }
    });
    state("transfer-saved", false, |m| sample_result(m, None));
    state("transfer-saved-open", true, |m| sample_result(m, Some("The link dropped")));
    // The pages after this one are without it.
    state("transfer-none", false, |_| ());
}

/// A sample phone share on its way; the last look has it done unless `running`.
fn sample_run(m: &mut crate::features::transfers::Monitor, running: bool, feed: &Last) {
    use crate::features::transfers::meter::Snapshot;
    use crate::features::transfers::monitor::Row;
    let row = |id, name: &str, incoming, total: u64, done: u64| Row {
        file: Snapshot { id, name: name.into(), incoming, total, done: done.min(total) },
        state: if done >= total { FileState::Done } else { FileState::Running },
    };
    let mut done = 0;
    let looks = 40;
    for i in 0..looks {
        done += 700_000 + (i * i * 37 % 11) * 90_000;
        let clip = if running { done } else { done + 60_000_000 * u64::from(i == looks - 1) };
        let rows = vec![
            row(1, "Sample clip 004.mp4", true, 61_000_000, clip),
            row(2, "Sample slides.pdf", false, 9_600_000, done),
        ];
        m.apply(rows, i as f64 / 4.0, 1_000 + i as i64 * 250, feed);
    }
}

fn sample_result(m: &mut crate::features::transfers::Monitor, failure: Option<&str>) {
    let last = Last::default();
    sample_run(m, false, &last);
    let files = vec!["/sample/Sample clip 004.mp4".into()];
    let total = if failure.is_some() { 2 } else { 1 };
    m.show_receipt(Receipt { files, total, failure: failure.map(str::to_owned), can_open: true }, &last);
}

/// A sample share that arrived, as Activity lists it.
pub(super) fn sample_batch() -> crate::features::transfers::Batch {
    let last = Last::default();
    let mut m = crate::features::transfers::Monitor::default();
    sample_run(&mut m, false, &last);
    let files = vec!["/sample/Sample clip 004.mp4".into()];
    m.show_receipt(Receipt { files, total: 1, failure: None, can_open: true }, &last);
    m.end_batch(12_000, &last);
    last.0.take()
}

/// Keeps only the newest.
#[derive(Default)]
struct Last(RefCell<crate::features::transfers::Batch>);

impl crate::features::transfers::Feed for Last {
    fn record(&self, b: crate::features::transfers::Batch) -> u64 {
        self.0.replace(b);
        0
    }
    fn update(&self, _: u64, b: crate::features::transfers::Batch) {
        self.0.replace(b);
    }
}

const CSS: &str = r"
.tp-panel {
  padding: 10px 14px; border-radius: 24px; border-spacing: 7px; background-color: @cg_float; color: @cg_ink;
  box-shadow: 0 6px 24px alpha(black, 0.28), inset 0 1px @cg_rim_soft;
}
.tp-panel.tp-open { padding: 16px; border-spacing: 12px; }
.tp-title { font-size: 12.5px; font-weight: 600; }
.tp-open .tp-title { font-size: 14px; }
.tp-detail { font-size: 11px; color: @cg_ink_muted; }
.tp-trailing { font-size: 12.5px; font-weight: 600; }
.tp-trailing.tp-failed, .tp-status.tp-failed { color: @cg_error; }
.tp-name { font-size: 12.5px; font-weight: 500; }
.tp-status { font-size: 11.5px; font-weight: 600; color: @cg_ink_muted; }
.tp-arrow { color: @cg_accent_ink; }
.tp-secret { filter: blur(6px); }
button.tp-close { min-width: 26px; min-height: 26px; padding: 0; background: none; box-shadow: none; color: @cg_ink_muted; }
button.tp-close:hover { background-color: alpha(@cg_ink, 0.08); }
.tp-graph { border-radius: 14px; background-color: @cg_tile; color: @cg_lens_accent; }
.tp-peak { padding: 6px 10px; font-size: 10.5px; font-weight: 500; color: @cg_ink_muted; }
progressbar.tp-bar > trough { border: none; border-radius: 999px; background-color: alpha(@cg_ink, 0.12); }
progressbar.tp-bar > trough > progress { border: none; border-radius: 999px; background-color: @cg_lens_accent; background-image: none; }
progressbar.tp-bar.tp-failed > trough > progress { background-color: @cg_error; }
progressbar.tp-bar.tp-stopped > trough > progress { background-color: @cg_ink_faint; }
button.tp-cancel { min-height: 0; padding: 0 4px; border: none; border-radius: 6px; background: none; box-shadow: none; color: @cg_accent_ink; font-size: 11px; font-weight: 500; }
button.tp-cancel:hover { background-color: alpha(@cg_ink, 0.08); }
progressbar.tp-thin > trough, progressbar.tp-thin > trough > progress { min-height: 4px; }
progressbar.tp-thick > trough, progressbar.tp-thick > trough > progress { min-height: 6px; }
";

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
