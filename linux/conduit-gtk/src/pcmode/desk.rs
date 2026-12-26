//! The desktop itself: app icons the user arranges, its right-click menu, and what a window dragged to an
//! edge will do.
//!
//! The windows are part of the phone's picture, so the icons above it stay out of their way: an icon
//! hides while a window is over it, also over the place a dragged window has just come to.

use super::display::DisplayArea;
use super::model::*;
use super::shell::{Cx, Panel};
use super::style::{self, app_icon, column, item, row, set_class, EDGE};
use super::taskbar::app_menu;
use super::wallpaper::swatch;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, pango};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

const CELL: (i32, i32) = (100, 100);
const ICON: i32 = 46;
/// A window that only touches this much of a cell's sides leaves the icon visible.
const SIDE: f64 = 20.0;
const TOP: i32 = 14;
/// Below the clock that the phone draws on its own picture.
const TOP_CLOCK: i32 = 118;
const LEFT: i32 = 14;
/// Farther than this is a drag, not a click.
const SLOP: f64 = 7.0;
/// Until the window list tells where a dropped window went.
const SETTLE: Duration = Duration::from_millis(700);
/// The picture is a moment old, and windows leave with an animation: an icon comes back after that.
const UNCOVER: Duration = Duration::from_millis(280);
/// This close to its border (logical) a drag changes a window's size.
const BORDER: f64 = 14.0;

mod imp {
    use super::*;

    /// A [`gtk::Fixed`] that only its children make solid: the picture below gets every other event.
    #[derive(Default)]
    pub struct IconLayer;

    #[glib::object_subclass]
    impl ObjectSubclass for IconLayer {
        const NAME: &'static str = "ConduitPcIconLayer";
        type Type = super::IconLayer;
        type ParentType = gtk::Fixed;
    }

    impl ObjectImpl for IconLayer {}

    impl WidgetImpl for IconLayer {
        fn contains(&self, _x: f64, _y: f64) -> bool {
            false
        }

        // The icons never ask for a larger window.
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (0, 0, -1, -1)
        }
    }

    impl FixedImpl for IconLayer {}
}

