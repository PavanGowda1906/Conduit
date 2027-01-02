//! What the pages Phone and Camera share: the live card (numbers, start, quality), the captures and
//! the phone's notifications.

use super::super::captures::{captures, when, Capture, Captures};
use super::super::controller::Controller;
use super::super::model::*;
use crate::design::mac::{self, ic, AppTile, Columns, List, MenuItem, Row, Segmented, Thumb};
use crate::design::widgets::{set_accessible_label, text};
use crate::features::notifications::{self, NotificationStore};
use crate::scrcpy_ui::prefs::CameraQuality;
use crate::ui::home::{age_text, alert_texts};
use crate::ui::{Ctx, Section};
use conduit_ffi::NotificationItem;
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

// ---- The live card -------------------------------------------------------------------------------------

/// "Full HD" for the size a stream really has.
pub fn picture_name(size: (u32, u32)) -> String {
    match size.0.min(size.1) {
        2160.. => "4K".into(),
        1440.. => "Quad HD".into(),
        1080.. => "Full HD".into(),
        720.. => "HD".into(),
        s => format!("{s}p"),
    }
}

/// What the card says and offers while there is no picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub title: String,
    pub detail: String,
    pub button: &'static str,
    /// The blue one, for a start; stopping is not the main thing to do.
    pub main: bool,
    pub act: Act,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Connect,
    Start,
    Stop,
}

/// `None` while the picture is live: then there are numbers instead.
pub fn offer(m: &StageModel, page: StageMode) -> Option<Offer> {
    let camera = page == StageMode::Camera;
    let phone = m.phone.clone().unwrap_or_else(|| "Your phone".into());
    let start = if camera { "Start camera" } else { "Start mirroring" };
    let of = |title: &str, detail: &str, button, main, act| Some(Offer { title: title.into(), detail: detail.into(), button, main, act });
    let route = m.route.as_ref().map_or_else(|| "Ready".into(), |r| format!("Ready over {}", r.link));
    if m.phase == Phase::NoPhone && m.note.is_some() {
        // Only the phone can end this: there is nothing to press here.
        return of("No phone connected", m.note.as_deref().unwrap_or(""), "", false, Act::Connect);
    }
    if m.phase == Phase::NoPhone {
        return of("No phone connected", "Plug it in, or open Conduit on it.", "Connect", true, Act::Connect);
    }
    if m.mode != page && m.phase.is_running() {
        let other = if camera { "The phone's screen is shown now." } else { "The camera is shown now." };
        return of(&phone, other, start, true, Act::Start);
    }
    match &m.phase {
        Phase::Live => None,
        Phase::Starting => of("Starting", m.note.as_deref().unwrap_or("One moment."), "Cancel", false, Act::Stop),
        Phase::Reconnecting => of("Reconnecting", m.note.as_deref().unwrap_or("The picture comes back by itself."), "Stop", false, Act::Stop),
        Phase::Elsewhere(what) => of(&phone, what, "Stop", false, Act::Stop),
        Phase::Ended(why) if m.mode == page => {
            of(if camera { "The camera stopped" } else { "Mirroring stopped" }, why, "Start again", true, Act::Start)
        }
        _ => of(&phone, &route, start, true, Act::Start),
    }
}

struct Metric {
    root: gtk::Box,
    number: gtk::Label,
    label: gtk::Label,
}

impl Metric {
    fn new(label: &str, tip: &str) -> Metric {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let number = text("", &["mac-num-m", "mac-tnum"]);
        let label = mac::small(label);
        root.append(&number);
        root.append(&label);
        root.set_tooltip_text(Some(tip));
        Metric { root, number, label }
    }

    fn set(&self, v: Option<String>) {
        self.root.set_visible(v.is_some());
        if let Some(v) = v {
            self.number.set_text(&v);
        }
    }
}

