//! scrcpy-driven features of the GTK app: Mirror, App Windows, Camera (webcam sink and
//! recording), Wireless scrcpy over the encrypted ADB bridge, and PC Mode with its taskbar.
//! Ports `ScrcpySessionManager.swift`'s app-side role, `CameraController`,
//! `CameraRecordingController`, `AppWindowController`, `WirelessScrcpyController` and
//! `PcModeController` / `PcModeTaskbarController` / `PcModeTilingController`.
//!
//! [`Scrcpy`] is one per process (`get`), created the first time a section asks for it. It owns
//! the `conduit_scrcpy::SessionManager` (one process per `SessionKey`), forwards its events to the
//! GLib main loop, and fans them out to the controllers. Every session targets the paired phone
//! only: the USB serial from the core's adb watcher, else the verified `127.0.0.1:<port>` bridge
//! serial (route priority USB > bridge). There is no other source of serials.
//!
//! Public entry points for other sections: [`open_app_window`], [`close_app_window`],
//! [`is_app_window_open`], [`toggle_mirror`] (also the `app.mirror-toggle` action).
//!
//! Privacy: logs carry session kinds, pids and statuses only (never package names, file names
//! or phone output).

pub mod camera;
pub mod camera_aspect;
pub mod floating;
pub mod mirror_prefs;
pub mod pc_sizes;
pub mod pcmode;
pub mod prefs;
pub mod quit;
pub mod recording;
pub mod taskbar;
pub mod tasks;
pub mod wireless;

use crate::client::HubEvent;
use crate::embed::PanelNews;
use crate::features::calls::sound as call_sound;
use crate::features::phone_sound::{self, SoundUse};
use crate::state::Changes;
use crate::ui::Ctx;
use conduit_adb::Serial;
use conduit_scrcpy::config::{route, window_title};
use conduit_scrcpy::guard::FreeformSettingsGuard;
use conduit_scrcpy::quick::PhoneQuickActions;
use conduit_scrcpy::{
    arguments, encoder, ScrcpyConfig, ScrcpyMode, SessionEvent, SessionKey, SessionManager,
};
use gtk::glib;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

/// Journal file of the freeform settings guard (phone serial + two integers, mode 0600).
pub const JOURNAL_FILE: &str = "pc-mode-journal.json";

thread_local! {
    static SCRCPY: RefCell<Option<Rc<Scrcpy>>> = const { RefCell::new(None) };
}

/// The process-wide controller; created and wired on first use.
pub fn get(ctx: &Ctx) -> Rc<Scrcpy> {
    if let Some(s) = SCRCPY.with(|s| s.borrow().clone()) {
        return s;
    }
    let s = Scrcpy::new(ctx);
    SCRCPY.with(|slot| *slot.borrow_mut() = Some(Rc::clone(&s)));
    s.install();
    s.changed.add(phone_sound::poke);
    s.changed.add(call_sound::poke);
    s
}

/// The controller if something already created it (does not create one).
pub fn existing() -> Option<Rc<Scrcpy>> {
    SCRCPY.with(|s| s.borrow().clone())
}

/// Opens `package` in its own scrcpy window on a new virtual display (App Windows). `label` is the
/// app's name for the window title. Errors are shown as toasts.
#[allow(dead_code)] // public API for the Apps section and shortcuts
pub fn open_app_window(ctx: &Ctx, package: &str, label: &str) {
    // The floating, phone-sized path (Hyprland placement) the Apps page uses.
    crate::features::start(ctx)
        .app_windows
        .open_window(package, label, crate::features::app_windows::Orientation::Portrait);
}

/// Closes the App Window of `package`, if open.
#[allow(dead_code)] // public API for the Apps section and shortcuts
pub fn close_app_window(ctx: &Ctx, package: &str) {
    get(ctx).stop(SessionKey::App(package.to_owned()));
}

#[allow(dead_code)] // public API for the Apps section and shortcuts
pub fn is_app_window_open(ctx: &Ctx, package: &str) -> bool {
    get(ctx).is_running(&SessionKey::App(package.to_owned()))
}

/// Starts or stops the mirror (in the app or in a scrcpy window, see [`crate::mirror`]).
#[allow(dead_code)] // public API for the Apps section and shortcuts
pub fn toggle_mirror(ctx: &Ctx) {
    get(ctx).toggle_mirror();
}

/// Main-thread change listeners (views re-read the controllers when called).
type Listener = Rc<dyn Fn()>;