glib::wrapper! {
    pub struct IconLayer(ObjectSubclass<imp::IconLayer>)
        @extends gtk::Fixed, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

struct Icon {
    root: gtk::Button,
    face: gtk::Box,
    name: gtk::Label,
    package: String,
    texture: RefCell<Option<gdk::Texture>>,
    /// Where it was put; the layer itself only knows after the next frame.
    at: Cell<(f64, f64)>,
    /// A window is, or was a moment ago, over it.
    covered: Cell<bool>,
    /// Since when nothing is over it.
    free: Cell<Option<Instant>>,
}

/// A window being dragged, by its title bar or by its border.
struct Drag {
    window: u32,
    from: (f64, f64),
    /// Its place when the drag began, in the picture's pixels.
    was: Bounds,
    /// By the title bar: it moves and can be snapped.
    moves: bool,
    moved: bool,
}

pub struct Desk {
    cx: Cx,
    pub layer: IconLayer,
    /// Where a dragged window will go.
    pub hint: gtk::Box,
    display: DisplayArea,
    icons: RefCell<Vec<Icon>>,
    cells: RefCell<Vec<Option<(u16, u16)>>>,
    size: Cell<(i32, i32)>,
    /// The icon under the button, and whether it was moved.
    lifted: Cell<Option<(usize, bool)>>,
    drag: RefCell<Option<Drag>>,
    /// The window that is dragged, or was just dropped, and where: its place in the list is old.
    moving: Cell<Option<(u32, Bounds)>>,
    settle: RefCell<Option<glib::SourceId>>,
    /// Looks again when a covered icon may come back.
    uncover: RefCell<Option<glib::SourceId>>,
    /// The press opened the desktop's menu; the phone sees neither press nor release.
    mine: Cell<bool>,
}

impl Desk {
    pub fn new(cx: &Cx, display: &DisplayArea) -> Rc<Desk> {
        let layer: IconLayer = glib::Object::new();
        layer.set_overflow(gtk::Overflow::Hidden);
        let hint = row(0);
        hint.add_css_class("pc-snap");
        hint.set_can_target(false);
        hint.set_visible(false);
        for side in [gtk::Widget::set_margin_start, gtk::Widget::set_margin_end, gtk::Widget::set_margin_top, gtk::Widget::set_margin_bottom] {
            side(hint.upcast_ref(), EDGE);
        }
        let d = Rc::new(Desk {
            cx: cx.clone(),
            layer,
            hint,
            display: display.clone(),
            icons: RefCell::default(),
            cells: RefCell::default(),
            size: Cell::new((0, 0)),
            lifted: Cell::new(None),
            drag: RefCell::new(None),
            moving: Cell::new(None),
            settle: RefCell::new(None),
            uncover: RefCell::new(None),
            mine: Cell::new(false),
        });
        d.wire();
        d
    }

    fn wire(self: &Rc<Self>) {
        // On the layer, whose place does not change while an icon moves.
        let g = gtk::GestureDrag::new();
        g.set_button(gdk::BUTTON_PRIMARY);
        g.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = Rc::downgrade(self);
        g.connect_drag_begin(move |_, x, y| {
            if let Some(d) = me.upgrade() {
                d.lifted.set(d.icon_at(x, y).map(|i| (i, false)));
            }
        });
        let me = Rc::downgrade(self);
        g.connect_drag_update(move |g, dx, dy| {
            if let Some(d) = me.upgrade() {
                d.drag_icon(g, dx, dy);
            }
        });
        let me = Rc::downgrade(self);
        g.connect_drag_end(move |g, dx, dy| {
            if let (Some(d), Some((x, y))) = (me.upgrade(), g.start_point()) {
                d.drop_icon(x + dx, y + dy);
            }
        });
        let me = Rc::downgrade(self);
        g.connect_cancel(move |_, _| {
            if let Some(d) = me.upgrade() {
                d.lifted.set(None);
                d.place();
            }
        });
        self.layer.add_controller(g);
    }

    // MARK: Icons

    pub fn update(self: &Rc<Self>, m: &ShellModel) {
        let same = {
            let icons = self.icons.borrow();
            icons.len() == m.desktop.len() && icons.iter().zip(&m.desktop).all(|(a, b)| a.package == b.package)
        };
        if !same {
            self.lifted.set(None);
            for i in self.icons.take() {
                self.layer.remove(&i.root);
            }
            let new: Vec<Icon> = m.desktop.iter().map(|i| self.icon(&i.package)).collect();
            *self.icons.borrow_mut() = new;
        }
        for i in self.icons.borrow().iter() {
            let label = m.label(&i.package);
            let texture = m.icon(&i.package).cloned();
            if i.name.text() != label || *i.texture.borrow() != texture || i.face.first_child().is_none() {
                style::clear(&i.face);
                i.face.append(&app_icon(&label, texture.as_ref(), ICON));
                i.name.set_text(&label);
                style::name_for_a11y(&i.root, &label);
                i.texture.replace(texture);
            }
        }
        self.place();
    }

    fn icon(self: &Rc<Self>, package: &str) -> Icon {
        let face = row(0);
        face.set_halign(gtk::Align::Center);
        let name = style::label("", &["pc-name"]);
        name.set_xalign(0.5);
        name.set_justify(gtk::Justification::Center);
        name.set_wrap(true);
        name.set_wrap_mode(pango::WrapMode::WordChar);
        name.set_lines(2);
        name.set_ellipsize(pango::EllipsizeMode::End);
        name.set_max_width_chars(12);
        let col = column(6);
        col.append(&face);
        col.append(&name);
        let root = style::button(&col, "", &["pc-app"]);
        root.set_size_request(CELL.0 - 6, CELL.1 - 4);
        let (cx, p) = (self.cx.clone(), package.to_owned());
        root.connect_clicked(move |_| cx.launch(&p));
        let g = gtk::GestureClick::new();
        g.set_button(gdk::BUTTON_SECONDARY);
        let (cx, p) = (self.cx.clone(), package.to_owned());
        g.connect_pressed(move |g, _, x, y| {
            g.set_state(gtk::EventSequenceState::Claimed);
            if let Some(w) = g.widget() {
                app_menu(&cx, &w, Some((x, y)), &p);
            }
        });
        root.add_controller(g);
        self.layer.put(&root, 0.0, 0.0);
        Icon { root, face, name, package: package.to_owned(), texture: RefCell::default(), at: Cell::new((0.0, 0.0)), covered: Cell::new(false), free: Cell::new(None) }
    }

    /// The desktop's size changed.
    pub fn set_space(self: &Rc<Self>, width: i32, height: i32) {
        if self.size.replace((width, height)) != (width, height) {
            self.place();
        }
    }

    fn grid(&self) -> (u16, u16) {
        let (w, h) = self.size.get();
        let fit = |len: i32, cell: i32| u16::try_from(len / cell).unwrap_or(0);
        (fit(w - LEFT, CELL.0), fit(h - self.top(), CELL.1))
    }

    fn top(&self) -> i32 {
        if self.cx.model().wallpaper.and_then(Wallpaper::colors).is_some() {
            TOP
        } else {
            TOP_CLOCK
        }
    }

    fn corner(&self, cell: (u16, u16)) -> (f64, f64) {
        (f64::from(LEFT + i32::from(cell.0) * CELL.0), f64::from(self.top() + i32::from(cell.1) * CELL.1))
    }

    /// Everything above the desktop, in the picture's pixels: the windows, where a dragged one is by now
    /// (and where it was, as long as the picture may show it there), and what else the phone shows.
    fn above(&self, m: &ShellModel) -> Vec<Bounds> {
        let mut all: Vec<Bounds> = m.windows.iter().filter(|w| !w.minimized).filter_map(|w| w.bounds).collect();
        all.extend(&m.others);
        if let Some((id, now)) = self.moving.get() {
            if self.drag.borrow().is_some() {
                all = m.windows.iter().filter(|w| !w.minimized && w.id != id).filter_map(|w| w.bounds).chain(m.others.iter().copied()).collect();
            }
            all.push(now);
        }
        all
    }

    /// Puts every icon into its cell, and hides those a window covers.
    fn place(self: &Rc<Self>) {
        let m = self.cx.model();
        let (cols, rows) = self.grid();
        let cells = icon_cells(&m.desktop, cols, rows);
        let windows = self.above(&m);
        let now = Instant::now();
        let mut wait: Option<Duration> = None;
        let lifted = self.lifted.get().filter(|l| l.1).map(|l| l.0);
        for (n, (i, cell)) in self.icons.borrow().iter().zip(&cells).enumerate() {
            if lifted == Some(n) {
                continue;
            }
            let Some(cell) = *cell else {
                i.root.set_visible(false);
                continue;
            };
            let (x, y) = self.corner(cell);
            if i.at.replace((x, y)) != (x, y) {
                self.layer.move_(&i.root, x, y);
            }
            let covered = !windows.is_empty()
                && self
                    .display
                    .area_to_phone(x + SIDE, y + 6.0, f64::from(CELL.0) - 2.0 * SIDE, f64::from(CELL.1) - 12.0)
                    .is_none_or(|a| windows.iter().any(|w| w.meets(&a)));
            if covered {
                i.covered.set(true);
                i.free.set(None);
            } else if i.covered.get() {
                let since = i.free.get().unwrap_or(now);
                i.free.set(Some(since));
                let left = UNCOVER.saturating_sub(now.duration_since(since));
                i.covered.set(!left.is_zero());
                if i.covered.get() {
                    wait = Some(wait.map_or(left, |w| w.min(left)));
                }
            }
            i.root.set_visible(!i.covered.get());
        }
        drop(m);
        if let Some(wait) = wait.filter(|_| self.uncover.borrow().is_none()) {
            let me = Rc::downgrade(self);
            let id = glib::timeout_add_local_once(wait, move || {
                if let Some(d) = me.upgrade() {
                    d.uncover.take();
                    d.place();
                }
            });
            self.uncover.replace(Some(id));
        }
        *self.cells.borrow_mut() = cells;
    }

    fn cell_at(&self, x: f64, y: f64) -> Option<(u16, u16)> {
        let (cols, rows) = self.grid();
        let on = |v: f64, start: i32, cell: i32, count: u16| {
            let n = ((v - f64::from(start)) / f64::from(cell)).floor();
            (n >= 0.0 && n < f64::from(count)).then_some(n as u16)
        };
        on(x, LEFT, CELL.0, cols).zip(on(y, self.top(), CELL.1, rows))
    }

    /// The visible icon there.
    pub(super) fn icon_at(&self, x: f64, y: f64) -> Option<usize> {
        let cell = self.cell_at(x, y)?;
        let i = self.cells.borrow().iter().position(|c| *c == Some(cell))?;
        self.icons.borrow().get(i).filter(|i| i.root.is_visible()).map(|_| i)
    }

    fn drag_icon(&self, g: &gtk::GestureDrag, dx: f64, dy: f64) {
        let Some((i, moved)) = self.lifted.get() else { return };
        let Some(cell) = self.cells.borrow().get(i).copied().flatten() else { return };
        let icons = self.icons.borrow();
        let Some(icon) = icons.get(i) else { return };
        if !moved {
            if dx.hypot(dy) < SLOP {
                return;
            }
            // No click any more.
            g.set_state(gtk::EventSequenceState::Claimed);
            self.lifted.set(Some((i, true)));
            icon.root.add_css_class("pc-lifted");
        }
        let (x, y) = self.corner(cell);
        icon.at.set((x + dx, y + dy));
        self.layer.move_(&icon.root, x + dx, y + dy);
    }

    pub(super) fn drop_icon(self: &Rc<Self>, x: f64, y: f64) {
        let Some((i, true)) = self.lifted.take() else { return };
        if let Some(icon) = self.icons.borrow().get(i) {
            icon.root.remove_css_class("pc-lifted");
        }
        let to = self.cell_at(x, y);
        let next = to.map(|to| drop_icon(&self.cx.model().desktop, &self.cells.borrow(), i, to));
        self.place();
        if let Some(icons) = next {
            self.cx.send(ShellAction::SetDesktop(icons));
        }
    }

    #[cfg(test)]
    pub(super) fn lift(&self, i: usize) {
        self.lifted.set(Some((i, true)));
    }

    #[cfg(test)]
    pub(super) fn button(&self, i: usize) -> gtk::Button {
        self.icons.borrow()[i].root.clone()
    }

    // MARK: Pointer

    /// Looks at what the pointer does to the phone's picture. `true`: the phone must not see it.
    pub fn pointer(self: &Rc<Self>, e: &gdk::Event, over_display: bool) -> bool {
        use gdk::EventType as T;
        let button = || e.downcast_ref::<gdk::ButtonEvent>().map(|b| b.button());
        match e.event_type() {
            T::ButtonPress => {
                self.mine.set(false);
                let Some(at) = self.point(e).filter(|_| over_display) else { return false };
                match button() {
                    Some(gdk::BUTTON_SECONDARY) if self.is_free(at) => {
                        self.mine.set(true);
                        self.menu(at);
                        return true;
                    }
                    Some(gdk::BUTTON_PRIMARY) => self.grab(at),
                    _ => {}
                }
                false
            }
            T::MotionNotify => {
                if self.drag.borrow().is_some() {
                    if let Some(at) = self.point(e) {
                        self.drag_window(at);
                    }
                }
                false
            }
            T::ButtonRelease => {
                if button() == Some(gdk::BUTTON_PRIMARY) {
                    self.let_go(self.point(e));
                }
                button() == Some(gdk::BUTTON_SECONDARY) && self.mine.replace(false)
            }
            _ => false,
        }
    }

    fn point(&self, e: &gdk::Event) -> Option<(f64, f64)> {
        let (x, y) = e.position()?;
        let native = self.display.native()?;
        let (dx, dy) = native.surface_transform();
        let p = native.compute_point(&self.display, &gtk::graphene::Point::new((x - dx) as f32, (y - dy) as f32))?;
        Some((f64::from(p.x()), f64::from(p.y())))
    }

    /// Nothing but the desktop is at this point.
    pub(super) fn is_free(&self, (x, y): (f64, f64)) -> bool {
        let m = self.cx.model();
        let above = self.above(&m);
        above.is_empty() || self.display.to_phone(x, y).is_some_and(|p| !above.iter().any(|b| b.contains(p)))
    }

    /// The button went down: on a title bar or a border it may become a drag of that window.
    pub(super) fn grab(&self, (x, y): (f64, f64)) {
        let Some(p) = self.display.to_phone(x, y) else { return };
        let Some(one) = self.display.area_to_phone(0.0, 0.0, 44.0, BORDER) else { return };
        let (bar, border) = (one.width, one.height);
        let m = self.cx.model();
        let drag = window_near(&m.windows, p, border).and_then(|w| {
            let was = w.bounds?;
            // The border is a little inside and outside of the frame.
            let deep = Bounds { x: was.x + border, y: was.y + border / 2, width: was.width - 2 * border, height: was.height - border * 3 / 2 };
            let moves = deep.contains(p) && p.1 < was.y + bar;
            (moves || !deep.contains(p)).then_some(Drag { window: w.id, from: (x, y), was, moves, moved: false })
        });
        *self.drag.borrow_mut() = drag;
    }

    pub(super) fn drag_window(self: &Rc<Self>, (x, y): (f64, f64)) {
        let mut drag = self.drag.borrow_mut();
        let Some(d) = drag.as_mut() else { return };
        if !d.moved {
            if (x - d.from.0).hypot(y - d.from.1) < SLOP {
                return;
            }
            d.moved = true;
            if let Some(id) = self.settle.take() {
                id.remove();
            }
        }
        // Where the phone shows the window in a moment.
        let to = self.display.area_to_phone(d.from.0, d.from.1, x - d.from.0, y - d.from.1);
        if let Some((dx, dy)) = to.map(|t| (t.width, t.height)) {
            let b = d.was;
            let at = if d.moves {
                Bounds { x: b.x + dx, y: b.y + dy, ..b }
            } else {
                // Larger at any side the pointer went out of; smaller is read from the phone.
                let (px, py) = self.display.area_to_phone(x, y, 0.0, 0.0).map_or((b.x, b.y), |p| (p.x, p.y));
                let (l, t) = (b.x.min(px), b.y.min(py));
                let (r, u) = ((b.x + b.width).max(px), (b.y + b.height).max(py));
                Bounds { x: l, y: t, width: r - l, height: u - t }
            };
            self.moving.set(Some((d.window, at)));
        }
        let moves = d.moves;
        drop(drag);
        self.place();
        if moves {
            self.show_edge(edge_at(x, y, f64::from(self.display.width())));
        }
    }

    fn show_edge(&self, e: Option<Edge>) {
        let half = self.display.width() / 2 - 2 * EDGE;
        let (align, width) = match e {
            Some(Edge::Left) => (gtk::Align::Start, half),
            Some(Edge::Right) => (gtk::Align::End, half),
            _ => (gtk::Align::Fill, -1),
        };
        self.hint.set_halign(align);
        self.hint.set_size_request(width, -1);
        self.hint.set_visible(e.is_some());
    }

    pub(super) fn let_go(self: &Rc<Self>, at: Option<(f64, f64)>) {
        let Some(d) = self.drag.take().filter(|d| d.moved) else { return };
        self.show_edge(None);
        if let Some(e) = at.filter(|_| d.moves).and_then(|(x, y)| edge_at(x, y, f64::from(self.display.width()))) {
            self.cx.send(match e {
                Edge::Left => ShellAction::Snap(d.window, TileSnap::Left),
                Edge::Right => ShellAction::Snap(d.window, TileSnap::Right),
                Edge::Top => ShellAction::Maximize(d.window),
            });
        }
        let me = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(SETTLE, move || {
            if let Some(d) = me.upgrade() {
                d.settle.take();
                d.moving.set(None);
                d.place();
            }
        });
        if let Some(old) = self.settle.replace(Some(id)) {
            old.remove();
        }
    }

    // MARK: Menu

    pub(super) fn menu(&self, (x, y): (f64, f64)) {
        let cx = self.cx.clone();
        let extra = row(4);
        extra.set_margin_start(8);
        extra.set_margin_end(8);
        extra.set_margin_top(6);
        extra.set_margin_bottom(6);
        let now = self.cx.model().wallpaper;
        for w in Wallpaper::ALL.into_iter().filter(|_| now.is_some()) {
            let b = style::button(&swatch(w), &format!("{} wallpaper", w.title()), &["pc-swatch"]);
            b.set_tooltip_text(Some(w.title()));
            set_class(&b, "pc-on", Some(w) == now);
            let cx = self.cx.clone();
            b.connect_clicked(move |_| cx.send(ShellAction::SetWallpaper(w)));
            extra.append(&b);
        }
        let (c1, c2, c3) = (cx.clone(), cx.clone(), cx.clone());
        let items = vec![
            Some(item("apps", "All apps", move || c1.toggle(Panel::Launcher))),
            Some(item("sort_by_alpha", "Arrange icons by name", move || {
                let m = c2.model().clone();
                c2.send(ShellAction::SetDesktop(arranged(&m.desktop, |p| m.label(p))));
            })),
            Some(item("tune", "Quick Settings", move || c3.toggle(Panel::Quick))),
            None,
        ];
        style::menu_with(&self.display, Some((x, y)), items, now.map(|_| extra.upcast_ref()), move || cx.focus_display());
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        for t in [&self.settle, &self.uncover] {
            if let Some(id) = t.take() {
                id.remove();
            }
        }
    }
}