pub struct LiveCard {
    pub root: gtk::Box,
    page: StageMode,
    ctx: Ctx,
    numbers: gtk::Box,
    delay: Metric,
    frames: Metric,
    picture: Metric,
    battery: Metric,
    offer: gtk::Box,
    title: gtk::Label,
    detail: gtk::Label,
    button: gtk::Button,
    act: Cell<Act>,
    seg: Rc<Segmented>,
    foot: gtk::Box,
    hint: gtk::Label,
    step: gtk::Button,
    narrow: Cell<bool>,
}

impl LiveCard {
    pub fn new(ctx: &Ctx, controller: &Rc<Controller>, actions: &StageActions, page: StageMode) -> Rc<LiveCard> {
        let root = mac::card_padded(18);
        let numbers = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        numbers.set_homogeneous(true);
        let delay = Metric::new("Delay", "From receiving a picture to handing it to the display. The phone and the network add to it.");
        let frames = Metric::new("Frames a second", "Pictures shown here in the last second");
        let picture = Metric::new("Picture", "");
        let battery = Metric::new("Battery", "The phone's battery");
        for m in [&delay, &frames, &picture, &battery] {
            numbers.append(&m.root);
        }
        root.append(&numbers);

        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let words = gtk::Box::new(gtk::Orientation::Vertical, 1);
        words.set_hexpand(true);
        words.set_valign(gtk::Align::Center);
        let title = mac::title("");
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let detail = mac::wrapped(mac::muted(""));
        words.append(&title);
        words.append(&detail);
        let button = mac::primary("Start", None);
        row.append(&words);
        row.append(&button);
        root.append(&row);

        let names: Vec<&str> = match page {
            StageMode::Screen => Look::ALL.iter().map(|l| l.title()).collect(),
            StageMode::Camera => CameraQuality::ALL.iter().map(|q| q.title()).collect(),
        };
        let seg = Segmented::new(&names, 0).stretch();
        seg.root.set_margin_top(14);
        seg.root.set_halign(gtk::Align::Fill);
        set_accessible_label(&seg.root, "Picture quality", false);
        root.append(&seg.root);
        let edit = Rc::clone(&actions.quality);
        seg.connect_changed(move |i| match page {
            StageMode::Screen => {
                if let Some(l) = Look::ALL.get(i) {
                    edit(QualityEdit::Look(*l));
                }
            }
            StageMode::Camera => {
                if let Some(q) = CameraQuality::ALL.get(i) {
                    edit(QualityEdit::Camera(*q));
                }
            }
        });
        let foot = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let hint = mac::wrapped(mac::small(""));
        hint.set_hexpand(true);
        let step = mac::link("");
        step.set_valign(gtk::Align::Start);
        foot.append(&hint);
        foot.append(&step);
        foot.set_margin_top(10);
        foot.set_visible(false);
        root.append(&foot);

        let card = Rc::new(LiveCard {
            root,
            page,
            ctx: ctx.clone(),
            numbers,
            delay,
            frames,
            picture,
            battery,
            offer: row,
            title,
            detail,
            button,
            act: Cell::new(Act::Start),
            seg,
            foot,
            hint,
            step,
            narrow: Cell::new(false),
        });
        let (weak, c, connect) = (Rc::downgrade(&card), Rc::clone(controller), Rc::clone(&actions.connect_phone));
        card.button.connect_clicked(move |_| match weak.upgrade().map(|k| k.act.get()) {
            Some(Act::Connect) => connect(()),
            Some(Act::Start) => c.start(page),
            Some(Act::Stop) => c.stop(),
            None => {}
        });
        let improve = actions.improve_route.clone();
        card.step.connect_clicked(move |b| {
            if !improve.as_ref().is_some_and(|f| f()) {
                if let Some(p) = super::super::page::existing() {
                    p.stage().open_at(super::super::popovers::Kind::Connection, b.upcast_ref());
                }
            }
        });
        card
    }

    pub fn set_narrow(&self, on: bool) {
        self.narrow.set(on);
        // The button under the words, where it can say all of its own.
        self.offer.set_orientation(if on { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal });
        self.button.set_halign(if on { gtk::Align::Fill } else { gtk::Align::End });
        self.frames.label.set_text(if on { "Frames" } else { "Frames a second" });
    }