#[derive(Default)]
pub struct Listeners {
    list: RefCell<Vec<(u64, Listener)>>,
    next: Cell<u64>,
}

impl Listeners {
    pub fn add(&self, f: impl Fn() + 'static) -> u64 {
        let id = self.next.get() + 1;
        self.next.set(id);
        self.list.borrow_mut().push((id, Rc::new(f)));
        id
    }

    pub fn remove(&self, id: u64) {
        self.list.borrow_mut().retain(|(i, _)| *i != id);
    }

    pub fn emit(&self) {
        let fs: Vec<Listener> = self.list.borrow().iter().map(|(_, f)| Rc::clone(f)).collect();
        for f in fs {
            f();
        }
    }
}

/// Where a session streams from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamRoute {
    Usb,
    Bridge,
    /// The in-app view: H.264 over the encrypted Conduit tunnel (Wi-Fi or USB), no scrcpy.
    Tunnel,
}

impl StreamRoute {
    pub fn of(serial: &Serial) -> StreamRoute {
        if serial.is_bridge() {
            StreamRoute::Bridge
        } else {
            StreamRoute::Usb
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            StreamRoute::Usb => "cable",
            StreamRoute::Bridge => "encrypted Wi-Fi",
            StreamRoute::Tunnel => "the basic view",
        }
    }
}

/// Sort key for [`Scrcpy::sessions`].
fn session_order(k: &SessionKey) -> (u8, String) {
    match k {
        SessionKey::Screen => (0, String::new()),
        SessionKey::Desktop => (1, String::new()),
        SessionKey::Camera => (2, String::new()),
        SessionKey::App(p) => (3, p.clone()),
    }
}

/// The phone a new session targets: USB first, then the verified bridge. `None` means "no
/// phone": never a fallback to plain adb or another device.
pub fn pick_target(usb: Option<Serial>, bridge: Option<Serial>) -> Option<Serial> {
    usb.or(bridge.filter(Serial::is_bridge))
}

const NO_SCRCPY: &str =
    "This copy of Conduit came without a part this needs (scrcpy). Conduit's downloads for this system have it.";

pub struct Scrcpy {
    pub ctx: Ctx,
    me: Weak<Scrcpy>,
    manager: RefCell<Option<(PathBuf, Option<PathBuf>, SessionManager)>>,
    guard: RefCell<Option<Arc<FreeformSettingsGuard>>>,
    quick: RefCell<Option<Arc<PhoneQuickActions>>>,
    /// Sessions this app started and that have not exited, with the serial they target.
    running: RefCell<HashMap<SessionKey, Serial>>,
    /// What each window does with the phone's sound, from its launch until it is told to stop.
    sounds: RefCell<HashMap<SessionKey, SoundUse>>,
    /// Why a session ended on its own (window closed, phone gone, launch failed), per kind.
    exits: RefCell<HashMap<SessionKey, String>>,
    /// Told the process of a window's next start, when it starts again by itself.
    restarts: RefCell<HashMap<SessionKey, Rc<dyn Fn(u32)>>>,
    pub changed: Listeners,
    /// The in-app viewer's change hook is installed (once).
    video_hooked: Cell<bool>,
    pub wireless: Rc<wireless::Wireless>,
    pub camera: Rc<camera::Camera>,
    pub pcmode: Rc<pcmode::PcMode>,
}

impl Scrcpy {
    fn new(ctx: &Ctx) -> Rc<Scrcpy> {
        Rc::new_cyclic(|me: &Weak<Scrcpy>| Scrcpy {
            ctx: ctx.clone(),
            me: me.clone(),
            manager: RefCell::new(None),
            guard: RefCell::new(None),
            quick: RefCell::new(None),
            running: RefCell::new(HashMap::new()),
            sounds: RefCell::default(),
            exits: RefCell::new(HashMap::new()),
            restarts: RefCell::default(),
            changed: Listeners::default(),
            video_hooked: Cell::new(false),
            wireless: wireless::Wireless::new(ctx, me.clone()),
            camera: camera::Camera::new(ctx, me.clone()),
            pcmode: pcmode::PcMode::new(ctx, me.clone()),
        })
    }

