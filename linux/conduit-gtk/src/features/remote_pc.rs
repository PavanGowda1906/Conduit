//! Remote PC: the paired phone controls this computer (touchpad, keyboard, media and slide keys,
//! screen lock, and a live view of the screen with tap-to-click).
//!
//! Safety model:
//! * Off by default. Nothing is applied unless the user turned on "Allow this phone to control
//!   this computer" here ([`remote_pc_row`], `Settings::extra["remote_pc_allow"]`). Turning it
//!   off drops the virtual input devices at once.
//! * Everything rides the existing encrypted, authenticated control tunnel: input arrives as
//!   `remotepc.*` pushes from the paired phone; no listener is opened on any network.
//! * While the phone controls the computer, a toast says so and [`RemotePc::indicator`] shows a
//!   pill with Stop. Stop ignores the phone until its Remote PC screen is opened again. With the
//!   window closed, a notification says so and the tray shows it, with Stop in its menu.
//!
//! Injection runs on one dedicated thread (`conduit-remote-input`) that owns the backend from
//! `conduit_platform::remote_input`, or, where the desktop itself does it, as [`control`] describes.
//! Whatever the phone holds down is let go when control ends. The shared screen is captured on the hub runtime and paced by
//! the phone's answers: with `grim` where the compositor serves it, else as [`view`] describes.
//!
//! Privacy: typed text and key codes never reach a log; logs carry event counts and states.

use crate::client::HubEvent;
use crate::design;
use crate::design::widgets::lens::{centre_in_tile, icon_btn};
use crate::design::widgets::set_accessible_label;
use crate::features::Observers;
use crate::state::{Changes, StateData};
use crate::ui::Ctx;
use conduit_ffi::remote_pc::{FrameAck, RemotePcEvent, RemotePcSubscription};
use conduit_platform::remote_input::remote_desktop::{self, Offer};
use conduit_platform::remote_input::screencast::{Area, Monitor, SharedScreen};
use conduit_platform::remote_input::{
    self as ri, Button, InputAction, InputReport, LockMethod, MediaKey, MediaOutcome, Press,
};
use conduit_protocol::remote_pc::{
    caps, jpeg_dimensions, MediaAction, PointerButton, PowerAction, PressAction, RemoteControl, RemoteInput,
    RemotePcStatus, ScreenFrame, MAX_DETAIL_LEN,
};
use gtk::{gdk, glib, prelude::*};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;
use view::{Method, Missing};

mod control;
mod view;

/// `Settings::extra` key: the phone may control this computer (bool, default off).
pub const KEY_REMOTE_PC_ALLOW: &str = "remote_pc_allow";

/// Whether remote control is allowed (missing or non-bool reads as off).
pub fn remote_pc_allowed(extra: &serde_json::Map<String, serde_json::Value>) -> bool {
    extra.get(KEY_REMOTE_PC_ALLOW).and_then(serde_json::Value::as_bool).unwrap_or(false)
}

pub fn write_remote_pc_allowed(extra: &mut serde_json::Map<String, serde_json::Value>, on: bool) {
    extra.insert(KEY_REMOTE_PC_ALLOW.to_owned(), serde_json::Value::Bool(on));
}

/// What this computer can offer, found by the injector thread.
#[derive(Debug, Clone)]
pub struct Probe {
    pub input: InputReport,
    pub lock: Option<LockMethod>,
    pub screen: Result<Method, Missing>,
    /// Input goes through the desktop's own remote control, which asks the user.
    pub desktop: Option<Offer>,
}

impl Probe {
    /// The phone's view of the screen comes with the same yes.
    fn one_yes(&self) -> bool {
        self.desktop.is_some() && self.screen == Ok(Method::Portal)
    }
}

/// The status the phone sees (pure, so it is unit-tested).
pub fn build_status(allowed: bool, controlling: bool, probe: Option<&Probe>) -> RemotePcStatus {
    if !allowed {
        return RemotePcStatus {
            enabled: false,
            controlling: false,
            caps: 0,
            backend: String::new(),
            detail: "Remote control is off. On the computer, open Conduit Settings and turn on \"Allow this phone to control this computer\"."
                .to_owned(),
        };
    }
    let Some(p) = probe else {
        return RemotePcStatus {
            enabled: true,
            controlling,
            caps: 0,
            backend: String::new(),
            detail: "Checking what this computer supports...".to_owned(),
        };
    };
    let c = p.input.caps;
    let mut bits = 0u16;
    if c.pointer {
        bits |= caps::POINTER;
    }
    if c.keyboard {
        bits |= caps::KEYBOARD | caps::MEDIA;
    }
    if c.unicode_text {
        bits |= caps::UNICODE_TEXT;
    }
    if c.absolute && p.screen.is_ok() {
        bits |= caps::ABSOLUTE_POINTER;
    }
    if p.screen.is_ok() {
        bits |= caps::SCREEN_VIEW | caps::MEDIA;
    }
    if p.lock.is_some() {
        bits |= caps::LOCK;
    }
    let mut detail = missing_text(p, Missing::text);
    if detail.len() > MAX_DETAIL_LEN {
        detail = missing_text(p, Missing::short);
    }
    truncate_utf8(&mut detail, MAX_DETAIL_LEN);
    RemotePcStatus {
        enabled: true,
        controlling,
        caps: bits,
        backend: p.input.backend.unwrap_or("").to_owned(),
        detail,
    }
}

/// Everything that is missing here, and how to get it.
fn missing_text(p: &Probe, screen: fn(Missing) -> &'static str) -> String {
    let mut notes: Vec<&str> = Vec::new();
    if !p.input.detail.is_empty() {
        notes.push(&p.input.detail);
    }
    if let Err(m) = p.screen {
        notes.push(screen(m));
    }
    if p.lock.is_none() {
        notes.push("Lock needs a screen locker such as hyprlock or swaylock.");
    }
    notes.join(" ")
}

