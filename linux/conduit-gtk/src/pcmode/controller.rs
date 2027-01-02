//! Joins the PC Mode window to everything behind it: the engine that shows the phone's display
//! ([`EmbeddedDisplay`]), the session (`scrcpy_ui::pcmode`), notifications, telemetry and settings.
//!
//! ```text
//! PcMode (phases, windows, phone settings) ─┐                        ┌─> Shell (what is shown)
//! embed::Session (picture, link)            ├─ Controller::refresh ──┤
//! notifications, telemetry, settings       ─┘                        └<─ ShellAction (what is asked)
//! ```
//!
//! The mapping is made of pure functions; [`Controller`] only collects their input. Nothing here logs
//! names, texts or keys.

use super::model::*;
use super::osd::Kind;
use super::quick_more::{scanner, shown_playing, ExtraAction, Extras, Mount, Track, PLAY_PATIENCE};
use super::shell::{Panel, Shell};
use super::time_habits;
use crate::client::error_text;
use crate::embed::{self, Cause, Ended, Input, InputOptions, Session, State};
use crate::features::choices::{self, Choice};
use crate::features::mount::MountStatus;
use crate::features::notifications::{self as notes, NotificationStore};
use crate::scrcpy_ui::pcmode::{self, PcMode};
use crate::state::{Changes, ListenerId};
use crate::ui::Ctx;
use conduit_adb::Serial;
use conduit_ffi::{MediaAction, NotificationItem};
use conduit_mirror::ControlMessage;
use conduit_platform::remote_input::{self, LockMethod};
use conduit_scrcpy::output::VirtualDisplayInfo;
use conduit_scrcpy::pcmode::{DesktopWindowStyle, PcModePhase, Resolution};
use conduit_scrcpy::pcmode_rate::{LinkSample, RateControl};
use conduit_scrcpy::pcmode_session::{DesktopDisplay, DisplayEvent, DisplayEvents, DisplayStart, LocalFuture};
use conduit_scrcpy::tasks::{MediaVolume, PhoneTask};
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// The button a one-time code gets. Phones number a notification's own buttons from zero.
const COPY_CODE: u8 = u8::MAX;
/// How long the reason for an end stays on screen when nobody reacts; the PC Mode page keeps it.
const READ_WHY: Duration = Duration::from_secs(20);
/// A phone switch ends the session itself; this is for the case that it does not. Within the four
/// seconds the engine keeps the display for its owner.
const SWITCH_GRACE: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 3_000 });
/// The phone's switches are read again this long after a change, and once more as long after that: radios take a
/// moment.
const READ_BACK: [Duration; 2] = [Duration::from_millis(700), Duration::from_millis(2_000)];
/// A display that sends nothing at all is shown empty after this long.
const NO_PICTURE: Duration = Duration::from_secs(5);
/// Android lists an attached keyboard a moment after it was attached.
const READ_LAYOUT: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 2_500 });
/// `KEYCODE_BACK`.
const ANDROID_BACK: u32 = 4;

// MARK: Engine

struct Run {
    events: DisplayEvents,
    shown: Option<VirtualDisplayInfo>,
    /// The end was seen; it is reported once the phone is clean.
    ending: bool,
}

/// The phone's desktop display in Conduit's own window: [`embed::Session`] as a [`DesktopDisplay`].
///
/// A lost connection is not an end: the session tries again by itself, and its new display is
/// reported as [`DisplayEvent::Ready`] once more. An end is reported after everything of the engine
/// has left the phone, so the settings restore that follows never races with it.
pub struct EmbeddedDisplay {
    me: Weak<EmbeddedDisplay>,
    session: Rc<Session>,
    /// The display follows the window's size.
    flexible: bool,
    run: RefCell<Option<Run>>,
    watch: Cell<u64>,
}

impl EmbeddedDisplay {
    pub fn new(session: &Rc<Session>, flexible: bool) -> Rc<EmbeddedDisplay> {
        let d = Rc::new_cyclic(|me| EmbeddedDisplay {
            me: me.clone(),
            session: Rc::clone(session),
            flexible,
            run: RefCell::new(None),
            watch: Cell::new(0),
        });
        let weak = d.me.clone();
        d.watch.set(session.connect_changed(move || {
            if let Some(d) = weak.upgrade() {
                d.look();
            }
        }));
        d
    }

    /// Reports what changed since the last look.
    fn look(&self) {
        let mut run = self.run.borrow_mut();
        let Some(run) = run.as_mut().filter(|r| !r.ending) else { return };
        if let State::Ended(why) = self.session.state() {
            run.ending = true;
            return self.end(why);
        }
        let Some(d) = self.session.display() else {
            // The next one is a new display, also if it gets the same id.
            run.shown = None;
            return;
        };
        match run.shown {
            Some(shown) if shown.display_id == d.display_id => {
                let size = self.session.control().filter(|_| self.flexible).and_then(|c| c.video_size());
                let Some(s) = size else { return };
                let now = VirtualDisplayInfo { width: s.width, height: s.height, ..shown };
                if now != shown {
                    run.shown = Some(now);
                    run.events.send(DisplayEvent::Resized(now));
                }
            }
            _ => {
                run.shown = Some(d);
                run.events.send(DisplayEvent::Ready(d));
            }
        }
    }

    fn end(&self, why: Ended) {
        if why == Ended::Stopped {
            return;
        }
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            if why == Ended::PhoneChanged {
                // PC Mode is told to stop as well, and closes its desktop before the display goes.
                glib::timeout_future(SWITCH_GRACE).await;
            }
            let Some(d) = me.upgrade().filter(|d| d.run.borrow().is_some()) else { return };
            let clean = d.session.stop();
            clean.await;
            let run = d.run.borrow_mut().take();
            if let Some(r) = run {
                r.events.send(DisplayEvent::Exited { message: Some(why.message()) });
            }
        });
    }
}

impl Drop for EmbeddedDisplay {
    fn drop(&mut self) {
        self.session.disconnect_changed(self.watch.get());
    }
}

impl DesktopDisplay for EmbeddedDisplay {
    fn start(&self, start: DisplayStart, events: DisplayEvents) -> LocalFuture<'_, Result<(), String>> {
        Box::pin(async move {
            self.session.start(embed::SessionOptions::desktop(&start.options, self.flexible));
            if let State::Ended(why) = self.session.state() {
                return Err(why.message());
            }
            *self.run.borrow_mut() = Some(Run { events, shown: None, ending: false });
            self.look();
            Ok(())
        })
    }

    fn resize(&self, width: u32, height: u32, _dpi: u32) -> bool {
        if self.flexible {
            self.session.resize_display(width, height);
        }
        self.flexible
    }

    fn stop(&self) -> LocalFuture<'_, ()> {
        self.run.borrow_mut().take();
        Box::pin(self.session.stop())
    }

    fn is_embedded(&self) -> bool {
        true
    }
}

// MARK: Mapping

/// The start and stop screen for where the session stands; `None` shows the desktop.
///
/// `over`: it ended by itself (`true` when the desktop had been up) and this is why.
/// `preparing`: Conduit's desktop is not on the phone's display yet.
fn stage(phase: PcModePhase, starting: bool, preparing: bool, link: &State, over: Option<&(bool, String)>) -> Option<Stage> {
    if let Some((ran, why)) = over {
        return Some(if *ran { Stage::Ended(why.clone()) } else { Stage::Failed(why.clone()) });
    }
    match phase {
        PcModePhase::Idle if !starting => Some(Stage::Restoring),
        PcModePhase::Idle | PcModePhase::Preparing => Some(Stage::Preparing),
        PcModePhase::Launching => Some(Stage::CreatingDisplay),
        PcModePhase::Stopping => Some(Stage::Restoring),
        PcModePhase::Running(_) => match link {
            State::Live if preparing => Some(Stage::WaitingForPicture),
            // The user asked for another quality: the picture stays, nothing to explain.
            State::Live | State::Reconnecting(Cause::Restart) => None,
            State::Reconnecting(Cause::Lost) => Some(Stage::Reconnecting),
            State::Idle | State::Starting => Some(Stage::WaitingForPicture),
            State::Ended(_) => Some(Stage::Restoring),
        },
    }
}

