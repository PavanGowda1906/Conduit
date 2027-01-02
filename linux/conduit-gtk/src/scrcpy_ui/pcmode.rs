//! PC Mode (port of PcModeController.swift, PcModeTilingController.swift and the Quick Settings
//! half of PcModeTaskbarController.swift): a scrcpy virtual display sized for the chosen monitor,
//! with Conduit's desktop as its home and apps as freeform windows.
//!
//! Lifecycle: `Idle → Preparing` (the freeform settings guard journals the phone's own values
//! under `paths::data_dir()` and writes the PC Mode ones, each read back) `→ Launching` (the
//! display is created; at most 20 s) `→ Running` (the desktop is started as the display's home,
//! the window list is read about once a second, the taskbar window opens) `→ Stopping → Idle`
//! (desktop closed, display gone, settings put back). One task per session runs it all
//! (`conduit_scrcpy::pcmode_session`); this module is its host.
//!
//! The desktop is shown by [`crate::pcmode::Controller`]: one window with the picture, the taskbar
//! and every panel, fed by Conduit's own engine. Only when that engine cannot be used here (a
//! scrcpy version it does not know, no decoder) does a scrcpy window ([`display::ExternalDisplay`])
//! with a simple taskbar take its place, and the user is told why once.
//!
//! The journal is also replayed after an unexpected exit, at quit, and on the next start after a
//! crash (`recover_if_needed`, at most every 30 s while a phone is reachable). A restore that did
//! not finish is shown with a Restore Now action, never discarded (R-31).
//!
//! Window actions reach the phone one at a time in click order, through one queue per session
//! (`conduit_scrcpy::pcmode_queue`); stopping drops what is still queued (R-32). Layouts inside
//! the display are decided by `conduit_scrcpy::phone_tiler`. Nothing here logs package names or
//! phone output.
//!
//! Desktop tiling (`tiling`, Hyprland only): with the scrcpy window, the chosen layout also places
//! that window and the App Windows on the Linux desktop; dragging one of them switches the layout
//! to Floating. PC Mode's own window is never placed. Without Hyprland the layout applies inside the PC Mode display only and
//! the desktop says why.
//!
//! A lost connection keeps the session: the engine makes a new display when the phone is back, over
//! whatever route it finds, and the apps that were open are opened again on it.

use super::tasks::{batch_result, error_text, new_packages, DesktopSetup, Frames, TaskClient};
use super::{prefs, taskbar, Scrcpy};
use crate::ui::Ctx;
use conduit_adb::Serial;
use conduit_ffi::AppInfo;
use conduit_scrcpy::config::{route, DesktopOptions, ImePolicy, KeyboardMode, MouseMode, VideoCodec, WindowFrame};
use conduit_scrcpy::error::PhoneError;
use conduit_scrcpy::guard::FreeformSettingsGuard;
use conduit_scrcpy::output::VirtualDisplayInfo;
use conduit_scrcpy::keyboard_layout::PhoneLayout;
use conduit_scrcpy::pcmode::{
    planner, DesktopDisplayPlan, LogicalRect, Oversize, PcModeEvent, PcModePhase, PcModeSettings, Resolution,
    ScreenGeometry, SettingsRestoreOutcome,
};
use conduit_scrcpy::pcmode_queue::{within, ActionQueue, ActionSlot};
use conduit_scrcpy::pcmode_rate;
use conduit_scrcpy::pcmode_session::{self, DesktopDisplay, DisplayStart, LocalFuture, SessionHandle, SessionHost};
use conduit_scrcpy::pcmode_watch::{DesktopWatch, PollCadence, PollResult};
use conduit_scrcpy::phone_tiler::{PhoneTiler, TileCommand, TileStep};
use conduit_scrcpy::quick::{LinkContext, QuickMessage};
use conduit_scrcpy::shell::NavigationKey;
use conduit_scrcpy::system::SystemToggle;
use conduit_scrcpy::tasks::pc_mode_tasks::{self, OldPhone, OldPhoneNews};
use conduit_scrcpy::tasks::PhoneTask;
use conduit_scrcpy::tile::{TileLayout, TileSnap};
use gtk::glib;
use adw::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[path = "pcmode_tiling.rs"]
pub mod tiling;
#[path = "pcmode_display.rs"]
pub mod display;
#[path = "desktop_model.rs"]
pub mod desktop_model;
use crate::pcmode::{AppsState, Controller, Panel, Unread};
use desktop_model::{DesktopIcon, DesktopPrefs, Wallpaper};

/// H.264: every encoder and decoder takes it, and where it is decoded in software (scrcpy) it
/// costs far less than H.265 at desktop sizes.
pub const CODEC: VideoCodec = VideoCodec::H264;
const RECOVERY_INTERVAL: Duration = Duration::from_secs(30);
/// Longest wait for PC Mode's window to appear; the display is then planned for the monitor.
const WINDOW_WAIT: Duration = Duration::from_secs(3);
const WINDOW_SETTLE: Duration = Duration::from_millis(200);
/// The phone does what a button asks for within this time, or the user is told that it did not.
const ANSWER: Duration = Duration::from_secs(5);
/// A picture of the display is several megabytes.
const PICTURE: Duration = Duration::from_secs(12);
/// Longest wait for a session's end when Conduit quits.
const QUIT_LIMIT: Duration = Duration::from_secs(10);
/// Longest wait at the end of a session for a window action that is on its way.
const ACTION_LIMIT: Duration = Duration::from_secs(2);
/// Most apps opened again after a lost connection.
const REOPEN: usize = 6;
const CAME_FULL_SCREEN: &str =
    "This app was already open on the phone, so it fills the screen. Close it and open it again to get a window.";
const FULL_SCREEN_ONLY: &str = "This phone opens apps full screen in PC Mode.";

/// Stream options for a plan; the bit rate follows its pixels and the route.
pub fn desktop_options(plan: &DesktopDisplayPlan, s: &PcModeSettings, route: route::Route) -> DesktopOptions {
    let fps = s.quality.fps(route);
    let rate = pcmode_rate::bit_rate(plan.width, plan.height, fps, CODEC, route);
    let most = match route {
        route::Route::Usb => pcmode_rate::USB_MAX_BIT_RATE,
        route::Route::Bridge => route::BRIDGE_MAX_BIT_RATE,
    };
    DesktopOptions {
        width: plan.width,
        height: plan.height,
        dpi: plan.dpi,
        render_driver: None,
        audio_enabled: s.audio_enabled,
        start_app: None,
        codec: Some(CODEC),
        bit_rate: Some(s.quality.apply(rate, most)),
        max_fps: Some(fps),
        window_frame: Some(WindowFrame {
            x: plan.window_x,
            y: plan.window_y,
            width: plan.window_width,
            height: plan.window_height,
        }),
        borderless: plan.borderless,
        keyboard: Some(KeyboardMode::Uhid),
        mouse: Some(MouseMode::Sdk),
        mouse_bind: Some(s.right_click.mouse_bind().to_owned()),
        ime_policy: Some(ImePolicy::Local),
        move_apps_to_phone_on_close: s.move_apps_to_phone_on_close,
        system_decorations: false,
    }
}

/// The route of a session on `serial`.
fn route_of(serial: &Serial) -> route::Route {
    route::for_serial(Some(serial.as_str()), conduit_scrcpy::wireless::is_bridge_serial)
}

/// What can show the desktop on this computer.
enum Viewer {
    Window,
    /// Only a scrcpy window, and why.
    Scrcpy(String),
    Nothing(String),
}

/// One GDK monitor.
#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    pub connector: Option<String>,
    pub label: String,
    pub geometry: ScreenGeometry,
}

/// The attached monitors (logical pixels; Wayland gives no work area, so it is the full frame).
pub fn monitors() -> Vec<Monitor> {
    let Some(display) = gtk::gdk::Display::default() else { return Vec::new() };
    let list = display.monitors();
    (0..list.n_items())
        .filter_map(|i| list.item(i).and_downcast::<gtk::gdk::Monitor>())
        .map(|m| {
            let g = m.geometry();
            let frame = LogicalRect {
                x: f64::from(g.x()),
                y: f64::from(g.y()),
                width: f64::from(g.width()),
                height: f64::from(g.height()),
            };
            let connector = m.connector().map(|c| c.to_string());
            let name = m.description().map(|d| d.to_string()).or_else(|| m.model().map(|d| d.to_string()));
            let label = match (&connector, name) {
                (Some(c), Some(n)) => format!("{n} ({c})"),
                (Some(c), None) => c.clone(),
                (None, Some(n)) => n,
                (None, None) => "Monitor".into(),
            };
            Monitor {
                connector,
                label,
                geometry: ScreenGeometry { frame, work_area: frame, scale: monitor_scale(&m) },
            }
        })
        .collect()
}

/// The monitor's real scale. `scale_factor` is the integer ceiling (2 on a 1.25 Hyprland
/// output), which would plan a virtual display 1.6 times too large in each direction: four times
/// the pixels to render, encode and stream. GTK 4.14 has the fractional `scale` property; it is
/// read at runtime because the build targets GTK 4.12.
fn monitor_scale(m: &gtk::gdk::Monitor) -> f64 {
    let fallback = f64::from(m.scale_factor().max(1));
    if m.find_property("scale").is_none() {
        return fallback;
    }
    m.property_value("scale").get::<f64>().ok().and_then(sane_scale).unwrap_or(fallback)
}

/// A usable fractional scale (finite, 1x to 4x after rounding to 1/120 like Wayland does).
pub fn sane_scale(s: f64) -> Option<f64> {
    if !s.is_finite() || s <= 0.0 {
        return None;
    }
    let r = (s * 120.0).round() / 120.0;
    (0.5..=4.0).contains(&r).then_some(r.max(1.0))
}

/// The saved monitor, else the one showing `window`, else the first.
pub fn choose_monitor(list: &[Monitor], wanted: Option<&str>, current: Option<&str>) -> Option<Monitor> {
    let by = |c: Option<&str>| c.and_then(|c| list.iter().find(|m| m.connector.as_deref() == Some(c)));
    by(wanted).or_else(|| by(current)).or_else(|| list.first()).cloned()
}

pub struct PcMode {
    ctx: Ctx,
    owner: Weak<Scrcpy>,
    me: Weak<PcMode>,
    phase: Cell<PcModePhase>,
    windows: RefCell<Vec<PhoneTask>>,
    last_error: RefCell<Option<String>>,
    pending_restore: Cell<Option<SettingsRestoreOutcome>>,
    plan: Cell<Option<DesktopDisplayPlan>>,
    serial: RefCell<Option<Serial>>,
    client: RefCell<Option<TaskClient>>,
    /// The running session's lifecycle task.
    session: RefCell<Option<SessionHandle>>,
    /// PC Mode's window, from the click on Start until the phone is put back (or a failure was read).
    window: RefCell<Option<Rc<Controller>>>,
    /// Why a scrcpy window is used instead; found out at the last start.
    fallback: RefCell<Option<String>>,
    /// The built-in viewer started but cannot play here: not tried again until Conduit restarts.
    no_viewer: RefCell<Option<String>>,
    /// The reason the user was told already.
    told: RefCell<Option<String>>,
    external: Rc<display::ExternalDisplay>,
    /// The running session is in PC Mode's window: no taskbar window, no placing.
    embedded: Cell<bool>,
    /// The desktop area of PC Mode's window: device pixels and scale.
    view: Cell<Option<(u32, u32, f64)>>,
    /// Why the session ends, when nobody asked for it.
    failure: RefCell<Option<String>>,
    /// The user (or a phone switch) ended it.
    left: Cell<bool>,
    /// The display came up in this session.
    ran: Cell<bool>,
    /// The connection broke and is being set up again.
    lost: Cell<bool>,
    /// Apps to open again on the next display, top first.
    reopen: RefCell<Vec<String>>,
    /// Bumped when a session starts or ends: answers of an earlier one are dropped.
    session_gen: Cell<u64>,
    queue: RefCell<Option<Rc<ActionQueue>>>,
    slides: [SlideState; 2],
    /// Switches whose change is on its way, and what to set after it.
    switching: RefCell<HashMap<SystemToggle, Option<bool>>>,
    /// The notifications seen in PC Mode; it outlives the window.
    unread: RefCell<Unread>,
    cadence: Cell<PollCadence>,
    /// Ends the wait before the next read of the window list.
    wake: RefCell<Option<async_channel::Sender<()>>>,
    /// The latest read listed no windows although there were some; the next one decides.
    emptied: Cell<bool>,
    poll_error_shown: Cell<bool>,
    action_error_shown: Cell<bool>,
    desktop_ready: Cell<bool>,
    /// The desktop of a new display is being set up: until then the phone may show anything there.
    preparing: Cell<bool>,
    /// Set when the display can't be told to open windows (before Android 13).
    old_phone: RefCell<Option<OldPhone>>,
    /// The app on the phone draws the desktop in the user's colours.
    styled: Cell<bool>,
    /// What else is on the display (see [`pc_mode_tasks::others`]).
    others: RefCell<Vec<conduit_scrcpy::tasks::PixelRect>>,
    desktop_watch: Cell<DesktopWatch>,
    /// A pointer button is held on the display (embedded engines).
    held: Cell<bool>,
    recovering: Cell<bool>,
    /// The phone (by its route) and time of the last one.
    last_recovery: RefCell<Option<(Serial, Instant)>>,
    /// A phone that has nothing to put back: the journal is another one's, so it is not asked again.
    owes_nothing: RefCell<Option<Serial>>,
    restore_retry: RefCell<Option<glib::SourceId>>,
    /// The journal file holds something (read off the main thread).
    has_pending: Cell<bool>,
    settings: RefCell<PcModeSettings>,
    /// The layout inside the display and what it asks of the phone.
    phone_tiler: RefCell<PhoneTiler>,
    apps: RefCell<Vec<AppInfo>>,
    apps_state: Cell<AppsState>,
    /// Bumped with every new list.
    apps_gen: Cell<u64>,
    /// The phone generation (`ClientHub::generation`) the list belongs to.
    apps_from: Cell<u64>,
    /// Launcher icons for the app drawer, by package (memory only).
    icons: RefCell<HashMap<String, gtk::gdk::Texture>>,
    /// Bumped when icons come in or go.
    icons_gen: Cell<u64>,
    /// Icons are being loaded, for this phone generation.
    icons_loading: Cell<Option<u64>>,
    /// Failed loads of the list or of icons since the link came up.
    load_tries: Cell<u8>,
    taskbar: RefCell<Option<Rc<taskbar::Taskbar>>>,
    /// The Hyprland desktop tiler (runs on the tokio runtime).
    tiler: RefCell<Option<tiling::TilerHandle>>,
    desktop: RefCell<tiling::DesktopTiling>,
    prefs: RefCell<DesktopPrefs>,
    /// The monitor's usable area from Hyprland (bars excluded), for the display plan.
    work_area: Cell<Option<conduit_platform::hyprland::Geometry>>,
    /// A start waits for the monitor's usable area; the number tells it when it was cancelled.
    starting: Cell<Option<u64>>,
    start_count: Cell<u64>,
}

