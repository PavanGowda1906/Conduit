//! Open windows as previews. Two uses of the same cards:
//!
//! - the **task view** (Super+Tab, the taskbar button) covers the display, takes the keyboard, and
//!   stays until a window is picked;
//! - the **switcher** (Alt+Tab held) sits in the middle and follows the shell's key handling; the
//!   keyboard stays with the display.
//!
//! A window whose pixels are all visible shows them live, cut out of the display's picture. One
//! that is covered or minimized shows its app icon: nothing on the phone is captured for this.

use super::model::{is_uncovered, step, task_rows, Bounds, ShellAction, ShellModel, WindowInfo};
use super::shell::{Cx, Panel};
use super::style::{self, app_icon, column, icon_button, line, pill, row, set_class};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

// MARK: Live cut-out

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Crop {
        pub source: RefCell<Option<gdk::Paintable>>,
        pub bounds: Cell<Option<Bounds>>,
        pub handler: RefCell<Option<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Crop {
        const NAME: &'static str = "ConduitPcWindowPicture";
        type Type = super::Crop;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for Crop {
        fn dispose(&self) {
            if let (Some(s), Some(id)) = (self.source.take(), self.handler.take()) {
                s.disconnect(id);
            }
        }
    }

    impl PaintableImpl for Crop {
        fn intrinsic_width(&self) -> i32 {
            self.bounds.get().map_or(0, |b| b.width)
        }

        fn intrinsic_height(&self) -> i32 {
            self.bounds.get().map_or(0, |b| b.height)
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            let (source, Some(b)) = (self.source.borrow(), self.bounds.get()) else { return };
            let Some(source) = &*source else { return };
            let (Some(s), true) = (snapshot.downcast_ref::<gtk::Snapshot>(), b.width > 0 && b.height > 0) else { return };
            let (sx, sy) = (width / f64::from(b.width), height / f64::from(b.height));
            s.push_clip(&graphene::Rect::new(0.0, 0.0, width as f32, height as f32));
            s.save();
            s.translate(&graphene::Point::new((-f64::from(b.x) * sx) as f32, (-f64::from(b.y) * sy) as f32));
            source.snapshot(s, f64::from(source.intrinsic_width()) * sx, f64::from(source.intrinsic_height()) * sy);
            s.restore();
            s.pop();
        }
    }
}

glib::wrapper! {
    /// The part of the display's picture inside a window's frame.
    pub struct Crop(ObjectSubclass<imp::Crop>) @implements gdk::Paintable;
}

impl Crop {
    pub fn new(source: &gdk::Paintable, bounds: Bounds) -> Crop {
        let c: Crop = glib::Object::new();
        c.imp().bounds.set(Some(bounds));
        let weak = c.downgrade();
        let id = source.connect_invalidate_contents(move |_| {
            if let Some(c) = weak.upgrade() {
                c.invalidate_contents();
            }
        });
        c.imp().source.replace(Some(source.clone()));
        c.imp().handler.replace(Some(id));
        c
    }
}

// MARK: View

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    View,
    Switcher,
}

struct Shown {
    windows: Vec<WindowInfo>,
    space: (i32, i32),
    mode: Mode,
    /// Which windows had an icon.
    icons: Vec<bool>,
}

pub struct TaskView {
    pub root: gtk::Box,
    cx: Cx,
    holder: gtk::Box,
    rows: gtk::Box,
    head: gtk::Box,
    empty: gtk::Box,
    cards: RefCell<Vec<gtk::Widget>>,
    layout: RefCell<Vec<Vec<usize>>>,
    selected: Cell<usize>,
    mode: Cell<Mode>,
    space: Cell<(i32, i32)>,
    shown: RefCell<Option<Shown>>,
    picture: RefCell<Option<gdk::Paintable>>,
}