fn truncate_utf8(s: &mut String, max: usize) {
    if s.len() <= max {
        return;
    }
    let mut cut = max;
    while !s.is_char_boundary(cut) {
        cut -= 1;
    }
    s.truncate(cut);
}

/// Wire events to injector actions; media and power come back separately (pure).
pub fn split_events(events: Vec<RemoteInput>) -> (Vec<InputAction>, Vec<MediaKey>, bool) {
    let press = |a: PressAction| match a {
        PressAction::Up => Press::Up,
        PressAction::Down => Press::Down,
        PressAction::Tap => Press::Tap,
    };
    let mut actions = Vec::with_capacity(events.len());
    let mut media = Vec::new();
    let mut lock = false;
    for e in events {
        match e {
            RemoteInput::Move { dx, dy } => {
                // Coalesce consecutive moves into one motion.
                if let Some(InputAction::Move { dx: px, dy: py }) = actions.last_mut() {
                    *px += f64::from(dx);
                    *py += f64::from(dy);
                } else {
                    actions.push(InputAction::Move { dx: f64::from(dx), dy: f64::from(dy) });
                }
            }
            RemoteInput::MoveTo { x, y } => {
                actions.push(InputAction::MoveTo { x: f64::from(x) / 65_535.0, y: f64::from(y) / 65_535.0 })
            }
            RemoteInput::Button { button, action } => actions.push(InputAction::Button {
                button: match button {
                    PointerButton::Left => Button::Left,
                    PointerButton::Right => Button::Right,
                    PointerButton::Middle => Button::Middle,
                },
                press: press(action),
            }),
            RemoteInput::Scroll { dx, dy } => {
                actions.push(InputAction::Scroll { dx: f64::from(dx) / 120.0, dy: f64::from(dy) / 120.0 })
            }
            RemoteInput::Key { code, action, mods } => {
                if code > 0 && code <= ri::keys::MAX_ACCEPTED {
                    actions.push(InputAction::Key { code, press: press(action), mods });
                }
            }
            RemoteInput::Text(t) => actions.push(InputAction::Text(t)),
            RemoteInput::Media(a) => media.push(match a {
                MediaAction::PlayPause => MediaKey::PlayPause,
                MediaAction::Next => MediaKey::Next,
                MediaAction::Previous => MediaKey::Previous,
                MediaAction::VolumeUp => MediaKey::VolumeUp,
                MediaAction::VolumeDown => MediaKey::VolumeDown,
                MediaAction::Mute => MediaKey::Mute,
                MediaAction::Stop => MediaKey::Stop,
            }),
            RemoteInput::Power(PowerAction::Lock) => lock = true,
        }
    }
    (actions, media, lock)
}

// ---------------------------------------------------------------------------------------------
// Injector thread

enum ToInjector {
    /// Open the backend (if not open) and report what works.
    Probe,
    Apply(Vec<InputAction>),
    /// Release what the phone holds down, then drop the sender.
    LetGo(mpsc::Sender<()>),
    /// Drop the virtual devices (remote control turned off).
    Close,
}

enum FromWorker {
    Probed(Probe),
    /// With the hub's generation: what the previous phone sent last is dropped.
    Event(u64, RemotePcEvent),
    /// Some messages of the phone were dropped, perhaps the one that lets a key go.
    Missed(u64),
    /// The backend failed mid-use; it is reopened on the next probe.
    InputFailed,
    /// With the view's number: what an earlier one still says (but its token) is dropped.
    View(u64, view::Event),
    /// The same for the desktop's remote control.
    Control(u64, control::Event),
}