#[derive(Clone, Copy)]
enum Slide {
    Volume,
    Brightness,
}

impl Slide {
    fn name(self) -> &'static str {
        match self {
            Slide::Volume => "Volume",
            Slide::Brightness => "Brightness",
        }
    }
}

/// Whether a change is on its way, and the one (level, max) to send after it.
type SlideState = Cell<(bool, Option<(u32, u32)>)>;

impl PcMode {
    pub fn new(ctx: &Ctx, owner: Weak<Scrcpy>) -> Rc<PcMode> {
        let (settings, layout, desk) = {
            let s = ctx.settings.borrow();
            (prefs::pc_mode_settings(&s.extra), prefs::tile_layout(&s.extra), DesktopPrefs::read(&s.extra))
        };
        let external = Rc::new(display::ExternalDisplay::new(owner.clone()));
        let p = Rc::new_cyclic(|me| PcMode {
            ctx: ctx.clone(),
            owner,
            me: me.clone(),
            phase: Cell::new(PcModePhase::Idle),
            windows: RefCell::new(Vec::new()),
            last_error: RefCell::new(None),
            pending_restore: Cell::new(None),
            plan: Cell::new(None),
            serial: RefCell::new(None),
            client: RefCell::new(None),
            session: RefCell::new(None),
            window: RefCell::new(None),
            fallback: RefCell::new(None),
            no_viewer: RefCell::new(None),
            told: RefCell::new(None),
            external,
            embedded: Cell::new(false),
            view: Cell::new(None),
            failure: RefCell::new(None),
            left: Cell::new(false),
            ran: Cell::new(false),
            lost: Cell::new(false),
            reopen: RefCell::default(),
            session_gen: Cell::new(0),
            queue: RefCell::new(None),
            slides: Default::default(),
            switching: RefCell::default(),
            unread: RefCell::default(),
            cadence: Cell::new(PollCadence::new(false)),
            wake: RefCell::new(None),
            emptied: Cell::new(false),
            poll_error_shown: Cell::new(false),
            action_error_shown: Cell::new(false),
            desktop_ready: Cell::new(false),
            preparing: Cell::new(false),
            old_phone: RefCell::default(),
            styled: Cell::new(false),
            others: RefCell::default(),
            desktop_watch: Cell::new(DesktopWatch::default()),
            held: Cell::new(false),
            recovering: Cell::new(false),
            last_recovery: RefCell::new(None),
            owes_nothing: RefCell::new(None),
            restore_retry: RefCell::new(None),
            has_pending: Cell::new(false),
            settings: RefCell::new(settings),
            phone_tiler: RefCell::new(PhoneTiler::new(layout)),
            apps: RefCell::new(Vec::new()),
            apps_state: Cell::default(),
            apps_gen: Cell::new(0),
            apps_from: Cell::new(0),
            icons: RefCell::new(HashMap::new()),
            icons_gen: Cell::new(0),
            icons_loading: Cell::new(None),
            load_tries: Cell::new(0),
            taskbar: RefCell::new(None),
            tiler: RefCell::new(None),
            desktop: RefCell::new(tiling::DesktopTiling::Checking),
            prefs: RefCell::new(desk),
            work_area: Cell::new(None),
            starting: Cell::new(None),
            start_count: Cell::new(0),
        });
        p.phone_tiler.borrow_mut().set_auto_tile(p.prefs.borrow().auto_tile);
        p.start_tiler();
        p
    }

