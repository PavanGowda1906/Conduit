//! The window and how its parts work together: panels, focus, keys, capture, messages.
//!
//! ```text
//! window
//! └ Overlay
//!   ├ column: [title bar, in a window only] · desktop · taskbar
//!   │   desktop = Overlay: DisplayArea < icons < click catcher < panels < messages
//!   └ start/stop screen, question (cover everything)
//! ```

use super::desk::Desk;
use super::display::DisplayArea;
use super::keys::{self, Change, Press};
use super::launcher::{self, Launcher};
use super::model::{switch_start, Combo, Level, Message, MessageKind, Question, ShellAction, ShellActions, ShellModel};
use super::notifications::{self, Notifications};
use super::osd::{self, Osd};
use super::quick::{self, Quick};
use super::shortcut_sheet::{self, Sheet};
use super::splash::SplashView;
use super::style::{self, column, icon_button, line, pill, row, set_class, EDGE};
use super::taskbar::Taskbar;
use super::taskview::{Mode, TaskView};
use crate::design::icon::sym;
use crate::embed::touchpad::{self, Owner, Swipe, Swiped};
use conduit_mirror::keys::keycode;
use adw::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, Ref, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

pub const TITLE: &str = "Conduit PC Mode";
/// A quick Alt+Tab switches without showing the previews.
const SWITCHER_DELAY: Duration = Duration::from_millis(110);
const MESSAGE: Duration = Duration::from_millis(3800);
const MESSAGE_WITH_BUTTON: Duration = Duration::from_millis(8000);
const POPUP: Duration = Duration::from_millis(6000);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Launcher,
    Quick,
    Notifications,
    Tasks,
    /// The list of shortcuts.
    Keys,
}

struct CxInner {
    model: RefCell<ShellModel>,
    actions: ShellActions,
    shell: RefCell<Weak<Inner>>,
}

/// What every part of the shell gets: the current model and the way to the shell and out.
#[derive(Clone)]
pub struct Cx(Rc<CxInner>);

impl Cx {
    fn shell(&self) -> Option<Rc<Inner>> {
        self.0.shell.borrow().upgrade()
    }

    /// Clone it before sending an action: the receiver may update the model at once.
    pub fn model(&self) -> Ref<'_, ShellModel> {
        self.0.model.borrow()
    }

    pub fn send(&self, a: ShellAction) {
        self.0.actions.send(a);
    }

    /// Opens an app and shows that it is on its way.
    pub fn launch(&self, package: &str) {
        self.starting(package);
        self.send(ShellAction::Launch(package.to_owned()));
    }

    pub fn starting(&self, package: &str) {
        if let Some(s) = self.shell() {
            s.taskbar.mark_starting(package);
        }
    }

    pub fn toggle(&self, p: Panel) {
        if let Some(s) = self.shell() {
            s.toggle(p);
        }
    }

    pub fn close_panels(&self) {
        if let Some(s) = self.shell() {
            s.close_panels();
        }
    }

    /// The keyboard goes back to the phone (unless a panel is open).
    pub fn focus_display(&self) {
        if let Some(s) = self.shell() {
            s.focus_display();
        }
    }

    /// The phone has a reply: the keyboard goes back to where it came from.
    pub fn replied(&self) {
        if let Some(s) = self.shell() {
            match s.open.get() {
                Some(Panel::Notifications) => s.notes.focus(),
                _ => s.focus_display(),
            }
        }
    }

    /// A slider of Quick Settings was moved to `value`: the keys go on from there.
    pub fn slid(&self, k: osd::Kind, value: u32) {
        let known = level_of(&self.model(), k);
        if let (Some(s), Some(l)) = (self.shell(), known) {
            s.osd.slid(k, Level { value, ..l });
        }
        self.send(set_level(k, value));
    }

    pub fn toggle_fullscreen(&self) {
        if let Some(s) = self.shell() {
            s.window.set_fullscreened(!s.window.is_fullscreen());
        }
    }

    /// Takes or gives back the desktop shortcuts for now.
    pub fn capture(&self, on: bool) {
        if let Some(s) = self.shell() {
            s.gave_back.set(!on);
            s.apply_capture();
        }
    }

    /// The setting itself changed in Quick Settings.
    pub fn capture_setting(&self, on: bool) {
        if let Some(s) = self.shell() {
            s.gave_back.set(false);
        }
        self.send(ShellAction::SetCapture(on));
    }
}

fn level_of(m: &ShellModel, k: osd::Kind) -> Option<Level> {
    match k {
        osd::Kind::Volume => m.quick.volume,
        osd::Kind::Brightness => m.quick.brightness,
    }
}

fn set_level(k: osd::Kind, value: u32) -> ShellAction {
    match k {
        osd::Kind::Volume => ShellAction::SetVolume(value),
        osd::Kind::Brightness => ShellAction::SetBrightness(value),
    }
}