/// The phone's display is gone with the connection. While the next one is set up the session still
/// says that it reconnects, but from its first report on that display is in use.
fn is_lost(link: &State, display: Option<VirtualDisplayInfo>) -> bool {
    matches!(link, State::Reconnecting(_)) && display.is_none()
}

fn bounds(b: &conduit_scrcpy::tasks::PixelRect) -> Bounds {
    Bounds { x: b.left, y: b.top, width: b.right - b.left, height: b.bottom - b.top }
}

/// `windows` top first, as the phone lists them.
fn window_list(windows: &[PhoneTask], is_maximized: impl Fn(&PhoneTask) -> bool) -> Vec<WindowInfo> {
    let front = windows.iter().find(|w| w.is_visible).map(|w| w.task_id);
    windows
        .iter()
        .map(|w| WindowInfo {
            id: w.task_id,
            package: w.package().to_owned(),
            title: None,
            focused: front == Some(w.task_id),
            minimized: !w.is_visible,
            maximized: w.is_visible && is_maximized(w),
            bounds: Some(bounds(&w.bounds)),
        })
        .collect()
}

/// One notification. A one-time code is masked in the text, as everywhere else in Conduit, and gets a
/// button that copies it. A hidden one carries no content at all.
fn notification(item: &NotificationItem) -> NotificationEntry {
    let code = notes::otp_for(item);
    let text = |s: &str| match &code {
        _ if item.redacted => String::new(),
        Some(c) => notes::mask_code_in(s, c),
        None => s.to_owned(),
    };
    let copy = code.as_ref().map(|_| NotificationButton { index: COPY_CODE, title: "Copy code".into(), reply: false });
    let own = item
        .actions
        .iter()
        .filter(|a| a.index != COPY_CODE && !item.redacted && !a.title.trim().is_empty())
        .map(|a| NotificationButton { index: a.index, title: a.title.clone(), reply: a.has_reply });
    NotificationEntry {
        key: item.key.clone(),
        package: item.package.clone(),
        app: notes::app_name(item).to_owned(),
        title: text(&item.title),
        text: text(&item.text),
        posted_ms: item.post_time_ms,
        ongoing: item.is_ongoing,
        hidden: item.redacted,
        buttons: copy.into_iter().chain(own).collect(),
    }
}

/// The phone's answer to a read of its switches and levels. A part it could not tell stays as it was.
fn read_quick(old: &QuickState, new: pcmode::QuickState) -> QuickState {
    let level = |v: i32| u32::try_from(v).unwrap_or(0);
    QuickState {
        system: new.system.unwrap_or(old.system),
        volume: new
            .volume
            .map(|v| Level { value: level(v.level), min: level(v.min), max: level(v.max) })
            .or(old.volume),
        brightness: new
            .brightness
            .map(|b| Level { value: b.level, min: conduit_scrcpy::quick::MIN_BRIGHTNESS, max: b.max })
            .or(old.brightness),
        adaptive_brightness: new.brightness.map_or(old.adaptive_brightness, |b| b.auto),
        screen_off: old.screen_off,
        busy: Vec::new(),
    }
}

/// `latency` is that of Conduit's own link.
fn link(serial: Option<&Serial>, live: bool, latency: Option<u64>) -> Link {
    let Some(s) = serial.filter(|_| live) else { return Link::default() };
    let (kind, name) = if s.is_bridge() { (LinkKind::Wifi, "Wi-Fi") } else { (LinkKind::Usb, "Cable") };
    let detail = latency.map_or_else(|| name.to_owned(), |ms| format!("{name}, {ms} ms"));
    Link { kind, detail, latency_ms: latency }
}

/// The next rate sample from the running totals of a connection.
fn sample(last: &mut (u64, u64), received: u64, dropped: u64, delay_ms: f32) -> LinkSample {
    let step = |now: u64, before: u64| u32::try_from(now.saturating_sub(before)).unwrap_or(u32::MAX);
    let lost = step(dropped, last.1);
    let s = LinkSample {
        received: step(received, last.0).saturating_sub(lost),
        dropped: lost,
        // In range: a clamped, finite number of milliseconds.
        delay_ms: if delay_ms.is_finite() { delay_ms.clamp(0.0, 60_000.0) as u32 } else { 0 },
    };
    *last = (received, dropped);
    s
}

/// The paired phone's name. PC Mode also works with a phone on the cable that is not paired yet.
fn phone_name(ctx: &Ctx) -> String {
    ctx.state.with(|d| if d.is_paired() { d.phone_name() } else { "your phone".to_owned() })
}

/// The app in front, for game mode. Phones with an older companion don't say what is a game: then the
/// guess from the name counts.
fn front_app(m: &ShellModel, pc: &PcMode) -> Option<embed::FrontApp> {
    let package = m.windows.iter().find(|w| w.focused)?.package.clone();
    let app = m.apps.iter().find(|a| a.package == package);
    let listed = pc.apps().iter().any(|a| a.package == package && a.is_game);
    let is_game = listed || app.is_some_and(|a| a.category == Category::Games);
    let label = app.map_or_else(|| package.clone(), |a| a.label.clone());
    Some(embed::FrontApp { package, label, is_game })
}

// MARK: Controller

/// One engine session with its input.
struct Screen {
    session: Rc<Session>,
    engine: Rc<EmbeddedDisplay>,
    input: Rc<Input>,
    /// The phone's keyboard layout was compared (once per session).
    layout_read: Cell<bool>,
    watch: u64,
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.session.disconnect_changed(self.watch);
    }
}

struct Rate {
    control: RateControl,
    totals: (u64, u64),
    /// The message that offers a lower rate, and that rate. Once per session, and never by itself: it
    /// makes the phone build a new desktop.
    offered: Option<(u64, u32)>,
}

type Accept = Box<dyn FnOnce()>;

/// PC Mode's window and its session. Owned by [`PcMode`].
pub struct Controller {
    me: Weak<Controller>,
    ctx: Ctx,
    pc: Weak<PcMode>,
    store: Rc<NotificationStore>,
    shell: RefCell<Option<Shell>>,
    screen: RefCell<Option<Screen>>,
    /// The phone's name when the session began: the window says goodbye to that one.
    phone: RefCell<String>,
    /// It ended by itself: whether the desktop had been up, and why it ended.
    over: RefCell<Option<(bool, String)>>,
    message: RefCell<Option<Message>>,
    messages: Cell<u64>,
    question: RefCell<Option<(Question, Accept)>>,
    /// Shown as done before the phone confirms it.
    wishes: RefCell<Wishes>,
    /// The icons of a desktop the user never changed; made once per app list.
    first_icons: RefCell<(u64, Vec<DesktopIcon>)>,
    quick: RefCell<QuickState>,
    /// Switches as asked for, until the phone says the same.
    asked: RefCell<Asked>,
    /// Reads of the phone's switches: the last one asked for, and the last one answered. An answer to an earlier
    /// question no longer counts.
    quick_reads: Cell<(u64, u64)>,
    /// The switches are read every few seconds, for the open panel.
    polling: Cell<bool>,
    /// The levels the keys asked for are being read.
    levels_read: Cell<[bool; 2]>,
    /// How the user's answers to notifications went.
    notes: RefCell<Rc<NoteState>>,
    rate: RefCell<Option<Rate>>,
    apps: RefCell<(u64, Rc<[AppEntry]>)>,
    icons: RefCell<(u64, Rc<HashMap<String, gdk::Texture>>)>,
    notifications: RefCell<Rc<[NotificationEntry]>>,
    /// The next refresh reads the notifications again.
    notifications_stale: Cell<bool>,
    refreshing: Cell<bool>,
    /// Pop these up after the next refresh, when the shell knows them.
    alerts: RefCell<Vec<String>>,
    app_watch: Cell<u64>,
    note_watch: Cell<u64>,
    state_watch: Cell<Option<ListenerId>>,
    mount_watch: Cell<u64>,
    /// Mount or eject was asked for here: a failure is said here too.
    mount_asked: Cell<bool>,
    /// Play or Pause was clicked, and when.
    play_wish: Cell<Option<(bool, Instant)>>,
    close_timer: RefCell<Option<glib::SourceId>>,
    /// The message about another keyboard layout on the phone.
    layout_message: Cell<Option<u64>>,
}