    /// Starts the desktop tiler and forwards its updates to the main loop.
    fn start_tiler(&self) {
        let (handle, updates) = tiling::spawn(&self.ctx.hub.runtime());
        *self.tiler.borrow_mut() = Some(handle);
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            while let Ok(u) = updates.recv().await {
                let Some(p) = me.upgrade() else { break };
                p.tiler_update(u);
            }
        });
        self.sync_tiler(false);
    }

    fn tiler_update(&self, u: tiling::Update) {
        match u {
            tiling::Update::Status(s) => {
                if *self.desktop.borrow() != s {
                    let ready = s.is_ready() && !self.desktop.borrow().is_ready();
                    *self.desktop.borrow_mut() = s;
                    if ready {
                        self.update_work_area();
                    }
                    self.emit();
                }
            }
            // A dragged desktop window: Floating, as the tiler already is.
            tiling::Update::Floating => {
                if self.layout().is_some() {
                    self.phone_tiler.borrow_mut().set_layout(None, Instant::now());
                    self.ctx.update_settings(|s| prefs::write_tile_layout(&mut s.extra, None));
                    self.emit();
                }
            }
        }
    }

    /// Tells the tiler the current phase and layout; `retile` re-applies an unchanged layout.
    fn sync_tiler(&self, retile: bool) {
        if let Some(t) = self.tiler.borrow().as_ref() {
            let own_windows = !self.embedded.get();
            let config = tiling::Config {
                active: own_windows && matches!(self.phase.get(), PcModePhase::Running(_)),
                layout: self.layout(),
                desktop_pid: self.external.pid(),
                pc_size: self.plan.get().map(|p| (p.window_width, p.window_height)),
                monitor: self.settings.borrow().monitor.clone(),
            };
            t.configure(config, retile);
        }
    }

    fn rc(&self) -> Option<Rc<PcMode>> {
        self.me.upgrade()
    }

    fn owner(&self) -> Option<Rc<Scrcpy>> {
        self.owner.upgrade()
    }

    fn emit(&self) {
        if let Some(o) = self.owner() {
            o.changed.emit();
        }
    }

    // ---- State ------------------------------------------------------------------------------

    pub fn phase(&self) -> PcModePhase {
        self.phase.get()
    }

    pub fn is_active(&self) -> bool {
        self.phase.get().is_active()
    }

    pub fn display(&self) -> Option<VirtualDisplayInfo> {
        self.phase.get().display()
    }

    pub fn windows(&self) -> Vec<PhoneTask> {
        self.windows.borrow().clone()
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.borrow().clone()
    }

    pub fn pending_restore(&self) -> Option<SettingsRestoreOutcome> {
        self.pending_restore.get()
    }

    pub fn session_serial(&self) -> Option<Serial> {
        self.display().and_then(|_| self.serial.borrow().clone())
    }

    pub fn settings(&self) -> PcModeSettings {
        self.settings.borrow().clone()
    }

    pub fn set_settings(&self, s: PcModeSettings) {
        if *self.settings.borrow() == s {
            return;
        }
        let other_monitor = self.settings.borrow().monitor != s.monitor;
        *self.settings.borrow_mut() = s.clone();
        if other_monitor {
            self.update_work_area();
        }
        self.ctx.update_settings(move |st| prefs::write_pc_mode_settings(&mut st.extra, &s));
        self.emit();
    }

    pub fn layout(&self) -> Option<TileLayout> {
        self.phone_tiler.borrow().layout()
    }

    /// The app's label for a package (from the drawer list), else the package.
    pub fn label_for(&self, package: &str) -> String {
        self.apps
            .borrow()
            .iter()
            .find(|a| a.package == package)
            .map(|a| a.label.clone())
            .filter(|l| !l.trim().is_empty())
            .unwrap_or_else(|| package.to_owned())
    }

    pub fn apps(&self) -> Vec<AppInfo> {
        self.apps.borrow().clone()
    }

    /// Where the list stands, and a number that changes with it.
    pub fn apps_state(&self) -> (AppsState, u64) {
        (self.apps_state.get(), self.apps_gen.get())
    }

    pub fn icons(&self) -> HashMap<String, gtk::gdk::Texture> {
        self.icons.borrow().clone()
    }

    /// The launcher icon of `package`, once loaded.
    pub fn icon_for(&self, package: &str) -> Option<gtk::gdk::Texture> {
        self.icons.borrow().get(package).cloned()
    }

    /// Changes with every change of [`Self::icons`].
    pub fn icons_generation(&self) -> u64 {
        self.icons_gen.get()
    }

    /// Loads the launchable apps for the drawer (once per session, or on demand), then their
    /// icons. The list comes over the Conduit tunnel, so it works over Wi-Fi too.
    pub fn load_apps(&self) {
        self.load_tries.set(0);
        self.fetch_apps();
    }

    /// Conduit's own link to the phone is up again: loads what is still missing.
    pub fn link_up(&self) {
        self.load_tries.set(0);
        self.load_missing();
    }

    fn load_missing(&self) {
        if self.apps_from.get() == self.ctx.hub.generation() {
            if !self.apps.borrow().is_empty() {
                return self.load_icons();
            }
            if self.apps_state.get() == AppsState::Loading {
                // Its answer decides.
                return;
            }
        }
        self.fetch_apps();
        self.emit();
    }

    /// A load failed. A link that is up gets a few more tries; one that is down starts anew with
    /// [`Self::link_up`].
    fn load_again(&self) {
        let tries = self.load_tries.get();
        if tries >= LOAD_TRIES || !self.ctx.state.with(|d| d.is_active()) {
            return;
        }
        self.load_tries.set(tries + 1);
        let (me, generation) = (self.me.clone(), self.ctx.hub.generation());
        glib::timeout_add_local_once(LOAD_AGAIN, move || {
            if let Some(p) = me.upgrade().filter(|p| p.ctx.hub.generation() == generation) {
                p.load_missing();
            }
        });
    }

    fn fetch_apps(&self) {
        let generation = self.ctx.hub.generation();
        if self.apps_from.replace(generation) != generation {
            // Another phone's.
            self.apps.borrow_mut().clear();
            self.icons.borrow_mut().clear();
            self.apps_gen.set(self.apps_gen.get() + 1);
            self.icons_gen.set(self.icons_gen.get() + 1);
        }
        self.apps_state.set(AppsState::Loading);
        let me = self.me.clone();
        self.ctx.hub.call(
            // The phone's own apps too: Settings, Files, Camera, Clock.
            |c| async move { c.list_apps(true).await },
            move |r| {
                let Some(p) = me.upgrade().filter(|p| p.apps_from.get() == generation) else { return };
                let loaded = r.is_ok();
                if let Ok(list) = r {
                    p.took_apps(list);
                } else {
                    log::info!("PC Mode: the app list did not load");
                }
                let have = !p.apps.borrow().is_empty();
                p.apps_state.set(if have { AppsState::Ready } else { AppsState::Unavailable });
                p.emit();
                if !loaded {
                    p.load_again();
                }
            },
        );
    }

    fn took_apps(&self, mut list: Vec<AppInfo>) {
        list.retain(|a| conduit_scrcpy::names::is_valid_package(&a.package));
        list.sort_by_key(|a| a.label.to_lowercase());
        *self.apps.borrow_mut() = list;
        self.apps_gen.set(self.apps_gen.get() + 1);
        self.load_icons();
    }

    /// Launcher icons: the Apps section's disk cache first (read only), then the phone for the
    /// missing ones, in batches. Icons stay in memory.
    fn load_icons(&self) {
        let generation = self.apps_from.get();
        if self.icons_loading.get() == Some(generation) {
            return;
        }
        let have: std::collections::HashSet<String> = self.icons.borrow().keys().cloned().collect();
        let wanted: Vec<(String, i64)> = self
            .apps
            .borrow()
            .iter()
            .filter(|a| !have.contains(&a.package))
            .map(|a| (a.package.clone(), a.last_update_ms))
            .collect();
        if wanted.is_empty() {
            return;
        }
        let Some(client) = self.ctx.hub.client() else { return };
        let dir = {
            let name = self.ctx.state.with(|d| d.phone_name());
            conduit_platform::paths::cache_dir()
                .ok()
                .map(|b| b.join("AppIcons").join(crate::features::policy::sanitized_device_name(Some(&name))))
        };
        self.icons_loading.set(Some(generation));
        let (tx, rx) = async_channel::bounded(4);
        let fetch = move |packages: Vec<String>| {
            let client = Arc::clone(&client);
            async move { Some(client.fetch_app_icons(packages).await.ok()?.into_iter().map(|i| (i.package, i.png_bytes)).collect()) }
        };
        self.ctx.hub.runtime().spawn(read_icons(wanted, dir, fetch, tx));
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            // The phone may be another one by now.
            let current = || me.upgrade().filter(|p| p.icons_loading.get() == Some(generation) && p.ctx.hub.generation() == generation);
            let mut complete = true;
            while let Ok(part) = rx.recv().await {
                let Some(part) = part else {
                    complete = false;
                    continue;
                };
                let mut turn = Instant::now();
                for (package, png) in part {
                    // GTK decodes on the main thread only: in small steps, after input and drawing.
                    if turn.elapsed() > DECODE_TURN {
                        glib::timeout_future_with_priority(glib::Priority::DEFAULT_IDLE, Duration::ZERO).await;
                        turn = Instant::now();
                    }
                    let Some(p) = current() else { return };
                    if let Ok(icon) = gtk::gdk::Texture::from_bytes(&glib::Bytes::from_owned(png)) {
                        p.icons.borrow_mut().insert(package, icon);
                    }
                }
                let Some(p) = current() else { return };
                p.icons_gen.set(p.icons_gen.get() + 1);
                p.emit();
            }
            if let Some(p) = current() {
                p.icons_loading.set(None);
                if !complete {
                    log::info!("PC Mode: some app icons did not load");
                    p.load_again();
                }
            }
        });
    }

    fn current_monitor_connector(&self) -> Option<String> {
        let window = self.ctx.window()?;
        let surface = window.surface()?;
        let display = gtk::gdk::Display::default()?;
        display.monitor_at_surface(&surface).and_then(|m| m.connector()).map(|c| c.to_string())
    }

    fn chosen_monitor(&self) -> Option<Monitor> {
        let wanted = self.settings.borrow().monitor.clone();
        let current = self.current_monitor_connector();
        choose_monitor(&monitors(), wanted.as_deref(), current.as_deref())
    }

    /// The chosen monitor for GTK, to go full screen on.
    pub fn gdk_monitor(&self) -> Option<gtk::gdk::Monitor> {
        let connector = self.chosen_monitor()?.connector?;
        let list = gtk::gdk::Display::default()?.monitors();
        (0..list.n_items())
            .filter_map(|i| list.item(i).and_downcast::<gtk::gdk::Monitor>())
            .find(|m| m.connector().is_some_and(|c| c == connector))
    }

    /// Why the desktop opens in a scrcpy window here, when it does.
    pub fn fallback(&self) -> Option<String> {
        self.fallback.borrow().clone()
    }

    /// The chosen monitor. A scrcpy window has to leave the desktop's own bars alone (Hyprland tells
    /// how much room is left); PC Mode's window covers them.
    fn screen(&self) -> Option<ScreenGeometry> {
        let g = self.chosen_monitor()?.geometry;
        Some(if self.fallback.borrow().is_some() { with_work_area(g, self.work_area.get()) } else { g })
    }

    /// The plan for the current settings: on the chosen monitor, or in PC Mode's window as it is.
    pub fn preview_plan(&self) -> Option<DesktopDisplayPlan> {
        self.plan_with(self.settings())
    }

    /// The plan "Match Screen" gives with the other settings as they are.
    pub fn match_plan(&self) -> Option<DesktopDisplayPlan> {
        self.plan_with(PcModeSettings { resolution: Resolution::MatchScreen, ..self.settings() })
    }

    fn plan_with(&self, s: PcModeSettings) -> Option<DesktopDisplayPlan> {
        let screen = self.screen()?;
        let plan = planner::plan(s.resolution, s.density, s.style, &screen, planner::ENCODER_LIMIT)?;
        if self.fallback.borrow().is_some() || s.resolution != Resolution::MatchScreen {
            return Some(plan);
        }
        let (w, h, scale) = self.view.get().unwrap_or_else(|| window_view(&screen));
        plan_for_view(plan, w, h, scale, &s)
    }

    /// Set when the chosen Fixed resolution has more pixels than the screen can show; the page
    /// then offers [`match_screen`](Self::match_screen).
    pub fn oversize(&self) -> Option<Oversize> {
        let (resolution, style) = {
            let s = self.settings.borrow();
            (s.resolution, s.style)
        };
        planner::oversize(resolution, style, &self.screen()?)
    }

    /// Automatic resolution from the next start on.
    pub fn match_screen(&self) {
        let s = PcModeSettings { resolution: Resolution::MatchScreen, ..self.settings() };
        self.set_settings(s);
    }

    /// For the line of numbers on the card. Nothing for a desktop in a scrcpy window.
    pub fn reading(&self) -> Option<crate::embed::meter::Reading> {
        self.window.borrow().as_ref().and_then(|c| c.reading())
    }

    pub fn plan(&self) -> Option<DesktopDisplayPlan> {
        self.plan.get()
    }

    // ---- Start / stop -----------------------------------------------------------------------

    pub fn toggle(&self) {
        if self.is_busy() {
            self.stop();
        } else {
            self.start();
        }
    }

    /// The click on Start, up to the first change on the phone.
    pub fn is_starting(&self) -> bool {
        self.starting.get().is_some()
    }

    /// Running, starting or stopping.
    pub fn is_busy(&self) -> bool {
        self.is_active() || self.starting.get().is_some()
    }

    /// The desktop area of PC Mode's window, in device pixels. The display is planned for exactly
    /// this; while it runs, the view asks the engine for its new size itself.
    pub fn set_view(&self, width: u32, height: u32, scale: f64) {
        self.view.set(Some((width, height, scale)));
    }

    /// A pointer button went down on, or up from, the display. Layouts wait while it is down, so
    /// a window the user drags is never pulled back.
    pub fn set_pointer_held(&self, held: bool) {
        if self.held.replace(held) == held {
            return;
        }
        self.phone_tiler.borrow_mut().set_held(held);
        if !held {
            self.refresh_soon();
        }
    }

    pub fn start(&self) {
        if self.is_busy() || self.session.borrow().is_some() {
            return self.show_window();
        }
        if let Some(why) = self.owner().and_then(|o| o.blocker()) {
            return self.refuse(&why);
        }
        let Some(me) = self.rc() else { return };
        let count = self.start_count.get() + 1;
        self.start_count.set(count);
        self.starting.set(Some(count));
        *self.last_error.borrow_mut() = None;
        self.emit();
        glib::spawn_future_local(async move {
            let viewer = me.viewer().await;
            // Stopped, or the phone was switched, while this waited.
            if me.starting.get() != Some(count) {
                return;
            }
            let embedded = match viewer {
                Viewer::Window => {
                    *me.fallback.borrow_mut() = None;
                    me.open_window(count).await;
                    true
                }
                Viewer::Scrcpy(why) => {
                    *me.fallback.borrow_mut() = Some(why);
                    me.close_window();
                    // The monitor's usable area from Hyprland first (bars excluded), so the planned
                    // display fills exactly the space above the taskbar.
                    me.refresh_work_area().await;
                    false
                }
                Viewer::Nothing(why) => {
                    me.starting.set(None);
                    return me.refuse(&why);
                }
            };
            if me.starting.get() == Some(count) {
                me.starting.set(None);
                me.start_planned(embedded);
            }
        });
    }

    async fn viewer(&self) -> Viewer {
        if let Some(why) = self.no_viewer.borrow().clone() {
            return Viewer::Scrcpy(why);
        }
        let program = self.ctx.scrcpy_program();
        let found = self.ctx.hub.run(async move { conduit_mirror::ServerInstall::find(program.as_deref()).await }).await;
        match found {
            Some(Ok(_)) => Viewer::Window,
            Some(Err(e)) if e.should_use_external_window() => Viewer::Scrcpy(crate::embed::sentence(&e.to_string())),
            Some(Err(e)) => Viewer::Nothing(crate::embed::sentence(&e.to_string())),
            None => Viewer::Nothing("Conduit is closing.".into()),
        }
    }

    /// Opens PC Mode's window (or uses the one that shows why the last start failed) and waits until
    /// it knows its size.
    async fn open_window(&self, count: u64) {
        let Some(me) = self.rc() else { return };
        let existing = self.window.borrow().clone();
        let c = match existing {
            Some(c) => c,
            None => {
                self.view.set(None);
                let c = Controller::open(&me, &self.ctx);
                *self.window.borrow_mut() = Some(Rc::clone(&c));
                c
            }
        };
        c.begin();
        let until = Instant::now() + WINDOW_WAIT;
        while self.view.get().is_none() && Instant::now() < until && self.starting.get() == Some(count) {
            glib::timeout_future(Duration::from_millis(25)).await;
        }
        // Full screen may arrive as a second size.
        glib::timeout_future(WINDOW_SETTLE).await;
    }

    fn close_window(&self) {
        let c = self.window.borrow_mut().take();
        if let Some(c) = c {
            c.close();
            self.view.set(None);
        }
    }

    /// Asks the tiler for the chosen monitor's usable area (at most 600 ms). `true` when it
    /// changed.
    async fn refresh_work_area(&self) -> bool {
        let handle = self.desktop.borrow().is_ready().then(|| self.tiler.borrow().clone()).flatten();
        let Some(handle) = handle else { return false };
        let monitor = self.settings.borrow().monitor.clone().or_else(|| self.current_monitor_connector());
        let rx = handle.usable(monitor);
        let timeout = Box::pin(glib::timeout_future(Duration::from_millis(600)));
        match futures_util::future::select(rx, timeout).await {
            futures_util::future::Either::Left((Ok(area), _)) => self.work_area.replace(area) != area,
            _ => false,
        }
    }

    /// The same in the background, so the size the page shows is the one a start will use.
    fn update_work_area(&self) {
        let Some(me) = self.rc() else { return };
        glib::spawn_future_local(async move {
            if me.refresh_work_area().await {
                me.emit();
            }
        });
    }

    fn start_planned(&self, embedded: bool) {
        if self.is_active() || self.session.borrow().is_some() {
            return;
        }
        let Some(owner) = self.owner() else { return };
        if let Some(why) = owner.blocker() {
            return self.refuse(&why);
        }
        let (Some(serial), Some(adb)) = (owner.stream_target(), self.ctx.adb()) else {
            return self.refuse("The phone is not connected any more.");
        };
        let Some(guard) = owner.guard() else {
            // With adb present, the guard is missing only when there is no data folder.
            return self.refuse("PC Mode needs a home folder for its recovery journal (HOME is not set)");
        };
        let Some(plan) = self.preview_plan() else {
            return self.refuse("This screen is too small for PC Mode");
        };
        let window = self.window.borrow().clone().filter(|_| embedded);
        let engine: Rc<dyn DesktopDisplay> = match window.and_then(|c| c.engine()) {
            Some(e) => e,
            None => Rc::clone(&self.external) as Rc<dyn DesktopDisplay>,
        };
        let options = desktop_options(&plan, &self.settings.borrow(), route_of(&serial));
        let client = TaskClient::new(adb, serial.clone());
        *self.last_error.borrow_mut() = None;
        self.windows.borrow_mut().clear();
        *self.serial.borrow_mut() = Some(serial.clone());
        *self.client.borrow_mut() = Some(client);
        self.plan.set(Some(plan));
        self.embedded.set(engine.is_embedded());
        *self.failure.borrow_mut() = None;
        self.left.set(false);
        self.ran.set(false);
        self.lost.set(false);
        self.reopen.borrow_mut().clear();
        self.session_gen.set(self.session_gen.get() + 1);
        *self.queue.borrow_mut() = Some(Rc::new(ActionQueue::new(&self.ctx.hub.runtime())));
        self.load_apps();
        let Some(me) = self.rc() else { return };
        let (handle, inbox) = pcmode_session::channel();
        *self.session.borrow_mut() = Some(handle);
        glib::spawn_future_local(async move {
            let host = Host { p: Rc::clone(&me), serial: serial.clone(), guard };
            let start = DisplayStart { serial, plan, options };
            let outcome = pcmode_session::run(&host, &*engine, start, inbox).await;
            me.owes_nothing.replace(None);
            me.publish_restore(outcome, after_restore(outcome, me.has_pending.get()));
            me.finished(outcome);
        });
    }

    /// The session is over and the phone is put back, or as far as it could be.
    fn finished(&self, outcome: SettingsRestoreOutcome) {
        let left_over = outcome.message().filter(|_| after_restore(outcome, self.has_pending.get()) == AfterRestore::Left);
        let (why, ran, left) = (self.failure.take(), self.ran.replace(false), self.left.replace(false));
        let Some(c) = self.window.borrow().clone() else { return };
        if let Some(reason) = c.needs_scrcpy_window().filter(|_| !left) {
            *self.no_viewer.borrow_mut() = Some(reason);
            self.close_window();
            return self.start();
        }
        match why.filter(|_| !left) {
            Some(why) => {
                let rest = left_over.map(|m| format!(" {m}")).unwrap_or_default();
                c.over(ran, format!("{why}{rest}"));
            }
            None => {
                self.close_window();
                // The page shows it too, but it may be closed.
                if let Some(m) = left_over {
                    self.ctx.toast(&m);
                }
            }
        }
    }

    /// PC Mode cannot start; `why` goes to the page.
    fn refuse(&self, why: &str) {
        *self.last_error.borrow_mut() = Some(why.to_owned());
        let window = self.window.borrow().clone();
        if let Some(c) = window {
            c.over(false, why.to_owned());
        }
        self.emit();
    }

    /// Ends the session, or a start that is still on its way. Safe at any time.
    pub fn stop(&self) {
        self.starting.set(None);
        let session = self.session.borrow().clone();
        match session {
            Some(s) => {
                self.left.set(true);
                s.stop(None);
            }
            None => self.close_window(),
        }
        self.emit();
    }

    /// Conduit quits: ends the session first, with the main loop still running, and calls `done` when
    /// the phone is put back (ten seconds at most).
    pub fn quit_then(&self, done: impl FnOnce() + 'static) {
        self.stop();
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            let until = Instant::now() + QUIT_LIMIT;
            while me.upgrade().is_some_and(|p| p.session.borrow().is_some()) && Instant::now() < until {
                glib::timeout_future(Duration::from_millis(40)).await;
            }
            done();
        });
    }

    /// scrcpy reported the virtual display.
    pub fn display_ready(&self, info: VirtualDisplayInfo) {
        self.external.display_ready(info);
    }

    /// The scrcpy window's process, also when it started again by itself.
    pub fn window_opened(&self, pid: u32) {
        self.external.opened(pid);
    }

    /// The scrcpy process is gone.
    pub fn session_exited(&self, requested: bool) {
        self.external.exited(requested);
    }

    /// The connection broke; the engine is setting it up again. The window list stays as it was.
    pub fn connection_lost(&self) {
        if !matches!(self.phase.get(), PcModePhase::Running(_)) || self.lost.replace(true) {
            return;
        }
        let mut open: Vec<String> = Vec::new();
        for w in self.windows.borrow().iter().filter(|w| w.is_visible) {
            if open.len() < REOPEN && !open.iter().any(|p| p == w.package()) {
                open.push(w.package().to_owned());
            }
        }
        *self.reopen.borrow_mut() = open;
        self.stop_polling();
        self.desktop_ready.set(false);
    }

    /// The display is there: its desktop, the window list and the layout start. Again after a lost
    /// connection, on a new display and maybe over another route.
    fn display_running(&self, info: VirtualDisplayInfo) {
        let again = self.ran.replace(true);
        if again {
            self.connection_lost();
            self.lost.set(false);
            self.windows.borrow_mut().clear();
            *self.queue.borrow_mut() = Some(Rc::new(ActionQueue::new(&self.ctx.hub.runtime())));
        }
        let now_on = self.window.borrow().as_ref().and_then(|c| c.serial());
        if let (Some(s), Some(adb)) = (now_on, self.ctx.adb()) {
            if self.serial.borrow().as_ref() != Some(&s) {
                *self.client.borrow_mut() = Some(TaskClient::new(adb, s.clone()));
                *self.serial.borrow_mut() = Some(s);
            }
        }
        let Some(client) = self.client.borrow().clone() else { return };
        let layout = self.layout();
        self.phone_tiler.borrow_mut().start(&info, layout);
        self.start_polling(info.display_id);
        let gen = self.session_gen.get();
        self.preparing.set(true);
        self.others.borrow_mut().clear();
        let colors = self.prefs.borrow().wallpaper.colors();
        let me = self.me.clone();
        let prepare = async move {
            if again {
                // The desktop of the display that is gone may have landed on the phone's own screen.
                let _ = client.remove_desktops(Some(0)).await;
            }
            client.prepare_desktop(info.display_id, colors).await
        };
        self.ctx.hub.spawn(prepare, move |r| {
            let Some(p) = me.upgrade().filter(|p| p.session_gen.get() == gen) else { return };
            p.preparing.set(false);
            match r {
                Ok(DesktopSetup { freeform, styled }) => {
                    p.desktop_ready.set(true);
                    p.styled.set(styled);
                    p.phone_tiler.borrow_mut().set_freeform(freeform);
                    *p.old_phone.borrow_mut() = (!freeform).then(OldPhone::default);
                    // The one that was on top last, so it is on top again.
                    let reopen = p.reopen.take();
                    for package in reopen.iter().rev() {
                        p.open_app(package);
                    }
                    if again {
                        p.notify(if reopen.is_empty() {
                            "PC Mode is back on a new desktop"
                        } else {
                            "PC Mode is back on a new desktop. Your apps were opened again."
                        });
                    }
                }
                Err(e) => {
                    let why = format!("Could not start the Conduit desktop on the PC Mode display: {}", error_text(&e));
                    p.notify(&why);
                    *p.last_error.borrow_mut() = Some(why);
                }
            }
            p.refresh_soon();
            p.emit();
        });
        // Once: why this is not in Conduit's own window.
        let why = self.fallback.borrow().clone().filter(|_| !self.embedded.get());
        if why.is_some() && *self.told.borrow() != why {
            if let Some(why) = &why {
                self.notify(&format!("PC Mode opened in a plain window. {why}"));
            }
            *self.told.borrow_mut() = why;
        }
    }

    /// Asks the app on the phone for the desktop in the user's colours.
    fn style_desktop(&self) {
        let (Some(client), Some(d)) = (self.client.borrow().clone(), self.display()) else { return };
        let (gen, me, w) = (self.session_gen.get(), self.me.clone(), self.prefs.borrow().wallpaper);
        self.ctx.hub.spawn(async move { client.style_desktop(d.display_id, w.colors()).await }, move |r| {
            let Some(p) = me.upgrade().filter(|p| p.session_gen.get() == gen) else { return };
            // Not answered: it still shows what it showed.
            if let Ok(styled) = r {
                if p.styled.replace(styled) != styled {
                    p.emit();
                }
            }
        });
    }

    /// The colours of the desktop; `None` while the app on the phone draws its first picture.
    pub fn wallpaper(&self) -> Option<Wallpaper> {
        self.styled.get().then(|| self.prefs.borrow().wallpaper)
    }

    pub fn is_preparing(&self) -> bool {
        self.preparing.get()
    }

    pub fn others(&self) -> Vec<conduit_scrcpy::tasks::PixelRect> {
        self.others.borrow().clone()
    }

    fn display_resized(&self, info: VirtualDisplayInfo) {
        if let Some(mut plan) = self.plan.get() {
            (plan.width, plan.height, plan.dpi) = (info.width, info.height, info.dpi);
            self.plan.set(Some(plan));
        }
        self.phone_tiler.borrow_mut().set_display(&info);
        self.refresh_soon();
    }

    /// No more reads and actions; resolves once none is on its way.
    async fn quiesce(&self) {
        self.stop_polling();
        self.desktop_ready.set(false);
        self.preparing.set(false);
        let queue = self.queue.borrow_mut().take();
        if let Some(q) = queue {
            q.close_and_wait(ACTION_LIMIT).await;
        }
    }

    fn transition(&self, event: PcModeEvent) {
        let prev = self.phase.get();
        let next = prev.handling(event);
        if next == prev {
            return;
        }
        self.phase.set(next);
        if next == PcModePhase::Idle {
            *self.serial.borrow_mut() = None;
            *self.client.borrow_mut() = None;
            self.plan.set(None);
            self.poll_error_shown.set(false);
            self.action_error_shown.set(false);
            self.desktop_ready.set(false);
            self.preparing.set(false);
            self.desktop_watch.set(DesktopWatch::default());
            self.windows.borrow_mut().clear();
            self.session.borrow_mut().take();
            self.queue.borrow_mut().take();
            self.phone_tiler.borrow_mut().end();
            self.held.set(false);
            self.stop_polling();
            self.close_taskbar();
            self.embedded.set(false);
            // The restore powered the phone's display back on (macOS clears `isOff` here too).
            if let Some(q) = self.owner().and_then(|o| o.quick()) {
                q.forget_screen_off();
            }
        }
        let came_up = matches!(next, PcModePhase::Running(_)) && !matches!(prev, PcModePhase::Running(_));
        if came_up && !self.embedded.get() {
            self.open_taskbar();
        }
        self.sync_tiler(false);
        self.emit();
    }

    // ---- Restore and crash recovery ---------------------------------------------------------

    /// Reads whether a journal is waiting (file I/O off the main thread), then recovers.
    pub fn check_pending(&self) {
        let Some(guard) = self.owner().and_then(|o| o.guard()) else { return };
        let me = self.me.clone();
        self.ctx.hub.spawn_blocking(
            move || guard.has_pending_restore(),
            move |pending| {
                if let Some(p) = me.upgrade() {
                    p.has_pending.set(pending);
                    if pending {
                        p.recover_if_needed();
                    }
                }
            },
        );
    }

    /// Replays a journal an earlier session left (crash, unplugged mid-session) once a phone is
    /// reachable. At most every 30 s and phone; a journal for another phone stays put.
    pub fn recover_if_needed(&self) {
        if self.phase.get() != PcModePhase::Idle || self.recovering.get() || !self.has_pending.get() {
            return;
        }
        let Some(serial) = self.owner().and_then(|o| o.stream_target()) else { return };
        if self.owes_nothing.borrow().as_ref() == Some(&serial)
            || recovery_too_soon(self.last_recovery.borrow().as_ref(), &serial, Instant::now())
        {
            return;
        }
        self.run_restore(serial);
    }

    /// The PC Mode card's Restore Now.
    pub fn restore_now(&self) {
        if self.phase.get() != PcModePhase::Idle || self.recovering.get() {
            return;
        }
        let Some(serial) = self.owner().and_then(|o| o.stream_target()) else {
            *self.last_error.borrow_mut() =
                Some("Plug in the cable, or turn on Screen over Wi-Fi. Then use Restore now.".into());
            self.emit();
            return;
        };
        self.run_restore(serial);
    }

    fn run_restore(&self, serial: Serial) {
        let Some(me) = self.rc() else { return };
        *self.last_recovery.borrow_mut() = Some((serial.clone(), Instant::now()));
        self.recovering.set(true);
        self.emit();
        glib::spawn_future_local(async move {
            let Some(guard) = me.owner().and_then(|o| o.guard()) else {
                me.recovering.set(false);
                return me.emit();
            };
            let asked = serial.clone();
            let r = me
                .ctx
                .hub
                .run(async move { (guard.recover(&serial).await, guard.has_pending_restore()) })
                .await;
            me.recovering.set(false);
            let shown = me.pending_restore.get().is_some();
            match r {
                Some((Some(outcome), pending)) => {
                    me.has_pending.set(pending);
                    if outcome.is_clean() {
                        me.owes_nothing.replace(Some(asked));
                    }
                    me.publish_restore(outcome, after_check(outcome, pending, shown));
                }
                // A session runs on that phone by now; its end puts the settings back.
                Some((None, _)) => me.emit(),
                None => {
                    let outcome = SettingsRestoreOutcome::Unreachable;
                    me.publish_restore(outcome, after_check(outcome, me.has_pending.get(), shown));
                }
            }
        });
    }

    /// R-31: an outcome is shown, never discarded; while a journal is left it is retried every 31 s.
    fn publish_restore(&self, outcome: SettingsRestoreOutcome, after: AfterRestore) {
        if after != AfterRestore::Left {
            if let Some(prev) = self.pending_restore.take() {
                if *self.last_error.borrow() == prev.message() {
                    *self.last_error.borrow_mut() = None;
                }
            }
        }
        match after {
            AfterRestore::Done => {
                if let Some(id) = self.restore_retry.borrow_mut().take() {
                    id.remove();
                }
            }
            // The phone that answered is fine; another one still has a journal.
            AfterRestore::OtherPhone => self.schedule_restore_retry(),
            AfterRestore::Left => {
                self.pending_restore.set(Some(outcome));
                *self.last_error.borrow_mut() = outcome.message();
                self.schedule_restore_retry();
            }
        }
        self.emit();
    }

    fn schedule_restore_retry(&self) {
        if let Some(id) = self.restore_retry.borrow_mut().take() {
            id.remove();
        }
        let me = self.me.clone();
        let id = glib::timeout_add_seconds_local_once(31, move || {
            let Some(p) = me.upgrade() else { return };
            p.restore_retry.borrow_mut().take();
            if !p.has_pending.get() {
                return;
            }
            p.recover_if_needed();
            // A running one schedules the next by its outcome.
            if !p.recovering.get() {
                p.schedule_restore_retry();
            }
        });
        *self.restore_retry.borrow_mut() = Some(id);
    }

    pub fn is_recovering(&self) -> bool {
        self.recovering.get()
    }

    /// At quit: the phone to put back, when a journal may be pending.
    pub fn quit_restore_target(&self) -> Option<Serial> {
        if !self.has_pending.get() && !self.is_active() {
            return None;
        }
        self.serial.borrow().clone().or_else(|| self.owner().and_then(|o| o.stream_target()))
    }

    // ---- Window polling ---------------------------------------------------------------------

    fn start_polling(&self, display: u32) {
        let gen = self.session_gen.get();
        let bridge = self.serial.borrow().as_ref().is_some_and(Serial::is_bridge);
        self.cadence.set(PollCadence::new(bridge));
        let (tx, wake) = async_channel::bounded::<()>(1);
        *self.wake.borrow_mut() = Some(tx);
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            loop {
                let Some(p) = me.upgrade() else { return };
                if p.session_gen.get() != gen || p.display().map(|d| d.display_id) != Some(display) {
                    return;
                }
                let Some(client) = p.client.borrow().clone() else { return };
                let started = Instant::now();
                let r = p.ctx.hub.run(async move { client.snapshot().await }).await;
                if p.session_gen.get() != gen {
                    return;
                }
                let (result, error) = match r {
                    Some(Ok(all)) => (p.apply_poll(all, display, started), None),
                    Some(Err(e)) => (PollResult::Failed, Some(e)),
                    None => return,
                };
                let mut cadence = p.cadence.get();
                let delay = cadence.next(result);
                p.cadence.set(cadence);
                if let Some(e) = error.filter(|_| cadence.failures() == 3) {
                    p.poll_failed(&e);
                }
                drop(p);
                let wait = Box::pin(glib::timeout_future(delay));
                let _ = futures_util::future::select(wait, Box::pin(wake.recv())).await;
            }
        });
    }

    fn stop_polling(&self) {
        self.session_gen.set(self.session_gen.get() + 1);
        self.wake.borrow_mut().take();
        self.emptied.set(false);
    }

    /// Reads the window list now and a few more times shortly after.
    pub fn refresh_soon(&self) {
        let mut cadence = self.cadence.get();
        cadence.kick();
        self.cadence.set(cadence);
        if let Some(w) = self.wake.borrow().as_ref() {
            let _ = w.try_send(());
        }
    }

    /// Takes one read of the window list.
    fn apply_poll(&self, all: Vec<PhoneTask>, display: u32, started: Instant) -> PollResult {
        let next = pc_mode_tasks::windows(&all, display);
        // R-30: a list that is suddenly empty is not trusted before it was read twice.
        if next.is_empty() && !self.windows.borrow().is_empty() && !self.emptied.replace(true) {
            self.phone_tiler.borrow_mut().observe(&next, started, Instant::now());
            self.refresh_soon();
            return PollResult::Changed;
        }
        self.emptied.set(false);
        let opened = new_packages(&self.windows.borrow(), &next);
        let others = pc_mode_tasks::others(&all, display);
        let moved = *self.others.borrow() != others;
        *self.others.borrow_mut() = others;
        let changed = *self.windows.borrow() != next || moved;
        self.follow_old_phone(&all, display);
        let step = self.phone_tiler.borrow_mut().observe(&next, started, Instant::now());
        if changed {
            *self.windows.borrow_mut() = next;
        }
        self.run_step(step);
        if self.poll_error_shown.replace(false) {
            *self.last_error.borrow_mut() = None;
            self.emit();
        } else if changed {
            self.emit();
        }
        self.check_desktop(&all, display, !opened.is_empty());
        if let Some(client) = self.client.borrow().clone().filter(|_| !opened.is_empty()) {
            self.ctx.hub.runtime().spawn(async move {
                for package in opened {
                    client.warm(&package).await;
                }
            });
        }
        if changed {
            PollResult::Changed
        } else {
            PollResult::Same
        }
    }

    /// On a phone that can't switch a whole display to windows, its apps show whether they are some.
    fn follow_old_phone(&self, all: &[PhoneTask], display: u32) {
        let news = self.old_phone.borrow_mut().as_mut().map(|p| p.polled(all, display)).unwrap_or_default();
        for n in news {
            match n {
                OldPhoneNews::Windows => {
                    self.phone_tiler.borrow_mut().set_freeform(true);
                    let mut error = self.last_error.borrow_mut();
                    if error.as_deref() == Some(FULL_SCREEN_ONLY) {
                        *error = None;
                    }
                }
                OldPhoneNews::FullScreenOnly => *self.last_error.borrow_mut() = Some(FULL_SCREEN_ONLY.into()),
                OldPhoneNews::CameFullScreen => self.notify(CAME_FULL_SCREEN),
            }
        }
    }

    /// Keeps Conduit's desktop the display's home (see [`DesktopWatch`]).
    fn check_desktop(&self, all: &[PhoneTask], display: u32, opening: bool) {
        if !self.desktop_ready.get() {
            return;
        }
        let busy = opening || self.held.get() || self.queue.borrow().as_ref().is_some_and(|q| q.is_busy());
        let mut watch = self.desktop_watch.get();
        let repair = watch.observe(all, display, busy, Instant::now());
        self.desktop_watch.set(watch);
        if repair {
            let frames = self.frames();
            // A failure is retried by a later read.
            self.act(None, move |c, d| async move { c.restore_desktop(d, true, &frames).await }, |_, _| {});
        }
    }

    fn poll_failed(&self, e: &PhoneError) {
        if self.display().is_none() {
            return;
        }
        self.poll_error_shown.set(true);
        *self.last_error.borrow_mut() = Some(format!("Can't read the PC Mode windows: {}", error_text(e)));
        self.emit();
    }

    // ---- Window actions ---------------------------------------------------------------------

    /// Frames that were sent to the phone but not read back yet.
    fn frames(&self) -> Frames {
        let t = self.phone_tiler.borrow();
        self.windows.borrow().iter().filter_map(|w| Some((w.task_id, t.pending_frame(w.task_id)?))).collect()
    }

    /// Runs `op` against the running session after every action asked for before it. `done` gets
    /// `None` when a newer action took its place; after the session's end it is not called.
    fn act<F, Fut>(
        &self,
        slot: Option<ActionSlot>,
        op: F,
        done: impl FnOnce(&PcMode, Option<Result<(), PhoneError>>) + 'static,
    ) where
        F: FnOnce(TaskClient, u32) -> Fut,
        Fut: Future<Output = Result<(), PhoneError>> + Send + 'static,
    {
        let (Some(client), Some(display)) = (self.client.borrow().clone(), self.display()) else { return };
        let Some(queue) = self.queue.borrow().clone() else { return };
        let answer = queue.ask_phone(slot, ANSWER, op(client, display.display_id));
        let gen = self.session_gen.get();
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            let r = answer.await.ok();
            let Some(p) = me.upgrade().filter(|p| p.session_gen.get() == gen) else { return };
            let ran = r.is_some();
            done(&p, r);
            if ran {
                p.refresh_soon();
            }
        });
    }

    /// An action the user asked for: a failure is shown.
    fn perform<F, Fut>(&self, slot: Option<ActionSlot>, failure: &'static str, op: F)
    where
        F: FnOnce(TaskClient, u32) -> Fut,
        Fut: Future<Output = Result<(), PhoneError>> + Send + 'static,
    {
        self.act(slot, op, move |p, r| match r {
            Some(Err(e)) => {
                let msg = format!("{failure}: {}", error_text(&e));
                p.action_error_shown.set(true);
                *p.last_error.borrow_mut() = Some(msg.clone());
                p.failed(&msg);
                p.emit();
            }
            Some(Ok(())) if p.action_error_shown.replace(false) => {
                *p.last_error.borrow_mut() = None;
                p.emit();
            }
            _ => {}
        });
    }

    pub fn focus(&self, w: &PhoneTask) {
        let (w, frames) = (w.clone(), self.frames());
        self.phone_tiler.borrow_mut().note_focused(w.task_id, Instant::now());
        self.perform(Some(ActionSlot::Front), "Could not focus the window", move |c, d| async move {
            c.focus(&w, d, &frames).await
        });
    }

    /// Brings `w` to the front, then runs `then`, also when that failed; with `false` if PC Mode is over.
    pub fn focus_then(&self, w: &PhoneTask, then: impl FnOnce(bool) + 'static) {
        /// `act` lets go of its answer when there is no session, or another one.
        struct Then<F: FnOnce(bool)>(Option<F>);
        impl<F: FnOnce(bool)> Drop for Then<F> {
            fn drop(&mut self) {
                if let Some(f) = self.0.take() {
                    f(false);
                }
            }
        }
        let mut then = Then(Some(then));
        let (w, frames) = (w.clone(), self.frames());
        self.phone_tiler.borrow_mut().note_focused(w.task_id, Instant::now());
        self.act(Some(ActionSlot::Front), move |c, d| async move { c.focus(&w, d, &frames).await }, move |_, _| {
            if let Some(f) = then.0.take() {
                f(true);
            }
        });
    }

    /// Hides `w` behind the desktop; the other visible windows come back above it.
    pub fn minimize(&self, w: &PhoneTask) {
        let (id, frames) = (w.task_id, self.frames());
        self.perform(None, "Could not minimize the window", move |c, d| async move { c.minimize(id, d, &frames).await });
    }

    pub fn close(&self, w: &PhoneTask) {
        let root = w.root_task_id;
        self.perform(None, "Could not close the window", move |c, _| async move { c.close(root).await });
    }

    pub fn back(&self) {
        self.perform(None, "Back did not reach the phone", |c, d| async move { c.key(NavigationKey::Back, d).await });
    }

    pub fn show_desktop(&self) {
        self.perform(Some(ActionSlot::Front), "Could not show the desktop", |c, d| async move {
            c.restore_desktop(d, false, &Frames::new()).await
        });
    }

    /// Opens the app of a notification, or says that it has no window of its own, like the phone's
    /// download service. An app that is newer than the list is asked for first.
    pub fn open_from_notification(&self, package: String, app: String) {
        if self.apps.borrow().iter().any(|a| a.package == package) {
            return self.open_if_it_can(&package, &app, Some(true));
        }
        let (me, generation) = (self.me.clone(), self.ctx.hub.generation());
        self.ctx.hub.call(
            |c| async move { c.list_apps(true).await },
            move |r| {
                let Some(p) = me.upgrade().filter(|p| p.ctx.hub.generation() == generation) else { return };
                let listed = r.ok().map(|list| {
                    let found = list.iter().any(|a| a.package == package);
                    if found && p.apps_from.get() == generation {
                        p.took_apps(list);
                        p.emit();
                    }
                    found
                });
                p.open_if_it_can(&package, &app, listed);
            },
        );
    }

    fn open_if_it_can(&self, package: &str, app: &str, listed: Option<bool>) {
        let has_window = self.windows.borrow().iter().any(|w| w.package() == package);
        if desktop_model::can_open(package, listed, has_window) {
            self.launch_app(package);
        } else {
            self.notify(&format!("{app} has no window to open"));
        }
    }

    /// Opens an app at its place in the layout (or where its last window was). An app with a
    /// window gets that window brought forward: launching it again would move it.
    pub fn launch_app(&self, package: &str) {
        if !conduit_scrcpy::names::is_valid_package(package) {
            return;
        }
        self.update_prefs(|p| p.opened(package));
        let open = self.windows.borrow().iter().find(|w| w.package() == package).cloned();
        if let Some(w) = open {
            return self.focus(&w);
        }
        self.open_app(package);
    }

    fn open_app(&self, package: &str) {
        if let Some(p) = self.old_phone.borrow_mut().as_mut() {
            p.opening(package);
        }
        let bounds = self.phone_tiler.borrow().launch_bounds(package);
        let pkg = package.to_owned();
        self.perform(Some(ActionSlot::Launch(package.to_owned())), "Could not open the app", move |c, d| async move {
            c.launch(&pkg, d, bounds).await
        });
    }

    // ---- Tiling -----------------------------------------------------------------------------

    /// `None` is Floating. Saved for the next session too.
    pub fn set_layout(&self, layout: Option<TileLayout>) {
        let step = self.phone_tiler.borrow_mut().set_layout(layout, Instant::now());
        self.ctx.update_settings(move |s| prefs::write_tile_layout(&mut s.extra, layout));
        self.run_step(step);
        self.sync_tiler(true);
        self.emit();
    }

    /// Sends what the tiler asks for and reports back to it.
    fn run_step(&self, step: TileStep) {
        self.run_tile_commands(step.commands);
        if step.floating {
            // Dragged, snapped or maximized: Floating for this session; the saved layout stays.
            self.sync_tiler(false);
            self.emit();
        }
    }

    fn run_tile_commands(&self, commands: Vec<TileCommand>) {
        for c in commands {
            match c {
                TileCommand::Resize { ticket, entries } => self.act(
                    None,
                    move |c, _| async move { c.resize(&entries).await },
                    move |p, r| {
                        let next = p.phone_tiler.borrow_mut().resized(ticket, batch_result(r.as_ref()), Instant::now());
                        p.run_tile_commands(next);
                    },
                ),
                TileCommand::MakeResizeable { ticket, task_id } => self.act(
                    None,
                    move |c, _| async move { c.make_resizeable(task_id).await },
                    move |p, r| {
                        let ok = matches!(r, Some(Ok(())));
                        let next = p.phone_tiler.borrow_mut().made_resizeable(ticket, task_id, ok);
                        p.run_tile_commands(next);
                    },
                ),
            }
        }
    }

    pub fn snap(&self, w: &PhoneTask, side: TileSnap) {
        let step = self.phone_tiler.borrow_mut().snap(w, side);
        self.run_step(step);
    }

    pub fn is_maximized(&self, w: &PhoneTask) -> bool {
        self.phone_tiler.borrow().is_maximized(w)
    }

    pub fn maximize(&self, w: &PhoneTask) {
        let step = self.phone_tiler.borrow_mut().maximize(w);
        self.run_step(step);
    }

    pub fn restore_size(&self, w: &PhoneTask) {
        let step = self.phone_tiler.borrow_mut().restore_size(w);
        self.run_step(step);
    }

    /// Opens the app list.
    pub fn open_app_drawer(&self) {
        if !matches!(self.phase.get(), PcModePhase::Running(_)) {
            self.ctx.toast("Start PC Mode to open its app list");
            return;
        }
        self.show_window();
        if let Some(c) = self.window.borrow().as_ref() {
            c.show_panel(Panel::Launcher);
        }
    }

    /// What PC Mode's own window does itself, for the shortcut called `name`.
    pub fn run_in_window(&self, combo: crate::pcmode::Combo, name: &str) {
        let window = self.window.borrow().clone().filter(|_| self.embedded.get());
        match window {
            Some(c) => c.run(combo),
            None => self.notify(&format!("{name} doesn't work in the plain PC Mode window")),
        }
    }

    /// Opens or closes a panel of PC Mode's own window, for the shortcut called `name`.
    pub fn toggle_panel(&self, p: Panel, name: &str) {
        let window = self.window.borrow().clone().filter(|_| self.embedded.get());
        match window {
            Some(c) => c.toggle_panel(p),
            None => self.notify(&format!("{name} doesn't open in the plain PC Mode window")),
        }
    }

    // ---- Quick Settings ---------------------------------------------------------------------

    fn quick_target(&self) -> Option<(Arc<conduit_scrcpy::quick::PhoneQuickActions>, Serial)> {
        let q = self.owner()?.quick()?;
        let serial = self.session_serial()?;
        Some((q, serial))
    }

    fn show(&self, r: Result<QuickMessage, String>) {
        match r {
            Ok(m) if m.detail.is_empty() => self.notify(&m.title),
            Ok(m) => self.notify(&format!("{}. {}", m.title, m.detail)),
            Err(e) => self.notify(&e),
        }
        self.quick_changed();
        self.emit();
    }

    /// A phone setting changed: Quick Settings reads the phone again.
    fn quick_changed(&self) {
        if let Some(c) = self.window.borrow().as_ref() {
            c.quick_changed();
        }
    }

    /// A short message: in PC Mode's window or on its taskbar (the main window is behind them), else
    /// as a toast.
    pub fn notify(&self, text: &str) {
        let window = self.window.borrow().clone().filter(|_| self.embedded.get());
        match (window, self.taskbar.borrow().as_ref()) {
            (Some(c), _) => c.message(text),
            (None, Some(t)) => t.flash(text),
            (None, None) => self.ctx.toast(text),
        }
    }

    /// [`notify`](Self::notify) for something the user asked for that did not happen: what the window
    /// already showed of it goes back.
    fn failed(&self, text: &str) {
        let window = self.window.borrow().clone().filter(|_| self.embedded.get());
        match window {
            Some(c) => c.failed(text),
            None => self.notify(text),
        }
    }

    pub fn is_screen_off(&self) -> bool {
        self.owner().and_then(|o| o.quick()).is_some_and(|q| q.is_screen_off())
    }

    /// The phone's own screen off (journaled first) while PC Mode keeps streaming, or back on.
    pub fn toggle_screen_off(&self) {
        let Some((q, serial)) = self.quick_target() else { return };
        // A mirror that runs too may have darkened the panel; no display power command lights that.
        if q.is_screen_off() && !q.is_powered_off() && crate::mirror::light_if_dark() {
            return;
        }
        let me = self.me.clone();
        let lights = q.is_screen_off();
        self.ctx.hub.spawn(async move { q.toggle_screen_off(&serial, false).await }, move |r| {
            // Both may have been dark: the panel can only be lit once it has power.
            if lights && r.is_ok() {
                crate::mirror::light_if_dark();
            }
            if let Some(p) = me.upgrade() {
                p.show(r.map_err(|e| format!("Could not change the phone screen: {}", error_text(&e))));
                p.emit();
            }
        });
    }

    /// Copies a PNG of the PC Mode display to this computer's clipboard (memory only).
    pub fn screenshot(&self) {
        let (Some((q, serial)), Some(d)) = (self.quick_target(), self.display()) else { return };
        let ctx = self.ctx.clone();
        let me = self.me.clone();
        self.ctx.hub.spawn(async move { within(PICTURE, q.screenshot(&serial, Some(d.display_id))).await }, move |r| match r {
            Ok(Some(png)) => {
                if gtk::gdk::Texture::from_bytes(&gtk::glib::Bytes::from(&png[..])).is_err() {
                    let mut png = png;
                    png.fill(0);
                    notify_weak(&me, "The phone did not return a usable image");
                    return;
                }
                // Through the clipboard sync so its echo guard records the write and Auto-Sync
                // does not send the screenshot straight back to the phone.
                crate::features::start(&ctx).clipboard.copy_image_then("image/png", png, move |there| {
                    notify_weak(&me, if there { "Screenshot copied" } else { crate::shortcuts::handlers::NOT_COPIED });
                });
            }
            Ok(None) => {}
            Err(e) => notify_weak(&me, &format!("Could not capture the PC Mode screen: {}", error_text(&e))),
        });
    }

    pub fn cycle_ringer(&self) {
        let Some((q, serial)) = self.quick_target() else { return self.asked_failed(None) };
        let me = self.me.clone();
        self.ctx.hub.spawn(async move { within(ANSWER, q.cycle_ringer(&serial)).await }, move |r| {
            let Some(p) = me.upgrade() else { return };
            if r.is_err() {
                p.asked_failed(None);
            }
            p.show(r.map_err(|e| format!("The ringer did not change: {}", error_text(&e))));
        });
    }

    /// PC Mode's window shows a switch (`None`: the ringer) as asked for; the change did not happen.
    fn asked_failed(&self, what: Option<SystemToggle>) {
        if let Some(c) = self.window.borrow().as_ref() {
            c.asked_failed(what);
        }
    }

    /// How this computer reaches the phone, for the Wi-Fi / airplane rule.
    pub fn link_context(&self, serial: &Serial) -> LinkContext {
        let (route_host, hosts, last) = self.ctx.state.with(|d| {
            let route = match &d.session.route {
                conduit_ffi::ActiveRoute::Wifi { host, .. } => Some(host.clone()),
                _ => None,
            };
            // Not the dial list: that always has the gateway in it.
            let hosts = d.phone_lan.as_ref().map(|l| l.hosts.clone()).unwrap_or_default();
            (route, hosts, d.paired_summary().and_then(|p| p.last_lan_host.clone()))
        });
        let gateway = conduit_platform::lan::default_gateway().map(|g| g.to_string());
        LinkContext {
            wireless_session: serial.is_bridge() || route_host.is_some(),
            phone_hotspot: conduit_platform::lan::desktop_is_on_phone_hotspot(
                gateway.as_deref(),
                &hosts,
                route_host.as_deref(),
                last.as_deref(),
            ),
        }
    }

    /// Sets a phone switch. Turning Wi-Fi or airplane mode in the direction that cuts the link
    /// asks first over a Wi-Fi link and is refused on the phone's own hotspot.
    pub fn set_toggle(&self, toggle: SystemToggle, on: bool) {
        let Some(serial) = self.session_serial() else { return };
        match link_decision(toggle, on, self.link_context(&serial)) {
            LinkDecision::Apply => self.apply_toggle(toggle, on, serial),
            LinkDecision::Refuse => self.notify(&format!(
                "{} stays {}: this computer is on the phone's Mobile Hotspot, and the change would cut it off.",
                toggle.title(),
                if on { "off" } else { "on" }
            )),
            LinkDecision::Confirm => self.confirm_toggle(toggle, on, serial),
        }
    }

    fn confirm_toggle(&self, toggle: SystemToggle, on: bool, serial: Serial) {
        let heading = format!("Turn {} {}?", toggle.title(), if on { "on" } else { "off" });
        let body = "Conduit reaches the phone over Wi-Fi. This change can disconnect PC Mode and the phone until \
                    you reconnect with the cable or the phone's Wi-Fi comes back.";
        let window = self.window.borrow().clone().filter(|_| self.embedded.get());
        if let Some(c) = window {
            let me = self.me.clone();
            return c.ask(&heading, body, "Turn it anyway", move || {
                if let Some(p) = me.upgrade() {
                    p.apply_toggle(toggle, on, serial);
                }
            });
        }
        let dialog = adw::AlertDialog::new(Some(&heading), Some(body));
        dialog.add_responses(&[("cancel", "Cancel"), ("apply", "Turn it anyway")]);
        dialog.set_response_appearance("apply", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        crate::ui::alerts::one_phone(&self.ctx, &dialog);
        let (me, phone) = (self.me.clone(), self.ctx.hub.for_this_phone());
        dialog.connect_response(None, move |_, response| {
            if response == "apply" && phone.is_current() {
                if let Some(p) = me.upgrade() {
                    p.apply_toggle(toggle, on, serial.clone());
                }
            }
        });
        let parent = self.ctx.window();
        dialog.present(parent.as_ref());
    }

    /// One change of a switch is on its way at a time; of those asked for meanwhile only the last counts.
    fn apply_toggle(&self, toggle: SystemToggle, on: bool, serial: Serial) {
        let Some(adb) = self.ctx.adb() else { return };
        if let Some(c) = self.window.borrow().as_ref() {
            c.asked(toggle, on);
        }
        if let Some(next) = self.switching.borrow_mut().get_mut(&toggle) {
            *next = Some(on);
            return;
        }
        self.switching.borrow_mut().insert(toggle, None);
        let me = self.me.clone();
        let s2 = serial.clone();
        self.ctx.hub.spawn(
            async move {
                // Bluetooth and airplane mode answer only once the radios have switched.
                conduit_scrcpy::phone::run(
                    &adb,
                    &s2,
                    &conduit_scrcpy::shell::system_set(toggle, on),
                    Duration::from_secs(10),
                    conduit_scrcpy::phone::RefusalCheck::On,
                )
                .await
            },
            move |r| {
                let Some(p) = me.upgrade() else { return };
                let next = p.switching.borrow_mut().remove(&toggle).flatten().filter(|n| *n != on);
                match r {
                    Ok(_) => match next {
                        Some(on) => p.apply_toggle(toggle, on, serial),
                        None => {
                            p.notify(&format!("{} {}", toggle.title(), if on { "on" } else { "off" }));
                            p.quick_changed();
                            p.emit();
                        }
                    },
                    Err(e) => {
                        p.asked_failed(Some(toggle));
                        p.notify(&format!("{} did not change: {}", toggle.title(), error_text(&e)));
                        p.quick_changed();
                    }
                }
            },
        );
    }

    // ---- Taskbar ----------------------------------------------------------------------------

    fn open_taskbar(&self) {
        if self.taskbar.borrow().is_some() {
            return;
        }
        let Some(owner) = self.owner() else { return };
        let t = taskbar::Taskbar::open(&owner);
        *self.taskbar.borrow_mut() = Some(t);
    }

    /// Brings PC Mode's window to the front, or the taskbar of a scrcpy window (again, if the user
    /// closed it).
    pub fn show_window(&self) {
        if let Some(c) = self.window.borrow().as_ref() {
            return c.present();
        }
        if let Some(t) = self.taskbar.borrow().as_ref() {
            t.window().present();
            return;
        }
        if matches!(self.phase.get(), PcModePhase::Running(_)) {
            self.open_taskbar();
        }
    }

    /// The taskbar goes with the session. PC Mode's own window stays until the phone is put back.
    pub fn close_taskbar(&self) {
        if let Some(t) = self.taskbar.borrow_mut().take() {
            t.destroy();
        }
    }

    // ---- Desktop shell ----------------------------------------------------------------------

    pub fn desktop_prefs(&self) -> DesktopPrefs {
        self.prefs.borrow().clone()
    }

    fn update_prefs(&self, f: impl FnOnce(&mut DesktopPrefs)) {
        let before = self.prefs.borrow().clone();
        f(&mut self.prefs.borrow_mut());
        let now = self.prefs.borrow().clone();
        if now != before {
            self.ctx.update_settings(move |s| now.write(&mut s.extra));
            self.emit();
        }
    }

    pub fn toggle_pin(&self, package: &str) {
        let mut changed = false;
        self.update_prefs(|p| changed = p.toggle_pin(package));
        if !changed && !self.prefs.borrow().is_pinned(package) {
            self.notify("The taskbar is full: unpin an app first");
        }
    }

    /// The icons on the desktop, as the user left them. The first change makes the shown ones theirs.
    pub fn set_desktop_icons(&self, icons: Vec<DesktopIcon>) {
        self.update_prefs(|p| p.icons = Some(icons));
    }

    pub fn set_wallpaper(&self, w: Wallpaper) {
        self.update_prefs(|p| p.wallpaper = w);
        self.style_desktop();
    }

    pub fn set_capture_keys(&self, on: bool) {
        self.update_prefs(|p| p.capture_keys = on);
    }

    /// With it off, windows keep their places until a layout is chosen again.
    pub fn set_auto_tile(&self, on: bool) {
        self.phone_tiler.borrow_mut().set_auto_tile(on);
        self.update_prefs(|p| p.auto_tile = on);
    }

    pub fn set_hint_seen(&self) {
        self.update_prefs(|p| p.hint_seen = true);
    }

    /// Closes every window on the PC Mode display.
    pub fn close_all_windows(&self) {
        let windows = self.windows.borrow().clone();
        let mut roots: Vec<u32> = windows.iter().map(|w| w.root_task_id).collect();
        roots.sort_unstable();
        roots.dedup();
        for root in roots {
            self.perform(None, "Could not close the window", move |c, _| async move { c.close(root).await });
        }
    }

    /// The labelled sample apps of the design pictures, as if the phone had listed them.
    #[cfg(test)]
    pub fn show_sample_apps(&self) {
        let (apps, icons) = crate::pcmode::sample_apps();
        *self.apps.borrow_mut() = apps;
        *self.icons.borrow_mut() = icons;
        self.icons_gen.set(self.icons_gen.get() + 1);
        self.apps_gen.set(self.apps_gen.get() + 1);
        self.apps_state.set(AppsState::Ready);
        self.emit();
    }

    #[cfg(test)]
    pub fn shell(&self) -> Option<crate::pcmode::Shell> {
        self.window.borrow().as_ref().and_then(|c| c.shell())
    }

    #[cfg(test)]
    pub fn picture_stats(&self) -> String {
        self.window.borrow().as_ref().map(|c| c.picture_stats()).unwrap_or_default()
    }

    /// How the session reaches the phone.
    pub fn link_text(&self) -> String {
        match self.session_serial() {
            Some(s) if s.is_bridge() => format!("Connected over {}", self.ctx.state.with(|d| d.air_name())),
            Some(_) => "Connected by cable".into(),
            None => "Not connected".into(),
        }
    }

    pub fn link_symbol(&self) -> &'static str {
        match self.session_serial() {
            Some(s) if s.is_bridge() && self.ctx.state.with(|d| d.air_name()) != "Wi-Fi" => "lan",
            Some(s) if s.is_bridge() => "wifi",
            Some(_) => "usb",
            None => "link_off",
        }
    }

    /// How many of the alerts shown in PC Mode are new, for its bell.
    pub fn unread(&self) -> &RefCell<Unread> {
        &self.unread
    }

    /// Reads the phone's switches alone; `None` when it did not answer.
    pub fn system_state(&self, done: impl FnOnce(Option<conduit_scrcpy::system::SystemState>) + 'static) {
        let Some((q, serial)) = self.quick_target() else { return done(None) };
        self.ctx.hub.spawn(async move { within(ANSWER, q.system_state(&serial)).await.ok() }, done);
    }

    /// Reads one level of the phone; `None` when it did not tell it.
    pub fn read_level(&self, volume: bool, done: impl FnOnce(QuickState) + 'static) {
        let Some((q, serial)) = self.quick_target() else { return done(QuickState::default()) };
        self.ctx.hub.spawn(
            async move {
                let mut s = QuickState::default();
                if volume {
                    s.volume = within(ANSWER, q.media_volume(&serial)).await.ok().flatten();
                } else {
                    s.brightness = within(ANSWER, q.brightness(&serial)).await.ok().flatten();
                }
                s
            },
            done,
        );
    }

    /// Reads the phone's toggles, media volume and brightness, then calls `done` on the main
    /// loop (each part `None` when it could not be read).
    pub fn quick_state(&self, done: impl FnOnce(QuickState) + 'static) {
        let Some((q, serial)) = self.quick_target() else {
            return done(QuickState::default());
        };
        self.ctx.hub.spawn(
            async move {
                let system = within(ANSWER, q.system_state(&serial)).await.ok();
                if system.is_none() {
                    // The other questions would only keep the user's own actions waiting.
                    return QuickState::default();
                }
                let volume = within(ANSWER, q.media_volume(&serial)).await.ok().flatten();
                let brightness = within(ANSWER, q.brightness(&serial)).await.ok().flatten();
                QuickState { system, volume, brightness }
            },
            done,
        );
    }

    /// The layout the phone uses for the keyboard Conduit attaches; `None` when it doesn't tell.
    pub fn keyboard_layout(&self, done: impl FnOnce(Option<PhoneLayout>) + 'static) {
        let Some((q, serial)) = self.quick_target() else { return done(None) };
        self.ctx.hub.spawn(
            async move { within(ANSWER, q.keyboard_layout(&serial, conduit_mirror::keys::KEYBOARD_NAME)).await.ok().flatten() },
            done,
        );
    }

    /// Media volume at `level` (the slider).
    pub fn set_volume_level(&self, level: u32) {
        self.slide(Slide::Volume, level, 0);
    }

    /// Phone screen brightness at `level` of `max` (the slider; adaptive brightness goes off until the end).
    pub fn set_brightness(&self, level: u32, max: u32) {
        self.slide(Slide::Brightness, level, max);
    }

    /// One change of a slider is on its way at a time; of those that come meanwhile only the last counts.
    fn slide(&self, what: Slide, level: u32, max: u32) {
        let state = &self.slides[what as usize];
        if state.get().0 {
            return state.set((true, Some((level, max))));
        }
        let Some((q, serial)) = self.quick_target() else { return };
        state.set((true, None));
        let me = self.me.clone();
        self.ctx.hub.spawn(
            async move {
                match what {
                    Slide::Volume => within(ANSWER, q.set_media_volume(&serial, level)).await,
                    Slide::Brightness => within(ANSWER, q.set_brightness(&serial, level, max)).await.map(|()| None),
                }
            },
            move |r| {
                let Some(p) = me.upgrade() else { return };
                let (_, next) = p.slides[what as usize].replace((false, None));
                match r {
                    Ok(took) => {
                        if let Some((level, max)) = next {
                            return p.slide(what, level, max);
                        }
                        let window = p.window.borrow().clone();
                        match (window, what, took) {
                            (Some(c), Slide::Volume, Some(v)) => c.volume_is(v),
                            (Some(c), Slide::Brightness, _) => c.brightness_is(level),
                            _ => {}
                        }
                    }
                    Err(e) => {
                        p.notify(&format!("{} did not reach the phone: {}", what.name(), error_text(&e)));
                        match next {
                            // Moved on meanwhile: the last position still counts.
                            Some((level, max)) => p.slide(what, level, max),
                            // The slider shows what was asked; the phone knows better.
                            None => {
                                let window = p.window.borrow().clone();
                                if let Some(c) = window {
                                    c.level_failed(matches!(what, Slide::Volume));
                                }
                            }
                        }
                    }
                }
            },
        );
    }

    pub(super) fn taskbar_closed(&self) {
        self.taskbar.borrow_mut().take();
    }
}