fn spawn_injector(back: async_channel::Sender<FromWorker>, rt: tokio::runtime::Handle) -> Option<mpsc::Sender<ToInjector>> {
    let (tx, rx) = mpsc::channel::<ToInjector>();
    let spawned = std::thread::Builder::new().name("conduit-remote-input".into()).spawn(move || {
        let mut inj: Option<Box<dyn ri::Injector>> = None;
        let mut held = ri::Held::default();
        let mut failures = 0u32;
        while let Ok(msg) = rx.recv() {
            match msg {
                ToInjector::Probe => {
                    let screen = view::find_method(&rt);
                    let mut desktop = None;
                    let input = match &inj {
                        Some(i) => InputReport { backend: Some(i.name()), caps: i.caps(), detail: String::new() },
                        None => {
                            let (opened, report) = ri::open_injector();
                            inj = opened;
                            if inj.is_none() {
                                desktop = rt.block_on(remote_desktop::offered());
                            }
                            desktop.map_or(report, |d| d.report(screen == Ok(Method::Portal)))
                        }
                    };
                    log::info!("remote pc: input backend {:?}", input.backend);
                    let probe = Probe { input, lock: ri::lock_method(), screen, desktop };
                    let _ = back.try_send(FromWorker::Probed(probe));
                }
                ToInjector::Apply(actions) => {
                    let Some(i) = inj.as_mut() else { continue };
                    for a in &actions {
                        held.note(a);
                        match i.apply(a) {
                            Ok(()) => failures = 0,
                            Err(ri::InjectError::Unsupported(_)) => {}
                            Err(e) => {
                                failures += 1;
                                log::warn!("remote pc: input failed ({failures}): {e}");
                                if failures >= 3 {
                                    held.let_go(i.as_mut());
                                    inj = None;
                                    let _ = back.try_send(FromWorker::InputFailed);
                                }
                                break;
                            }
                        }
                    }
                }
                ToInjector::LetGo(_done) => {
                    if let Some(i) = inj.as_mut() {
                        held.let_go(i.as_mut());
                    }
                }
                ToInjector::Close => {
                    if let Some(mut i) = inj.take() {
                        held.let_go(i.as_mut());
                    }
                }
            }
        }
    });
    match spawned {
        Ok(_) => Some(tx),
        Err(e) => {
            log::warn!("remote pc: injector thread did not start: {e}");
            None
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Service

/// The Remote PC service (one per process, started from [`crate::features::start`]).
pub struct RemotePc {
    ctx: Ctx,
    tx_back: async_channel::Sender<FromWorker>,
    injector: RefCell<Option<mpsc::Sender<ToInjector>>>,
    sub: RefCell<Option<RemotePcSubscription>>,
    probe: RefCell<Option<Probe>>,
    probing: Cell<bool>,
    active: Cell<bool>,
    allowed: Cell<bool>,
    /// The phone's Remote PC screen is open and input is being applied.
    controlling: Cell<bool>,
    /// Stop was pressed here: ignore the phone until it opens the screen again.
    stopped_here: Cell<bool>,
    /// The running shared-screen loop.
    view: RefCell<Option<tokio::task::AbortHandle>>,
    /// The same without `grim`, how far it is, and which one it is.
    shared: RefCell<Option<view::Running>>,
    shown: RefCell<view::State>,
    view_number: Cell<u64>,
    /// The desktop's remote control: the session, how far it is, which one it is, and its screen.
    control: RefCell<Option<control::Running>>,
    allows: Cell<control::State>,
    control_number: Cell<u64>,
    screen: RefCell<Option<SharedScreen>>,
    /// The phone wants to look, and the desktop has not said yes so far.
    wanted: Cell<Option<view::Request>>,
    /// The switch was just turned on: somebody sits here who can answer the desktop.
    ask_now: Cell<bool>,
    /// Throttles the "turned off" status reply to stray input.
    last_refusal: Cell<Option<std::time::Instant>>,
    pub observers: Observers,
}

impl RemotePc {
    pub fn start(ctx: &Ctx) -> Rc<Self> {
        let (tx_back, rx_back) = async_channel::unbounded();
        let this = Rc::new(RemotePc {
            ctx: ctx.clone(),
            tx_back,
            injector: RefCell::new(None),
            sub: RefCell::new(None),
            probe: RefCell::new(None),
            probing: Cell::new(false),
            active: Cell::new(false),
            allowed: Cell::new(remote_pc_allowed(&ctx.settings.borrow().extra)),
            controlling: Cell::new(false),
            stopped_here: Cell::new(false),
            view: RefCell::new(None),
            shared: RefCell::new(None),
            shown: RefCell::default(),
            view_number: Cell::new(0),
            control: RefCell::new(None),
            allows: Cell::default(),
            control_number: Cell::new(0),
            screen: RefCell::new(None),
            wanted: Cell::new(None),
            ask_now: Cell::new(false),
            last_refusal: Cell::new(None),
            observers: Observers::default(),
        });
        let weak = Rc::downgrade(&this);
        glib::spawn_future_local(async move {
            while let Ok(msg) = rx_back.recv().await {
                let Some(this) = weak.upgrade() else { return };
                match msg {
                    FromWorker::Probed(p) => this.on_probed(p),
                    FromWorker::Event(generation, ev) => {
                        if generation == this.ctx.hub.generation() {
                            this.on_event(ev);
                        }
                    }
                    FromWorker::Missed(generation) => {
                        if generation == this.ctx.hub.generation() {
                            this.let_go();
                        }
                    }
                    // Each token is good for one use, so the newest one counts, also from a view that just ended.
                    FromWorker::View(_, view::Event::Token(token)) => this.keep_token(view::KEY_SCREEN_TOKEN, token),
                    FromWorker::Control(_, control::Event::Token(token)) => this.keep_token(control::KEY_CONTROL_TOKEN, token),
                    FromWorker::Control(number, ev) => {
                        if number == this.control_number.get() {
                            this.on_control(ev);
                        }
                    }
                    FromWorker::View(number, ev) => {
                        if number == this.view_number.get() {
                            this.on_view(ev);
                        }
                    }
                    FromWorker::InputFailed => {
                        *this.probe.borrow_mut() = None;
                        this.ctx.toasts.info("Remote control: input stopped working on this computer");
                        this.request_probe();
                    }
                }
            }
        });
        if design::demo::enabled() {
            return this;
        }
        let weak = Rc::downgrade(&this);
        ctx.hub.subscribe(move |ev| {
            let Some(this) = weak.upgrade() else { return };
            if let HubEvent::ClientChanged(alive) = ev {
                // Another phone, or none: what the last one had ends here.
                this.stopped_here.set(false);
                this.end_control();
                this.attach(*alive);
            }
        });
        if ctx.hub.has_client() {
            this.attach(true);
        }
        let weak = Rc::downgrade(&this);
        ctx.state.listen(move |d: &StateData, ch: Changes| {
            let Some(this) = weak.upgrade() else { return };
            if ch.contains(Changes::SETTINGS) {
                let allowed = remote_pc_allowed(&this.ctx.settings.borrow().extra);
                if this.allowed.replace(allowed) != allowed {
                    this.on_allowed_changed(allowed);
                }
            }
            if ch.contains(Changes::SESSION) {
                let active = d.is_active();
                if this.active.replace(active) != active {
                    this.on_session(active);
                }
            }
        });
        if this.allowed.get() {
            this.request_probe();
        }
        this
    }

    fn attach(&self, alive: bool) {
        if let Some(s) = self.sub.borrow_mut().take() {
            s.cancel();
        }
        if !alive {
            return;
        }
        let Some(client) = self.ctx.hub.client() else { return };
        let (tx, generation) = (self.tx_back.clone(), self.ctx.hub.generation());
        let sub = client.subscribe_remote_pc(move |ev| {
            let _ = tx.try_send(ev.map_or(FromWorker::Missed(generation), |ev| FromWorker::Event(generation, ev)));
        });
        *self.sub.borrow_mut() = Some(sub);
    }

    fn injector(&self) -> Option<mpsc::Sender<ToInjector>> {
        if self.injector.borrow().is_none() {
            *self.injector.borrow_mut() = spawn_injector(self.tx_back.clone(), self.ctx.hub.runtime());
        }
        self.injector.borrow().clone()
    }

    fn send_injector(&self, msg: ToInjector) {
        let Some(tx) = self.injector() else { return };
        if tx.send(msg).is_err() {
            // The thread ended; start a new one next time.
            *self.injector.borrow_mut() = None;
        }
    }

    fn request_probe(&self) {
        if self.probing.replace(true) {
            return;
        }
        self.send_injector(ToInjector::Probe);
    }

    fn on_probed(&self, p: Probe) {
        self.probing.set(false);
        *self.probe.borrow_mut() = Some(p);
        let ask = self.ask_now.replace(false) && self.asks_first() && self.offer().is_some_and(|o| o.remembers);
        if ask || self.controlling.get() {
            self.open_control();
        }
        self.observers.notify();
        self.send_status();
    }

    /// The desktop's remote control, where that is the way in.
    fn offer(&self) -> Option<Offer> {
        self.probe.borrow().as_ref().and_then(|p| p.desktop)
    }

    /// The desktop has no yes that is kept.
    fn asks_first(&self) -> bool {
        view::token(&self.ctx.settings.borrow().extra, control::KEY_CONTROL_TOKEN).is_none()
    }

    /// Opens the desktop's remote control, where that is the way in and it is not open already.
    fn open_control(&self) {
        let over = matches!(self.allows.get(), control::State::Ended(_));
        if over || self.offer().is_none() || self.control.borrow().is_some() {
            return;
        }
        let job = control::Job {
            app_id: self.ctx.app.application_id().map(|s| s.to_string()),
            token: view::token(&self.ctx.settings.borrow().extra, control::KEY_CONTROL_TOKEN),
            screen: self.one_yes(),
        };
        let number = self.control_number.get();
        let back = self.tx_back.clone();
        let running = control::start(&self.ctx.hub.runtime(), job, move |ev| {
            let _ = back.try_send(FromWorker::Control(number, ev));
        });
        self.control.replace(Some(running));
    }

    fn one_yes(&self) -> bool {
        self.probe.borrow().as_ref().is_some_and(Probe::one_yes)
    }

    fn on_control(&self, ev: control::Event) {
        match ev {
            control::Event::Token(_) => return,
            control::Event::Asking => self.allows.set(control::State::Asking),
            // Asked from the switch: the desktop keeps the yes, and shows the computer as controlled
            // only while it is.
            control::Event::Allowed(..) if !self.controlling.get() => self.close_control(),
            control::Event::Allowed(caps, screen) => {
                self.allows.set(control::State::Allowed { caps, screen: screen.is_some() });
                self.screen.replace(screen);
                if let Some(request) = self.wanted.take() {
                    self.share_view(true, request);
                }
            }
            control::Event::Ended(end) => {
                // Stopped with the desktop's own button: as good as Conduit's.
                let stopped = end == view::End::Stopped;
                if stopped || self.one_yes() {
                    self.stop_view();
                }
                self.close_control();
                if stopped {
                    self.stopped_here.set(true);
                    self.end_control();
                }
                self.allows.set(control::State::Ended(end));
            }
        }
        self.observers.notify();
        self.send_status();
    }

    /// Ends the desktop's remote control, which lets go of everything held down.
    fn close_control(&self) {
        // What the old one still says is about nothing that runs.
        self.control_number.set(self.control_number.get() + 1);
        self.control.take();
        self.screen.take();
        self.wanted.take();
        if !matches!(self.allows.get(), control::State::Ended(_)) {
            self.allows.take();
        }
    }

    /// The probe result, for the Settings row.
    pub fn probe(&self) -> Option<Probe> {
        self.probe.borrow().clone()
    }

    pub fn is_controlling(&self) -> bool {
        self.controlling.get()
    }

    fn on_allowed_changed(&self, allowed: bool) {
        self.ask_now.set(allowed);
        if allowed {
            self.request_probe();
        } else {
            self.end_control();
            // It may be asking, though no phone is there.
            self.close_control();
            self.allows.take();
            *self.probe.borrow_mut() = None;
            self.send_injector(ToInjector::Close);
            // Switched on again, the desktop asks again.
            self.forget_token(view::KEY_SCREEN_TOKEN);
            self.forget_token(control::KEY_CONTROL_TOKEN);
            self.send_status();
        }
        self.observers.notify();
    }

    fn on_session(&self, active: bool) {
        if active {
            self.send_status();
        } else {
            self.stopped_here.set(false);
            self.end_control();
        }
    }

    fn end_control(&self) {
        self.stop_view();
        if self.controlling.replace(false) {
            self.close_control();
            self.let_go_own();
            log::info!("remote pc: control ended");
            self.observers.notify();
        }
    }

    /// Releases what the phone holds down on Conduit's own devices.
    fn let_go_own(&self) {
        // The desktop's way needs no thread; asking for one here would start it.
        if let Some(tx) = &*self.injector.borrow() {
            let _ = tx.send(ToInjector::LetGo(mpsc::channel().0));
        }
    }

    /// Releases everything the phone holds down; control goes on.
    fn let_go(&self) {
        if let Some(desktop) = self.control.borrow().as_ref().map(control::Running::input) {
            let _ = desktop.send(vec![InputAction::LetGo]);
        }
        self.let_go_own();
    }

    fn begin_control(&self) {
        if self.controlling.replace(true) {
            return;
        }
        log::info!("remote pc: control started");
        let phone = self.ctx.state.with(|d| d.phone_name());
        let text = format!("{phone} is controlling this computer");
        // The toast and the pill are in the window: whoever looks elsewhere gets a notification.
        if self.ctx.app.windows().iter().any(|w| w.is_active()) {
            self.ctx.toasts.info(&text);
        } else {
            self.ctx.toasts.note(&text, "Stop it in Conduit's window or its tray menu.");
        }
        self.observers.notify();
    }

    fn send_status(&self) {
        if !self.active.get() {
            return;
        }
        let mut status = build_status(self.allowed.get(), self.controlling.get(), self.probe.borrow().as_ref());
        self.shown.borrow().adjust(&mut status);
        self.allows.get().adjust(&mut status, self.one_yes());
        truncate_utf8(&mut status.detail, MAX_DETAIL_LEN);
        self.ctx.hub.call_quiet(
            move |c| async move { c.remote_pc_send_status(&status).await },
            |e| log::debug!("remote pc: status not delivered: {e:?}"),
        );
    }

    fn on_event(&self, ev: RemotePcEvent) {
        match ev {
            RemotePcEvent::Control(RemoteControl::Open) => {
                self.stopped_here.set(false);
                if matches!(*self.shown.borrow(), view::State::Ended(_)) {
                    self.shown.take();
                }
                if matches!(self.allows.get(), control::State::Ended(_)) {
                    self.allows.take();
                }
                if self.allowed.get() {
                    // grim or the desktop's portal may be there by now.
                    if self.probe.borrow().as_ref().is_none_or(|p| p.screen.is_err() || p.input.backend.is_none()) {
                        self.request_probe();
                    }
                    self.begin_control();
                    self.open_control();
                }
                self.send_status();
            }
            RemotePcEvent::Control(RemoteControl::Close) => {
                self.end_control();
                self.send_status();
            }
            RemotePcEvent::Control(RemoteControl::ViewStart { max_edge, fps, quality }) => {
                if self.may_apply() {
                    // Whoever sees the screen is shown here, whatever came before.
                    self.begin_control();
                    self.open_control();
                    self.start_view(max_edge, fps, quality);
                }
            }
            RemotePcEvent::Control(RemoteControl::ViewStop) => self.stop_view(),
            RemotePcEvent::Input(events) => {
                if !self.may_apply() {
                    self.refuse();
                    return;
                }
                self.begin_control();
                self.open_control();
                let (mut actions, media, lock) = split_events(events);
                if let view::State::Shown(taps) = &*self.shown.borrow() {
                    taps.apply(&mut actions);
                }
                if !actions.is_empty() {
                    if self.offer().is_some() {
                        if let Some(c) = &*self.control.borrow() {
                            let _ = c.input().send(actions);
                        }
                    } else {
                        self.send_injector(ToInjector::Apply(actions));
                    }
                }
                for key in media {
                    self.media(key);
                }
                if lock {
                    self.lock();
                }
            }
        }
    }

    fn may_apply(&self) -> bool {
        self.allowed.get() && self.active.get() && !self.stopped_here.get()
    }

    /// Input that is not allowed: tell the phone why, at most every few seconds.
    fn refuse(&self) {
        let now = std::time::Instant::now();
        if self.last_refusal.get().is_some_and(|t| now.duration_since(t) < Duration::from_secs(3)) {
            return;
        }
        self.last_refusal.set(Some(now));
        self.send_status();
    }

    fn media(&self, key: MediaKey) {
        let desktop = self.control.borrow().as_ref().map(control::Running::input);
        let thread = if self.offer().is_none() { self.injector() } else { None };
        self.ctx.hub.spawn(ri::media_key(key), move |outcome| {
            if outcome == MediaOutcome::SendKey {
                let tap = vec![InputAction::Key { code: key.key_code(), press: Press::Tap, mods: 0 }];
                if let Some(tx) = desktop {
                    let _ = tx.send(tap);
                } else if let Some(tx) = thread {
                    let _ = tx.send(ToInjector::Apply(tap));
                }
            }
        });
    }

    fn lock(&self) {
        let Some(method) = self.probe.borrow().as_ref().and_then(|p| p.lock.clone()) else {
            self.ctx.toasts.info("The phone asked to lock this computer, but no screen locker is installed");
            return;
        };
        let toasts = Rc::clone(&self.ctx.toasts);
        self.ctx.hub.spawn_blocking(
            move || ri::lock_screen(&method),
            move |r| {
                if let Err(e) = r {
                    toasts.info(&format!("Could not lock the screen: {e}"));
                }
            },
        );
    }

    fn start_view(&self, max_edge: u16, fps: u8, quality: u8) {
        let Some(method) = self.probe.borrow().as_ref().and_then(|p| p.screen.clone().ok()) else {
            self.stop_view();
            self.send_status();
            return;
        };
        let Method::Grim(grim) = method else {
            return self.share_view(method == Method::Portal, view::Request { max_edge, fps, quality });
        };
        self.stop_view();
        let Some(client) = self.ctx.hub.client() else { return };
        let interval = Duration::from_millis(1000 / u64::from(fps.max(1)));
        let task = self.ctx.hub.runtime().spawn(async move {
            let mut scale = 0.5f64;
            let mut seq = 0u32;
            let mut errors = 0u32;
            loop {
                let started = tokio::time::Instant::now();
                let g = grim.clone();
                let s = scale;
                let shot = tokio::task::spawn_blocking(move || ri::capture_jpeg(&g, s, quality)).await;
                let jpeg = match shot {
                    Ok(Ok(j)) => j,
                    _ => {
                        errors += 1;
                        if errors >= 5 {
                            log::info!("remote pc: screen capture keeps failing, view stopped");
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(500)).await;
                        continue;
                    }
                };
                let Some((w, h)) = jpeg_dimensions(&jpeg) else { break };
                scale = ri::next_scale(scale, u32::from(w), u32::from(h), u32::from(max_edge));
                seq = seq.wrapping_add(1);
                let frame = ScreenFrame { seq, width: w, height: h, jpeg };
                match client.remote_pc_send_frame(&frame).await {
                    Ok(FrameAck::Shown) => errors = 0,
                    Ok(FrameAck::Gone) => break,
                    Err(_) => {
                        errors += 1;
                        if errors >= 5 {
                            break;
                        }
                    }
                }
                tokio::time::sleep_until(started + interval).await;
            }
        });
        *self.view.borrow_mut() = Some(task.abort_handle());
    }

    /// The ways that need no `grim`.
    fn share_view(&self, portal: bool, request: view::Request) {
        // After a no, or a stop on this computer, only the user opening the page again starts another.
        if matches!(*self.shown.borrow(), view::State::Ended(_)) {
            return self.send_status();
        }
        // The phone asks again after a short gap: nobody is asked twice.
        if self.shared.borrow().as_ref().is_some_and(|r| r.update(request)) {
            return;
        }
        self.stop_view();
        let job = if !portal {
            view::Job::X11
        } else if self.one_yes() {
            match (self.allows.get(), &*self.screen.borrow()) {
                (control::State::Allowed { .. }, Some(screen)) => view::Job::Control(screen.clone()),
                // The status says why there is no picture.
                (control::State::Allowed { .. } | control::State::Ended(_), _) => return self.send_status(),
                // It follows the user's yes.
                _ => return self.wanted.set(Some(request)),
            }
        } else {
            view::Job::Portal {
                app_id: self.ctx.app.application_id().map(|s| s.to_string()),
                token: view::token(&self.ctx.settings.borrow().extra, view::KEY_SCREEN_TOKEN),
            }
        };
        let Some(client) = self.ctx.hub.client() else { return };
        let number = self.view_number.get();
        let back = self.tx_back.clone();
        let running = view::start(
            &self.ctx.hub.runtime(),
            job,
            request,
            move |frame| {
                let client = std::sync::Arc::clone(&client);
                async move { client.remote_pc_send_frame(&frame).await.ok() }
            },
            move |ev| {
                let _ = back.try_send(FromWorker::View(number, ev));
            },
        );
        self.shared.replace(Some(running));
    }

    fn on_view(&self, ev: view::Event) {
        let state = match ev {
            view::Event::Token(_) => return,
            view::Event::Asking => view::State::Asking,
            view::Event::Shown(place) => view::State::Shown(view::Taps::of(place, monitors())),
            view::Event::Ended(end) => {
                self.shared.take();
                if end == view::End::PhoneGone { view::State::Idle } else { view::State::Ended(end) }
            }
        };
        self.shown.replace(state);
        self.send_status();
    }

    /// One of the desktop's tokens. Switched off, nothing is kept.
    fn keep_token(&self, key: &str, token: Option<String>) {
        if self.allowed.get() && view::token(&self.ctx.settings.borrow().extra, key) != token {
            self.ctx.update_settings(|s| view::write_token(&mut s.extra, key, token));
        }
    }

    fn forget_token(&self, key: &str) {
        if view::token(&self.ctx.settings.borrow().extra, key).is_some() {
            self.ctx.update_settings(|s| view::write_token(&mut s.extra, key, None));
        }
    }

    fn stop_view(&self) {
        if let Some(h) = self.view.borrow_mut().take() {
            h.abort();
        }
        // What the old one still says is about nothing that runs.
        self.view_number.set(self.view_number.get() + 1);
        self.shared.take();
        self.wanted.take();
        if !matches!(*self.shown.borrow(), view::State::Ended(_)) {
            self.shown.take();
        }
    }

    /// The app ends. A key that is still down would stay down, so this waits for a moment.
    pub fn shutdown(&self) {
        self.stop_view();
        if let Some(c) = self.control.take() {
            c.stop_and_wait();
        }
        if self.controlling.get() {
            if let Some(tx) = &*self.injector.borrow() {
                let (done, released) = mpsc::channel();
                let _ = tx.send(ToInjector::LetGo(done));
                let _ = released.recv_timeout(Duration::from_millis(500));
            }
        }
        self.end_control();
    }

    /// Stop pressed on this computer.
    pub fn stop_here(&self) {
        self.stopped_here.set(true);
        self.end_control();
        if self.active.get() {
            let mut status = build_status(self.allowed.get(), false, self.probe.borrow().as_ref());
            status.detail = "Stopped on the computer. Close and reopen Remote PC on the phone to continue.".to_owned();
            self.ctx.hub.call_quiet(move |c| async move { c.remote_pc_send_status(&status).await }, |_| {});
        }
    }

    /// A pill for the window header or Home: hidden unless the phone controls the computer;
    /// then "Controlled by <phone>" with Stop.
    pub fn indicator(self: &Rc<Self>) -> gtk::Widget {
        install_css();
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        root.add_css_class("cg-remote-indicator");
        root.set_valign(gtk::Align::Center);
        root.set_visible(false);
        let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        tile.add_css_class("cg-icon-tile");
        tile.add_css_class("cg-accent");
        tile.set_size_request(32, 32);
        tile.set_valign(gtk::Align::Center);
        let glyph = design::icon(design::icon::sym::DESKTOP, 17, true);
        tile.append(&glyph);
        centre_in_tile(&tile, &glyph);
        root.append(&tile);
        let title = gtk::Label::new(None);
        title.add_css_class("cg-row-title");
        title.add_css_class("cg-ink-strong");
        title.set_use_markup(false);
        root.append(&title);
        let stop = icon_btn(design::icon::sym::CLOSE, "Stop remote control", false);
        stop.add_css_class("cg-remote-stop-btn");
        root.append(&stop);
        {
            let weak = Rc::downgrade(self);
            stop.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.stop_here();
                }
            });
        }
        let render: Rc<dyn Fn()> = {
            let weak = Rc::downgrade(self);
            let (root, title) = (root.downgrade(), title.downgrade());
            Rc::new(move || {
                let (Some(this), Some(root), Some(title)) = (weak.upgrade(), root.upgrade(), title.upgrade()) else {
                    return;
                };
                let on = this.is_controlling();
                root.set_visible(on);
                if on {
                    let phone = this.ctx.state.with(|d| d.phone_name());
                    title.set_text(&format!("Controlled by {phone}"));
                    set_accessible_label(&root, &format!("{phone} is controlling this computer"), false);
                }
            })
        };
        render();
        let r = Rc::clone(&render);
        let _ = self.observers.add(move || r());
        root.upcast()
    }
}