    fn install(self: &Rc<Self>) {
        // The tray's Mirror command and any shortcut.
        let weak = Rc::downgrade(self);
        let action = gtk::gio::SimpleAction::new("mirror-toggle", None);
        action.connect_activate(move |_, _| {
            if let Some(s) = weak.upgrade() {
                s.toggle_mirror();
            }
        });
        self.ctx.app.add_action(&action);
        crate::features::flashlight::follow_camera(self);
        crate::features::surfaces::follow(self);

        // Client lifecycle for the bridge subscription.
        let weak = Rc::downgrade(self);
        self.ctx.hub.subscribe(move |ev: &HubEvent| {
            if let Some(s) = weak.upgrade() {
                if let HubEvent::ClientChanged(alive) = ev {
                    s.wireless.client_changed(*alive);
                }
            }
        });

        // Tunnel, USB and adb changes: the bridge reconciles, PC Mode replays a pending journal.
        let weak = Rc::downgrade(self);
        let first_adb = Cell::new(true);
        self.ctx.state.listen(move |d, ch| {
            let Some(s) = weak.upgrade() else { return };
            if ch.contains(Changes::SESSION | Changes::USB | Changes::CAPS) {
                let wifi_host = match &d.session.route {
                    conduit_ffi::ActiveRoute::Wifi { host, .. } if d.is_active() => Some(host.clone()),
                    _ => None,
                };
                let usb = d.usb_serial().and_then(|u| Serial::parse(u).ok());
                let peer_known = d.session.peer.is_some();
                let active = d.is_active();
                let s2 = Rc::clone(&s);
                // Deferred: listeners must not re-enter AppState.
                glib::idle_add_local_once(move || {
                    s2.wireless.update(active, wifi_host, usb, peer_known);
                    s2.pcmode.recover_if_needed();
                    crate::mirror::recover_panel(&s2.ctx);
                    s2.changed.emit();
                });
            }
            if first_adb.get() && s.ctx.adb().is_some() {
                first_adb.set(false);
                let s2 = Rc::clone(&s);
                glib::idle_add_local_once(move || {
                    s2.wireless.cleanup_stale_entry();
                    s2.pcmode.check_pending();
                    crate::mirror::recover_panel(&s2.ctx);
                });
            }
        });

        self.wireless.start_timer();
    }

    // ---- Shared handles ---------------------------------------------------------------------

    /// The session manager for the current scrcpy and adb paths. A path change takes effect once
    /// no session runs.
    fn manager(&self) -> Option<SessionManager> {
        let scrcpy = self.ctx.scrcpy_program()?;
        let adb = self.ctx.adb().map(|a| a.path().as_path().to_path_buf());
        let mut slot = self.manager.borrow_mut();
        if let Some((p, a, m)) = slot.as_ref() {
            if (*p == scrcpy && *a == adb) || m.has_active_sessions() {
                return Some(m.clone());
            }
        }
        // The server that came with this scrcpy: in an AppImage its built-in path is not reliable.
        let server = scrcpy.parent().and_then(|bin| bin.parent()).map(|d| d.join("share/scrcpy/scrcpy-server"));
        let m = SessionManager::with_paths(scrcpy.clone(), adb.clone(), server.filter(|p| p.is_file()));
        self.pump(&m);
        *slot = Some((scrcpy, adb, m.clone()));
        Some(m)
    }