/// The session's side of the app: phone settings through the guard, the desktop and windows through
/// `TaskClient`. It keeps the serial it started on, so a phone switched away is still put back.
struct Host {
    p: Rc<PcMode>,
    serial: Serial,
    guard: Arc<FreeformSettingsGuard>,
}

impl Host {
    fn remove_desktops(&self, display: u32) -> LocalFuture<'_, ()> {
        let Some(client) = self.p.client.borrow().clone() else { return Box::pin(async {}) };
        let removed = self.p.ctx.hub.run(async move { client.remove_desktops(Some(display)).await });
        Box::pin(async move {
            let _ = removed.await;
        })
    }
}

impl SessionHost for Host {
    fn phase(&self, event: PcModeEvent) {
        self.p.transition(event);
    }

    fn message(&self, text: String) {
        *self.p.failure.borrow_mut() = Some(text.clone());
        *self.p.last_error.borrow_mut() = Some(text);
    }

    fn prepare(&self) -> LocalFuture<'_, Result<(), String>> {
        let (guard, serial) = (Arc::clone(&self.guard), self.serial.clone());
        let prepared = self.p.ctx.hub.run(async move { guard.prepare(&serial).await });
        Box::pin(async move {
            let r = prepared.await;
            self.p.has_pending.set(true);
            let why = match r {
                Some(Ok(())) => return Ok(()),
                Some(Err(e)) => error_text(&e),
                None => "interrupted".into(),
            };
            Err(format!("Could not enable desktop windows on the phone: {why}"))
        })
    }

    fn running(&self, display: VirtualDisplayInfo) {
        self.p.display_running(display);
    }

    fn resized(&self, display: VirtualDisplayInfo) {
        self.p.display_resized(display);
    }

    fn leaving(&self) -> LocalFuture<'_, ()> {
        Box::pin(self.p.quiesce())
    }

    fn close_desktop(&self, display_id: u32) -> LocalFuture<'_, ()> {
        self.remove_desktops(display_id)
    }

    fn restore(&self) -> LocalFuture<'_, SettingsRestoreOutcome> {
        let (guard, first, now) = (Arc::clone(&self.guard), self.serial.clone(), self.p.serial.borrow().clone());
        let restored = self.p.ctx.hub.run(async move {
            let outcome = restore_over(&guard, &first, now.as_ref()).await;
            (outcome, guard.has_pending_restore())
        });
        Box::pin(async move {
            let Some((outcome, pending)) = restored.await else { return SettingsRestoreOutcome::Unreachable };
            self.p.has_pending.set(pending);
            outcome
        })
    }

    fn sweep_phone(&self) -> LocalFuture<'_, ()> {
        self.remove_desktops(0)
    }

    fn sleep(&self, time: Duration) -> LocalFuture<'_, ()> {
        Box::pin(glib::timeout_future(time))
    }
}