/// The monitors in the desktop's coordinates.
fn monitors() -> Vec<Monitor> {
    let Some(display) = gdk::Display::default() else { return Vec::new() };
    let all = display.monitors();
    let monitors = (0..all.n_items()).filter_map(|i| all.item(i).and_downcast::<gdk::Monitor>());
    monitors
        .map(|m| {
            let g = m.geometry();
            Monitor { area: Area { x: g.x(), y: g.y(), width: g.width(), height: g.height() }, scale: m.scale() }
        })
        .collect()
}

/// The Settings switch "Allow this phone to control this computer" (off by default). The
/// subtitle reports honestly which input method works here and what is missing.
pub fn remote_pc_row(ctx: &Ctx, service: &Rc<RemotePc>) -> gtk::ListBoxRow {
    const TITLE: &str = "Allow this phone to control this computer";
    const SUBTITLE: &str =
        "Touchpad, keyboard, media keys and a view of this screen from the phone's Remote PC page, over the paired, encrypted link only.";
    let r = crate::ui::settings::SettingRow::new(Some("touch_app"), TITLE, SUBTITLE);
    let sw = crate::ui::settings::row_switch(remote_pc_allowed(&ctx.settings.borrow().extra), TITLE);
    r.set_trailing(&sw);
    r.row.set_activatable(true);
    set_accessible_label(&r.row, TITLE, false);
    {
        let ctx = ctx.clone();
        sw.connect_active_notify(move |s| {
            let v = s.is_active();
            ctx.update_settings(|st| write_remote_pc_allowed(&mut st.extra, v));
        });
    }
    let subtitle = r.subtitle.downgrade();
    let switch = sw.downgrade();
    let weak = Rc::downgrade(service);
    let render = move || {
        let (Some(l), Some(sw), Some(svc)) = (subtitle.upgrade(), switch.upgrade(), weak.upgrade()) else { return };
        let text = if !sw.is_active() {
            SUBTITLE.to_owned()
        } else {
            match svc.probe() {
                None => "Checking which input method works here...".to_owned(),
                Some(p) => match svc.allows.get().settings_text() {
                    Some(text) => text.to_owned(),
                    None => settings_status_text(&p, svc.asks_first()),
                },
            }
        };
        l.set_text(&text);
        l.set_visible(true);
    };
    render();
    let _ = service.observers.add(render);
    r.row
}