    pub fn follow(&self, m: &StageModel) {
        let offer = offer(m, self.page);
        self.numbers.set_visible(offer.is_none());
        self.offer.set_visible(offer.is_some());
        if let Some(o) = offer {
            self.title.set_text(&o.title);
            self.detail.set_text(&o.detail);
            self.detail.set_visible(!o.detail.is_empty());
            self.button.set_visible(!o.button.is_empty());
            mac::set_button(&self.button, o.button, None);
            super::super::rail::set_class(&self.button, "primary", o.main);
            self.act.set(o.act);
        } else {
            let s = &m.stats;
            self.delay.set(s.delay_ms.map(|d| format!("{} ms", d.round().max(1.0))));
            // No rate in the first second.
            self.frames.set(Some(s.fps.map_or("…".into(), |f| format!("{}", f.round().max(0.0)))));
            let battery = self.ctx.state.with(|d| d.telemetry.as_ref().filter(|_| d.is_active()).map(|t| t.battery.level_pct)).filter(|_| self.narrow.get() && self.page == StageMode::Screen);
            self.battery.set(battery.map(|b| format!("{b}%")));
            self.picture.set(s.size.map(picture_name).filter(|_| battery.is_none()));
            let mut tip = s.size.map(|(w, h)| format!("{w} × {h}")).unwrap_or_default();
            if let Some(b) = s.mbps {
                tip = format!("{tip}, {b:.1} Mbit/s");
            }
            self.picture.root.set_tooltip_text(Some(&tip));
            // The first stands at the left edge, the last at the right one.
            let all = [&self.delay, &self.frames, &self.picture, &self.battery];
            let shown: Vec<&gtk::Box> = all.iter().map(|m| &m.root).filter(|r| r.is_visible()).collect();
            for (i, r) in shown.iter().enumerate() {
                r.set_halign(match i {
                    0 => gtk::Align::Start,
                    i if i + 1 == shown.len() => gtk::Align::End,
                    _ => gtk::Align::Center,
                });
            }
        }
        let q = &m.quality;
        let chosen = match self.page {
            StageMode::Screen => Look::of(q).and_then(|l| Look::ALL.iter().position(|x| *x == l)),
            StageMode::Camera => Some(q.camera.index()),
        };
        match chosen {
            Some(i) => self.seg.select(i),
            None => none_chosen(&self.seg),
        }
        self.seg.root.set_visible(!self.narrow.get());
        // One line about what holds the picture back, and the step that helps.
        let route = m.route.as_ref().filter(|_| m.mode == self.page && m.phase != Phase::NoPhone);
        let own = chosen.is_none().then(|| format!("Your own values: {} fps, {} Mbit/s", q.fps, q.mbps));
        let hint = route.and_then(|r| r.limit.clone()).or_else(|| q.note.clone()).or(own);
        let step = route.and_then(|r| r.step.clone());
        self.hint.set_text(hint.as_deref().unwrap_or(""));
        self.step.set_label(step.as_deref().unwrap_or(""));
        self.step.set_visible(step.is_some());
        self.foot.set_visible(hint.is_some() || step.is_some());
    }
}

/// The user's own values are none of the names.
fn none_chosen(s: &Segmented) {
    let mut next = s.root.first_child();
    while let Some(w) = next {
        next = w.next_sibling();
        if let Some(b) = w.downcast_ref::<gtk::ToggleButton>() {
            b.set_active(false);
        }
    }
}

// ---- Captures ---------------------------------------------------------------------------------------------

/// The newest captures as one row of pictures.
pub struct Shots {
    pub root: gtk::Box,
    all: Rc<Captures>,
    grid: Columns,
    empty: gtk::Label,
    small: bool,
    camera: bool,
    count: Cell<usize>,
    shown: RefCell<Vec<(Capture, bool, String)>>,
}