struct Inner {
    cx: Cx,
    window: adw::ApplicationWindow,
    bar: gtk::WindowHandle,
    bar_title: gtk::Label,
    display: DisplayArea,
    desk: Rc<Desk>,
    catcher: gtk::Box,
    launcher: Rc<Launcher>,
    quick: Quick,
    notes: Notifications,
    tasks: Rc<TaskView>,
    sheet: Sheet,
    osd: Osd,
    taskbar: Rc<Taskbar>,
    splash: SplashView,
    toast: gtk::Box,
    toast_id: Cell<Option<u64>>,
    toast_timer: RefCell<Option<glib::SourceId>>,
    popup: gtk::Box,
    /// The notification popped up now, by key.
    popped: RefCell<Option<(String, notifications::Card)>>,
    /// Came in while a reply was typed; pops up after that.
    popup_next: RefCell<Option<String>>,
    popup_timer: RefCell<Option<glib::SourceId>>,
    hint: gtk::Box,
    /// Its second half, about the shortcuts.
    hint_keys: gtk::Box,
    question: gtk::Box,
    asked: RefCell<Option<Question>>,
    open: Cell<Option<Panel>>,
    /// Alt is held and Alt+Tab was pressed.
    switching: Cell<bool>,
    switch_timer: RefCell<Option<glib::SourceId>>,
    /// Super went down and nothing else since.
    super_alone: Cell<bool>,
    swipe: RefCell<Swipe>,
    /// The key (hardware code) of the last press the shell acted on, until it is released.
    acted_on: Cell<Option<u32>>,
    /// The compositor really sends its shortcuts here.
    captured: Cell<bool>,
    /// The compositor was asked for its shortcuts.
    requested: Cell<bool>,
    /// The user gave the shortcuts back for now (Super+Esc).
    gave_back: Cell<bool>,
    space: Cell<(i32, i32)>,
}

/// The PC Mode desktop in one window. Clones are handles to the same shell. See [`super`].
#[derive(Clone)]
pub struct Shell(Rc<Inner>);

impl Shell {
    /// The phone told its level (`settled`: after it was asked to change it). Gives the one to show: the keys' own
    /// counts over an answer from before. Presses that waited for the answer go on from it.
    pub fn level_answered(&self, k: osd::Kind, l: Level, settled: bool) -> Level {
        if let Some(next) = self.0.osd.answered(k, l, settled) {
            self.0.cx.send(set_level(k, next));
        }
        self.0.osd.level(k).unwrap_or(l)
    }

    /// The phone did not tell its level, or did not take the one it was sent.
    pub fn level_failed(&self, k: osd::Kind) {
        self.0.osd.failed(k);
    }

    /// The phone has the reply to the notification `key`.
    pub fn reply_sent(&self, key: &str) {
        self.0.notes.sent(key);
        if self.0.has_popped(key) {
            self.0.close_popup();
        }
    }

    /// The user sees the notification `key` here, in the panel or popped up.
    pub fn shows_note(&self, key: &str) -> bool {
        self.0.has_popped(key) || (self.0.open.get() == Some(Panel::Notifications) && self.0.notes.has_card(key))
    }

    /// Builds the window, hidden. `actions` outlives the widgets: capture weak references in it.
    pub fn new(app: &adw::Application, model: ShellModel, actions: ShellActions) -> Shell {
        style::install();
        let cx = Cx(Rc::new(CxInner { model: RefCell::new(model), actions, shell: RefCell::new(Weak::new()) }));
        let shell = Shell(Inner::build(app, cx));
        let m = shell.0.cx.model().clone();
        shell.0.show(&m);
        shell
    }

    /// Shows the window (full screen unless told otherwise) and gives the display the keyboard.
    pub fn present(&self, fullscreen: bool, monitor: Option<&gdk::Monitor>) {
        match monitor.filter(|_| fullscreen) {
            Some(m) => self.0.window.fullscreen_on_monitor(m),
            None => self.0.window.set_fullscreened(fullscreen),
        }
        self.0.window.present();
        self.0.focus_display();
    }

    /// Closes the window for good, without asking or sending anything.
    pub fn destroy(&self) {
        self.0.window.destroy();
    }

    pub fn window(&self) -> &adw::ApplicationWindow {
        &self.0.window
    }

    /// The place of the live picture: give it the paintable, add the controllers that feed the
    /// phone, ask it for the exact size.
    pub fn display(&self) -> &DisplayArea {
        &self.0.display
    }

    pub fn set_picture(&self, p: Option<&gdk::Paintable>) {
        self.0.display.set_paintable(p);
        self.0.tasks.set_picture(p);
    }

    pub fn model(&self) -> ShellModel {
        self.0.cx.model().clone()
    }

    /// Shows this model. Only what differs from the current one is touched.
    pub fn update(&self, model: ShellModel) {
        self.0.cx.0.model.replace(model.clone());
        self.0.show(&model);
    }

    #[cfg(test)]
    /// Changes the current model and shows the result.
    pub fn edit(&self, change: impl FnOnce(&mut ShellModel)) {
        let mut m = self.model();
        change(&mut m);
        self.update(m);
    }

    /// An action failed: no app is on its way any more.
    pub fn forget_starting(&self) {
        self.0.taskbar.forget_starting();
    }

    /// Pops up one notification of the model for a few seconds.
    pub fn pop_up(&self, key: &str) {
        self.0.pop_up(key);
    }

    pub fn open_panel(&self) -> Option<Panel> {
        self.0.open.get()
    }

    pub fn show_panel(&self, p: Panel) {
        if self.0.open.get() != Some(p) {
            self.0.toggle(p);
        }
    }

    pub fn toggle_panel(&self, p: Panel) {
        self.0.toggle(p);
    }

    #[cfg(test)]
    pub fn close_panels(&self) {
        self.0.close_panels();
    }

    /// Does what the combination does, for a compositor without shortcut inhibition that delivers
    /// them another way.
    pub fn run(&self, c: Combo) {
        self.0.run(c);
    }