    /// Forwards the manager's broadcast events to the main loop.
    fn pump(&self, m: &SessionManager) {
        let mut rx = m.subscribe();
        let (tx, arx) = async_channel::unbounded::<SessionEvent>();
        self.ctx.hub.runtime().spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        if tx.send(ev).await.is_err() {
                            break;
                        }
                    }
                    Err(RecvError::Lagged(n)) => log::warn!("scrcpy events: {n} dropped"),
                    Err(RecvError::Closed) => break,
                }
            }
        });
        let weak = self.me.clone();
        glib::spawn_future_local(async move {
            while let Ok(ev) = arx.recv().await {
                let Some(s) = weak.upgrade() else { break };
                s.on_event(ev);
            }
        });
    }

    /// The freeform settings guard (one per app; shared by PC Mode and Screen Off).
    pub fn guard(&self) -> Option<Arc<FreeformSettingsGuard>> {
        if let Some(g) = self.guard.borrow().as_ref() {
            return Some(Arc::clone(g));
        }
        let adb = self.ctx.adb()?;
        let path = match conduit_platform::paths::data_dir() {
            Ok(dir) => dir.join(JOURNAL_FILE),
            Err(e) => {
                log::warn!("no data folder for the PC Mode recovery journal ({e})");
                return None;
            }
        };
        let g = Arc::new(FreeformSettingsGuard::new(adb, path));
        *self.guard.borrow_mut() = Some(Arc::clone(&g));
        Some(g)
    }

    pub fn quick(&self) -> Option<Arc<PhoneQuickActions>> {
        if let Some(q) = self.quick.borrow().as_ref() {
            return Some(Arc::clone(q));
        }
        let q = Arc::new(PhoneQuickActions::new(self.ctx.adb()?, self.guard()?));
        *self.quick.borrow_mut() = Some(Arc::clone(&q));
        Some(q)
    }

    /// The phone a new session targets (USB > bridge), or `None`. Before a pairing only one that can't be paired
    /// until somebody types its PIN.
    pub fn stream_target(&self) -> Option<Serial> {
        let on_cable = self.ctx.phone_serial().or_else(crate::auto_pair::phone_behind_its_pin);
        pick_target(on_cable, self.wireless.bridge_serial())
    }

    /// Why no window of scrcpy's own (App windows, the camera) can start right now, for the UI.
    pub fn scrcpy_blocker(&self) -> Option<String> {
        if self.ctx.scrcpy_program().is_none() {
            return Some(NO_SCRCPY.into());
        }
        self.blocker()
    }

    /// Why no session can start right now, for the UI; `None` when one can. The mirror and PC Mode do
    /// without an installed scrcpy.
    pub fn blocker(&self) -> Option<String> {
        if self.ctx.scrcpy_program().is_none() && !conduit_mirror::ServerInstall::has_own() {
            return Some(NO_SCRCPY.into());
        }
        if self.ctx.adb().is_none() {
            return Some("adb is not installed (android-tools on Arch and Fedora, adb on Ubuntu).".into());
        }
        if self.stream_target().is_none() {
            return Some(format!("{}.", self.wireless.status().route_hint().trim_end_matches('…')));
        }
        None
    }

    pub fn is_running(&self, key: &SessionKey) -> bool {
        self.running.borrow().contains_key(key)
    }

    /// The sessions this app started that are still running, with their route, in a stable
    /// order (Screen, Desktop, Camera, then App Windows by package).
    pub fn sessions(&self) -> Vec<(SessionKey, StreamRoute)> {
        let mut v: Vec<(SessionKey, StreamRoute)> =
            self.running.borrow().iter().map(|(k, s)| (k.clone(), StreamRoute::of(s))).collect();
        v.sort_by_key(|(k, _)| session_order(k));
        v
    }

    pub fn sound_uses(&self) -> Vec<SoundUse> {
        self.sounds.borrow().values().copied().collect()
    }

    fn sound_over(&self, key: &SessionKey) {
        if self.sounds.borrow_mut().remove(key).is_some() {
            phone_sound::poke();
        }
    }

    /// Anything streams from the phone: scrcpy's windows, Conduit's own Mirror, PC Mode and camera, the
    /// phone's sound, and a call's.
    pub fn anything_streams(&self) -> bool {
        !self.running.borrow().is_empty() || crate::embed::activity().0 || phone_sound::activity().0 || call_sound::activity().0
    }

    /// The virtual display of `key`'s running scrcpy window.
    pub fn display_of(&self, key: &SessionKey) -> Option<u32> {
        let manager = self.manager.borrow().as_ref().map(|(_, _, m)| m.clone())?;
        manager.virtual_display(key).map(|d| d.display_id)
    }

    /// The last unexpected end of `key`'s session, until the next start.
    pub fn exit_message(&self, key: &SessionKey) -> Option<String> {
        self.exits.borrow().get(key).cloned()
    }

    /// `opened` places `key`'s window, whose process is `pid`; again when it starts again by itself.
    pub fn opened(&self, key: SessionKey, pid: u32, opened: impl Fn(u32) + 'static) {
        opened(pid);
        if self.is_running(&key) {
            self.restarts.borrow_mut().insert(key, Rc::new(opened));
        }
    }

    /// Starts `config` under `key` on `serial`, tuned for its route. `done` gets the pid or a
    /// message for the user.
    pub fn start_session(
        &self,
        key: SessionKey,
        config: ScrcpyConfig,
        serial: Serial,
        done: impl FnOnce(Result<u32, String>) + 'static,
    ) {
        let Some(m) = self.manager() else {
            return done(Err(NO_SCRCPY.into()));
        };
        let r = route::for_serial(Some(serial.as_str()), conduit_scrcpy::wireless::is_bridge_serial);
        // Every stream plays all of the phone's sound: a second one would be heard as an echo. Over the bridge
        // the sound always has its own: beside the picture in one connection it stutters more.
        let asked = config.forwards_phone_sound();
        let config = if r == route::Route::Bridge || phone_sound::has_its_own_stream() {
            config.without_phone_sound()
        } else {
            config
        };
        let sound = SoundUse::of(asked, config.forwards_phone_sound());
        let mut config = route::apply(&config, r);
        config.serial = Some(serial.as_str().to_owned());
        let argv = match arguments(&config) {
            Ok(a) => a,
            Err(e) => return done(Err(format!("Invalid scrcpy options: {e}"))),
        };
        let sdk = self.phone_sdk();
        if let Some(why) = conduit_scrcpy::needs::problem(&key, conduit_scrcpy::needs::asks_for_display(&argv), sdk) {
            return done(Err(why.to_owned()));
        }
        let argv = crate::embed::software_encoder(&self.ctx)
            .and_then(|name| encoder::apply(&argv, &name, key.has_own_display()))
            .unwrap_or(argv);
        self.exits.borrow_mut().remove(&key);
        // One that is open already keeps what it has.
        self.sounds.borrow_mut().entry(key.clone()).or_insert(sound);
        phone_sound::poke();
        let weak = self.me.clone();
        let k = key.clone();
        let target = serial.clone();
        let manager = m.clone();
        let generation = self.ctx.hub.generation();
        self.ctx.hub.spawn(
            async move { m.start(k, argv, &target).await },
            move |r| {
                let Some(s) = weak.upgrade() else { return };
                match r {
                    // Another phone became the active one while scrcpy started on this one.
                    Ok(pid) if s.ctx.hub.generation() != generation => {
                        if manager.pid(&key) == Some(pid) {
                            s.stop(key);
                        }
                        done(Err("Conduit switched to another phone.".into()));
                    }
                    Ok(pid) => {
                        // A process that already exited (its event came first) is not recorded.
                        if manager.pid(&key) == Some(pid) {
                            s.running.borrow_mut().insert(key, serial);
                        }
                        s.sessions_changed();
                        done(Ok(pid));
                    }
                    Err(e) => {
                        if !manager.is_running(&key) {
                            s.sound_over(&key);
                        }
                        log::warn!("scrcpy {} did not start", key.kind());
                        done(Err(e.to_string()));
                    }
                }
            },
        );
    }

    /// Stops `key` (SIGINT, then TERM, then KILL); `done` runs once the process is gone.
    pub fn stop_then(&self, key: SessionKey, done: impl FnOnce(conduit_scrcpy::StopOutcome) + 'static) {
        let Some(m) = self.manager.borrow().as_ref().map(|(_, _, m)| m.clone()) else {
            return done(conduit_scrcpy::StopOutcome::NotRunning);
        };
        self.sound_over(&key);
        self.ctx.hub.spawn(async move { m.stop(&key).await }, done);
    }

    pub fn stop(&self, key: SessionKey) {
        self.stop_then(key, |_| {});
    }

    /// The active phone is about to change: everything that runs on it ends. Nothing here is
    /// usable for a new session afterwards; the returned future (`None`: nothing was running)
    /// resolves once the phone's settings are back and its bridge is closed, at most ten seconds
    /// later. The caller keeps the phone's client until then.
    pub fn leave_phone(&self) -> Option<impl std::future::Future<Output = ()> + 'static> {
        self.exits.borrow_mut().clear();
        let bridge = self.wireless.phone_leaving();
        let serials: Vec<Serial> = self.running.borrow().values().cloned().collect();
        for (key, _) in self.sessions() {
            // PC Mode closes its desktop before its scrcpy.
            if key != SessionKey::Desktop {
                self.stop(key);
            }
        }
        let pc_mode = self.pcmode.phase() != conduit_scrcpy::pcmode::PcModePhase::Idle;
        self.pcmode.stop();
        let embedded = crate::embed::leave_phone();
        let sound = phone_sound::leave_phone();
        let call = call_sound::leave_phone();
        let lit = crate::mirror::panel_lit();
        let nothing_embedded = embedded.is_none() && sound.is_none() && call.is_none() && lit.is_none();
        if serials.is_empty() && !pc_mode && bridge.is_none() && nothing_embedded {
            return None;
        }
        let s = self.me.upgrade()?;
        Some(async move {
            for _ in 0..200 {
                let streaming = s.running.borrow().values().any(|v| serials.contains(v));
                if !streaming && (!pc_mode || s.pcmode.phase() == conduit_scrcpy::pcmode::PcModePhase::Idle) {
                    break;
                }
                glib::timeout_future(Duration::from_millis(50)).await;
            }
            if let Some(embedded) = embedded {
                embedded.await;
            }
            if let Some(sound) = sound {
                sound.await;
            }
            if let Some(call) = call {
                call.await;
            }
            if let Some(lit) = lit {
                lit.await;
            }
            if let Some((serial, client)) = bridge {
                s.wireless.close_left_bridge(serial, client).await;
            }
        })
    }

    fn on_event(&self, ev: SessionEvent) {
        match ev {
            SessionEvent::Started { .. } => {}
            SessionEvent::InputRefused => crate::embed::host::tell_input_refused(&self.ctx),
            SessionEvent::Panel { key, on } => {
                if key == SessionKey::Screen {
                    crate::mirror::window_panel(&self.ctx, PanelNews::Switched { on });
                }
            }
            SessionEvent::SoftwareEncoder { key, name } => {
                let pid = self.manager.borrow().as_ref().and_then(|(_, _, m)| m.pid(&key));
                match name {
                    None => crate::embed::set_software_encoder(&self.ctx, None),
                    // Closed meanwhile: maybe because another phone is in use now.
                    Some(name) => {
                        let Some(pid) = pid else { return };
                        crate::embed::set_software_encoder(&self.ctx, Some(&name));
                        let opened = self.restarts.borrow().get(&key).cloned();
                        if let Some(opened) = opened {
                            opened(pid);
                        }
                    }
                }
            }
            SessionEvent::DisplayId { key, info } => {
                match &key {
                    SessionKey::Desktop => self.pcmode.display_ready(info),
                    SessionKey::App(package) => {
                        let serial = self.running.borrow().get(&key).cloned();
                        if let Some(serial) = serial {
                            crate::features::start(&self.ctx).app_windows.display_ready(package, info.display_id, serial);
                        }
                    }
                    _ => {}
                }
            }
            SessionEvent::Exited { key, code, requested, summary } => {
                // A newer process under the same key is up or launching: this is the exit of the
                // one it replaced (a camera relaunch), already accounted for.
                let current = self.manager.borrow().as_ref().map(|(_, _, m)| m.clone());
                if current.is_some_and(|m| m.is_running(&key)) {
                    return;
                }
                let serial = self.running.borrow_mut().remove(&key);
                self.restarts.borrow_mut().remove(&key);
                self.sound_over(&key);
                if let (SessionKey::App(package), false) = (&key, requested) {
                    crate::features::start(&self.ctx).app_windows.ended(package, code, summary.as_deref());
                }
                if !requested {
                    let why = summary
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| format!("The window closed: {s}"))
                        .unwrap_or_else(|| match code {
                            Some(0) => "The window was closed.".to_owned(),
                            Some(c) => format!("The window closed with an error ({c})."),
                            None => "The window was closed from outside.".to_owned(),
                        });
                    if code != Some(0) {
                        self.exits.borrow_mut().insert(key.clone(), why);
                    }
                }
                match &key {
                    SessionKey::Screen => self.mirror_ended(serial),
                    SessionKey::Camera => self.camera.session_exited(requested, code),
                    SessionKey::Desktop => self.pcmode.session_exited(requested),
                    SessionKey::App(_) => {}
                }
                self.sessions_changed();
            }
        }
    }

    /// Route hold while any session streams over the bridge; activity for idle auto-disarm.
    pub(crate) fn sessions_changed(&self) {
        let embedded = crate::embed::activity();
        let (sound, call) = (phone_sound::activity(), call_sound::activity());
        let bridged = self.running.borrow().values().any(Serial::is_bridge) || embedded.1 || sound.1 || call.1;
        self.ctx.hub.set_route_hold(bridged);
        self.wireless.scrcpy_activity(self.anything_streams());
        self.changed.emit();
    }

    // ---- Mirror -----------------------------------------------------------------------------

    /// The phone's screen is shown, in the app or in a scrcpy window.
    pub fn mirror_running(&self) -> bool {
        self.is_running(&SessionKey::Screen) || crate::mirror::is_screen_running()
    }

    /// Mirror click: stops whatever mirror is live, else starts one where [`crate::mirror`] says.
    pub fn toggle_mirror(&self) {
        crate::mirror::toggle_screen(&self.ctx);
    }

    /// What the camera's route choice depends on, read now.
    /// The Android API level of the phone in use, while it is known.
    pub fn phone_sdk(&self) -> Option<u32> {
        self.ctx.state.with(|d| d.session.peer.as_ref().map(|p| p.sdk_int))
    }

    pub fn route_inputs(&self) -> crate::wireless_video::RouteInputs {
        let tunnel_active = self.ctx.state.with(|d| d.is_active());
        let st = self.ctx.settings.borrow();
        crate::wireless_video::RouteInputs {
            tunnel_active,
            built_in: crate::wireless_video::BUILT_IN,
            scrcpy_blocker: self.scrcpy_blocker(),
            camera_prefer_scrcpy: prefs::camera_prefers_scrcpy(&st.extra)
                && self.phone_sdk().is_none_or(|v| v >= conduit_scrcpy::needs::CAMERA),
        }
    }

    /// The in-app (H.264 over the tunnel) viewer, created on first use. Its coarse state changes
    /// (phase, kind) are re-emitted as [`Scrcpy::changed`] so the Mirror page follows.
    pub fn wireless_video(&self) -> Rc<crate::wireless_video::WirelessVideo> {
        let v = crate::wireless_video::get(&self.ctx);
        if !self.video_hooked.replace(true) {
            // A route for adb (cable plugged in, bridge armed) gives the in-app mirror control.
            let wv = Rc::downgrade(&v);
            self.changed.add(move || {
                if let Some(v) = wv.upgrade() {
                    if v.is_active(conduit_ffi::WirelessStreamKind::Mirror) {
                        let v = Rc::clone(&v);
                        glib::idle_add_local_once(move || v.ensure_adb_input());
                    }
                }
            });
            let weak = self.me.clone();
            let wv = Rc::downgrade(&v);
            let last = RefCell::new(None);
            v.connect_changed(move || {
                let (Some(s), Some(v)) = (weak.upgrade(), wv.upgrade()) else { return };
                let sig = Some((v.phase(), v.kind(), v.status_line(), v.camera_state().0, v.is_recording()));
                if *last.borrow() != sig {
                    *last.borrow_mut() = sig;
                    // Deferred: the controller may be mid-update.
                    let s = Rc::clone(&s);
                    glib::idle_add_local_once(move || s.changed.emit());
                }
            });
        }
        v
    }

    /// The camera shows in the app: it does already, or its route is the encrypted link.
    pub fn camera_in_app(&self) -> bool {
        crate::mirror::shaped_camera_on()
            || crate::wireless_video::existing().is_some_and(|v| v.is_active(conduit_ffi::WirelessStreamKind::Camera))
            || crate::wireless_video::camera_pick(&self.route_inputs()) == crate::wireless_video::Pick::InApp
    }

    /// The mirror in scrcpy's own window.
    pub fn start_mirror(&self) {
        if let Some(why) = self.scrcpy_blocker() {
            self.ctx.toast(&why);
            return;
        }
        let Some(serial) = self.stream_target() else { return };
        let mut options = prefs::mirror_options(&self.ctx.settings.borrow());
        // The phone's true aspect, scaled to fit the monitor height (not a tile, not full screen).
        let aspect = prefs::phone_aspect(&self.ctx.settings.borrow().extra);
        let size = self.phone_window_size(aspect);
        options.window_size = Some(size);
        let on_top = options.always_on_top;
        let config = ScrcpyConfig::new(ScrcpyMode::Screen(options)).with_title(window_title::MIRROR);
        let (ctx, weak, phone) = (self.ctx.clone(), self.me.clone(), serial.clone());
        self.start_session(SessionKey::Screen, config, serial, move |r| match r {
            Ok(pid) => {
                let Some(s) = weak.upgrade() else { return };
                s.opened(SessionKey::Screen, pid, move |pid| {
                    if weak.upgrade().is_some_and(|s| s.is_running(&SessionKey::Screen)) {
                        crate::mirror::window_panel(&ctx, PanelNews::Started(phone.clone()));
                    }
                    let c = ctx.clone();
                    float_scrcpy_window_then(&ctx, window_title::MIRROR, pid, Some(size), aspect, move || {
                        if on_top {
                            crate::mirror::keep_on_top(&c, window_title::MIRROR, pid);
                        }
                    });
                });
            }
            Err(e) => ctx.toast(&format!("Mirror did not start: {e}")),
        });
        self.changed.emit();
    }

    /// A phone-shaped window size for content of `aspect` on the main window's monitor.
    pub fn phone_window_size(&self, aspect: f64) -> (i32, i32) {
        let anchor: Option<gtk::Widget> = self.ctx.window().map(|w| w.upcast());
        floating::fit_window(aspect, 0, floating::monitor_area(anchor.as_ref()))
    }

    /// The phone's screen comes back on if Screen Off was used while mirroring, and is lit.
    fn mirror_ended(&self, serial: Option<Serial>) {
        let Some(serial) = serial else { return };
        let quick = self.quick.borrow().clone();
        let on = self.ctx.hub.run(async move {
            match quick {
                Some(q) => q.mirror_session_changed(&serial, false).await.is_ok(),
                None => true,
            }
        });
        crate::mirror::window_panel(
            &self.ctx,
            PanelNews::Ended(Box::pin(async move {
                if on.await == Some(false) {
                    log::warn!("phone screen did not come back on after the mirror closed");
                }
            })),
        );
    }

    // ---- Quit -------------------------------------------------------------------------------

    /// SIGINT for every scrcpy (recordings finalize), PC Mode's phone settings put back, the bridge
    /// closed. Synchronous, bounded: runs at `GApplication::shutdown` after the main loop ended,
    /// and before the client is shut down.
    pub fn shutdown_now(&self) {
        self.pcmode.close_taskbar();
        let manager = self.manager.borrow().as_ref().map(|(_, _, m)| m.clone());
        if let Some(m) = &manager {
            m.interrupt_all_now();
        }
        crate::mirror::light_for_quit(&self.ctx);
        let restore = self.pcmode.quit_restore_target().and_then(|serial| Some((self.guard()?, serial)));
        let (serial, client) = self.wireless.take_for_quit();
        let bridge = quit::Bridge { adb: self.ctx.adb(), serial, client };
        let recordings = crate::mirror::finish_recordings();
        let embedded = crate::embed::stop_for_quit();
        let (sound, call) = (phone_sound::stop_for_quit(), call_sound::stop_for_quit());
        let stop = async move {
            tokio::join!(recordings, embedded, sound, call);
            if let Some(m) = manager {
                m.stop_all().await;
            }
        };
        self.ctx.hub.runtime().block_on(quit::wind_down(quit::LIMITS, stop, restore, bridge));
    }
}