/// The Settings subtitle once enabled (pure). `asks`: the desktop keeps no yes.
pub fn settings_status_text(p: &Probe, asks: bool) -> String {
    let missing = missing_text(p, Missing::text);
    let input = p.input.backend.map(|b| {
        let what = if p.one_yes() { "Input and screen view" } else { "Input" };
        let first = if p.desktop.is_some() && asks { ", which asks you first" } else { "" };
        format!("On. {what}: {b}{first}.")
    });
    let notes = (!missing.is_empty()).then_some(missing);
    let screen = match &p.screen {
        _ if p.one_yes() => None,
        // With something else missing there is less to say about what works.
        Ok(Method::Grim(_)) if notes.is_some() => None,
        Ok(m) => Some(format!("Screen view: {}.", m.name())),
        Err(_) => None,
    };
    [input, notes, screen].into_iter().flatten().collect::<Vec<_>>().join(" ")
}

const CSS: &str = r#"
.cg-remote-indicator {
  padding: 4px 4px 4px 6px;
  border-radius: 999px;
  background-color: alpha(@cg_error, 0.10);
  box-shadow: inset 0 1px @cg_rim_soft;
}
.cg-remote-indicator .cg-icon-tile { border-radius: 999px; }
.cg-remote-indicator button.cg-remote-stop-btn { background-color: alpha(@cg_error, 0.16); color: @cg_error; }
.cg-remote-indicator button.cg-remote-stop-btn:hover { background-color: alpha(@cg_error, 0.26); }
"#;