/// Puts the phone's settings back over the route the session began on; when that is gone, over the one
/// it moved to (the journal belongs to the phone, not to the route). The phone is woken first.
pub async fn restore_over(guard: &FreeformSettingsGuard, first: &Serial, now: Option<&Serial>) -> SettingsRestoreOutcome {
    guard.wake(first).await;
    let outcome = guard.restore(first).await;
    match now {
        Some(s) if outcome == SettingsRestoreOutcome::Unreachable && s != first => {
            guard.wake(s).await;
            guard.recover(s).await.unwrap_or(outcome)
        }
        _ => outcome,
    }
}

/// The desktop area of a full screen PC Mode window: all of the monitor but the taskbar.
fn window_view(screen: &ScreenGeometry) -> (u32, u32, f64) {
    let px = |v: f64| (v * screen.scale).round().clamp(0.0, 65_535.0) as u32;
    let height = screen.frame.height - f64::from(crate::pcmode::BAR_HEIGHT);
    (px(screen.frame.width), px(height), screen.scale)
}

/// What a restore leaves to do. `pending`: the journal still has something, of whichever phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AfterRestore {
    Done,
    OtherPhone,
    Left,
}

fn after_restore(outcome: SettingsRestoreOutcome, pending: bool) -> AfterRestore {
    match outcome {
        // Without a journal nothing of the phone was changed, whether it answers or not.
        SettingsRestoreOutcome::Unreachable if !pending => AfterRestore::Done,
        SettingsRestoreOutcome::Clean if !pending => AfterRestore::Done,
        SettingsRestoreOutcome::Clean => AfterRestore::OtherPhone,
        _ => AfterRestore::Left,
    }
}