    #[cfg(test)]
    pub(super) fn press(&self, key: gdk::Key, mods: gdk::ModifierType) -> bool {
        self.0.pressed(key, mods)
    }

    #[cfg(test)]
    pub(super) fn release(&self, key: gdk::Key) {
        self.0.released(key);
    }

    #[cfg(test)]
    pub(super) fn swipe(&self, s: Swiped, owner: Owner) {
        self.0.swiped(s, owner);
    }

    #[cfg(test)]
    pub(super) fn switcher_visible(&self) -> bool {
        self.0.tasks.root.is_visible()
    }

    #[cfg(test)]
    pub(super) fn alive(&self) -> impl Fn() -> bool {
        let w = Rc::downgrade(&self.0);
        move || w.strong_count() > 0
    }

    #[cfg(test)]
    pub(super) fn cx(&self) -> Cx {
        self.0.cx.clone()
    }

    #[cfg(test)]
    pub(super) fn desk(&self) -> &Rc<Desk> {
        &self.0.desk
    }

    #[cfg(test)]
    pub(super) fn launcher(&self) -> &Launcher {
        &self.0.launcher
    }

    #[cfg(test)]
    pub(super) fn notes(&self) -> &Notifications {
        &self.0.notes
    }

    /// The pop-up's notification and its reply field.
    #[cfg(test)]
    pub(super) fn popped(&self) -> Option<(String, gtk::Entry)> {
        self.0.popped.borrow().as_ref().map(|(k, c)| (k.clone(), c.field().clone()))
    }

    #[cfg(test)]
    pub(super) fn taskbar(&self) -> &Taskbar {
        &self.0.taskbar
    }
}

fn stop_timer(t: &RefCell<Option<glib::SourceId>>) {
    if let Some(id) = t.take() {
        id.remove();
    }
}

impl Inner {
    fn build(app: &adw::Application, cx: Cx) -> Rc<Inner> {
        let window = adw::ApplicationWindow::new(app);
        window.set_title(Some(TITLE));
        window.set_icon_name(Some("io.conduit.Conduit"));
        window.add_css_class("pc-window");
        window.set_default_size(1280, 800);
        window.set_size_request(480, 360);

        // Title bar, for a window only.
        let bar = gtk::WindowHandle::new();
        let strip = gtk::CenterBox::new();
        strip.add_css_class("pc-title");
        let bar_title = line("", &[]);
        let ends = row(4);
        ends.set_valign(gtk::Align::Center);
        let full = icon_button("fullscreen", "Full screen (F11)", 18);
        ends.append(&full);
        ends.append(&gtk::WindowControls::new(gtk::PackType::End));
        strip.set_center_widget(Some(&bar_title));
        strip.set_end_widget(Some(&ends));
        bar.set_child(Some(&strip));
        {
            let cx = cx.clone();
            full.connect_clicked(move |_| cx.toggle_fullscreen());
        }

        let display = DisplayArea::default();
        display.update_property(&[gtk::accessible::Property::Label("Phone desktop")]);
        let catcher = column(0);
        catcher.set_visible(false);
        let desk = gtk::Overlay::new();
        desk.add_css_class("pc-desk");
        desk.set_child(Some(&display));
        let icons = Desk::new(&cx, &display);
        desk.add_overlay(&icons.layer);
        desk.add_overlay(&icons.hint);
        desk.add_overlay(&catcher);

        let launcher = Launcher::new(&cx);
        let quick = Quick::new(&cx);
        let notes = Notifications::new(&cx);
        let tasks = TaskView::new(&cx);
        tasks.root.set_visible(false);
        desk.add_overlay(&tasks.root);
        let sheet = Sheet::new(&cx);
        for p in [&launcher.root, &quick.root, &notes.root, &sheet.root] {
            p.set_margin_start(EDGE);
            p.set_margin_end(EDGE);
            p.set_margin_top(EDGE);
            p.set_margin_bottom(EDGE);
            p.set_visible(false);
            desk.add_overlay(p);
        }

        let popup = column(0);
        popup.set_halign(gtk::Align::End);
        popup.set_valign(gtk::Align::End);
        popup.set_margin_end(EDGE);
        popup.set_margin_bottom(EDGE);
        popup.set_visible(false);
        desk.add_overlay(&popup);
        let toast = row(10);
        toast.add_css_class("pc-toast");
        toast.set_halign(gtk::Align::Center);
        toast.set_valign(gtk::Align::End);
        toast.set_margin_bottom(16);
        toast.set_visible(false);
        desk.add_overlay(&toast);
        let osd = Osd::new();
        desk.add_overlay(&osd.root);
        let hint = row(10);
        hint.add_css_class("pc-toast");
        hint.set_halign(gtk::Align::Center);
        hint.set_valign(gtk::Align::Start);
        hint.set_margin_top(20);
        hint.set_visible(false);
        desk.add_overlay(&hint);

        let taskbar = Taskbar::new(&cx);
        let col = column(0);
        col.append(&bar);
        col.append(&desk);
        col.append(&taskbar.root);
        let all = gtk::Overlay::new();
        all.set_child(Some(&col));
        let splash = SplashView::new(&cx);
        all.add_overlay(&splash.root);
        let question = column(0);
        question.add_css_class("pc-dim");
        question.set_visible(false);
        all.add_overlay(&question);
        window.set_content(Some(&all));

        let inner = Rc::new(Inner {
            cx: cx.clone(),
            window,
            bar,
            bar_title,
            display,
            desk: icons,
            catcher,
            launcher,
            quick,
            notes,
            tasks,
            sheet,
            osd,
            taskbar,
            splash,
            toast,
            toast_id: Cell::new(None),
            toast_timer: RefCell::default(),
            popup,
            popped: RefCell::default(),
            popup_next: RefCell::default(),
            popup_timer: RefCell::default(),
            hint,
            hint_keys: row(10),
            question,
            asked: RefCell::default(),
            open: Cell::new(None),
            switching: Cell::new(false),
            switch_timer: RefCell::default(),
            super_alone: Cell::new(false),
            swipe: RefCell::default(),
            acted_on: Cell::new(None),
            captured: Cell::new(false),
            requested: Cell::new(false),
            gave_back: Cell::new(false),
            space: Cell::new((0, 0)),
        });
        *cx.0.shell.borrow_mut() = Rc::downgrade(&inner);
        inner.build_hint();
        inner.wire();
        inner
    }