impl Shots {
    /// `small`: for a narrow column, without words. `camera`: only photos and recordings of the camera.
    pub fn new(ctx: &Ctx, small: bool, camera: bool) -> Rc<Shots> {
        let root = mac::card_padded(if small { 12 } else { 14 });
        let grid = if small { Columns::new(80, 3, 8) } else { Columns::new(150, 6, 12) };
        let empty = mac::wrapped(mac::muted(if camera {
            "Photos and recordings of the camera appear here."
        } else {
            "Screenshots and recordings you make appear here."
        }));
        empty.set_margin_top(6);
        empty.set_margin_bottom(6);
        root.append(&grid);
        root.append(&empty);
        let s = Rc::new(Shots {
            root,
            all: captures(ctx),
            grid,
            empty,
            small,
            camera,
            count: Cell::new(3),
            shown: RefCell::default(),
        });
        let weak = Rc::downgrade(&s);
        s.all.connect_changed(&s.root, move || {
            if let Some(s) = weak.upgrade() {
                s.show();
            }
        });
        let weak = Rc::downgrade(&s);
        s.root.connect_map(move |_| {
            if let Some(s) = weak.upgrade() {
                s.all.refresh();
                s.show();
            }
        });
        s
    }

    /// The card is `w` wide: as many as fit in one row.
    pub fn set_width(&self, w: i32) {
        let n = if self.small { 3 } else { usize::try_from((w - 28 + 12) / 187).unwrap_or(1).clamp(2, 6) };
        if self.count.replace(n) != n {
            self.shown.borrow_mut().clear();
            self.show();
        }
    }

    fn show(&self) {
        let now = glib::DateTime::now_local().ok();
        let list: Vec<(Capture, bool, String)> = self
            .all
            .list()
            .into_iter()
            .filter(|c| !self.camera || c.kind.is_camera())
            .take(self.count.get())
            .map(|c| {
                let ready = self.all.preview(&c).is_some();
                let at = now.as_ref().map(|n| when(c.at, n)).unwrap_or_default();
                (c, ready, at)
            })
            .collect();
        self.empty.set_visible(list.is_empty());
        self.grid.set_visible(!list.is_empty());
        if *self.shown.borrow() == list && self.grid.first_child().is_some() {
            return;
        }
        self.grid.clear();
        for (c, _, at) in &list {
            self.grid.add(&self.tile(c, at));
        }
        if !list.is_empty() {
            // One picture alone keeps its size.
            for _ in list.len()..self.count.get() {
                self.grid.add(&gtk::Box::new(gtk::Orientation::Vertical, 0));
            }
        }
        self.shown.replace(list);
    }