impl Controller {
    /// Opens the window with the start screen. [`Controller::begin`] comes next.
    pub fn open(pc: &Rc<PcMode>, ctx: &Ctx) -> Rc<Controller> {
        let store = Rc::clone(&crate::features::start(ctx).notifications);
        let c = Rc::new_cyclic(|me| Controller {
            me: me.clone(),
            ctx: ctx.clone(),
            pc: Rc::downgrade(pc),
            store,
            shell: RefCell::new(None),
            screen: RefCell::new(None),
            phone: RefCell::new(phone_name(ctx)),
            over: RefCell::new(None),
            message: RefCell::new(None),
            messages: Cell::new(0),
            question: RefCell::new(None),
            wishes: RefCell::default(),
            first_icons: RefCell::new((u64::MAX, Vec::new())),
            quick: RefCell::default(),
            asked: RefCell::default(),
            quick_reads: Cell::new((0, 0)),
            polling: Cell::new(false),
            levels_read: Cell::default(),
            notes: RefCell::default(),
            rate: RefCell::new(None),
            apps: RefCell::new((u64::MAX, Rc::from([]))),
            icons: RefCell::default(),
            notifications: RefCell::new(Rc::from([])),
            notifications_stale: Cell::new(true),
            refreshing: Cell::new(false),
            alerts: RefCell::default(),
            app_watch: Cell::new(0),
            note_watch: Cell::new(0),
            state_watch: Cell::new(None),
            mount_watch: Cell::new(0),
            mount_asked: Cell::new(false),
            play_wish: Cell::new(None),
            close_timer: RefCell::new(None),
            layout_message: Cell::new(None),
        });
        let weak = c.me.clone();
        let actions = ShellActions::new(move |a| {
            if let Some(c) = weak.upgrade() {
                c.act(a);
            }
        });
        let shell = Shell::new(&ctx.app, c.model(pc), actions);
        let content = adw::prelude::AdwApplicationWindowExt::content(shell.window());
        if let Some(over) = content.and_downcast::<gtk::Overlay>() {
            let weak = c.me.clone();
            let read = move || embed::meter::Reading::of(&*weak.upgrade()?.session()?);
            over.add_overlay(&embed::meter::new(ctx, read));
        }
        *c.shell.borrow_mut() = Some(shell.clone());
        c.watch();
        c.watch_pointer(&shell);
        shell.present(pc.settings().style == DesktopWindowStyle::FullScreen, pc.gdk_monitor().as_ref());
        c
    }

    fn watch(&self) {
        let weak = self.me.clone();
        let changed = move || {
            if let Some(c) = weak.upgrade() {
                c.refresh_soon();
            }
        };
        if let Some(s) = crate::scrcpy_ui::existing() {
            self.app_watch.set(s.changed.add(changed.clone()));
        }
        let (weak, linked) = (self.me.clone(), Cell::new(true));
        let state = self.ctx.state.listen(move |d, ch| {
            if ch.contains(Changes::TELEMETRY | Changes::LATENCY | Changes::PHONE_INFO | Changes::SESSION | Changes::SETTINGS) {
                changed();
            }
            let up = d.is_active();
            if !linked.replace(up) && up {
                let weak = weak.clone();
                glib::idle_add_local_once(move || {
                    if let Some(p) = weak.upgrade().and_then(|c| c.pc.upgrade()) {
                        p.link_up();
                    }
                });
            }
        });
        self.state_watch.set(Some(state));
        let weak = self.me.clone();
        self.note_watch.set(self.store.changed.add(move || {
            if let Some(c) = weak.upgrade() {
                c.notifications_stale.set(true);
                c.refresh_soon();
            }
        }));
        let weak = self.me.clone();
        self.mount_watch.set(crate::features::start(&self.ctx).mount.changed.add(move || {
            if let Some(c) = weak.upgrade() {
                c.mount_changed();
            }
        }));
        // Phone alerts show up here while the desktop is up.
        let weak = self.me.clone();
        self.ctx.toasts.set_alert_view(Some(Rc::new(move |item: &NotificationItem| {
            weak.upgrade().is_some_and(|c| c.alert(item))
        })));
        let weak = self.me.clone();
        glib::timeout_add_seconds_local(1, move || match weak.upgrade() {
            Some(c) if c.shell.borrow().is_some() => {
                c.measure();
                glib::ControlFlow::Continue
            }
            _ => glib::ControlFlow::Break,
        });
    }

    /// Layouts wait while a button is down on the display, so they never fight a drag.
    fn watch_pointer(&self, shell: &Shell) {
        let held = |pc: &Weak<PcMode>, down: bool| {
            if let Some(p) = pc.upgrade() {
                p.set_pointer_held(down);
            }
        };
        let events = gtk::EventControllerLegacy::new();
        events.set_propagation_phase(gtk::PropagationPhase::Capture);
        let pc = self.pc.clone();
        events.connect_event(move |_, e| {
            if let Some(down) = pointer_held(e.event_type(), e.modifier_state()) {
                held(&pc, down);
            }
            glib::Propagation::Proceed
        });
        shell.display().add_controller(events);
        let pc = self.pc.clone();
        shell.display().connect_unmap(move |_| held(&pc, false));
    }

    pub(crate) fn shell(&self) -> Option<Shell> {
        self.shell.borrow().clone()
    }

    /// A new start in this window: a fresh engine, and the start screen again.
    pub fn begin(&self) {
        let (Some(pc), Some(shell)) = (self.pc.upgrade(), self.shell()) else { return };
        if let Some(id) = self.close_timer.borrow_mut().take() {
            id.remove();
        }
        self.over.borrow_mut().take();
        self.message.borrow_mut().take();
        *self.rate.borrow_mut() = None;
        *self.phone.borrow_mut() = phone_name(&self.ctx);
        // The old one's controllers leave the display first.
        self.screen.borrow_mut().take();
        let s = pc.settings();
        let session = Session::new(&self.ctx);
        let area = shell.display().downgrade();
        let place = move || area.upgrade().map(|a| a.placement()).unwrap_or_default();
        let input = Input::attach(shell.display(), &session, InputOptions::desktop(s.right_click), place);
        input.take_drops();
        let weak = self.me.clone();
        let watch = session.connect_changed(move || {
            if let Some(c) = weak.upgrade() {
                c.session_changed();
            }
        });
        // It lives as long as the input.
        let weak = self.me.clone();
        input.game().connect_changed(move || {
            if let Some(c) = weak.upgrade() {
                c.refresh_soon();
            }
        });
        let engine = EmbeddedDisplay::new(&session, s.resolution == Resolution::MatchScreen);
        *self.screen.borrow_mut() = Some(Screen { session, engine, input, layout_read: Cell::new(false), watch });
        self.refresh();
    }

    /// The display for `pcmode_session::run`.
    pub fn engine(&self) -> Option<Rc<dyn DesktopDisplay>> {
        self.screen.borrow().as_ref().map(|s| Rc::clone(&s.engine) as Rc<dyn DesktopDisplay>)
    }

    fn game(&self) -> Option<Rc<embed::Game>> {
        self.screen.borrow().as_ref().map(|s| Rc::clone(s.input.game()))
    }

    fn session(&self) -> Option<Rc<Session>> {
        self.screen.borrow().as_ref().map(|s| Rc::clone(&s.session))
    }

    /// The numbers of the running picture.
    pub fn reading(&self) -> Option<embed::meter::Reading> {
        embed::meter::Reading::of(&*self.session()?)
    }

    /// The route the display is on now.
    pub fn serial(&self) -> Option<Serial> {
        self.session().and_then(|s| s.serial())
    }

