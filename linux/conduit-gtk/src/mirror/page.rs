//! The phone's pane: the stage beside the pages (`dock.rs`), in a window of its own or full screen,
//! and the desktop around it (dropped files, keys).

use super::controller::Controller;
use super::dock::{self, MirrorHost, Want};
use super::mac::layout::Style;
use super::model::*;
use super::place::{self, Buttons, Memory, PanePrefs, Place, Side};
use super::room::{self, Room};
use super::{Mirror, Stage};
use crate::design::material::{quiet_glass, QuietGlass};
use crate::design::mac;
use crate::design::widgets::text;
use crate::embed::{Handed, Input, InputOptions, Placement};
use crate::scrcpy_ui::floating;
use crate::scrcpy_ui::prefs::MirrorSwitch;
use crate::ui::{Ctx, SurfaceCommand};
use adw::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

/// Title of the phone's own window.
const TITLE: &str = "Conduit · Phone";

pub(super) struct Pane {
    room: Rc<Room>,
    /// The aspect the phone's own window was made for.
    window_aspect: Cell<f64>,
    moving: Cell<bool>,
    grip: RefCell<Option<gtk::WindowHandle>>,
    me: Weak<Pane>,
    ctx: Ctx,
    mirror: Mirror,
    stage: Rc<Stage>,
    input: Rc<Input>,
    /// The stage and what lies over it; lives beside the pages or in `window`.
    body: gtk::Overlay,
    drop_hint: gtk::Label,
    window: RefCell<Option<adw::Window>>,
    quiet: RefCell<Option<QuietGlass>>,
    /// The system's own shortcuts are held back for the phone.
    holding: RefCell<Option<gdk::Toplevel>>,
    was_running: Cell<bool>,
    /// The page beside the phone, the pages it was opened on, and who wants to know.
    key: RefCell<String>,
    memory: RefCell<Memory>,
    is_open: Cell<bool>,
    open_changed: RefCell<Vec<Rc<dyn Fn(bool)>>>,
    /// The settings said "in its own window" for this mirror already.
    sent_out: Cell<bool>,
    /// The own window closes because the phone goes back beside the pages.
    coming_back: Cell<bool>,
}

thread_local!(static PANE: RefCell<Option<Rc<Pane>>> = const { RefCell::new(None) });

pub(super) fn existing() -> Option<Rc<Pane>> {
    PANE.with(|p| p.borrow().clone())
}

fn center(l: gtk::Label) -> gtk::Label {
    l.set_xalign(0.5);
    l.set_justify(gtk::Justification::Center);
    l.set_wrap(true);
    l.set_max_width_chars(32);
    l
}