    fn wire(self: &Rc<Self>) {
        // Breakpoints: a narrow window keeps what matters on the taskbar.
        for (width, level) in [(1080.0, 1u8), (980.0, 2), (700.0, 3)] {
            let c = adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MaxWidth, width, adw::LengthUnit::Px);
            let b = adw::Breakpoint::new(c);
            let (up, down) = (Rc::downgrade(self), Rc::downgrade(self));
            b.connect_apply(move |_| {
                if let Some(s) = up.upgrade() {
                    s.taskbar.set_density(level);
                }
            });
            b.connect_unapply(move |_| {
                if let Some(s) = down.upgrade() {
                    s.taskbar.set_density(0);
                }
            });
            self.window.add_breakpoint(b);
        }

        let cx = self.cx.clone();
        self.display.connect_size(move |s| cx.send(ShellAction::Resized(s)));
        let weak = Rc::downgrade(self);
        self.display.connect_layout(move || {
            // Not inside the allocation.
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(s) = weak.upgrade() {
                    s.fit();
                }
            });
        });

        let g = gtk::GestureClick::new();
        g.set_button(0);
        let weak = Rc::downgrade(self);
        g.connect_pressed(move |g, _, _, _| {
            g.set_state(gtk::EventSequenceState::Claimed);
            if let Some(s) = weak.upgrade() {
                s.close_panels();
            }
        });
        self.catcher.add_controller(g);

        // Before the phone's input, which sits on the display itself.
        let pointer = gtk::EventControllerLegacy::new();
        pointer.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        pointer.connect_event(move |c, e| {
            let (Some(s), Some(area)) = (weak.upgrade(), c.widget()) else { return glib::Propagation::Proceed };
            // Presses only: a drag goes on wherever the pointer is.
            let over = e.event_type() == gdk::EventType::ButtonPress && s.is_over_display(&area, e);
            if s.desk.pointer(e, over) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        if let Some(area) = self.display.parent() {
            area.add_controller(pointer);
        }

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |c, key, code, mods| {
            let Some(s) = weak.upgrade() else { return glib::Propagation::Proceed };
            if s.pressed_once(key, code, mods) {
                return glib::Propagation::Stop;
            }
            // Straight to the phone, before GTK looks at Conduit's own shortcuts (Ctrl+Q, Ctrl+1):
            // on the desktop those belong to the phone's apps.
            if s.display.has_focus() {
                c.forward(&s.display);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        let weak = Rc::downgrade(self);
        keys.connect_key_released(move |c, key, code, _| {
            let Some(s) = weak.upgrade() else { return };
            if s.acted_on.get() == Some(code) {
                s.acted_on.set(None);
            }
            s.released(key);
            // GTK ends the release here when the press was handled here, so the phone's display
            // would never see it and the key would stay down on the phone.
            if s.display.has_focus() {
                c.forward(&s.display);
            }
        });
        self.window.add_controller(keys);

        // Swipes with three fingers, wherever the pointer is.
        let events = gtk::EventControllerLegacy::new();
        events.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        events.connect_event(move |_, e| {
            let Some(s) = weak.upgrade() else { return glib::Propagation::Proceed };
            match e.event_type() {
                // Super with the pointer is no tap of Super.
                gdk::EventType::ButtonPress | gdk::EventType::Scroll => s.super_alone.set(false),
                gdk::EventType::TouchpadSwipe => {
                    let step = s.swipe.borrow_mut().event(e);
                    if let Some(step) = step {
                        s.swiped(step, touchpad::owner_for(&s.window));
                        return glib::Propagation::Stop;
                    }
                }
                _ => {}
            }
            glib::Propagation::Proceed
        });
        self.window.add_controller(events);

        let weak = Rc::downgrade(self);
        self.window.connect_close_request(move |_| {
            if let Some(s) = weak.upgrade() {
                s.cx.send(ShellAction::Exit);
            }
            // The owner closes the phone's desktop first, then calls `Shell::destroy`.
            glib::Propagation::Stop
        });
        let weak = Rc::downgrade(self);
        self.window.connect_fullscreened_notify(move |w| {
            if let Some(s) = weak.upgrade() {
                s.show_fullscreen();
                s.cx.send(ShellAction::Fullscreen(w.is_fullscreen()));
            }
        });
        self.show_fullscreen();
        let weak = Rc::downgrade(self);
        self.window.connect_is_active_notify(move |w| {
            let Some(s) = weak.upgrade() else { return };
            s.super_alone.set(false);
            s.acted_on.set(None);
            if !w.is_active() {
                s.end_switch(false);
            }
            s.apply_capture();
        });
        let weak = Rc::downgrade(self);
        self.window.connect_realize(move |w| {
            let Some(t) = w.surface().and_downcast::<gdk::Toplevel>() else { return };
            let weak = weak.clone();
            t.connect_shortcuts_inhibited_notify(move |t| {
                if let Some(s) = weak.upgrade() {
                    s.set_captured(t.is_shortcuts_inhibited());
                }
            });
        });
    }

    /// The press goes to the phone's picture, and to nothing above it.
    fn is_over_display(&self, area: &gtk::Widget, e: &gdk::Event) -> bool {
        let find = || {
            let (x, y) = e.position()?;
            let native = area.native()?;
            let (dx, dy) = native.surface_transform();
            let p = native.compute_point(area, &gtk::graphene::Point::new((x - dx) as f32, (y - dy) as f32))?;
            area.pick(f64::from(p.x()), f64::from(p.y()), gtk::PickFlags::DEFAULT)
        };
        find().is_some_and(|w| w == *self.display.upcast_ref::<gtk::Widget>())
    }

    fn show_fullscreen(&self) {
        let on = self.window.is_fullscreen();
        self.bar.set_visible(!on);
        self.quick.set_fullscreen(on);
    }

    /// The display's area changed: panels follow.
    fn fit(&self) {
        let (w, h) = (self.display.width(), self.display.height());
        if self.space.replace((w, h)) == (w, h) || w <= 0 {
            return;
        }
        let within = |want: i32, have: i32| want.min(have - 2 * EDGE).max(200);
        self.desk.set_space(w, h);
        self.launcher.set_space(within(launcher::WIDTH, w), within(launcher::HEIGHT, h));
        self.quick.root.set_size_request(within(quick::WIDTH, w), -1);
        self.notes.root.set_size_request(within(notifications::WIDTH, w), -1);
        self.notes.set_space(h);
        self.sheet.set_space(within(shortcut_sheet::WIDTH, w), within(shortcut_sheet::HEIGHT, h));
        self.tasks.set_space(w, h);
        if self.tasks.root.is_visible() {
            let m = self.cx.model().clone();
            self.tasks.update(&m);
        }
    }

    // MARK: Model

    fn show(&self, m: &ShellModel) {
        let phone = m.phone.trim();
        self.bar_title.set_text(&if phone.is_empty() { "PC Mode".to_owned() } else { format!("{phone}  ·  PC Mode") });
        self.taskbar.update(m);
        self.launcher.update(m);
        match self.open.get() {
            Some(Panel::Quick) => self.quick.update(m),
            Some(Panel::Notifications) => self.notes.update(m),
            _ => {}
        }
        if self.tasks.root.is_visible() || self.switching.get() {
            self.tasks.update(m);
        }
        self.desk.update(m);
        self.show_message(m.message.as_ref());
        let gone = self.popped.borrow().as_ref().is_some_and(|(key, card)| {
            notifications::update_popup(card, m, key);
            !card.is_held() && !m.notifications.iter().any(|n| n.key == *key)
        });
        if gone {
            self.close_popup();
        }
        if m.splash.is_some() {
            self.close_panels();
            self.end_switch(false);
        }
        if self.splash.update(m) {
            self.focus_display();
        }
        self.hint.set_visible(m.leave_hint && m.splash.is_none());
        self.hint_keys.set_visible(m.capture_keys);
        self.ask(m.question.as_ref());
        self.apply_capture();
    }

    // MARK: Panels

    fn root_of(&self, p: Panel) -> &gtk::Box {
        match p {
            Panel::Launcher => &self.launcher.root,
            Panel::Quick => &self.quick.root,
            Panel::Notifications => &self.notes.root,
            Panel::Tasks => &self.tasks.root,
            Panel::Keys => &self.sheet.root,
        }
    }

    fn toggle(&self, p: Panel) {
        self.end_switch(false);
        if self.open.get() == Some(p) {
            self.close_panels();
            return;
        }
        let m = self.cx.model().clone();
        if m.splash.is_some() || m.question.is_some() {
            return;
        }
        if let Some(old) = self.open.take() {
            self.root_of(old).set_visible(false);
        }
        self.popup_next.take();
        self.close_popup();
        self.open.set(Some(p));
        match p {
            Panel::Launcher => self.launcher.prepare(),
            Panel::Quick => {
                self.quick.update(&m);
                self.quick.prepare();
            }
            Panel::Notifications => self.notes.prepare(),
            Panel::Tasks => {
                let at = usize::from(m.windows.len() > 1 && m.focused_window().is_some());
                self.tasks.prepare(Mode::View, at);
            }
            Panel::Keys => self.sheet.prepare(),
        }
        self.catcher.set_visible(p != Panel::Tasks);
        self.root_of(p).set_visible(true);
        self.taskbar.set_open(Some(p));
        match p {
            Panel::Launcher => self.launcher.focus(),
            Panel::Quick => self.quick.focus(),
            Panel::Notifications => self.notes.focus(),
            Panel::Tasks => self.tasks.focus(),
            Panel::Keys => self.sheet.focus(),
        }
        // Rings only once the keyboard is used.
        self.window.set_focus_visible(false);
    }

    fn close_panels(&self) {
        let Some(p) = self.open.take() else { return };
        // The keyboard leaves first: hiding the focused widget would hand it to a random one.
        self.focus_display();
        self.root_of(p).set_visible(false);
        self.catcher.set_visible(false);
        self.taskbar.set_open(None);
    }

    fn focus_display(&self) {
        if self.open.get().is_none() && self.asked.borrow().is_none() && !self.splash.root.is_visible() {
            self.display.grab_focus();
        }
    }

    // MARK: Keys

    /// [`Self::pressed`], once per real press: a held Alt+F4 must not close one app after another.
    /// Only [`Combo::repeats`] goes on while the key is held.
    fn pressed_once(&self, key: gdk::Key, code: u32, mods: gdk::ModifierType) -> bool {
        if self.acted_on.get() == Some(code) {
            return true;
        }
        let key = keys::shortcut_key(key, code, mods);
        let shell = self.pressed(key, mods);
        let steps = self.switching.get() || matches!(keys::meaning(key, mods), Some(Press::Shell(c)) if c.repeats());
        let is_super = matches!(key, gdk::Key::Super_L | gdk::Key::Super_R);
        if shell && !steps && !is_super {
            self.acted_on.set(Some(code));
        }
        shell
    }

    /// `true` when the press is the shell's.
    fn pressed(&self, key: gdk::Key, mods: gdk::ModifierType) -> bool {
        if matches!(key, gdk::Key::Super_L | gdk::Key::Super_R) {
            self.super_alone.set(true);
            return true;
        }
        self.super_alone.set(false);
        if key == gdk::Key::Escape && mods.intersection(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SUPER_MASK | gdk::ModifierType::ALT_MASK).is_empty() && self.escape() {
            return true;
        }
        if self.switching.get() {
            match key {
                gdk::Key::Right | gdk::Key::Down => self.tasks.step(true),
                gdk::Key::Left | gdk::Key::Up => self.tasks.step(false),
                gdk::Key::Escape => self.end_switch(false),
                _ => {}
            }
            if !matches!(key, gdk::Key::Tab | gdk::Key::ISO_Left_Tab | gdk::Key::KP_Tab) {
                return true;
            }
        }
        match keys::meaning(key, mods) {
            Some(Press::Shell(c)) => self.run(c),
            Some(Press::Action(a)) => {
                if let Some(c) = crate::shortcuts::coordinator() {
                    c.perform(a);
                }
            }
            None => return false,
        }
        true
    }

    fn released(&self, key: gdk::Key) {
        match key {
            gdk::Key::Super_L | gdk::Key::Super_R if self.super_alone.replace(false) => self.toggle(Panel::Launcher),
            gdk::Key::Alt_L | gdk::Key::Alt_R | gdk::Key::Meta_L | gdk::Key::Meta_R => self.end_switch(true),
            _ => {}
        }
    }

    /// Escape closes the topmost thing of the shell, else it is the phone's.
    fn escape(&self) -> bool {
        if self.asked.borrow().is_some() {
            self.cx.send(ShellAction::Answer(false));
            return true;
        }
        if self.switching.get() {
            self.end_switch(false);
            return true;
        }
        match self.open.get() {
            Some(Panel::Launcher) if self.launcher.escape() => true,
            Some(_) => {
                self.close_panels();
                true
            }
            None if self.popup_has_focus() => {
                self.close_popup();
                true
            }
            None => false,
        }
    }

    fn run(&self, c: Combo) {
        if c == Combo::Fullscreen {
            self.cx.toggle_fullscreen();
            return;
        }
        if c == Combo::Release {
            self.cx.capture(false);
            return;
        }
        let m = self.cx.model().clone();
        if m.splash.is_some() || m.question.is_some() {
            return;
        }
        let front = m.focused_window().cloned();
        let act = |a: fn(u32) -> ShellAction| {
            if let Some(w) = &front {
                self.cx.send(a(w.id));
            }
        };
        match c {
            Combo::Launcher => self.toggle(Panel::Launcher),
            Combo::TaskView => self.toggle(Panel::Tasks),
            Combo::Shortcuts => self.toggle(Panel::Keys),
            Combo::Quick => self.toggle(Panel::Quick),
            Combo::Notifications => self.toggle(Panel::Notifications),
            Combo::Switch { forward } => self.switch(&m, forward),
            Combo::Desktop => {
                self.close_panels();
                self.cx.send(ShellAction::ShowDesktop);
            }
            Combo::Snap(side) => {
                if let Some(w) = &front {
                    self.cx.send(ShellAction::Snap(w.id, side));
                }
            }
            Combo::Maximize => act(ShellAction::Maximize),
            Combo::Lower if front.as_ref().is_some_and(|w| w.maximized) => act(ShellAction::Restore),
            Combo::Lower => act(ShellAction::Minimize),
            Combo::CloseWindow => act(ShellAction::Close),
            Combo::Dock(i) => self.taskbar.activate(i),
            Combo::Next { forward } => {
                if let Some(id) = keys::next_window(&m.windows, forward) {
                    self.close_panels();
                    self.cx.send(ShellAction::Focus(id));
                }
            }
            // As on the phone: Back closes what is open first.
            Combo::Back if self.open.get().is_some() => self.close_panels(),
            Combo::Back => self.cx.send(ShellAction::Back),
            Combo::Files => match keys::files_app(&m.apps) {
                Some(a) => self.open_app(&a.package),
                // Not known (yet): the user can look for it.
                None => self.toggle(Panel::Launcher),
            },
            Combo::Settings => self.open_app("com.android.settings"),
            Combo::Screenshot => self.cx.send(ShellAction::Screenshot),
            Combo::Language => self.cx.send(ShellAction::Press(keycode::LANGUAGE_SWITCH)),
            Combo::Lock => self.cx.send(ShellAction::Lock),
            Combo::Volume(change) => {
                let step = match change {
                    Change::Up => osd::Step::By { up: true },
                    Change::Down => osd::Step::By { up: false },
                    Change::Mute => osd::Step::Mute,
                };
                self.level(osd::Kind::Volume, step);
            }
            Combo::Brightness { up } => self.level(osd::Kind::Brightness, osd::Step::By { up }),
            Combo::Release | Combo::Fullscreen => {}
        }
    }

    fn open_app(&self, package: &str) {
        self.close_panels();
        self.cx.launch(package);
    }

    fn level(&self, k: osd::Kind, step: osd::Step) {
        self.cx.send(match self.osd.press(k, step) {
            Some(level) => set_level(k, level),
            None => ShellAction::ReadLevel(k),
        });
    }

    // MARK: Swipes

    fn swiped(&self, s: Swiped, owner: Owner) {
        touchpad::note_swipe();
        match s {
            Swiped::Go { fingers, to } if owner == Owner::Window => match keys::swipe(fingers, to) {
                Some(Combo::TaskView) if self.open.get() == Some(Panel::Tasks) => {}
                // Down first closes what is open.
                Some(Combo::Desktop) if self.open.get().is_some() => self.close_panels(),
                Some(c) => self.run(c),
                None => {}
            },
            Swiped::Go { .. } => {}
            Swiped::End { done } => self.end_switch(done),
        }
    }

    // MARK: Alt+Tab

    fn switch(&self, m: &ShellModel, forward: bool) {
        if self.switching.get() {
            self.tasks.step(forward);
            return;
        }
        if m.windows.is_empty() {
            return;
        }
        self.close_panels();
        self.switching.set(true);
        self.tasks.prepare(Mode::Switcher, switch_start(&m.windows, forward));
        stop_timer(&self.switch_timer);
        let weak = self.cx.0.shell.borrow().clone();
        let id = glib::timeout_add_local_once(SWITCHER_DELAY, move || {
            if let Some(s) = weak.upgrade() {
                s.switch_timer.take();
                s.tasks.root.set_visible(s.switching.get());
            }
        });
        *self.switch_timer.borrow_mut() = Some(id);
    }

    /// Alt went up (or the switch was given up).
    fn end_switch(&self, go: bool) {
        if !self.switching.replace(false) {
            return;
        }
        stop_timer(&self.switch_timer);
        self.tasks.root.set_visible(false);
        if go {
            if let Some(id) = self.tasks.chosen() {
                self.cx.send(ShellAction::Focus(id));
            }
        }
    }

    // MARK: Desktop shortcuts

    /// Asks the compositor for its shortcuts, or gives them back. The request may stand while another
    /// window is active: it only counts while this one has the keyboard.
    fn apply_capture(&self) {
        let Some(t) = self.window.surface().and_downcast::<gdk::Toplevel>() else { return };
        let want = {
            let m = self.cx.model();
            m.capture_keys && m.splash.is_none() && !self.gave_back.get()
        };
        if self.requested.replace(want) != want {
            if want {
                t.inhibit_system_shortcuts(None::<&gdk::Event>);
            } else {
                t.restore_system_shortcuts();
            }
        }
        let wanted = self.cx.model().capture_keys;
        self.taskbar.set_released(wanted && self.gave_back.get());
    }

    fn set_captured(&self, on: bool) {
        if self.captured.replace(on) == on {
            return;
        }
        self.cx.send(ShellAction::Captured(on));
        if on {
            return;
        }
        // Losing the focus ends it too, in either order. Still active a moment later and still asked
        // for: the compositor's own way out was used, so offer to take them again.
        let weak = self.cx.0.shell.borrow().clone();
        glib::timeout_add_local_once(Duration::from_millis(250), move || {
            if let Some(s) = weak.upgrade() {
                if !s.captured.get() && s.requested.get() && s.window.is_active() {
                    s.cx.capture(false);
                }
            }
        });
    }

    // MARK: Messages, hint, question

    fn show_message(&self, msg: Option<&Message>) {
        let Some(msg) = msg else {
            if self.toast_id.take().is_some() {
                stop_timer(&self.toast_timer);
                self.toast.set_visible(false);
            }
            return;
        };
        if self.toast_id.replace(Some(msg.id)) == Some(msg.id) {
            return;
        }
        stop_timer(&self.toast_timer);
        style::clear(&self.toast);
        let symbol = match msg.kind {
            MessageKind::Info => sym::INFO,
            MessageKind::Done => sym::CHECK,
            MessageKind::Problem => "warning",
        };
        set_class(&self.toast, "pc-problem", msg.kind == MessageKind::Problem);
        let face = style::glyph(symbol, 18);
        face.add_css_class("pc-face");
        self.toast.append(&face);
        let t = line(&msg.text, &[]);
        t.set_max_width_chars(72);
        t.set_margin_end(8);
        t.set_tooltip_text(Some(&msg.text));
        self.toast.append(&t);
        if let Some(b) = &msg.button {
            let (cx, id) = (self.cx.clone(), msg.id);
            let b = pill(b, &[]);
            b.connect_clicked(move |_| cx.send(ShellAction::MessageButton(id)));
            self.toast.append(&b);
        }
        // Shown again: play the entry again.
        self.toast.set_visible(false);
        self.toast.set_visible(true);
        let wait = if msg.button.is_some() { MESSAGE_WITH_BUTTON } else { MESSAGE };
        let weak = self.cx.0.shell.borrow().clone();
        let id = glib::timeout_add_local_once(wait, move || {
            if let Some(s) = weak.upgrade() {
                s.toast_timer.take();
                s.toast.set_visible(false);
            }
        });
        *self.toast_timer.borrow_mut() = Some(id);
    }

    fn pop_up(&self, key: &str) {
        let m = self.cx.model().clone();
        if self.open.get() == Some(Panel::Notifications) || m.splash.is_some() {
            return;
        }
        let (same, held) = self.popped.borrow().as_ref().map_or((false, false), |(k, c)| (k == key, c.is_held()));
        if held {
            // `show` brought this one up to date; another one waits.
            if !same {
                self.popup_next.replace(Some(key.to_owned()));
            }
            return;
        }
        let Some((w, card)) = notifications::popup(&self.cx, &m, key) else { return };
        if self.popup_has_focus() {
            self.focus_display();
        }
        style::clear(&self.popup);
        self.popup.append(&w);
        self.popup.set_visible(true);
        self.popped.replace(Some((key.to_owned(), card)));
        let over = gtk::EventControllerMotion::new();
        w.add_controller(over.clone());
        self.time_popup(over);
    }

    /// Closes the pop-up after a while, but not under the pointer or while a reply is typed.
    fn time_popup(&self, over: gtk::EventControllerMotion) {
        stop_timer(&self.popup_timer);
        let weak = self.cx.0.shell.borrow().clone();
        let id = glib::timeout_add_local_once(POPUP, move || {
            let Some(s) = weak.upgrade() else { return };
            s.popup_timer.take();
            let held = s.popped.borrow().as_ref().is_some_and(|(_, c)| c.is_held());
            if held || over.contains_pointer() || s.popup_has_focus() {
                s.time_popup(over);
            } else {
                s.close_popup();
            }
        });
        *self.popup_timer.borrow_mut() = Some(id);
    }

    fn close_popup(&self) {
        stop_timer(&self.popup_timer);
        if self.popped.take().is_none() {
            return;
        }
        if self.popup_has_focus() {
            self.focus_display();
        }
        self.popup.set_visible(false);
        style::clear(&self.popup);
        if let Some(next) = self.popup_next.take() {
            self.pop_up(&next);
        }
    }

    fn popup_has_focus(&self) -> bool {
        gtk::prelude::RootExt::focus(&self.window).is_some_and(|f| f.is_ancestor(&self.popup))
    }

    fn has_popped(&self, key: &str) -> bool {
        self.popped.borrow().as_ref().is_some_and(|(k, _)| k == key)
    }

    fn build_hint(&self) {
        let key = |t: &str| {
            let l = gtk::Label::new(Some(t));
            l.add_css_class("pc-key");
            l.set_valign(gtk::Align::Center);
            l
        };
        let face = style::glyph("power_settings_new", 18);
        face.add_css_class("pc-face");
        self.hint.append(&face);
        self.hint.append(&style::label("leaves PC Mode", &[]));
        let gap = row(0);
        self.hint_keys.append(&gap);
        let keys = row(4);
        keys.append(&key("Super"));
        keys.append(&key("Esc"));
        self.hint_keys.append(&keys);
        self.hint_keys.append(&style::label("gives shortcuts back to this computer", &[]));
        self.hint.append(&self.hint_keys);
        let ok = pill("Got it", &["pc-main"]);
        ok.set_margin_start(8);
        let cx = self.cx.clone();
        ok.connect_clicked(move |_| {
            if let Some(s) = cx.shell() {
                s.hint.set_visible(false);
                s.focus_display();
            }
            cx.send(ShellAction::HintSeen);
        });
        self.hint.append(&ok);
    }

    fn ask(&self, q: Option<&Question>) {
        if self.asked.borrow().as_ref() == q {
            return;
        }
        self.asked.replace(q.cloned());
        style::clear(&self.question);
        let Some(q) = q else {
            self.question.set_visible(false);
            self.focus_display();
            return;
        };
        self.end_switch(false);
        self.close_panels();
        let card = column(8);
        card.add_css_class("pc-panel");
        card.set_halign(gtk::Align::Center);
        card.set_valign(gtk::Align::Center);
        card.set_vexpand(true);
        let inside = column(8);
        inside.set_margin_top(22);
        inside.set_margin_bottom(18);
        inside.set_margin_start(24);
        inside.set_margin_end(24);
        inside.set_size_request(340, -1);
        inside.append(&style::label(&q.title, &["pc-h"]));
        let body = style::label(&q.body, &[]);
        body.set_wrap(true);
        body.set_max_width_chars(48);
        inside.append(&body);
        let buttons = row(8);
        buttons.set_halign(gtk::Align::End);
        buttons.set_margin_top(14);
        let no = pill("Cancel", &[]);
        let yes = pill(&q.accept, &["pc-warn"]);
        for (b, a) in [(&no, false), (&yes, true)] {
            let cx = self.cx.clone();
            b.connect_clicked(move |_| cx.send(ShellAction::Answer(a)));
            buttons.append(b);
        }
        inside.append(&buttons);
        card.append(&inside);
        self.question.append(&card);
        self.question.set_visible(true);
        no.grab_focus();
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        for t in [&self.toast_timer, &self.popup_timer, &self.switch_timer] {
            stop_timer(t);
        }
    }
}