    /// The display can't be played here, but a scrcpy window may work.
    pub fn needs_scrcpy_window(&self) -> Option<String> {
        match self.session()?.state() {
            State::Ended(Ended::UseScrcpyWindow(why)) => Some(why),
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn picture_stats(&self) -> String {
        self.session().map(|s| format!("{:?} {:?}", s.state(), s.stats())).unwrap_or_default()
    }

    pub fn present(&self) {
        if let Some(s) = self.shell() {
            s.window().present();
        }
    }

    /// The session ended without the user asking for it. Says why; the window closes by itself later.
    pub fn over(&self, ran: bool, why: String) {
        *self.over.borrow_mut() = Some((ran, why));
        self.question.borrow_mut().take();
        self.refresh();
        let me = self.me.clone();
        let id = glib::timeout_add_local_once(READ_WHY, move || {
            let Some(c) = me.upgrade() else { return };
            c.close_timer.borrow_mut().take();
            // Only closes the window: nothing runs any more.
            if let Some(p) = c.pc.upgrade() {
                p.stop();
            }
        });
        if let Some(old) = self.close_timer.borrow_mut().replace(id) {
            old.remove();
        }
    }

    /// Closes the window for good.
    pub fn close(&self) {
        if let Some(id) = self.close_timer.borrow_mut().take() {
            id.remove();
        }
        self.ctx.toasts.set_alert_view(None);
        if let Some(id) = self.state_watch.take() {
            self.ctx.state.unlisten(id);
        }
        self.store.changed.remove(self.note_watch.get());
        crate::features::start(&self.ctx).mount.changed.remove(self.mount_watch.get());
        if let Some(s) = crate::scrcpy_ui::existing() {
            s.changed.remove(self.app_watch.get());
        }
        self.screen.borrow_mut().take();
        let shell = self.shell.borrow_mut().take();
        if let Some(s) = shell {
            s.destroy();
        }
    }

    // MARK: Model

    /// Shows what changed, once per turn of the main loop.
    fn refresh_soon(&self) {
        if self.refreshing.replace(true) {
            return;
        }
        let me = self.me.clone();
        glib::idle_add_local_once(move || {
            if let Some(c) = me.upgrade() {
                c.refresh();
            }
        });
    }

    fn refresh(&self) {
        self.refreshing.set(false);
        let (Some(pc), Some(shell)) = (self.pc.upgrade(), self.shell()) else { return };
        let mut model = self.model(&pc);
        // Its own handle: it may start or stop game mode, which asks for another refresh.
        if let Some(g) = self.game() {
            let front = front_app(&model, &pc);
            let plays = front.as_ref().is_some_and(|f| f.is_game);
            g.set_front_app(front);
            model.game = (plays || g.is_on()).then(|| g.is_on());
        }
        shell.update(model);
        for key in self.alerts.take() {
            shell.pop_up(&key);
        }
    }

    fn model(&self, pc: &PcMode) -> ShellModel {
        let (apps_state, generation) = pc.apps_state();
        if self.apps.borrow().0 != generation {
            let list = pc.apps().iter().map(|a| AppEntry::new(&a.package, &a.label, a.is_system).game(a.is_game)).collect();
            *self.apps.borrow_mut() = (generation, list);
        }
        let icons = pc.icons_generation();
        if self.icons.borrow().0 != icons {
            *self.icons.borrow_mut() = (icons, Rc::new(pc.icons()));
        }
        if self.notifications_stale.replace(false) {
            *self.notifications.borrow_mut() = self.store.sections().0.iter().map(notification).collect();
        }
        self.look_at_notes();
        let viewing = self.shell().is_some_and(|s| s.open_panel() == Some(Panel::Notifications));
        let unread = pc.unread().borrow_mut().count(&self.notifications.borrow(), viewing);
        let state = self.session().map(|s| s.state()).unwrap_or_default();
        let phase = pc.phase();
        let live = matches!(phase, PcModePhase::Running(_)) && state == State::Live;
        let (battery, latency) = self.ctx.state.with(|d| {
            let b = d.telemetry.as_ref().filter(|_| !d.telemetry_stale);
            (b.map(|t| BatteryLevel { percent: t.battery.level_pct, charging: t.battery.is_charging }), d.latency_ms)
        });
        let desk = pc.desktop_prefs();
        let desktop = desk.icons.clone().unwrap_or_else(|| {
            let mut first = self.first_icons.borrow_mut();
            if first.0 != generation {
                *first = (generation, first_icons(&desk.pinned, &self.apps.borrow().1));
            }
            first.1.clone()
        });
        let windows = window_list(&pc.windows(), |w| pc.is_maximized(w));
        let windows = self.wishes.borrow_mut().show(windows, Instant::now());
        // Live is the stream; the first picture still has to come out of the decoder.
        let shown = match self.session() {
            Some(s) if state == State::Live && s.format().is_none() && s.stats().live_for < Some(NO_PICTURE) => State::Starting,
            _ => state,
        };
        let splash = stage(phase, pc.is_starting(), pc.is_preparing(), &shown, self.over.borrow().as_ref());
        ShellModel {
            phone: self.phone.borrow().clone(),
            apps: Rc::clone(&self.apps.borrow().1),
            apps_state,
            icons: Rc::clone(&self.icons.borrow().1),
            pinned: desk.pinned,
            recents: desk.recents,
            windows,
            layout: pc.layout(),
            link: link(self.serial().as_ref(), live, latency),
            battery,
            clock: time_habits::clock(),
            week_start: time_habits::week_start(),
            notifications: Rc::clone(&self.notifications.borrow()),
            notes: Rc::clone(&self.notes.borrow()),
            unread,
            quick: {
                let q = self.quick.borrow();
                let (system, busy) = self.asked.borrow_mut().show(q.system, Instant::now());
                QuickState { system, busy, screen_off: pc.is_screen_off(), ..q.clone() }
            },
            extras: self.extras(desk.auto_tile),
            wallpaper: pc.wallpaper(),
            desktop,
            game: None,
            others: pc.others().iter().map(bounds).collect(),
            splash: splash.map(|stage| Splash { stage, progress: None }),
            message: self.message.borrow().clone(),
            question: self.question.borrow().as_ref().map(|(q, _)| q.clone()),
            capture_keys: desk.capture_keys,
            true_mouse: embed::host::true_mouse(&self.ctx.settings.borrow().extra, true),
            leave_hint: !desk.hint_seen,
        }
    }

    /// Why the notifications may be old, and which reasons on the cards still have one.
    fn look_at_notes(&self) {
        let note = if self.store.needs_access() {
            let text = "Conduit cannot read notifications yet. Allow notification access for Conduit in the phone's settings.";
            Some(text.to_owned())
        } else {
            self.store.not_live()
        };
        let (list, shell) = (self.notifications.borrow(), self.shell());
        let kept = |key: &str| list.iter().any(|n| n.key == key) || shell.as_ref().is_some_and(|s| s.shows_note(key));
        let old = Rc::clone(&self.notes.borrow());
        if note != old.note || old.problems.keys().any(|k| !kept(k)) {
            self.change_notes(|s| {
                s.note = note;
                s.problems.retain(|k, _| kept(k));
            });
        }
    }

    fn change_notes(&self, f: impl FnOnce(&mut NoteState)) {
        f(Rc::make_mut(&mut self.notes.borrow_mut()));
    }

    /// Sends the user's answer to a notification, one at a time. Until its outcome the card waits; what did not
    /// work is said on it, or in a message when it is not on screen.
    fn answer(&self, key: String, send: impl FnOnce(&Rc<NotificationStore>, &str, Box<dyn FnOnce(Option<String>)>), worked: impl FnOnce(&Controller, &str) + 'static) {
        if self.notes.borrow().busy.contains(&key) {
            return;
        }
        self.change_notes(|s| {
            s.busy.push(key.clone());
            s.problems.remove(&key);
        });
        self.refresh_soon();
        let (me, k) = (self.me.clone(), key.clone());
        let done = move |why: Option<String>| {
            let Some(c) = me.upgrade() else { return };
            c.change_notes(|s| s.busy.retain(|b| *b != k));
            match why {
                None => worked(&c, &k),
                Some(why) => {
                    if c.shell().is_none_or(|s| !s.shows_note(&k)) {
                        c.say(&why, MessageKind::Problem, None);
                    }
                    c.change_notes(|s| {
                        s.problems.insert(k, why);
                    });
                }
            }
            c.refresh_soon();
        };
        send(&self.store, &key, Box::new(done));
    }

    fn clear_notifications(&self) {
        if self.notes.borrow().clearing {
            return;
        }
        self.change_notes(|s| (s.clearing, s.clear_problem) = (true, None));
        self.refresh_soon();
        let me = self.me.clone();
        self.store.clear_all_then(move |why| {
            let Some(c) = me.upgrade() else { return };
            c.change_notes(|s| s.clearing = false);
            let open = c.shell().is_some_and(|s| s.open_panel() == Some(Panel::Notifications));
            match why {
                Some(why) if open => c.change_notes(|s| s.clear_problem = Some(why)),
                Some(why) => {
                    c.say(&why, MessageKind::Problem, None);
                }
                None => {}
            }
            c.refresh_soon();
        });
    }

    fn extras(&self, auto_tile: bool) -> Extras {
        let (track, connected) = self.ctx.state.with(|d| {
            let media = d.telemetry.as_ref().filter(|_| !d.telemetry_stale).map(|t| &t.media).filter(|m| m.available);
            // The phone does what was asked for: from now on it is right.
            if media.is_some_and(|m| self.play_wish.get().is_some_and(|(on, _)| on == m.is_playing)) {
                self.play_wish.set(None);
            }
            let track = media.map(|m| Track {
                title: m.title.clone(),
                artist: m.artist.clone(),
                playing: shown_playing(self.play_wish.get(), m.is_playing, Instant::now()),
                can_previous: m.can_prev,
                can_next: m.can_next,
            });
            (track, d.is_active())
        });
        let s = self.ctx.settings.borrow();
        Extras {
            track,
            clipboard_sync: Choice::ClipboardSync.is_on(&s),
            mount: Mount::of(&crate::features::start(&self.ctx).mount.status(), connected),
            auto_tile,
            scanner: scanner(&self.apps.borrow().1),
            alerts: Choice::FloatingAlerts.is_on(&s),
        }
    }

    fn session_changed(&self) {
        let (Some(s), Some(shell)) = (self.session(), self.shell()) else { return };
        if is_lost(&s.state(), s.display()) {
            if let Some(p) = self.pc.upgrade() {
                p.connection_lost();
            }
        }
        shell.set_picture(s.paintable().as_ref());
        if s.state() == State::Live {
            self.read_layout();
        }
        self.refresh_soon();
    }

    // MARK: Keyboard

    /// Once the desktop is up: does the phone read this keyboard as this computer does? The volume and
    /// brightness keys need the phone's levels too.
    fn read_layout(&self) {
        if self.screen.borrow().as_ref().is_none_or(|s| s.layout_read.replace(true)) {
            return;
        }
        let me = self.me.clone();
        glib::timeout_add_local_once(READ_LAYOUT, move || {
            let Some(c) = me.upgrade() else { return };
            let Some(pc) = c.pc.upgrade().filter(|p| matches!(p.phase(), PcModePhase::Running(_))) else { return };
            c.read_quick();
            let me = c.me.clone();
            pc.keyboard_layout(move |phone| {
                let Some(c) = me.upgrade() else { return };
                let here = c.screen.borrow().as_ref().and_then(|s| s.input.layout());
                let differs = here.zip(phone).and_then(|(h, p)| embed::layout::mismatch(h, &p));
                if let Some(text) = differs {
                    c.layout_message.set(Some(c.say(&text, MessageKind::Info, Some("Choose layout"))));
                }
            });
        });
    }

    fn keyboard_settings(&self) {
        let control = self.session().and_then(|s| s.control());
        if control.is_some_and(|c| c.send(ControlMessage::KeyboardSettings)) {
            self.say("Choose the layout of Conduit Keyboard on the phone's own screen", MessageKind::Info, None);
        }
    }

    fn lock(&self) {
        let me = self.me.clone();
        self.ctx.hub.spawn_blocking(
            || {
                let own = remote_input::lock_method();
                let sure = own.is_some();
                remote_input::lock_screen(&own.unwrap_or(LockMethod::Logind)).map(|()| sure)
            },
            move |r| {
                let Some(c) = me.upgrade() else { return };
                match r {
                    Ok(true) => {}
                    // Desktop shells with a lock screen of their own listen to this; nobody else says so.
                    Ok(false) => c.message("Asked your desktop to lock. If nothing happens, it has no screen locker."),
                    Err(e) => c.failed(&format!("Could not lock this computer: {e}")),
                }
            },
        );
    }

    /// Watches whether the stream keeps up, about once a second.
    fn measure(&self) {
        let Some(s) = self.session().filter(|s| s.state() == State::Live) else {
            if let Some(r) = self.rate.borrow_mut().as_mut() {
                // The counters start again with the next connection.
                r.totals = (0, 0);
            }
            return;
        };
        if s.format().is_none() {
            self.refresh_soon();
        }
        let Some(target) = s.options().and_then(|o| o.video_bit_rate) else { return };
        let stats = s.stats();
        let mut rate = self.rate.borrow_mut();
        let rate =
            rate.get_or_insert_with(|| Rate { control: RateControl::new(target), totals: (0, 0), offered: None });
        // Behind is behind, whether the decoder or the link is slow.
        let behind = stats.video.decode_ms.max(s.take_lateness().unwrap_or(0) as f32);
        let sample = sample(&mut rate.totals, stats.engine.video_frames, stats.dropped, behind);
        let next = rate.control.observe(sample, Instant::now()).filter(|n| *n < target);
        if let (Some(next), None) = (next, rate.offered) {
            let text = "The picture can't keep up. A lighter one opens your apps again.";
            rate.offered = Some((self.say(text, MessageKind::Problem, Some("Use a lighter picture")), next));
        }
    }

    // MARK: Messages

    fn say(&self, text: &str, kind: MessageKind, button: Option<&str>) -> u64 {
        let id = self.messages.get() + 1;
        self.messages.set(id);
        *self.message.borrow_mut() =
            Some(Message { id, text: text.to_owned(), kind, button: button.map(str::to_owned) });
        self.refresh_soon();
        id
    }

    /// A short line above the taskbar.
    pub fn message(&self, text: &str) {
        self.say(text, MessageKind::Info, None);
    }

    /// The phone did not do what was asked: what is on screen tells the truth again.
    pub fn failed(&self, text: &str) {
        self.wishes.borrow_mut().clear();
        if let Some(s) = self.shell() {
            s.forget_starting();
        }
        self.say(text, MessageKind::Problem, None);
    }

    /// Shows `id` the way it will be, now.
    fn wish(&self, id: u32, want: Want) {
        self.wishes.borrow_mut().ask(id, want, Instant::now());
        self.refresh_soon();
        // Nothing else may come that shows the phone's own view again.
        let me = self.me.clone();
        glib::timeout_add_local_once(Wishes::KEEP, move || {
            if let Some(c) = me.upgrade() {
                c.refresh_soon();
            }
        });
    }

    fn wish_all(&self, pc: &PcMode, want: Want) {
        for w in pc.windows() {
            self.wish(w.task_id, want);
        }
    }

    /// Asks before `accept` runs.
    pub fn ask(&self, title: &str, body: &str, button: &str, accept: impl FnOnce() + 'static) {
        let q = Question { title: title.into(), body: body.into(), accept: button.into() };
        *self.question.borrow_mut() = Some((q, Box::new(accept)));
        self.refresh_soon();
    }

    pub fn show_panel(&self, p: Panel) {
        if let Some(s) = self.shell() {
            s.show_panel(p);
        }
    }

    /// For the panel's shortcut: opens it, or closes it when it is what the user looks at.
    pub fn toggle_panel(&self, p: Panel) {
        let Some(s) = self.shell() else { return };
        if s.window().is_active() {
            s.toggle_panel(p);
        } else {
            self.present();
            s.show_panel(p);
        }
    }

    /// A shortcut the desktop delivered.
    pub fn run(&self, c: super::keys::Combo) {
        if let Some(s) = self.shell() {
            s.run(c);
        }
    }

    /// A phone alert. `true` when the user sees it here and needs no desktop notification.
    fn alert(&self, item: &NotificationItem) -> bool {
        let Some(shell) = self.shell() else { return false };
        if shell.model().splash.is_some() || !shell.window().is_mapped() {
            return false;
        }
        // The store takes it in after this call.
        self.alerts.borrow_mut().push(item.key.clone());
        self.notifications_stale.set(true);
        self.refresh_soon();
        shell.window().is_active()
    }

    // MARK: Quick Settings

    /// Reads the phone's switches and levels.
    fn read_quick(&self) {
        let Some(pc) = self.pc.upgrade() else { return };
        let read = self.next_read();
        let me = self.me.clone();
        pc.quick_state(move |q| {
            let Some(c) = me.upgrade() else { return };
            let next = read_quick(&c.quick.borrow(), q.clone());
            if let Some(b) = q.brightness {
                c.quick.borrow_mut().adaptive_brightness = b.auto;
            }
            if let Some(s) = q.system.filter(|_| c.counts(read)) {
                c.switches_are(s);
            }
            for (k, l) in [(Kind::Volume, q.volume.and(next.volume)), (Kind::Brightness, q.brightness.and(next.brightness))] {
                if let Some(l) = l {
                    c.level_is(k, l, false);
                }
            }
            c.refresh_soon();
        });
    }

    fn next_read(&self) -> u64 {
        let (asked, answered) = self.quick_reads.get();
        self.quick_reads.set((asked + 1, answered));
        asked + 1
    }

    /// Whether the answer to `read` is newer than what is known.
    fn counts(&self, read: u64) -> bool {
        let (asked, answered) = self.quick_reads.get();
        if read > answered {
            self.quick_reads.set((asked, read));
        }
        read > answered
    }

    fn switches_are(&self, s: SystemState) {
        self.asked.borrow_mut().answered(&s);
        self.quick.borrow_mut().system = s;
        self.refresh_soon();
    }

    /// Reads the switches alone. `done`: whether the phone answered.
    fn read_switches(&self, done: impl FnOnce(bool) + 'static) {
        let Some(pc) = self.pc.upgrade() else { return done(false) };
        let read = self.next_read();
        let me = self.me.clone();
        pc.system_state(move |s| {
            if let (Some(c), Some(s)) = (me.upgrade(), s) {
                if c.counts(read) {
                    c.switches_are(s);
                }
            }
            done(s.is_some());
        });
    }

    fn quick_open(&self) -> bool {
        self.shell().is_some_and(|s| s.open_panel() == Some(Panel::Quick))
    }

    /// Quick Settings opened: everything is read now, and the switches again and again while it is open.
    fn quick_opened(&self) {
        self.read_quick();
        if self.polling.replace(true) {
            return;
        }
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            let mut failures = 0;
            loop {
                glib::timeout_future(poll_after(failures)).await;
                let Some(c) = me.upgrade() else { return };
                if !c.quick_open() {
                    c.polling.set(false);
                    return;
                }
                let (tell, told) = tokio::sync::oneshot::channel();
                c.read_switches(move |ok| {
                    let _ = tell.send(ok);
                });
                drop(c);
                failures = if told.await.unwrap_or(false) { 0 } else { failures + 1 };
            }
        });
    }