/// Builds the pane once; it opens and closes with the controller's state.
pub(super) fn install(ctx: &Ctx, mirror: &Mirror) {
    let c = &mirror.controller;
    let stage = Stage::new(StageActions::default());
    let input = {
        let (view, weak) = (stage.screen().downgrade(), Rc::downgrade(c));
        Input::attach(stage.screen(), c.session(), InputOptions::phone(), move || {
            let on = weak.upgrade().is_some_and(|c| c.takes_input());
            let Some(m) = view.upgrade().filter(|_| on).map(|v| v.map_now()) else { return Placement::default() };
            Placement { x: m.rect.x, y: m.rect.y, width: m.rect.w, height: m.rect.h, turn: m.turn }
        })
    };
    let weak = Rc::downgrade(&mirror.double_tap);
    input.set_on_double_click(move || {
        if let Some(d) = weak.upgrade() {
            d.double_clicked();
        }
    });
    let (weak, woke) = (Rc::downgrade(&mirror.double_tap), Rc::downgrade(&mirror.double_tap));
    input.set_front(
        move || weak.upgrade()?.front(),
        move || {
            if let Some(d) = woke.upgrade() {
                d.woke_phone();
            }
        },
    );

    let body = gtk::Overlay::new();
    body.add_css_class("cm-pane");
    if mac::enabled() {
        body.add_css_class("mac-pane");
        super::mac::install_css();
    }
    body.set_child(Some(&stage.root()));
    body.set_hexpand(true);
    body.set_vexpand(true);
    let drop_hint = center(text("", &["cg-section-title", "cm-drop"]));
    drop_hint.set_halign(gtk::Align::Center);
    drop_hint.set_valign(gtk::Align::Center);
    drop_hint.set_can_target(false);
    drop_hint.set_visible(false);
    body.add_overlay(&drop_hint);
    let weak = Rc::downgrade(c);
    body.add_overlay(&crate::embed::meter::new(ctx, move || weak.upgrade()?.reading()));

    let page = Rc::new_cyclic(|me| Pane {
        room: Rc::default(),
        window_aspect: Cell::new(0.0),
        moving: Cell::new(false),
        grip: RefCell::default(),
        me: me.clone(),
        ctx: ctx.clone(),
        mirror: mirror.clone(),
        stage,
        input,
        body,
        drop_hint,
        window: RefCell::new(None),
        quiet: RefCell::new(None),
        holding: RefCell::default(),
        was_running: Cell::new(false),
        key: RefCell::new("home".to_owned()),
        memory: RefCell::new(Memory::read(&ctx.settings.borrow().extra)),
        is_open: Cell::new(false),
        open_changed: RefCell::default(),
        sent_out: Cell::new(false),
        coming_back: Cell::new(false),
    });
    page.stage.set_actions(page.actions());
    page.connect_frame();
    page.connect_surfaces();
    page.connect_drop();
    let weak = Rc::downgrade(&page);
    c.connect_changed(move || {
        if let Some(p) = weak.upgrade() {
            p.refresh();
        }
    });
    let weak = Rc::downgrade(&page);
    c.set_window_control(move |c| {
        let Some(p) = weak.upgrade() else { return };
        match c {
            Control::PopOut if p.window.borrow().is_some() => p.bring_back(),
            Control::PopOut => p.pop_out(),
            Control::GameMode => p.input.game().toggle(),
            _ => p.toggle_full_screen(),
        }
    });
    if let Some(h) = dock::host() {
        let weak = Rc::downgrade(&page);
        h.connect_alone(move |_| {
            if let Some(p) = weak.upgrade() {
                p.show();
            }
        });
    }
    let weak = Rc::downgrade(&page);
    page.input.game().connect_changed(move || {
        if let Some(p) = weak.upgrade() {
            p.controller().set_game(p.input.game().is_on());
        }
    });
    page.input.game().keep_for_next();
    mirror.env.scan_webcams();
    PANE.with(|p| *p.borrow_mut() = Some(Rc::clone(&page)));
    page.refresh();
}

impl Pane {
    pub(super) fn controller(&self) -> &Rc<Controller> {
        &self.mirror.controller
    }