impl TaskView {
    pub fn new(cx: &Cx) -> Rc<TaskView> {
        let root = column(0);
        root.add_css_class("pc-tasks");
        root.set_focusable(true);
        style::name_for_a11y(&root, "Open windows");

        let head = row(8);
        head.set_halign(gtk::Align::End);
        head.set_margin_top(14);
        head.set_margin_end(16);
        let close_all = pill("Close all", &[]);
        head.append(&close_all);
        let c2 = cx.clone();
        close_all.connect_clicked(move |_| {
            c2.close_panels();
            c2.send(ShellAction::CloseAll);
        });

        let holder = column(0);
        holder.set_halign(gtk::Align::Center);
        holder.set_valign(gtk::Align::Center);
        holder.set_vexpand(true);
        let rows = column(0);
        rows.set_halign(gtk::Align::Center);
        holder.append(&rows);
        let empty = column(16);
        let nothing = gtk::Label::new(Some("No open windows"));
        nothing.add_css_class("pc-h");
        empty.append(&nothing);
        let apps = pill("Open an app", &["pc-main"]);
        apps.set_halign(gtk::Align::Center);
        let c3 = cx.clone();
        apps.connect_clicked(move |_| c3.toggle(Panel::Launcher));
        empty.append(&apps);
        holder.append(&empty);
        let all = gtk::Overlay::new();
        all.set_vexpand(true);
        all.set_child(Some(&holder));
        head.set_valign(gtk::Align::Start);
        all.add_overlay(&head);
        root.append(&all);

        let v = Rc::new(TaskView {
            root,
            cx: cx.clone(),
            holder,
            rows,
            head,
            empty,
            cards: RefCell::default(),
            layout: RefCell::default(),
            selected: Cell::new(0),
            mode: Cell::new(Mode::View),
            space: Cell::new((0, 0)),
            shown: RefCell::default(),
            picture: RefCell::default(),
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&v);
        keys.connect_key_pressed(move |_, key, _, mods| match weak.upgrade() {
            Some(v) if v.key(key, mods) => glib::Propagation::Stop,
            _ => glib::Propagation::Proceed,
        });
        v.root.add_controller(keys);
        // A click beside the cards closes the view.
        let g = gtk::GestureClick::new();
        let weak = Rc::downgrade(&v);
        g.connect_released(move |g, _, x, y| {
            let Some(v) = weak.upgrade() else { return };
            let hit = g.widget().and_then(|w| w.pick(x, y, gtk::PickFlags::DEFAULT));
            let beside = hit.is_none_or(|h| h == v.root || h.is::<gtk::Overlay>() || h == v.holder || h == v.rows || h.parent().is_some_and(|p| p == v.rows));
            if beside {
                v.cx.close_panels();
            }
        });
        v.root.add_controller(g);
        v
    }

    pub fn set_picture(&self, p: Option<&gdk::Paintable>) {
        self.picture.replace(p.cloned());
        self.shown.take();
    }

    pub fn set_space(&self, width: i32, height: i32) {
        self.space.set((width, height));
    }

    /// Before it shows, with the card to select.
    pub fn prepare(self: &Rc<Self>, mode: Mode, selected: usize) {
        self.mode.set(mode);
        self.selected.set(selected);
        self.shown.take();
        let m = self.cx.model().clone();
        self.update(&m);
        self.select(selected);
    }

    pub fn focus(&self) {
        if self.cards.borrow().is_empty() {
            self.empty.child_focus(gtk::DirectionType::TabForward);
        } else {
            self.root.grab_focus();
        }
    }

    pub fn update(self: &Rc<Self>, m: &ShellModel) {
        let mode = self.mode.get();
        let space = self.space.get();
        let icons: Vec<bool> = m.windows.iter().map(|w| m.icon(&w.package).is_some()).collect();
        let same = self.shown.borrow().as_ref().is_some_and(|s| s.windows == m.windows && s.space == space && s.mode == mode && s.icons == icons);
        if same {
            return;
        }
        let kept = self.shown.borrow().as_ref().and_then(|s| s.windows.get(self.selected.get()).map(|w| w.id));
        let switcher = mode == Mode::Switcher;
        set_class(&self.root, "pc-switcher", switcher);
        set_class(&self.holder, "pc-switch-card", switcher);
        self.head.set_visible(!switcher && !m.windows.is_empty());
        self.empty.set_visible(m.windows.is_empty());
        self.root.set_can_target(!switcher);

        style::clear(&self.rows);
        self.cards.borrow_mut().clear();
        let gap = if switcher { 6 } else { 14 };
        // A card is its preview plus 8 px around and a 28 px title row.
        let (w, h) = (space.0 - if switcher { 120 } else { 64 }, space.1 - if switcher { 120 } else { 130 });
        let aspects: Vec<f64> = m.windows.iter().map(|w| w.bounds.map_or(1.5, |b| f64::from(b.width.max(1)) / f64::from(b.height.max(1)))).collect();
        let max_h = if switcher { 150 } else { 340 };
        let plan = task_rows(&aspects, w, h, gap + 16, 28 + 16 - 16, max_h);
        self.rows.set_spacing(gap);
        for r in &plan.rows {
            let line_ = row(gap);
            line_.set_halign(gtk::Align::Center);
            for i in r {
                let (Some(win), Some(size)) = (m.windows.get(*i), plan.sizes.get(*i)) else { continue };
                let c = self.card(m, *i, win, *size, switcher);
                line_.append(&c);
                self.cards.borrow_mut().push(c);
            }
            self.rows.append(&line_);
        }
        self.layout.replace(plan.rows);
        self.shown.replace(Some(Shown { windows: m.windows.clone(), space, mode, icons }));
        // Closing a window keeps the selection where it was.
        let at = kept.and_then(|id| m.windows.iter().position(|w| w.id == id)).unwrap_or(self.selected.get());
        self.select(at);
    }

    fn card(self: &Rc<Self>, m: &ShellModel, index: usize, w: &WindowInfo, (pw, ph): (i32, i32), switcher: bool) -> gtk::Widget {
        let root = column(4);
        root.add_css_class("pc-task");
        set_class(&root, "pc-min", w.minimized);
        let title = m.window_title(w);
        let label = m.label(&w.package);
        let top = row(8);
        top.set_size_request(-1, 24);
        top.append(&app_icon(&label, m.icon(&w.package), 18));
        let name = line(&title, &["pc-name"]);
        name.set_hexpand(true);
        // The title never widens its card.
        name.set_width_chars(1);
        top.append(&name);
        if !switcher {
            let x = icon_button("close", &format!("Close {title}"), 16);
            x.set_focusable(false);
            let (cx, id) = (self.cx.clone(), w.id);
            x.connect_clicked(move |_| cx.send(ShellAction::Close(id)));
            top.append(&x);
        }
        root.append(&top);

        let shot = gtk::Overlay::new();
        shot.add_css_class("pc-shot");
        shot.set_overflow(gtk::Overflow::Hidden);
        shot.set_size_request(pw, ph);
        let live = is_uncovered(&m.windows, index).then_some(()).and(w.bounds).zip(self.picture.borrow().clone());
        match live {
            Some((b, p)) => {
                let pic = gtk::Picture::for_paintable(&Crop::new(&p, b));
                pic.set_content_fit(gtk::ContentFit::Cover);
                // An overlay is not measured: the window's own size must not widen the card.
                let place = row(0);
                place.set_size_request(pw, ph);
                shot.set_child(Some(&place));
                shot.add_overlay(&pic);
            }
            None => {
                let face = app_icon(&label, m.icon(&w.package), (ph * 2 / 5).clamp(32, 72));
                face.set_hexpand(true);
                face.set_vexpand(true);
                shot.set_child(Some(&face));
            }
        }
        root.append(&shot);
        let state = if w.minimized { ", minimized" } else { "" };
        style::name_for_a11y(&root, &format!("{title}{state}"));

        let g = gtk::GestureClick::new();
        g.set_button(0);
        let (weak, id) = (Rc::downgrade(self), w.id);
        g.connect_released(move |g, _, x, y| {
            let Some(v) = weak.upgrade() else { return };
            let on_button = g.widget().and_then(|w| w.pick(x, y, gtk::PickFlags::DEFAULT)).is_some_and(|w| w.ancestor(gtk::Button::static_type()).is_some());
            match g.current_button() {
                _ if on_button => {}
                gdk::BUTTON_PRIMARY => {
                    g.set_state(gtk::EventSequenceState::Claimed);
                    v.cx.close_panels();
                    v.cx.send(ShellAction::Focus(id));
                }
                gdk::BUTTON_MIDDLE => v.cx.send(ShellAction::Close(id)),
                _ => {}
            }
        });
        root.add_controller(g);
        let over = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(self);
        over.connect_motion(move |_, _, _| {
            if let Some(v) = weak.upgrade() {
                v.select(index);
            }
        });
        root.add_controller(over);
        root.upcast()
    }

    pub fn select(&self, index: usize) {
        let cards = self.cards.borrow();
        let index = index.min(cards.len().saturating_sub(1));
        self.selected.set(index);
        for (i, c) in cards.iter().enumerate() {
            set_class(c, "pc-sel", i == index);
        }
    }

    pub fn step(&self, forward: bool) {
        self.select(step(self.selected.get(), self.cards.borrow().len(), forward));
    }

    /// Up or down: the card in the next row closest to this one's place.
    fn step_row(&self, down: bool) {
        let layout = self.layout.borrow();
        let at = self.selected.get();
        let Some(r) = layout.iter().position(|r| r.contains(&at)) else { return };
        let next = if down { r + 1 } else { r.wrapping_sub(1) };
        let (Some(from), Some(to)) = (layout.get(r), layout.get(next)) else { return };
        let place = from.iter().position(|i| *i == at).unwrap_or(0);
        let target = (place * to.len() + to.len() / 2) / from.len().max(1);
        if let Some(i) = to.get(target.min(to.len().saturating_sub(1))) {
            self.select(*i);
        }
    }

    /// The window the selection stands on.
    pub fn chosen(&self) -> Option<u32> {
        self.shown.borrow().as_ref().and_then(|s| s.windows.get(self.selected.get())).map(|w| w.id)
    }

    fn key(&self, key: gdk::Key, mods: gdk::ModifierType) -> bool {
        // "Close all" and "Open an app" keep their own keys.
        let on_button = self.root.root().and_then(|r| r.focus()).is_some_and(|f| f.is::<gtk::Button>());
        match key {
            gdk::Key::Right => self.step(true),
            gdk::Key::Left => self.step(false),
            gdk::Key::Down => self.step_row(true),
            gdk::Key::Up => self.step_row(false),
            gdk::Key::Tab if mods.is_empty() && !on_button => self.step(true),
            gdk::Key::ISO_Left_Tab if !on_button => self.step(false),
            gdk::Key::Delete => {
                if let Some(id) = self.chosen() {
                    self.cx.send(ShellAction::Close(id));
                }
            }
            gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space if !on_button => {
                let id = self.chosen();
                self.cx.close_panels();
                if let Some(id) = id {
                    self.cx.send(ShellAction::Focus(id));
                }
            }
            _ => return false,
        }
        true
    }
}