    fn tile(&self, c: &Capture, at: &str) -> gtk::Button {
        let p = self.all.preview(c);
        let title = c.kind.title(p.as_ref().and_then(|p| p.seconds));
        let thumb = Thumb::new(-1, if self.small { 82 } else { 104 });
        thumb.set(p.as_ref().map(|p| p.picture.upcast_ref()));
        thumb.set_video(c.kind.is_video());
        let col = gtk::Box::new(gtk::Orientation::Vertical, 6);
        col.append(&thumb.root);
        if !self.small {
            col.append(&mac::caption(&title, at));
        }
        let b = gtk::Button::builder().child(&col).build();
        b.add_css_class("mac-shot");
        set_accessible_label(&b, &format!("{title}, {at}"), false);
        b.set_tooltip_text(Some("Open. Drag it out to use it elsewhere."));
        let (all, it) = (Rc::clone(&self.all), c.clone());
        b.connect_clicked(move |_| all.open(&it));

        let drag = gtk::DragSource::new();
        drag.set_actions(gdk::DragAction::COPY);
        let path = c.path.clone();
        drag.connect_prepare(move |_, _, _| Some(Captures::drag_content(&path)));
        if let Some(p) = &p {
            let t = p.picture.clone();
            drag.connect_drag_begin(move |s, _| {
                let k = 96.0 / f64::from(t.width().max(t.height()).max(1));
                let snap = gtk::Snapshot::new();
                gdk::prelude::PaintableExt::snapshot(&t, &snap, f64::from(t.width()) * k, f64::from(t.height()) * k);
                s.set_icon(snap.to_paintable(None).as_ref(), 12, 12);
            });
        }
        b.add_controller(drag);

        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_SECONDARY);
        let (all, it) = (Rc::clone(&self.all), c.clone());
        click.connect_pressed(move |g, _, x, y| {
            if let Some(w) = g.widget() {
                g.set_state(gtk::EventSequenceState::Claimed);
                shot_menu(&all, &it, &w, Some((x, y)));
            }
        });
        b.add_controller(click);
        let keys = gtk::EventControllerKey::new();
        let (all, it) = (Rc::clone(&self.all), c.clone());
        keys.connect_key_pressed(move |k, key, _, state| {
            let menu = key == gdk::Key::Menu || (key == gdk::Key::F10 && state.contains(gdk::ModifierType::SHIFT_MASK));
            match k.widget() {
                Some(w) if menu => shot_menu(&all, &it, &w, None),
                _ if key == gdk::Key::Delete => all.delete(&it),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        b.add_controller(keys);
        b
    }
}

fn shot_menu(all: &Rc<Captures>, c: &Capture, on: &gtk::Widget, at: Option<(f64, f64)>) {
    let item = |label: &str, icon, f: fn(&Rc<Captures>, &Capture)| {
        let (all, c) = (Rc::clone(all), c.clone());
        MenuItem::new(label, Some(icon), move || f(&all, &c))
    };
    let p = mac::menu_popover(&[
        item("Open", ic::EYE, |a, c| a.open(c)),
        item("Show in its folder", ic::FOLDER, |a, c| a.reveal(c)),
        MenuItem::Separator,
        item("Move to the trash", ic::TRASH, |a, c| a.delete(c)).destructive(),
    ]);
    p.set_hexpand(false);
    p.set_parent(on);
    let (x, y) = at.unwrap_or((f64::from(on.width()) / 2.0, f64::from(on.height()) / 2.0));
    p.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    p.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    p.popup();
}

// ---- Notifications --------------------------------------------------------------------------------------------

/// The newest notifications, each with what can be done about it at once.
pub struct Notes {
    pub root: gtk::Box,
    ctx: Ctx,
    store: Rc<NotificationStore>,
    list: List,
    blank: gtk::Box,
    empty: gtk::Label,
    /// Without buttons, for a narrow column.
    small: bool,
    shown: RefCell<Vec<(NotificationItem, String)>>,
    replying: RefCell<Option<String>>,
    draft: Rc<RefCell<String>>,
    me: Weak<Notes>,
}

/// What a row's button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Do {
    Reply,
    CopyCode,
    Open,
}

fn action(n: &NotificationItem) -> Do {
    if !n.redacted && notifications::otp_for(n).is_some() {
        Do::CopyCode
    } else if n.actions.iter().any(|a| a.has_reply) {
        Do::Reply
    } else {
        Do::Open
    }
}

impl Notes {
    pub fn new(ctx: &Ctx, small: bool) -> Rc<Notes> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let list = List::new();
        root.append(&list.root);
        let empty = mac::wrapped(mac::muted(""));
        let blank = mac::card_padded(16);
        blank.append(&empty);
        root.append(&blank);
        let store = crate::features::start(ctx).notifications.clone();
        let n = Rc::new_cyclic(|me| Notes {
            root,
            ctx: ctx.clone(),
            store,
            list,
            blank,
            empty,
            small,
            shown: RefCell::default(),
            replying: RefCell::default(),
            draft: Rc::default(),
            me: me.clone(),
        });
        let weak = Rc::downgrade(&n);
        n.store.changed.add(move || {
            if let Some(n) = weak.upgrade().filter(|n| n.root.is_mapped()) {
                n.show();
            }
        });
        let weak = Rc::downgrade(&n);
        n.store.icons_changed.add(move || {
            if let Some(n) = weak.upgrade().filter(|n| n.root.is_mapped()) {
                n.shown.borrow_mut().clear();
                n.show();
            }
        });
        let weak = Rc::downgrade(&n);
        n.root.connect_map(move |_| {
            if let Some(n) = weak.upgrade() {
                n.show();
            }
        });
        n
    }