    /// A switch was changed: the open panel asks the phone how they stand, twice.
    pub fn quick_changed(&self) {
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            for wait in READ_BACK {
                glib::timeout_future(wait).await;
                let Some(c) = me.upgrade().filter(|c| c.quick_open()) else { return };
                c.read_switches(|_| {});
            }
        });
    }

    /// `t` is being set: shown as asked for until the phone says the same.
    pub fn asked(&self, t: SystemToggle, on: bool) {
        self.asked.borrow_mut().toggle(t, on, Instant::now());
        self.show_asked();
    }

    fn show_asked(&self) {
        self.refresh_soon();
        // Nothing else may come that shows the phone's own state again.
        let me = self.me.clone();
        glib::timeout_add_local_once(Asked::KEEP, move || {
            if let Some(c) = me.upgrade() {
                c.refresh_soon();
            }
        });
    }

    /// The change of a switch (`None`: the ringer) did not happen.
    pub fn asked_failed(&self, what: Option<SystemToggle>) {
        match what {
            Some(t) => self.asked.borrow_mut().forget(t),
            None => self.asked.borrow_mut().forget_ringer(),
        }
        self.refresh_soon();
    }

    /// The switches as the panel shows them.
    fn shown_switches(&self) -> SystemState {
        self.asked.borrow_mut().show(self.quick.borrow().system, Instant::now()).0
    }

    /// The phone told a level (`settled`: after it was asked to change it).
    fn level_is(&self, k: Kind, l: Level, settled: bool) {
        self.set_level(k, l);
        // Not under a borrow: a key pressed meanwhile sets the next level from here.
        let shown = self.shell().map_or(l, |s| s.level_answered(k, l, settled));
        self.set_level(k, shown);
        self.refresh_soon();
    }

    fn set_level(&self, k: Kind, l: Level) {
        let mut q = self.quick.borrow_mut();
        match k {
            Kind::Volume => q.volume = Some(l),
            Kind::Brightness => q.brightness = Some(l),
        }
    }

    /// A key needs the phone's level first.
    fn read_level(&self, pc: &PcMode, k: Kind) {
        let mut reading = self.levels_read.get();
        if std::mem::replace(&mut reading[k as usize], true) {
            return;
        }
        self.levels_read.set(reading);
        let me = self.me.clone();
        pc.read_level(k == Kind::Volume, move |q| {
            let Some(c) = me.upgrade() else { return };
            let mut reading = c.levels_read.get();
            reading[k as usize] = false;
            c.levels_read.set(reading);
            let known = q.volume.is_some() || q.brightness.is_some();
            let next = read_quick(&c.quick.borrow(), q);
            c.quick.borrow_mut().adaptive_brightness = next.adaptive_brightness;
            match if k == Kind::Volume { next.volume } else { next.brightness }.filter(|_| known) {
                Some(l) => c.level_is(k, l, false),
                None => {
                    if let Some(s) = c.shell() {
                        s.level_failed(k);
                    }
                    let what = if k == Kind::Volume { "volume" } else { "brightness" };
                    c.say(&format!("Couldn't read the phone's {what}"), MessageKind::Problem, None);
                }
            }
        });
    }

    /// The phone did not take a level: nothing is known about it until it is read again.
    pub fn level_failed(&self, volume: bool) {
        if let Some(s) = self.shell() {
            s.level_failed(if volume { Kind::Volume } else { Kind::Brightness });
        }
        self.read_quick();
    }

    /// What the phone made of the last volume asked for: it may keep it lower (a volume limit).
    pub fn volume_is(&self, v: MediaVolume) {
        let now = read_quick(&self.quick.borrow(), pcmode::QuickState { volume: Some(v), ..Default::default() }).volume;
        if let Some(l) = now {
            self.level_is(Kind::Volume, l, true);
        }
    }

    /// The phone took this brightness.
    pub fn brightness_is(&self, value: u32) {
        let known = self.quick.borrow().brightness;
        if let Some(l) = known {
            self.level_is(Kind::Brightness, Level { value, ..l }, true);
        }
    }

    fn extra(&self, pc: &PcMode, a: ExtraAction) {
        match a {
            ExtraAction::PlayPause => {
                let phone = self.ctx.state.with(|d| d.telemetry.as_ref().is_some_and(|t| t.media.is_playing));
                let on = !shown_playing(self.play_wish.get(), phone, Instant::now());
                self.play_wish.set(Some((on, Instant::now())));
                self.refresh_soon();
                let me = self.me.clone();
                glib::timeout_add_local_once(PLAY_PATIENCE, move || {
                    if let Some(c) = me.upgrade() {
                        c.refresh_soon();
                    }
                });
                self.media(if on { MediaAction::Play } else { MediaAction::Pause });
            }
            ExtraAction::Previous => self.media(MediaAction::Prev),
            ExtraAction::Next => self.media(MediaAction::Next),
            ExtraAction::Mount => {
                let mount = Rc::clone(&crate::features::start(&self.ctx).mount);
                self.mount_asked.set(true);
                match mount.status() {
                    MountStatus::Mounted(_) => mount.unmount_by_user(),
                    MountStatus::Unmounted => mount.mount(),
                    MountStatus::Mounting | MountStatus::Unmounting => {}
                }
            }
            ExtraAction::AutoTile => pc.set_auto_tile(!pc.desktop_prefs().auto_tile),
            ExtraAction::Toggle(c) => choices::toggle(&self.ctx, c),
        }
    }

    fn media(&self, action: MediaAction) {
        let me = self.me.clone();
        self.ctx.hub.call(
            move |c| async move { c.media_control(action).await },
            move |r| {
                let (Some(c), Err(e)) = (me.upgrade(), r) else { return };
                c.play_wish.set(None);
                c.say(&format!("Media control didn't reach the phone: {}", error_text(&e)), MessageKind::Problem, None);
            },
        );
    }

    fn mount_changed(&self) {
        let mount = &crate::features::start(&self.ctx).mount;
        if !matches!(mount.status(), MountStatus::Mounting | MountStatus::Unmounting) && self.mount_asked.replace(false) {
            if let Some(why) = mount.error() {
                self.say(&why, MessageKind::Problem, None);
            }
        }
        self.refresh_soon();
    }

    // MARK: Actions

    fn act(&self, a: ShellAction) {
        let Some(pc) = self.pc.upgrade() else { return };
        let window = |id: u32| pc.windows().into_iter().find(|w| w.task_id == id);
        let on = |id: u32, f: fn(&PcMode, &PhoneTask)| {
            if let Some(w) = window(id) {
                f(&pc, &w);
            }
        };
        match a {
            ShellAction::Launch(package) => {
                let open = pc.windows().iter().find(|w| w.package() == package).map(|w| w.task_id);
                if let Some(id) = open {
                    self.wish(id, Want::Front);
                }
                pc.launch_app(&package);
            }
            ShellAction::Focus(id) => {
                self.wish(id, Want::Front);
                on(id, PcMode::focus);
            }
            ShellAction::Minimize(id) => {
                self.wish(id, Want::Hidden);
                on(id, PcMode::minimize);
            }
            ShellAction::Close(id) => {
                self.wish(id, Want::Gone);
                on(id, PcMode::close);
            }
            ShellAction::Maximize(id) => on(id, PcMode::maximize),
            ShellAction::Restore(id) => on(id, PcMode::restore_size),
            ShellAction::Snap(id, side) => {
                if let Some(w) = window(id) {
                    pc.snap(&w, side);
                }
            }
            ShellAction::CloseAll => {
                self.wish_all(&pc, Want::Gone);
                pc.close_all_windows();
            }
            ShellAction::ShowDesktop => {
                self.wish_all(&pc, Want::Hidden);
                pc.show_desktop();
            }
            // The display's own channel is there at once; adb starts a program on the phone first.
            ShellAction::Back => match self.session().filter(|s| s.state() == State::Live).and_then(|s| s.control()) {
                Some(c) if c.tap_key(ANDROID_BACK, 0) => pc.refresh_soon(),
                _ => pc.back(),
            },
            ShellAction::SetDesktop(icons) => pc.set_desktop_icons(icons),
            ShellAction::SetLayout(l) => pc.set_layout(l),
            ShellAction::TogglePin(package) => pc.toggle_pin(&package),
            ShellAction::LoadApps => {
                pc.load_apps();
                self.refresh_soon();
            }
            ShellAction::ReadQuick => self.quick_opened(),
            ShellAction::ReadLevel(k) => self.read_level(&pc, k),
            ShellAction::Toggle(t) => {
                if let Some(on) = self.shown_switches().get(t) {
                    pc.set_toggle(t, !on);
                }
            }
            ShellAction::ToggleScreen => pc.toggle_screen_off(),
            ShellAction::CycleRinger => {
                if let Some(now) = self.shown_switches().ringer {
                    self.asked.borrow_mut().ringer(now.next(), Instant::now());
                    self.show_asked();
                }
                pc.cycle_ringer();
            }
            ShellAction::Extra(a) => self.extra(&pc, a),
            ShellAction::SetVolume(level) => {
                if let Some(v) = &mut self.quick.borrow_mut().volume {
                    v.value = level;
                }
                pc.set_volume_level(level);
            }
            ShellAction::SetBrightness(level) => {
                let set = {
                    let mut q = self.quick.borrow_mut();
                    q.adaptive_brightness = false;
                    q.brightness.as_mut().map(|b| {
                        b.value = level;
                        b.max
                    })
                };
                if let Some(max) = set {
                    pc.set_brightness(level, max);
                }
            }
            ShellAction::Screenshot => pc.screenshot(),
            ShellAction::Press(key) => {
                if let Some(c) = self.session().and_then(|s| s.control()) {
                    c.tap_key(key, 0);
                }
            }
            ShellAction::Lock => self.lock(),
            ShellAction::KeyboardLayout => self.keyboard_settings(),
            ShellAction::SetWallpaper(w) => pc.set_wallpaper(w),
            ShellAction::SetCapture(on) => pc.set_capture_keys(on),
            ShellAction::GameMode => {
                if let Some(g) = self.game() {
                    g.toggle();
                }
            }
            ShellAction::SetTrueMouse(on) => embed::host::set_true_mouse(&self.ctx, true, on),
            ShellAction::Captured(_) | ShellAction::Fullscreen(_) => {}
            ShellAction::OpenNotification(key) => {
                let from = self.notifications.borrow().iter().find(|n| n.key == key).map(|n| (n.package.clone(), n.app.clone()));
                if let Some((p, app)) = from {
                    pc.open_from_notification(p, app);
                }
            }
            ShellAction::DismissNotification(key) => self.answer(key, |s, k, done| s.dismiss_then(k, done), |_, _| {}),
            ShellAction::NotificationButton(key, COPY_CODE) => self.copy_code(&key),
            ShellAction::NotificationButton(key, index) => {
                self.answer(key, move |s, k, done| s.invoke_then(k, index, done), |_, _| {});
            }
            // The phone takes the first reply action of the notification.
            ShellAction::ReplyNotification(key, _, text) => {
                self.answer(key, move |s, k, done| s.reply_then(k, text, done), |c, k| {
                    if let Some(s) = c.shell() {
                        s.reply_sent(k);
                    }
                    c.say("Reply sent", MessageKind::Done, None);
                });
            }
            ShellAction::ClearNotifications => self.clear_notifications(),
            ShellAction::SeenNotifications => {
                self.change_notes(|s| s.clear_problem = None);
                self.refresh_soon();
            }
            ShellAction::MessageButton(id) if self.layout_message.get() == Some(id) => {
                self.layout_message.set(None);
                self.keyboard_settings();
            }
            ShellAction::MessageButton(id) => self.lighter(id),
            ShellAction::Answer(yes) => {
                let asked = self.question.borrow_mut().take();
                self.refresh();
                if let (Some((_, accept)), true) = (asked, yes) {
                    accept();
                }
            }
            ShellAction::HintSeen => pc.set_hint_seen(),
            ShellAction::OpenConduit => self.open_conduit(),
            ShellAction::Exit => pc.stop(),
            ShellAction::Retry => pc.start(),
            ShellAction::Resized(s) => {
                pc.set_view(s.width, s.height, s.scale);
                if let Some(session) = self.session() {
                    // Now, or as soon as the display is there.
                    session.resize_display(s.width, s.height);
                }
            }
        }
    }

    fn copy_code(&self, key: &str) {
        let (alerting, quiet) = self.store.sections();
        let code = alerting.iter().chain(&quiet).find(|i| i.key == key).and_then(notes::otp_for);
        if let Some(code) = code {
            self.store.copy_code(&code);
            self.say("Code copied", MessageKind::Done, None);
        }
    }

    fn lighter(&self, id: u64) {
        let offered = self.rate.borrow().as_ref().and_then(|r| r.offered).filter(|(at, _)| *at == id);
        let (Some((_, rate)), Some(s)) = (offered, self.session()) else { return };
        self.message.borrow_mut().take();
        if let Some(o) = s.options() {
            s.set_quality(embed::Quality { bit_rate: Some(rate), ..embed::Quality::of(&o) });
        }
    }

    /// Conduit's main window. Hyprland keeps it behind a full screen window.
    fn open_conduit(&self) {
        if crate::scrcpy_ui::floating::is_hyprland() {
            if let Some(s) = self.shell() {
                s.window().set_fullscreened(false);
            }
        }
        self.ctx.app.activate();
    }
}