/// On Hyprland, floats the scrcpy window titled `title` of `pid` once it maps, at `size` (or a
/// fit for `aspect`), centred. Elsewhere the scrcpy size flags already applied.
pub fn float_scrcpy_window(ctx: &Ctx, title: &str, pid: u32, size: Option<(i32, i32)>, aspect: f64) {
    float_scrcpy_window_then(ctx, title, pid, size, aspect, || {});
}

/// `then` runs once the window floats.
fn float_scrcpy_window_then(
    ctx: &Ctx,
    title: &str,
    pid: u32,
    size: Option<(i32, i32)>,
    aspect: f64,
    then: impl FnOnce() + 'static,
) {
    if !floating::is_hyprland() {
        return;
    }
    let title = title.to_owned();
    ctx.hub.spawn(
        async move { floating::float_on_hyprland(title, Some(pid), size, aspect, 0, Duration::from_secs(10)).await },
        |placed| {
            if placed {
                then();
            } else {
                log::info!("scrcpy window was not floated (not found in time)");
            }
        },
    );
}

/// Runs `then` once PC Mode has ended and the phone is put back (ten seconds at most); right away
/// when it does not run.
pub fn leave_pc_mode_then(then: impl FnOnce() + 'static) {
    match existing().filter(|s| s.pcmode.is_busy()) {
        Some(s) => s.pcmode.quit_then(then),
        None => then(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_wins_over_the_bridge_and_nothing_else_is_used() {
        let usb = Serial::parse("10AD5F1E2B").ok();
        let bridge = Serial::bridge(40001).ok();
        assert!(usb.is_some() && bridge.is_some());
        assert_eq!(pick_target(usb.clone(), bridge.clone()), usb);
        assert_eq!(pick_target(None, bridge.clone()), bridge);
        assert_eq!(pick_target(None, None), None);
        // A USB serial passed as "bridge" is never used.
        assert_eq!(pick_target(None, usb), None);
    }

    #[test]
    fn routes_label_the_link() {
        let usb = Serial::parse("10AD5F1E2B").expect("usb");
        let bridge = Serial::bridge(40001).expect("bridge");
        assert_eq!(StreamRoute::of(&usb), StreamRoute::Usb);
        assert_eq!(StreamRoute::of(&bridge), StreamRoute::Bridge);
        assert!(StreamRoute::Bridge.label().contains("encrypted"));
    }

    #[test]
    fn listeners_add_emit_remove() {
        let l = Listeners::default();
        let hits = Rc::new(Cell::new(0));
        let h = Rc::clone(&hits);
        let id = l.add(move || h.set(h.get() + 1));
        l.emit();
        l.emit();
        l.remove(id);
        l.emit();
        assert_eq!(hits.get(), 2);
    }
}