    /// A callback that runs `f` with the page.
    fn on<T: 'static>(&self, f: fn(&Rc<Pane>, T)) -> Cb<T> {
        let me = self.me.clone();
        Rc::new(move |v| {
            if let Some(p) = me.upgrade() {
                f(&p, v);
            }
        })
    }

    pub(super) fn game(&self) -> &Rc<crate::embed::game::Game> {
        self.input.game()
    }

    pub(super) fn stage(&self) -> &Rc<Stage> {
        &self.stage
    }

    /// Beside the pages, not in a window of its own.
    fn docked(&self) -> Option<MirrorHost> {
        dock::host().filter(|_| self.window.borrow().is_none())
    }

    pub(super) fn actions(&self) -> StageActions {
        let me = self.me.clone();
        StageActions {
            start: self.on(|p, mode| {
                p.controller().start(mode);
                p.stage.grab_focus();
            }),
            mode: self.on(|p, mode| p.controller().set_mode(mode)),
            control: self.on(|p, c| p.controller().press(c)),
            touch: self.on(|p, t| p.controller().touch(t)),
            scroll: self.on(|p, s| p.controller().scroll(s)),
            key: self.on(|p, k| p.controller().key(k)),
            option: self.on(|p, id| p.mirror.env.option(id, p.controller().mode())),
            quality: self.on(|p, e| p.controller().edit_quality(e)),
            connection: self.on(|p, e| p.mirror.env.connection(e)),
            improve_route: Some(Rc::new(move || me.upgrade().is_some_and(|p| p.controller().improve_route()))),
            connect_phone: self.on(|p, ()| {
                if p.ctx.state.with(|d| d.is_paired()) {
                    p.ctx.hub.connect();
                    p.ctx.hub.probe_now();
                    p.ctx.toast("Looking for the phone. Plug it in, or open Conduit on it.");
                } else {
                    crate::ui::pairing::present_qr(&p.ctx);
                }
            }),
            zoom: self.on(|p, z| p.controller().zoom(z)),
            lens: self.on(|p, i| p.controller().lens(i)),
            webcam: self.on(|p, i| p.mirror.env.feed_webcam(i)),
            rescan_webcams: self.on(|p, ()| p.mirror.env.scan_webcams()),
            // A flexible display follows its view; the others keep their size.
            picture_px: self.on(|p, (w, h)| p.controller().session().resize_display(w, h)),
            hide: self.on(|p, ()| p.toggle()),
        }
    }

    // ---- Following the controller ----------------------------------------------------------------------

    fn refresh(&self) {
        let c = self.controller();
        let m = c.model();
        self.stage.set_picture(c.picture().as_ref());
        let typing = m.toggles.keyboard && c.takes_input();
        self.input.set_typing(typing);
        let every_key = typing && m.toggles.capture;
        self.hold_system_keys(every_key);
        if let Some(c) = crate::shortcuts::coordinator() {
            c.set_keys_to_phone(every_key && self.body.is_mapped());
        }
        // Full screen is for a picture; without one the user gets the page back.
        let running = m.phase.is_running();
        if self.was_running.replace(running) && !running {
            if m.toggles.full_screen {
                self.leave_full_screen();
            }
            // Stopped by the user: a phone that is only there on demand goes with it.
            if m.phase == Phase::Idle && place::get(&self.ctx).place == Place::OnDemand {
                self.remember(false);
            }
        }
        // Pictures come first: no moving glass next to them.
        let quiet = self.body.is_mapped() && self.window.borrow().is_none() && m.phase == Phase::Live;
        if quiet != self.quiet.borrow().is_some() {
            self.quiet.replace(quiet.then(quiet_glass));
        }
        if m.phase == Phase::Live && c.takes_input() && !m.flexible {
            if let Some((w, h)) = m.stats.size {
                self.mirror.env.learn_aspect(w, h);
            }
        }
        self.stage.set_model(m);
        self.show();
        if !running {
            self.sent_out.set(false);
        } else if mac::enabled() && place::get(&self.ctx).place == Place::OwnWindow && !self.sent_out.replace(true) {
            // Not from inside the controller's own step.
            let weak = self.me.clone();
            glib::idle_add_local_once(move || {
                if let Some(p) = weak.upgrade().filter(|p| p.window.borrow().is_none() && p.running()) {
                    p.pop_out();
                }
            });
        }
    }

    fn style(&self, p: &PanePrefs) -> Style {
        // Only a wide view has room for all its buttons over it; an upright phone has them below.
        let wide = self.stage.aspect() >= 1.0 && matches!(self.key.borrow().as_str(), "phone" | "camera");
        match (wide, p.buttons) {
            (true, _) => Style::Toolbar,
            (false, Buttons::Always) => Style::Bar,
            (false, Buttons::Hover) => Style::Hover,
        }
    }

    /// What the pane needs, as the host asks for it while it shares the window.
    fn want(&self, left: bool) -> Want {
        let cased = mac::enabled().then(|| (self.stage.pane_style(), self.stage.case()));
        Want { aspect: self.stage.aspect(), cased, left }
    }

    /// Opens or closes the pane.
    fn show(&self) {
        let busy = self.controller().wants_pane();
        let popped = self.window.borrow().is_some();
        let prefs = place::get(&self.ctx);
        let open = place::open(&prefs, &self.memory.borrow(), &self.key.borrow(), busy, popped);
        let w = self.window.borrow().clone();
        if let Some(w) = w.filter(|_| !busy) {
            // Nothing left to show in it.
            glib::idle_add_local_once(move || w.close());
        } else if let Some(w) = &*self.window.borrow() {
            let (now, was) = (self.stage.aspect(), self.window_aspect.get());
            if (now / was - 1.0).abs() > 0.02 {
                self.window_aspect.set(now);
                room::turn_window(&self.ctx, w, TITLE, now);
            }
        }
        // On its way from one window to the other it belongs to neither; whoever moves it calls again.
        let Some(h) = self.docked().filter(|_| !self.moving.get()) else { return };
        let left = mac::enabled() && prefs.side == Side::Left;
        super::rail::set_class(&self.body, "left", left);
        super::rail::set_class(&self.body, "only", h.is_alone());
        self.stage.set_pane_style(self.style(&prefs), h.is_alone(), !left || h.is_alone());
        let weak = self.me.clone();
        h.set_pane(Some(self.body.upcast_ref()), move || weak.upgrade().map_or(Want::plain(0.45), |p| p.want(p.body.has_css_class("left"))));
        if self.body.parent().is_some_and(|p| p == h) {
            h.queue_resize();
        }
        h.set_open(open);
        if self.is_open.replace(open) != open {
            let all: Vec<_> = self.open_changed.borrow().iter().map(Rc::clone).collect();
            all.iter().for_each(|f| f(open));
        }
        let upright = Want { aspect: self.stage.aspect().min(1.0), ..self.want(left) };
        let extra = upright.width(f64::from(h.width()), f64::from(h.height().max(1)));
        self.room.want(&self.ctx, open.then_some(extra.round() as i32));
    }

    pub(super) fn is_open(&self) -> bool {
        self.is_open.get()
    }

    pub(super) fn connect_open_changed(&self, f: impl Fn(bool) + 'static) {
        self.open_changed.borrow_mut().push(Rc::new(f));
    }

    fn remember(&self, open: bool) {
        let p = place::get(&self.ctx);
        self.memory.borrow_mut().set(&p, &self.key.borrow(), open);
        // Opened on demand is for now; only what differs from "always there" outlives the app.
        if p.place == Place::Beside {
            self.ctx.update_settings(|s| self.memory.borrow().write(&mut s.extra));
        }
    }

    /// Shows the phone beside this page, or hides it: a phone nobody sees is not mirrored.
    pub(super) fn toggle(&self) {
        let c = self.controller();
        if self.is_open.get() || c.wants_pane() {
            self.remember(false);
            c.stop();
        } else {
            let mode = if *self.key.borrow() == "camera" { StageMode::Camera } else { StageMode::Screen };
            self.remember(true);
            c.start(mode);
        }
        self.show();
    }

    pub(super) fn page_shown(&self, key: &str) {
        if *self.key.borrow() != key {
            self.key.replace(key.to_owned());
            self.show();
        }
    }

    /// The desktop's own shortcuts go to the phone too, in the window that shows it and no other.
    fn hold_system_keys(&self, on: bool) {
        let top = || self.body.native().and_then(|n| n.surface()).and_downcast::<gdk::Toplevel>();
        let now = on.then(top).flatten();
        if *self.holding.borrow() == now {
            return;
        }
        if let Some(old) = self.holding.replace(now.clone()) {
            old.restore_system_shortcuts();
        }
        if let Some(t) = now {
            t.inhibit_system_shortcuts(None::<&gdk::Event>);
        }
    }

    // ---- Where the stage is -------------------------------------------------------------------------------

    fn connect_frame(self: &Rc<Self>) {
        for shown in [true, false] {
            let weak = Rc::downgrade(self);
            let f = move |_: &gtk::Overlay| {
                let Some(p) = weak.upgrade() else { return };
                p.controller().set_shown(shown);
                p.refresh();
            };
            if shown {
                self.body.connect_map(f);
            } else {
                self.body.connect_unmap(f);
            }
        }
    }

    fn toggle_full_screen(self: &Rc<Self>) {
        let w = self.window.borrow().clone();
        match w {
            Some(w) => w.set_fullscreened(!w.is_fullscreen()),
            None if dock::host().is_some_and(|h| h.is_whole()) => self.leave_full_screen(),
            None => {
                let (Some(h), Some(w)) = (self.docked(), self.ctx.window()) else { return };
                h.set_whole(true);
                self.controller().set_full_screen(true);
                w.fullscreen();
                // The desktop may end it too.
                let (weak, id) = (Rc::downgrade(self), Rc::new(Cell::new(None)));
                let slot = Rc::clone(&id);
                id.set(Some(w.connect_fullscreened_notify(move |w| {
                    if w.is_fullscreen() {
                        return;
                    }
                    if let Some(id) = slot.take() {
                        w.disconnect(id);
                    }
                    if let Some(p) = weak.upgrade() {
                        p.whole_over();
                    }
                })));
                self.stage.grab_focus();
            }
        }
    }

    /// The pages are back beside the phone.
    fn whole_over(&self) {
        if let Some(h) = dock::host() {
            h.set_whole(false);
        }
        if self.window.borrow().is_none() {
            self.controller().set_full_screen(false);
        }
    }

    fn leave_full_screen(&self) {
        let w = self.window.borrow().clone();
        match w {
            Some(w) => w.set_fullscreened(false),
            None if dock::host().is_some_and(|h| h.is_whole()) => {
                if let Some(w) = self.ctx.window() {
                    w.unfullscreen();
                }
                self.whole_over();
            }
            None => {}
        }
    }

    fn pop_out(self: &Rc<Self>) {
        self.leave_full_screen();
        let aspect = self.stage.aspect();
        let anchor: Option<gtk::Widget> = self.ctx.window().map(|w| w.upcast());
        // Exactly the phone's shape: no title bar, no margins.
        let size = floating::fit_window(aspect, 0, floating::monitor_area(anchor.as_ref()));
        self.moving.set(true);
        if let Some(h) = dock::host() {
            h.set_pane(None, || Want::plain(0.45));
        }
        self.room.want(&self.ctx, None);
        self.window_aspect.set(aspect);
        let w = adw::Window::builder()
            .title(TITLE)
            .default_width(size.0)
            .default_height(size.1)
            .width_request(160)
            .height_request(160)
            .content(&self.body)
            .build();
        w.set_application(Some(&self.ctx.app));
        let weak = Rc::downgrade(self);
        w.connect_fullscreened_notify(move |w| {
            if let Some(p) = weak.upgrade() {
                p.controller().set_full_screen(w.is_fullscreen());
            }
        });
        // Closing it puts the phone back beside the pages.
        let weak = Rc::downgrade(self);
        w.connect_close_request(move |_| {
            if let Some(p) = weak.upgrade() {
                p.dock();
                // Its own window is the only place it has: closing it hides the phone.
                let only_here = mac::enabled() && place::get(&p.ctx).place == Place::OwnWindow;
                if !p.coming_back.take() && only_here && p.running() {
                    p.controller().stop();
                }
            }
            glib::Propagation::Proceed
        });
        if !floating::is_hyprland() {
            // Without a title bar there has to be a place to move it by.
            let grip = gtk::WindowHandle::new();
            grip.add_css_class("cm-grip");
            grip.set_size_request(72, 12);
            grip.set_halign(gtk::Align::Center);
            grip.set_valign(gtk::Align::Start);
            grip.set_tooltip_text(Some("Drag to move"));
            self.body.add_overlay(&grip);
            self.grip.replace(Some(grip));
        }
        self.window.replace(Some(w.clone()));
        self.moving.set(false);
        self.controller().set_popped_out(true);
        w.present();
        self.stage.grab_focus();
        if floating::is_hyprland() {
            self.ctx.hub.spawn(
                floating::float_on_hyprland(
                    TITLE.to_owned(),
                    Some(std::process::id()),
                    Some(size),
                    aspect,
                    0,
                    Duration::from_secs(5),
                ),
                {
                    let ctx = self.ctx.clone();
                    let on_top = if mac::enabled() {
                        place::get(&ctx).on_top
                    } else {
                        MirrorSwitch::AlwaysOnTop.read(&ctx.settings.borrow().extra)
                    };
                    move |placed| {
                        if placed && on_top {
                            room::keep_on_top(&ctx, TITLE, std::process::id());
                        }
                    }
                },
            );
        }
    }

    /// The stage goes back beside the pages.
    fn dock(&self) {
        let Some(w) = self.window.take() else { return };
        self.moving.set(true);
        w.set_content(None::<&gtk::Widget>);
        if let Some(g) = self.grip.take() {
            self.body.remove_overlay(&g);
        }
        self.controller().set_full_screen(false);
        self.controller().set_popped_out(false);
        self.moving.set(false);
        self.show();
    }

    fn bring_back(&self) {
        let w = self.window.borrow().clone();
        if let Some(w) = w {
            super::present(&self.ctx);
            self.coming_back.set(true);
            w.close();
            self.stage.grab_focus();
        }
    }

    // ---- The app's shortcuts --------------------------------------------------------------------------------

    fn connect_surfaces(self: &Rc<Self>) {
        let add = |cmd: SurfaceCommand, f: fn(&Rc<Pane>) -> Result<(), String>| {
            let weak = Rc::downgrade(self);
            self.ctx.connect_surface(cmd, move || weak.upgrade().map_or(Ok(()), |p| f(&p)));
        };
        add(SurfaceCommand::MirrorFullscreen, |p| {
            if !p.running() {
                // F11 means the app's own window then, as everywhere.
                return p.ctx.window().filter(|w| w.is_fullscreen()).map(|w| w.unfullscreen()).ok_or_else(|| {
                    "Start mirroring first, then full screen shows the phone".to_owned()
                });
            }
            if p.window.borrow().is_none() {
                super::present(&p.ctx);
            }
            p.toggle_full_screen();
            Ok(())
        });
        add(SurfaceCommand::MirrorStats, |p| {
            if !p.running() {
                return Err("Nothing is mirrored right now".into());
            }
            p.controller().toggle_stats();
            Ok(())
        });
        add(SurfaceCommand::MirrorKeyboardCapture, |p| match p.controller().toggle_capture() {
            Some(true) => {
                p.stage.grab_focus();
                p.ctx.toast("Every key goes to the phone now. Ctrl+Shift+K ends it.");
                Ok(())
            }
            Some(false) => Ok(()),
            None => Err("This needs the full view of the phone's screen".into()),
        });
    }

    fn running(&self) -> bool {
        self.controller().phase().is_running()
    }

    // ---- Dropped files ----------------------------------------------------------------------------------------

    fn connect_drop(self: &Rc<Self>) {
        let target = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let weak = Rc::downgrade(self);
        target.connect_accept(move |_, drop| {
            let f = drop.formats();
            let files = f.contain_mime_type("text/uri-list") || f.contains_type(gdk::FileList::static_type());
            files && weak.upgrade().is_some_and(|p| p.stage.model().phase != Phase::NoPhone)
        });
        let weak = Rc::downgrade(self);
        target.connect_enter(move |_, _, _| {
            if let Some(p) = weak.upgrade() {
                let name = p.stage.model().phone.unwrap_or_else(|| "the phone".into());
                p.drop_hint.set_text(&if p.controller().takes_input() {
                    "Drop it for the app that is open".to_owned()
                } else {
                    format!("Drop to send to {name}. Apps are installed.")
                });
                p.drop_hint.set_visible(true);
            }
            gdk::DragAction::COPY
        });
        let weak = Rc::downgrade(self);
        target.connect_leave(move |_| {
            if let Some(p) = weak.upgrade() {
                p.drop_hint.set_visible(false);
            }
        });
        let weak = Rc::downgrade(self);
        target.connect_drop(move |_, value, _, _| {
            let (Some(p), Ok(list)) = (weak.upgrade(), value.get::<gdk::FileList>()) else { return false };
            p.drop_hint.set_visible(false);
            let paths = list.files().iter().filter_map(|f| f.path()).collect();
            // The simple view, the camera and a picture that is still coming have no app that could take them.
            if p.controller().takes_input() {
                let session = p.controller().session();
                session.host().hand_over(Handed::Files(paths), session, None);
            } else {
                p.take_files(paths);
            }
            true
        });
        self.body.add_controller(target);
    }

    pub(super) fn take_files(&self, paths: Vec<PathBuf>) {
        let (apps, files) = sort_files(paths);
        if !files.is_empty() {
            if self.ctx.state.with(|d| d.is_active()) {
                let n = files.len();
                self.ctx.toast(&if n == 1 { "Sending the file".to_owned() } else { format!("Sending {n} files") });
                crate::features::start(&self.ctx).handoff.send_files(files);
            } else {
                self.ctx.toast("Files are sent when Conduit on the phone is connected");
            }
        }
        crate::ui::apps::install_apks(&self.ctx, apps);
    }
}

/// (apps to install, files to send)
fn sort_files(paths: Vec<PathBuf>) -> (Vec<PathBuf>, Vec<PathBuf>) {
    paths.into_iter().partition(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("apk")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_apps_are_installed_and_the_rest_is_sent() {
        let (apps, files) = sort_files(["/a/x.APK", "/a/photo.jpg", "/a/apk"].map(PathBuf::from).to_vec());
        assert_eq!(apps, [PathBuf::from("/a/x.APK")]);
        assert_eq!(files.len(), 2);
    }
}