/// The same for a phone that was only asked what an earlier session left. `shown`: the page already says that
/// something is not put back.
fn after_check(outcome: SettingsRestoreOutcome, pending: bool, shown: bool) -> AfterRestore {
    match outcome {
        // It did not say which phone it is, so it may owe nothing.
        SettingsRestoreOutcome::Unreachable if pending && !shown => AfterRestore::OtherPhone,
        _ => after_restore(outcome, pending),
    }
}

/// A phone is asked at most every [`RECOVERY_INTERVAL`]; another phone may be asked at once.
fn recovery_too_soon(last: Option<&(Serial, Instant)>, serial: &Serial, now: Instant) -> bool {
    last.is_some_and(|(s, at)| s == serial && now.saturating_duration_since(*at) < RECOVERY_INTERVAL)
}

/// `plan` for an embedded view of `width` x `height` device pixels.
fn plan_for_view(
    mut plan: DesktopDisplayPlan,
    width: u32,
    height: u32,
    scale: f64,
    s: &PcModeSettings,
) -> Option<DesktopDisplayPlan> {
    let d = planner::fit_area(width, height, scale, s.density, planner::ENCODER_LIMIT)?;
    (plan.width, plan.height, plan.dpi) = (d.width, d.height, d.dpi);
    plan.is_pixel_exact = d.width.abs_diff(width) < planner::ALIGNMENT && d.height.abs_diff(height) < planner::ALIGNMENT;
    Some(plan)
}