fn install_css() {
    thread_local! {
        static DONE: Cell<bool> = const { Cell::new(false) };
    }
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2);
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_platform::remote_input::InputCaps;
    use std::path::PathBuf;

    fn probe(pointer: bool, keyboard: bool, grim: bool, lock: bool) -> Probe {
        Probe {
            input: InputReport {
                backend: (pointer || keyboard).then_some("Wayland virtual input"),
                caps: InputCaps { pointer, keyboard, unicode_text: keyboard, absolute: pointer },
                detail: String::new(),
            },
            lock: lock.then_some(LockMethod::Logind),
            screen: if grim { Ok(Method::Grim(PathBuf::from("/usr/bin/grim"))) } else { Err(Missing::Grim) },
            desktop: None,
        }
    }

    /// GNOME or KDE without `/dev/uinput`.
    fn by_desktop(screen: Result<Method, Missing>) -> Probe {
        let offer = Offer { pointer: true, keyboard: true, remembers: true };
        Probe { input: offer.report(screen == Ok(Method::Portal)), lock: Some(LockMethod::Logind), screen, desktop: Some(offer) }
    }

    #[test]
    fn gnome_and_kde_need_no_system_file() {
        let p = by_desktop(Ok(Method::Portal));
        let s = build_status(true, true, Some(&p));
        for bit in [caps::POINTER, caps::KEYBOARD, caps::UNICODE_TEXT, caps::ABSOLUTE_POINTER, caps::SCREEN_VIEW] {
            assert_ne!(s.caps & bit, 0, "bit {bit}");
        }
        assert_eq!((s.backend.as_str(), s.detail.as_str()), ("your desktop's remote control", ""));
        assert!(s.backend.len() <= conduit_protocol::remote_pc::MAX_BACKEND_LEN);
        assert_eq!(settings_status_text(&p, true), "On. Input and screen view: your desktop's remote control, which asks you first.");
        assert_eq!(settings_status_text(&p, false), "On. Input and screen view: your desktop's remote control.");
    }

    #[test]
    fn a_missing_screen_view_takes_no_input_away() {
        let p = by_desktop(Err(Missing::PipeWirePlugin));
        assert!(!p.one_yes(), "only the devices are asked for");
        let s = build_status(true, true, Some(&p));
        assert_ne!(s.caps & caps::POINTER, 0);
        assert_eq!(s.caps & (caps::SCREEN_VIEW | caps::ABSOLUTE_POINTER), 0);
        let text = settings_status_text(&p, false);
        assert!(text.starts_with("On. Input: your desktop's remote control. Screen view needs GStreamer"), "{text}");
        assert!(!text.contains("uinput") && !text.contains("ydotool"));

        // On X11 the view works by itself, and there is no picture in the desktop's session to tap on.
        let p = by_desktop(Ok(Method::X11));
        assert!(!p.one_yes());
        assert_eq!(build_status(true, true, Some(&p)).caps & caps::ABSOLUTE_POINTER, 0);
        assert_eq!(settings_status_text(&p, false), "On. Input: your desktop's remote control. Screen view: X11.");
    }

    #[test]
    fn toggle_defaults_off_and_round_trips() {
        let mut extra = serde_json::Map::new();
        assert!(!remote_pc_allowed(&extra));
        extra.insert(KEY_REMOTE_PC_ALLOW.into(), serde_json::Value::String("true".into()));
        assert!(!remote_pc_allowed(&extra));
        write_remote_pc_allowed(&mut extra, true);
        assert!(remote_pc_allowed(&extra));
        write_remote_pc_allowed(&mut extra, false);
        assert!(!remote_pc_allowed(&extra));
    }

    #[test]
    fn status_when_off_offers_nothing() {
        let s = build_status(false, true, Some(&probe(true, true, true, true)));
        assert!(!s.enabled && !s.controlling);
        assert_eq!(s.caps, 0);
        assert!(s.detail.contains("Allow this phone to control this computer"));
    }

    #[test]
    fn status_reports_caps_honestly() {
        let full = build_status(true, true, Some(&probe(true, true, true, true)));
        assert!(full.enabled && full.controlling);
        for bit in [caps::POINTER, caps::KEYBOARD, caps::UNICODE_TEXT, caps::ABSOLUTE_POINTER, caps::SCREEN_VIEW, caps::MEDIA, caps::LOCK] {
            assert_ne!(full.caps & bit, 0, "bit {bit}");
        }
        assert!(full.detail.is_empty());
        let bare = build_status(true, false, Some(&probe(true, true, false, false)));
        assert_eq!(bare.caps & (caps::SCREEN_VIEW | caps::ABSOLUTE_POINTER | caps::LOCK), 0);
        assert!(bare.detail.contains("grim") && bare.detail.contains("screen locker"));
        let none = build_status(true, false, Some(&probe(false, false, false, false)));
        assert_eq!(none.caps & (caps::POINTER | caps::KEYBOARD), 0);
        assert!(none.backend.is_empty());
        let pending = build_status(true, false, None);
        assert!(pending.enabled && pending.caps == 0);
    }

    #[test]
    fn status_detail_fits_the_wire() {
        let mut p = probe(true, true, false, false);
        p.input.detail = "é".repeat(400);
        let s = build_status(true, false, Some(&p));
        assert!(s.detail.len() <= MAX_DETAIL_LEN);
        assert!(s.encode().is_ok());
    }

    #[test]
    fn events_split_and_scale() {
        let (actions, media, lock) = split_events(vec![
            RemoteInput::Move { dx: 2, dy: 3 },
            RemoteInput::Move { dx: -1, dy: 1 },
            RemoteInput::Scroll { dx: 0, dy: 240 },
            RemoteInput::MoveTo { x: 65_535, y: 0 },
            RemoteInput::Key { code: 0, action: PressAction::Tap, mods: 0 },
            RemoteInput::Key { code: 30, action: PressAction::Tap, mods: 1 },
            RemoteInput::Media(MediaAction::VolumeUp),
            RemoteInput::Power(PowerAction::Lock),
        ]);
        assert_eq!(
            actions,
            vec![
                InputAction::Move { dx: 1.0, dy: 4.0 },
                InputAction::Scroll { dx: 0.0, dy: 2.0 },
                InputAction::MoveTo { x: 1.0, y: 0.0 },
                InputAction::Key { code: 30, press: Press::Tap, mods: 1 },
            ]
        );
        assert_eq!(media, vec![MediaKey::VolumeUp]);
        assert!(lock);
    }

    #[test]
    fn settings_text_names_backend_and_gaps() {
        assert_eq!(settings_status_text(&probe(true, true, true, true), false), "On. Input: Wayland virtual input. Screen view: grim.");
        let t = settings_status_text(&probe(true, true, true, false), false);
        assert!(t.starts_with("On. Input: Wayland virtual input.") && t.contains("screen locker"));
        let mut none = probe(false, false, true, true);
        none.input.detail = "No way to control this computer: x.".into();
        assert!(settings_status_text(&none, false).starts_with("No way to control"));
        let mut gnome = probe(true, true, false, true);
        gnome.screen = Ok(Method::Portal);
        gnome.input.detail = "Typing follows US key positions.".into();
        assert_eq!(
            settings_status_text(&gnome, false),
            "On. Input: Wayland virtual input. Typing follows US key positions. Screen view: your desktop's screen sharing, which asks you first."
        );
    }

    #[test]
    fn a_missing_package_is_named_and_fits_the_wire() {
        // GNOME or KDE as it comes: no way in for input, no plugin for pictures.
        let mut p = probe(false, false, false, true);
        p.input.detail = "No way to control this computer: the compositor offers no Wayland virtual-input protocols, /dev/uinput is not writable by you, ydotool is not installed.".into();
        p.screen = Err(Missing::PipeWirePlugin);
        let here = settings_status_text(&p, false);
        for package in ["gst-plugin-pipewire (Arch)", "pipewire-gstreamer (Fedora)", "gstreamer1.0-pipewire (Debian, Ubuntu)"] {
            assert!(here.contains(package), "{package}");
        }
        let there = build_status(true, false, Some(&p));
        assert!(there.detail.ends_with("see Settings in Conduit on the computer."), "{}", there.detail);
        assert!(there.encode().is_ok());
        assert_eq!(there.caps & caps::SCREEN_VIEW, 0);
        // Alone it fits, so the phone names the package, too.
        p.input = probe(true, true, false, true).input;
        assert!(build_status(true, false, Some(&p)).detail.contains("gstreamer1.0-pipewire"));
    }
}