    fn show(&self) {
        let now = crate::features::policy::now_ms();
        let most = if self.small { 3 } else { 2 };
        let all = if crate::design::demo::enabled() { notifications::sample_items(now) } else { self.store.sections().0 };
        let items: Vec<(NotificationItem, String)> =
            all.into_iter().take(most).map(|i| (i.clone(), age_text(now, i.post_time_ms))).collect();
        let open = self.replying.borrow().clone();
        if let Some(k) = &open {
            // Not under the user's fingers, unless what they answer is gone.
            if items.iter().any(|(i, _)| i.key == *k) && self.list.root.first_child().is_some() {
                return;
            }
            self.replying.take();
        }
        if *self.shown.borrow() == items && self.list.root.first_child().is_some() {
            return;
        }
        self.fill(&items);
        self.shown.replace(items);
    }

    fn fill(&self, items: &[(NotificationItem, String)]) {
        self.list.clear();
        self.list.root.set_visible(!items.is_empty());
        self.blank.set_visible(items.is_empty());
        let connected = self.ctx.state.with(|d| d.is_active());
        self.empty.set_text(match (connected, self.store.needs_access()) {
            (true, true) => "Notification access is off on the phone. Turn it on in Conduit on the phone.",
            (true, false) => "No new notifications.",
            (false, _) => "Notifications of your phone appear here once it is connected.",
        });
        for (i, age) in items {
            self.list.add(&self.row(i, age));
            if self.replying.borrow().as_deref() == Some(i.key.as_str()) {
                self.list.root.append(&self.reply_row(i));
            }
        }
    }

    fn again(&self) {
        let items = self.shown.borrow().clone();
        self.fill(&items);
    }

    fn row(&self, i: &NotificationItem, age: &str) -> Row {
        let tile = AppTile::new(34);
        match self.store.app_icon(&i.package) {
            Some(t) => tile.set_picture(&t),
            None => tile.set_letter(notifications::app_name(i)),
        }
        let (title, line) = alert_texts(i);
        let mut row = Row::new(&title).strong().subtitle(&line).detail(age).leading(&tile);
        if !self.small {
            let (what, icon) = match action(i) {
                Do::Reply => ("Reply", Some(ic::REPLY)),
                Do::CopyCode => ("Copy code", None),
                Do::Open => ("Open", None),
            };
            let b = mac::button(what, icon, mac::Kind::Normal);
            let (weak, item) = (self.me.clone(), i.clone());
            b.connect_clicked(move |_| {
                if let Some(n) = weak.upgrade() {
                    n.act(&item);
                }
            });
            row = row.trailing(&b);
        }
        let ctx = self.ctx.clone();
        row.on_activate(move || ctx.navigate(Section::Alerts))
    }

    fn act(&self, i: &NotificationItem) {
        match action(i) {
            Do::CopyCode => {
                if let Some(code) = notifications::otp_for(i) {
                    self.store.copy_code(&code);
                }
            }
            Do::Open => crate::scrcpy_ui::open_app_window(&self.ctx, &i.package, notifications::app_name(i)),
            Do::Reply => {
                let same = self.replying.borrow().as_deref() == Some(i.key.as_str());
                self.replying.replace((!same).then(|| i.key.clone()));
                self.draft.borrow_mut().clear();
                self.again();
            }
        }
    }