fn notify_weak(me: &Weak<PcMode>, text: &str) {
    if let Some(p) = me.upgrade() {
        p.notify(text);
    }
}

/// `screen` with Hyprland's usable area (bars excluded) as its work area, when that area lies on
/// this monitor; the planner then sizes the display for the space above the taskbar exactly.
pub fn with_work_area(mut screen: ScreenGeometry, area: Option<conduit_platform::hyprland::Geometry>) -> ScreenGeometry {
    let Some(a) = area else { return screen };
    let f = screen.frame;
    let (cx, cy) = (f64::from(a.x) + f64::from(a.width) / 2.0, f64::from(a.y) + f64::from(a.height) / 2.0);
    let inside = cx >= f.x && cx < f.x + f.width && cy >= f.y && cy < f.y + f.height;
    if inside && a.width > 0 && a.height > 0 {
        screen.work_area = LogicalRect {
            x: f64::from(a.x),
            y: f64::from(a.y),
            width: f64::from(a.width),
            height: f64::from(a.height),
        };
    }
    screen
}

/// Icons per `fetch_app_icons` request (as the Apps section).
const ICON_BATCH: usize = 24;
/// More tries for the app list and icons while the link is up.
const LOAD_TRIES: u8 = 3;
const LOAD_AGAIN: Duration = Duration::from_secs(3);
/// Icons are decoded for this long at a time.
const DECODE_TURN: Duration = Duration::from_millis(3);