/// Whether this event says that a button (or finger) is down on the display; `None` when it says
/// nothing about it. A release that went to another window shows in the next movement.
fn pointer_held(event: gdk::EventType, state: gdk::ModifierType) -> Option<bool> {
    use gdk::{EventType as T, ModifierType as M};
    match event {
        T::ButtonPress | T::TouchBegin => Some(true),
        T::ButtonRelease | T::TouchEnd | T::TouchCancel | T::GrabBroken => Some(false),
        T::MotionNotify | T::EnterNotify if !state.intersects(M::BUTTON1_MASK | M::BUTTON2_MASK | M::BUTTON3_MASK) => {
            Some(false)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_scrcpy::tasks::PixelRect;

    #[test]
    fn the_screen_says_where_the_session_stands() {
        let up = PcModePhase::Running(VirtualDisplayInfo { width: 1280, height: 720, dpi: 160, display_id: 7 });
        let at = |phase, link: State| stage(phase, false, false, &link, None);
        assert_eq!(stage(PcModePhase::Idle, true, false, &State::Idle, None), Some(Stage::Preparing));
        assert_eq!(at(PcModePhase::Preparing, State::Idle), Some(Stage::Preparing));
        assert_eq!(at(PcModePhase::Launching, State::Starting), Some(Stage::CreatingDisplay));
        assert_eq!(at(up, State::Starting), Some(Stage::WaitingForPicture));
        assert_eq!(at(up, State::Live), None);
        // The last picture stays, with a word about it only when it was not the user's wish.
        assert_eq!(at(up, State::Reconnecting(Cause::Restart)), None);
        assert_eq!(at(up, State::Reconnecting(Cause::Lost)), Some(Stage::Reconnecting));
        // From the end of the display to the closed window: the phone is being put back.
        assert_eq!(at(up, State::Ended(Ended::Disconnected)), Some(Stage::Restoring));
        assert_eq!(at(PcModePhase::Stopping, State::Live), Some(Stage::Restoring));
        assert_eq!(at(PcModePhase::Idle, State::Ended(Ended::Stopped)), Some(Stage::Restoring));
        let why = |ran| Some((ran, "Why.".to_owned()));
        let over = |ran| stage(PcModePhase::Idle, false, false, &State::Idle, why(ran).as_ref());
        assert_eq!(over(true), Some(Stage::Ended("Why.".into())));
        assert_eq!(over(false), Some(Stage::Failed("Why.".into())));
    }

    #[test]
    fn a_connection_is_lost_once() {
        let next = VirtualDisplayInfo { width: 1280, height: 720, dpi: 160, display_id: 8 };
        assert!(is_lost(&State::Reconnecting(Cause::Lost), None) && is_lost(&State::Reconnecting(Cause::Restart), None));
        // The new display is in use before its picture is live.
        assert!(!is_lost(&State::Reconnecting(Cause::Lost), Some(next)));
        assert!(!is_lost(&State::Live, Some(next)) && !is_lost(&State::Starting, None));
    }

    #[test]
    fn windows_keep_their_order_and_one_has_the_focus() {
        let task = |id: u32, visible| PhoneTask {
            task_id: id,
            root_task_id: id,
            display_id: 7,
            component: format!("com.example.app{id}/.Main"),
            bounds: PixelRect::new(10, 20, 110, 220).expect("rect"),
            is_visible: visible,
            z_order: id,
            windowing_mode: None,
            root_activity_type: None,
        };
        let w = window_list(&[task(1, false), task(2, true), task(3, true)], |t| t.task_id != 2);
        assert_eq!(w.iter().map(|w| w.id).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(w.iter().filter(|w| w.focused).map(|w| w.id).collect::<Vec<_>>(), [2]);
        assert!(w[0].minimized && !w[0].maximized, "a minimized window is not maximized");
        assert!(!w[1].maximized && w[2].maximized);
        assert_eq!(w[1].package, "com.example.app2");
        assert_eq!(w[1].bounds, Some(Bounds { x: 10, y: 20, width: 100, height: 200 }));
        assert!(window_list(&[task(1, false)], |_| false).iter().all(|w| !w.focused));
    }

    fn item() -> NotificationItem {
        NotificationItem {
            key: "k".into(),
            package: "p".into(),
            app_label: "A".into(),
            post_time_ms: 5,
            is_ongoing: false,
            is_silent: false,
            is_call: false,
            live: None,
            is_sensitive: false,
            redacted: false,
            title: "Bank".into(),
            text: "Your code is 123456".into(),
            otp: Some("123456".into()),
            actions: vec![],
        }
    }

    #[test]
    fn a_code_is_never_on_screen() {
        let n = notification(&item());
        assert!(!n.text.contains("123456") && !n.title.contains("123456") && n.text.starts_with("Your code"));
        assert_eq!(n.buttons.iter().map(|b| b.index).collect::<Vec<_>>(), [COPY_CODE]);
        let hidden = notification(&NotificationItem { redacted: true, otp: None, ..item() });
        assert!(hidden.hidden && hidden.title.is_empty() && hidden.text.is_empty() && hidden.buttons.is_empty());
        let plain = notification(&NotificationItem { otp: None, text: "Hello".into(), ..item() });
        assert_eq!((plain.text.as_str(), plain.buttons.len()), ("Hello", 0));
    }

    #[test]
    fn what_the_phone_does_not_tell_stays() {
        let old = QuickState {
            volume: Some(Level { value: 3, min: 0, max: 15 }),
            brightness: Some(Level { value: 90, min: 1, max: 255 }),
            adaptive_brightness: true,
            screen_off: true,
            ..QuickState::default()
        };
        let same = read_quick(&old, pcmode::QuickState { system: None, volume: None, brightness: None });
        assert_eq!((same.volume, same.brightness, same.adaptive_brightness, same.screen_off), (old.volume, old.brightness, true, true));
        let brightness = conduit_scrcpy::quick::Brightness { level: 120, max: 255, auto: false };
        let new = read_quick(&old, pcmode::QuickState { system: None, volume: None, brightness: Some(brightness) });
        assert_eq!(new.brightness.map(|b| b.value), Some(120));
        assert!(!new.adaptive_brightness);
    }

    #[test]
    fn the_link_is_named_only_while_it_works() {
        let usb = Serial::parse("PHONE1").expect("usb");
        let bridge = Serial::bridge(40_001).expect("bridge");
        assert_eq!(link(Some(&usb), true, Some(4)), Link { kind: LinkKind::Usb, detail: "Cable, 4 ms".into(), latency_ms: Some(4) });
        assert_eq!(link(Some(&bridge), true, None).kind, LinkKind::Wifi);
        assert_eq!(link(Some(&usb), false, Some(4)), Link::default());
        assert_eq!(link(None, true, None), Link::default());
    }

    #[test]
    fn a_sample_is_what_happened_since_the_last_one() {
        let mut last = (0, 0);
        assert_eq!(sample(&mut last, 60, 0, 8.4), LinkSample { received: 60, dropped: 0, delay_ms: 8 });
        assert_eq!(sample(&mut last, 100, 10, 8.0), LinkSample { received: 30, dropped: 10, delay_ms: 8 });
        // The counters started again with a new connection.
        assert_eq!(sample(&mut last, 5, 0, f32::NAN), LinkSample { received: 0, dropped: 0, delay_ms: 0 });
        assert_eq!(sample(&mut last, 65, 0, 1.0).received, 60);
    }

    #[test]
    fn a_button_that_went_up_elsewhere_is_noticed() {
        use gdk::{EventType as T, ModifierType as M};
        assert_eq!(pointer_held(T::ButtonPress, M::empty()), Some(true));
        assert_eq!(pointer_held(T::ButtonRelease, M::BUTTON1_MASK), Some(false));
        assert_eq!(pointer_held(T::MotionNotify, M::BUTTON1_MASK), None, "a drag goes on");
        assert_eq!(pointer_held(T::MotionNotify, M::SHIFT_MASK), Some(false));
        assert_eq!(pointer_held(T::Scroll, M::empty()), None);
    }
}