    fn reply_row(&self, i: &NotificationItem) -> gtk::ListBoxRow {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let entry = mac::text_field(&format!("Reply in {}", notifications::app_name(i)));
        entry.set_hexpand(true);
        entry.set_max_length(4096);
        entry.set_text(&self.draft.borrow());
        let send = mac::primary("Send", None);
        send.set_sensitive(!entry.text().trim().is_empty());
        let (d, s) = (Rc::clone(&self.draft), send.downgrade());
        entry.connect_changed(move |e| {
            let t = e.text();
            if let Some(s) = s.upgrade() {
                s.set_sensitive(!t.trim().is_empty());
            }
            d.replace(t.into());
        });
        let run: Rc<dyn Fn()> = {
            let (weak, key, e, s) = (self.me.clone(), i.key.clone(), entry.downgrade(), send.downgrade());
            Rc::new(move || {
                let (Some(n), Some(e), Some(s)) = (weak.upgrade(), e.upgrade(), s.upgrade()) else { return };
                let t = e.text().to_string();
                if t.trim().is_empty() || !s.is_sensitive() {
                    return;
                }
                e.set_sensitive(false);
                s.set_sensitive(false);
                let (weak, e) = (Rc::downgrade(&n), e.downgrade());
                n.store.reply(&key, t, move |ok| {
                    let Some(n) = weak.upgrade() else { return };
                    if ok {
                        n.replying.take();
                        n.draft.borrow_mut().clear();
                        n.ctx.toast("Reply sent");
                        n.again();
                        n.show();
                    } else {
                        n.ctx.toast("The reply could not be sent");
                        if let Some(e) = e.upgrade() {
                            e.set_sensitive(true);
                        }
                        s.set_sensitive(true);
                    }
                });
            })
        };
        let f = Rc::clone(&run);
        entry.connect_activate(move |_| f());
        send.connect_clicked(move |_| run());
        let keys = gtk::EventControllerKey::new();
        let weak = self.me.clone();
        keys.connect_key_pressed(move |_, k, _, _| {
            let Some(n) = weak.upgrade().filter(|_| k == gdk::Key::Escape) else { return glib::Propagation::Proceed };
            n.replying.take();
            n.draft.borrow_mut().clear();
            n.again();
            glib::Propagation::Stop
        });
        entry.add_controller(keys);
        line.append(&entry);
        line.append(&send);
        let row = gtk::ListBoxRow::new();
        row.set_child(Some(&line));
        row.set_activatable(false);
        row.set_focusable(false);
        let e = entry.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(e) = e.upgrade() {
                e.grab_focus();
            }
        });
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_has_the_name_people_know() {
        for (size, name) in [
            ((1080, 2400), "Full HD"),
            ((2400, 1080), "Full HD"),
            ((1260, 2800), "Full HD"),
            ((1440, 3200), "Quad HD"),
            ((720, 1600), "HD"),
            ((2160, 3840), "4K"),
            ((540, 1200), "540p"),
        ] {
            assert_eq!(picture_name(size), name);
        }
    }

    #[test]
    fn there_is_always_exactly_one_thing_to_do_until_it_is_live() {
        let of = |phase: Phase, mode, page| offer(&StageModel { phase, mode, phone: Some("P".into()), ..Default::default() }, page);
        use StageMode::{Camera, Screen};
        assert_eq!(of(Phase::Live, Screen, Screen), None);
        assert_eq!(of(Phase::NoPhone, Screen, Screen).map(|o| o.act), Some(Act::Connect));
        let idle = of(Phase::Idle, Screen, Screen).expect("offer");
        assert!(idle.main && idle.act == Act::Start && idle.button == "Start mirroring" && idle.title == "P");
        assert_eq!(of(Phase::Idle, Screen, Camera).map(|o| o.button), Some("Start camera"));
        let wait = of(Phase::Starting, Screen, Screen).expect("offer");
        assert!(!wait.main && wait.act == Act::Stop);
        let ended = of(Phase::Ended("Locked".into()), Screen, Screen).expect("offer");
        assert!(ended.detail == "Locked" && ended.act == Act::Start);
        // The other page is live: this one offers to take over and never claims its numbers.
        let other = of(Phase::Live, Screen, Camera).expect("offer");
        assert!(other.act == Act::Start && other.detail.contains("screen"));
        assert_eq!(of(Phase::Ended("x".into()), Camera, Screen).map(|o| o.title), Some("P".into()));
    }
}