type Pngs = Vec<(String, Vec<u8>)>;

/// Sends the icons of `wanted` in small parts: those in the cache `dir`, then the others from `fetch`.
/// `None` is a part the phone did not answer for; after the second one the rest is left out.
async fn read_icons<F>(wanted: Vec<(String, i64)>, dir: Option<std::path::PathBuf>, fetch: impl Fn(Vec<String>) -> F, tx: async_channel::Sender<Option<Pngs>>)
where
    F: std::future::Future<Output = Option<Pngs>>,
{
    let mut missing: Vec<String> = Vec::new();
    for part in wanted.chunks(ICON_BATCH) {
        let (dir, lookup) = (dir.clone(), part.to_vec());
        let read = tokio::task::spawn_blocking(move || dir.map(|d| read_cached_icons(&d, &lookup)).unwrap_or_default());
        let cached = read.await.unwrap_or_default();
        missing.extend(part.iter().filter(|(p, _)| !cached.iter().any(|(c, _)| c == p)).map(|(p, _)| p.clone()));
        if !cached.is_empty() && tx.send(Some(cached)).await.is_err() {
            return;
        }
    }
    let mut failed = 0;
    for part in missing.chunks(ICON_BATCH) {
        let icons = fetch(part.to_vec()).await.map(|mut i| {
            i.retain(|(_, png)| crate::features::policy::is_png_icon(png));
            i
        });
        failed += usize::from(icons.is_none());
        if tx.send(icons).await.is_err() || failed > 1 {
            return;
        }
    }
}

/// Fresh icons from the Apps section's cache (`<dir>/<package>.png`, mtime = the app's update
/// time). Read only.
fn read_cached_icons(dir: &std::path::Path, apps: &[(String, i64)]) -> Pngs {
    use crate::features::policy;
    let mut out = Vec::new();
    for (pkg, stamp) in apps {
        let Some(path) = policy::icon_path(dir, pkg) else { continue };
        let mtime = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_millis()).ok());
        let Some(mtime) = mtime else { continue };
        if !policy::icon_is_fresh(mtime, *stamp) {
            continue;
        }
        if let Ok(bytes) = std::fs::read(&path) {
            if policy::is_png_icon(&bytes) {
                out.push((pkg.clone(), bytes));
            }
        }
    }
    out
}

/// What the Quick Settings panel shows about the phone.
#[derive(Clone, Debug, Default)]
pub struct QuickState {
    pub system: Option<conduit_scrcpy::system::SystemState>,
    pub volume: Option<conduit_scrcpy::tasks::MediaVolume>,
    pub brightness: Option<conduit_scrcpy::quick::Brightness>,
}

/// What a phone toggle request may do on the current link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkDecision {
    Apply,
    /// Over a Wi-Fi link: ask first.
    Confirm,
    /// This computer is on the phone's hotspot: refuse.
    Refuse,
}

pub fn link_decision(toggle: SystemToggle, turning_on: bool, link: LinkContext) -> LinkDecision {
    if !toggle.needs_link_confirmation(turning_on, link.phone_hotspot, link.wireless_session) {
        return LinkDecision::Apply;
    }
    if link.phone_hotspot {
        LinkDecision::Refuse
    } else {
        LinkDecision::Confirm
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_scrcpy::pcmode::{DesktopDensity, DesktopWindowStyle};
    use conduit_scrcpy::{ScrcpyConfig, ScrcpyMode};

    #[test]
    fn icons_come_in_parts_and_a_failed_one_is_told() {
        const PNG: &[u8] = b"\x89PNG\r\n\x1a\n....";
        let run = |bad: fn(usize) -> bool| {
            let wanted: Vec<(String, i64)> = (0..ICON_BATCH * 4).map(|i| (format!("com.example.a{i}"), 0)).collect();
            let asked = std::sync::atomic::AtomicUsize::new(0);
            let fetch = |part: Vec<String>| {
                let n = asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                assert!(part.len() <= ICON_BATCH);
                async move { (!bad(n)).then(|| part.into_iter().map(|p| (p, PNG.to_vec())).collect()) }
            };
            let (tx, rx) = async_channel::unbounded();
            let rt = tokio::runtime::Builder::new_current_thread().build().expect("runtime");
            rt.block_on(read_icons(wanted, None, fetch, tx));
            std::iter::from_fn(|| rx.try_recv().ok()).map(|p| p.map(|p| p.len())).collect::<Vec<_>>()
        };
        let all = Some(ICON_BATCH);
        assert_eq!(run(|_| false), [all; 4]);
        assert_eq!(run(|n| n == 0), [None, all, all, all], "one bad answer costs only its own icons");
        assert_eq!(run(|_| true), [None, None], "a phone that is gone is not asked on");
    }

    #[test]
    fn desktop_options_follow_the_plan_and_settings() {
        let screen = ScreenGeometry {
            frame: LogicalRect { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0 },
            work_area: LogicalRect { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0 },
            scale: 1.0,
        };
        let plan = planner::plan(
            Resolution::MatchScreen,
            DesktopDensity::Standard,
            DesktopWindowStyle::FullScreen,
            &screen,
            planner::ENCODER_LIMIT,
        )
        .expect("plan");
        let s = PcModeSettings { move_apps_to_phone_on_close: true, ..PcModeSettings::default() };
        let o = desktop_options(&plan, &s, route::Route::Usb);
        assert!((8_000_000..16_000_000).contains(&o.bit_rate.unwrap_or(0)));
        assert_eq!((o.width, o.height), (plan.width, plan.height));
        assert!(!o.system_decorations);
        assert_eq!(o.codec, Some(VideoCodec::H264));
        let cfg = ScrcpyConfig::new(ScrcpyMode::Desktop(o)).with_serial("10AD5F1E2B");
        let argv = conduit_scrcpy::arguments(&cfg).expect("argv");
        assert!(argv.iter().any(|a| a.starts_with("--new-display=")));
    }

    #[test]
    fn an_embedded_view_gets_its_own_pixels() {
        let screen = ScreenGeometry {
            frame: LogicalRect { x: 0.0, y: 0.0, width: 1536.0, height: 864.0 },
            work_area: LogicalRect { x: 0.0, y: 0.0, width: 1536.0, height: 864.0 },
            scale: 1.25,
        };
        let s = PcModeSettings::default();
        let plan = planner::plan(s.resolution, s.density, s.style, &screen, planner::ENCODER_LIMIT).expect("plan");
        let v = plan_for_view(plan, 1400, 805, 1.25, &s).expect("view");
        assert_eq!((v.width, v.height, v.is_pixel_exact), (1400, 800, true));
        assert!(plan_for_view(plan, 200, 805, 1.25, &s).is_none());
    }

    #[test]
    fn monitor_choice() {
        let g = ScreenGeometry::default();
        let list = vec![
            Monitor { connector: Some("eDP-1".into()), label: "a".into(), geometry: g },
            Monitor { connector: Some("DP-1".into()), label: "b".into(), geometry: g },
        ];
        assert_eq!(choose_monitor(&list, Some("DP-1"), None).and_then(|m| m.connector).as_deref(), Some("DP-1"));
        assert_eq!(choose_monitor(&list, Some("HDMI-9"), Some("DP-1")).and_then(|m| m.connector).as_deref(), Some("DP-1"));
        assert_eq!(choose_monitor(&list, None, None).and_then(|m| m.connector).as_deref(), Some("eDP-1"));
        assert!(choose_monitor(&[], None, None).is_none());
    }

    #[test]
    fn link_rules() {
        let wifi = LinkContext { wireless_session: true, phone_hotspot: false };
        let hotspot = LinkContext { wireless_session: false, phone_hotspot: true };
        let usb = LinkContext::default();
        assert_eq!(link_decision(SystemToggle::Wifi, false, wifi), LinkDecision::Confirm);
        assert_eq!(link_decision(SystemToggle::Airplane, true, wifi), LinkDecision::Confirm);
        assert_eq!(link_decision(SystemToggle::Wifi, true, wifi), LinkDecision::Apply);
        assert_eq!(link_decision(SystemToggle::Wifi, true, hotspot), LinkDecision::Refuse);
        assert_eq!(link_decision(SystemToggle::Airplane, true, hotspot), LinkDecision::Refuse);
        assert_eq!(link_decision(SystemToggle::Wifi, false, usb), LinkDecision::Apply);
        assert_eq!(link_decision(SystemToggle::Bluetooth, false, wifi), LinkDecision::Apply);
    }

    #[test]
    fn a_retry_goes_on_for_the_phone_that_still_needs_it() {
        use SettingsRestoreOutcome::{Clean, Unreachable};
        assert_eq!(after_restore(Clean, false), AfterRestore::Done);
        // The phone that answered had no journal; the one that has it is away.
        assert_eq!(after_restore(Clean, true), AfterRestore::OtherPhone);
        assert_eq!(after_restore(Unreachable, true), AfterRestore::Left);
        // Nothing was changed, so nothing is left: the real reason stays on the page.
        assert_eq!(after_restore(Unreachable, false), AfterRestore::Done);
        // Only asked: a phone that does not answer may owe nothing, but what is shown already stays.
        assert_eq!(after_check(Unreachable, true, false), AfterRestore::OtherPhone);
        assert_eq!(after_check(Unreachable, true, true), AfterRestore::Left);
        assert_eq!(after_check(Clean, true, true), AfterRestore::OtherPhone);
        // Asking one phone does not make the other one wait.
        let now = Instant::now();
        let (a, b) = (Serial::parse("PHONE1").expect("a"), Serial::parse("PHONE2").expect("b"));
        let last = (a.clone(), now);
        assert!(recovery_too_soon(Some(&last), &a, now + Duration::from_secs(5)));
        assert!(!recovery_too_soon(Some(&last), &b, now + Duration::from_secs(5)));
        assert!(!recovery_too_soon(Some(&last), &a, now + RECOVERY_INTERVAL));
        assert!(!recovery_too_soon(None, &a, now));
    }
}
