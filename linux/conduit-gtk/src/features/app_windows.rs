//! Phone apps from the Apps page: "Open on phone" (`PhoneAppLauncher.swift`), "Open in PC Mode"
//! and "Open in Window" (`AppWindowController.swift`, one scrcpy `--new-display` window per
//! package).
//!
//! * Open on phone runs `adb -s <serial> shell monkey -p <package> -c
//!   android.intent.category.LAUNCHER 1` as an argument vector, after strict package validation.
//!   The serial is the paired phone's USB serial, or the armed encrypted Wi-Fi bridge (never a
//!   plain adb).
//! * Open in PC Mode hands the package to the running PC Mode desktop
//!   (`scrcpy_ui::pcmode::PcMode::launch_app`); it is offered only while PC Mode runs.
//! * App Windows go through the shared scrcpy controller (`crate::scrcpy_ui`), keyed
//!   `SessionKey::App(package)`, so they share the session manager with Mirror, Camera and PC
//!   Mode. The virtual display is the phone's own size (`wm size`, asked once per phone and
//!   cached), in portrait or landscape. Titles are `Conduit · <app>`.
//! * Seamless windows: on Hyprland the window opens floating, phone-shaped, centred on the
//!   focused monitor (later windows cascade), focused and never tiled or fullscreen; see
//!   [`place`]. Elsewhere scrcpy sizes its own window to the virtual display.
//!
//! Logs carry the session kind and exit status only, never package names or titles.

mod place;

pub use place::Orientation;

use crate::features::Observers;
use crate::ui::Ctx;
use conduit_adb::{Adb, Serial};
use conduit_platform::hyprland::{Dispatch, DispatchSyntax, Geometry, Hyprland, WindowAddress};
use conduit_scrcpy::config::window_title;
use conduit_scrcpy::{AppWindowOptions, ScrcpyConfig, ScrcpyMode, SessionKey};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Deadline for `monkey`.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(15);
/// Deadline for `wm size`.
const SIZE_TIMEOUT: Duration = Duration::from_secs(4);
/// How long to look for the new window after scrcpy started (it maps after the first frame).
const MAP_DEADLINE: Duration = Duration::from_secs(20);
const MAP_POLL: Duration = Duration::from_millis(60);

/// The `adb` arguments that open `package`'s launcher activity (pure; `None` for an invalid
/// package).
pub fn launch_args(package: &str) -> Option<Vec<String>> {
    if !conduit_scrcpy::names::is_valid_package(package) {
        return None;
    }
    Some(
        ["shell", "monkey", "-p", package, "-c", "android.intent.category.LAUNCHER", "1"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect(),
    )
}

/// The App Window configuration for `package` on a `display` (width, height) virtual display.
pub fn window_config(package: &str, label: &str, display: (u32, u32)) -> ScrcpyConfig {
    let options = AppWindowOptions {
        width: Some(display.0),
        height: Some(display.1),
        ..AppWindowOptions::conduit_default(package)
    };
    ScrcpyConfig::new(ScrcpyMode::AppWindow(options)).with_title(window_title::app_window(label, package))
}

/// scrcpy arguments for an App Window (pure; what the controller runs, before route tuning).
#[cfg_attr(not(test), allow(dead_code))]
pub fn window_args(
    package: &str,
    label: &str,
    serial: &str,
    display: (u32, u32),
) -> Result<Vec<String>, conduit_scrcpy::ConfigError> {
    conduit_scrcpy::arguments(&window_config(package, label, display).with_serial(serial))
}

/// What the background preparation found before scrcpy starts.
struct Prepared {
    /// The phone's display size, when `wm size` answered.
    phone: Option<(u32, u32)>,
    display: (u32, u32),
    hypr: Option<Hyprland>,
    /// Where the window should end up (Hyprland only).
    want: Option<Geometry>,
    /// The window rule installed for this launch, if any.
    rule: Option<String>,
}

pub struct AppWindows {
    ctx: Ctx,
    /// Whether this service already listens to the scrcpy controller's changes.
    linked: Cell<bool>,
    pub changed: Observers,
    /// The phone's display size per serial (asked once).
    phone_size: RefCell<HashMap<String, (u32, u32)>>,
    /// Packages whose window is being prepared or started.
    launching: RefCell<HashSet<String>>,
    /// Hyprland window addresses of open App Windows (for "Show window").
    addresses: RefCell<HashMap<String, WindowAddress>>,
    /// A connected Hyprland, once found.
    hypr: RefCell<Option<Hyprland>>,
    /// Window rules already installed in this run (identical rules are sent once).
    rules: RefCell<HashSet<String>>,
}

impl AppWindows {
    pub fn new(ctx: &Ctx) -> Rc<Self> {
        Rc::new(Self {
            ctx: ctx.clone(),
            linked: Cell::new(false),
            changed: Observers::default(),
            phone_size: RefCell::new(HashMap::new()),
            launching: RefCell::new(HashSet::new()),
            addresses: RefCell::new(HashMap::new()),
            hypr: RefCell::new(None),
            rules: RefCell::new(HashSet::new()),
        })
    }

    /// The shared scrcpy controller, forwarding its changes to this service's observers once.
    fn scrcpy(self: &Rc<Self>) -> Rc<crate::scrcpy_ui::Scrcpy> {
        let s = crate::scrcpy_ui::get(&self.ctx);
        if !self.linked.replace(true) {
            let weak = Rc::downgrade(self);
            s.changed.add(move || {
                if let Some(this) = weak.upgrade() {
                    this.prune();
                    this.changed.notify();
                }
            });
        }
        s
    }

    /// Starts forwarding the scrcpy controller's changes (PC Mode phase, windows closed in the
    /// compositor) to [`AppWindows::changed`]. Cheap; call once a page shows.
    pub fn link(self: &Rc<Self>) {
        let _ = self.scrcpy();
    }

    pub fn is_open(&self, package: &str) -> bool {
        crate::scrcpy_ui::existing().is_some_and(|s| s.is_running(&SessionKey::App(package.to_owned())))
    }

    /// The window is being prepared or scrcpy is starting.
    pub fn is_launching(&self, package: &str) -> bool {
        self.launching.borrow().contains(package)
    }

    /// Open App Windows.
    pub fn open_count(&self) -> usize {
        crate::scrcpy_ui::existing()
            .map(|s| s.sessions().iter().filter(|(k, _)| matches!(k, SessionKey::App(_))).count())
            .unwrap_or(0)
    }

    /// Whether PC Mode's desktop is up, so apps can be opened in it.
    pub fn pc_mode_running(&self) -> bool {
        crate::scrcpy_ui::existing()
            .is_some_and(|s| matches!(s.pcmode.phase(), conduit_scrcpy::pcmode::PcModePhase::Running(_)))
    }

    /// Forgets addresses of windows that closed.
    fn prune(&self) {
        let Some(s) = crate::scrcpy_ui::existing() else { return };
        self.addresses
            .borrow_mut()
            .retain(|pkg, _| s.is_running(&SessionKey::App(pkg.clone())));
    }

    /// Opens `package` in its own window on a new virtual display, or brings its window to the
    /// front when it is already open.
    pub fn open_window(self: &Rc<Self>, package: &str, label: &str, orientation: Orientation) {
        if !conduit_scrcpy::names::is_valid_package(package) {
            return self.ctx.toast("That app can't be opened in a window");
        }
        let scrcpy = self.scrcpy();
        let key = SessionKey::App(package.to_owned());
        if scrcpy.is_running(&key) {
            return self.focus(package);
        }
        if self.is_launching(package) {
            return;
        }
        if let Some(why) = scrcpy.scrcpy_blocker() {
            return self.ctx.toast(&why);
        }
        let Some(serial) = scrcpy.stream_target() else { return };
        let adb = self.ctx.adb();
        let title = window_title::app_window(label, package);
        // Windows still starting count too, so quick successive opens cascade.
        let slot = self.open_count() + self.launching.borrow().len();
        let cached = self.phone_size.borrow().get(serial.as_str()).copied();
        let hypr = self.hypr.borrow().clone();
        let installed = self.rules.borrow().clone();
        self.launching.borrow_mut().insert(package.to_owned());
        self.changed.notify();

        let (weak, phone) = (Rc::downgrade(self), self.ctx.hub.for_this_phone());
        let (pkg, lbl, ttl) = (package.to_owned(), label.to_owned(), title.clone());
        let target = serial.clone();
        self.ctx.hub.spawn(
            async move { prepare(adb, target, cached, hypr, installed, ttl, orientation, slot).await },
            move |prep: Prepared| {
                let Some(this) = weak.upgrade() else { return };
                if let Some(size) = prep.phone {
                    this.phone_size.borrow_mut().insert(serial.as_str().to_owned(), size);
                }
                if let Some(h) = &prep.hypr {
                    *this.hypr.borrow_mut() = Some(h.clone());
                }
                if let Some(rule) = prep.rule {
                    this.rules.borrow_mut().insert(rule);
                }
                if !phone.is_current() {
                    this.launching.borrow_mut().remove(&pkg);
                    return this.changed.notify();
                }
                let config = window_config(&pkg, &lbl, prep.display);
                let weak = Rc::downgrade(&this);
                let package = pkg.clone();
                let (hypr, want) = (prep.hypr, prep.want);
                this.scrcpy().start_session(SessionKey::App(pkg), config, serial, move |r| {
                    let Some(this) = weak.upgrade() else { return };
                    this.launching.borrow_mut().remove(&package);
                    match r {
                        Ok(pid) => {
                            if let Some(h) = hypr {
                                this.track(&package, pid, title, h, want);
                            }
                        }
                        Err(e) => this.ctx.toast(&format!("The app window did not open: {e}")),
                    }
                    this.changed.notify();
                });
            },
        );
    }

    /// Waits for the window of scrcpy `pid` to map, puts it where it belongs and focuses it.
    fn track(self: &Rc<Self>, package: &str, pid: u32, title: String, hypr: Hyprland, want: Option<Geometry>) {
        let weak = Rc::downgrade(self);
        let pkg = package.to_owned();
        self.ctx.hub.spawn(async move { settle(&hypr, pid, &title, want).await }, move |found| {
            let Some(this) = weak.upgrade() else { return };
            match found {
                Some(address) if this.is_open(&pkg) => {
                    this.addresses.borrow_mut().insert(pkg, address);
                    this.changed.notify();
                }
                Some(_) => {}
                None => log::info!("app window: no Hyprland window found to place"),
            }
        });
    }

    /// Brings `package`'s window to the front (Hyprland), or says it is open.
    pub fn focus(self: &Rc<Self>, package: &str) {
        let address = self.addresses.borrow().get(package).cloned();
        let hypr = self.hypr.borrow().clone();
        let (Some(address), Some(hypr)) = (address, hypr) else {
            return self.ctx.toast("That app's window is already open");
        };
        let ctx = self.ctx.clone();
        self.ctx.hub.spawn(
            async move { hypr.dispatch(&Dispatch::Focus(address)).await },
            move |r| {
                if r.is_err() {
                    ctx.toast("Couldn't bring the window to the front");
                }
            },
        );
    }

    /// Closes `package`'s window.
    pub fn close_window(self: &Rc<Self>, package: &str) {
        self.scrcpy().stop(SessionKey::App(package.to_owned()));
        self.addresses.borrow_mut().remove(package);
        self.changed.notify();
    }

    /// Opens `package` in the running PC Mode desktop.
    pub fn open_in_pc_mode(self: &Rc<Self>, package: &str) {
        if !conduit_scrcpy::names::is_valid_package(package) {
            return self.ctx.toast("Invalid app identifier");
        }
        if !self.pc_mode_running() {
            return self.ctx.toast("Start PC Mode first");
        }
        self.scrcpy().pcmode.launch_app(package);
    }

    /// Opens `package` on the phone's own screen through adb.
    pub fn open_on_phone(&self, package: &str) {
        let ctx = self.ctx.clone();
        self.open_on_phone_or(package, move |why| ctx.toast(&why));
    }

    /// The same, with `refused` told why it did not work (an alert's button, with no window in front).
    pub fn open_on_phone_or(&self, package: &str, refused: impl Fn(String) + 'static) {
        let Some(args) = launch_args(package) else {
            return refused("Invalid app identifier".to_owned());
        };
        let Some(adb) = self.ctx.adb() else {
            return refused("adb was not found; install android-tools".to_owned());
        };
        // USB, or the armed encrypted Wi-Fi bridge (same target as Mirror and App Windows).
        let Some(serial) = crate::scrcpy_ui::get(&self.ctx).stream_target() else {
            return refused("Opening apps on the phone needs USB, or Wireless scrcpy armed for Wi-Fi".to_owned());
        };
        self.ctx.hub.spawn(
            async move {
                let argv: Vec<&str> = args.iter().map(String::as_str).collect();
                adb.run(Some(&serial), &argv, LAUNCH_TIMEOUT).await.map(|o| o.success())
            },
            move |r| match r {
                Ok(true) => {}
                Ok(false) => refused("The phone couldn't open the app".to_owned()),
                Err(e) => refused(format!("Couldn't open the app on the phone: {e}")),
            },
        );
    }
}

/// Off the main thread: the phone's display size, Hyprland, the target geometry and the window
/// rule. Every step is optional; a failure only makes the window less tidy, never blocks it.
#[allow(clippy::too_many_arguments)]
async fn prepare(
    adb: Option<Adb>,
    serial: Serial,
    cached: Option<(u32, u32)>,
    hypr: Option<Hyprland>,
    installed: HashSet<String>,
    title: String,
    orientation: Orientation,
    slot: usize,
) -> Prepared {
    let phone = match (cached, adb) {
        (Some(s), _) => Some(s),
        (None, Some(adb)) => conduit_scrcpy::phone::run(
            &adb,
            &serial,
            &conduit_scrcpy::shell::apps::display_size(),
            SIZE_TIMEOUT,
            conduit_scrcpy::phone::RefusalCheck::On,
        )
        .await
        .ok()
        .and_then(|out| conduit_scrcpy::shell::apps::parse_wm_size(&out)),
        (None, None) => None,
    };
    let display = place::display_size(phone.unwrap_or(place::FALLBACK_PHONE), orientation);
    let hypr = match hypr {
        Some(h) => Some(h),
        None => Hyprland::connect().await.ok(),
    };
    let mut want = None;
    let mut rule = None;
    if let Some(h) = &hypr {
        if let Ok(monitors) = h.monitors().await {
            if let Some(m) = place::target_monitor(&monitors) {
                let area = m.usable_area();
                let g = place::geometry(place::window_size(display, area), area, slot);
                want = Some(g);
                if h.syntax() == DispatchSyntax::Lua {
                    if let Some(req) = place::float_rule_request(&title, (g.width, g.height)) {
                        if installed.contains(&req) || h.request(&req).await.is_ok_and(|r| r.trim_ascii() == b"ok") {
                            rule = Some(req);
                        }
                    }
                }
            }
        }
    }
    Prepared { phone, display, hypr, want, rule }
}

/// Finds the mapped window of scrcpy `pid`, makes it float at `want` (out of fullscreen) and
/// focuses it. Checks once more shortly after, since layouts can still be settling.
async fn settle(hypr: &Hyprland, pid: u32, title: &str, want: Option<Geometry>) -> Option<WindowAddress> {
    let started = Instant::now();
    let window = loop {
        if started.elapsed() > MAP_DEADLINE {
            return None;
        }
        tokio::time::sleep(MAP_POLL).await;
        let Ok(clients) = hypr.clients().await else { continue };
        if let Some(w) = place::find_window(&clients, pid, title) {
            break w.clone();
        }
    };
    let address = window.address.clone();
    for attempt in 0..2 {
        let current = if attempt == 0 {
            Some(window.clone())
        } else {
            tokio::time::sleep(Duration::from_millis(250)).await;
            hypr.clients().await.ok().and_then(|c| place::find_window(&c, pid, title).cloned())
        };
        let Some(w) = current else { break };
        if w.fullscreen && hypr.syntax() == DispatchSyntax::Lua {
            for req in place::leave_fullscreen_requests(&address) {
                let _ = hypr.request(&req).await;
            }
        }
        let mut batch = Vec::new();
        match want {
            Some(g) if !place::is_placed(&w, g) => batch.extend(Dispatch::place(&address, g, !w.floating)),
            None if !w.floating => batch.push(Dispatch::SetFloating(address.clone())),
            _ => {}
        }
        if attempt == 0 {
            batch.push(Dispatch::Focus(address.clone()));
        }
        if !batch.is_empty() && hypr.dispatch_batch(&batch).await.is_err() {
            log::info!("app window: Hyprland did not take the placement");
        }
    }
    Some(address)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_args_validate_the_package() {
        let a = launch_args("com.example.app").expect("args");
        assert_eq!(a[..4], ["shell", "monkey", "-p", "com.example.app"]);
        assert!(launch_args("com.example;reboot").is_none());
        assert!(launch_args("").is_none());
        assert!(launch_args("-p").is_none());
    }

    #[test]
    fn window_args_carry_serial_title_and_display_size() {
        let a = window_args("com.example.app", "Example", "10AD0B1C2D", (1260, 2800)).expect("argv");
        assert!(a.iter().any(|x| x == "--serial=10AD0B1C2D" || x == "10AD0B1C2D"));
        assert!(a.iter().any(|x| x.contains("Conduit · Example")));
        assert!(a.iter().any(|x| x.starts_with("--new-display=1260x2800")), "{a:?}");
        assert!(a.iter().any(|x| x == "--start-app=com.example.app"));
        assert!(!a.iter().any(|x| x.contains("fullscreen")));
        let land = window_args(
            "com.example.app",
            "Example",
            "10AD0B1C2D",
            place::display_size((1260, 2800), Orientation::Landscape),
        )
        .expect("argv");
        assert!(land.iter().any(|x| x.starts_with("--new-display=2800x1260")), "{land:?}");
        assert!(window_args("bad pkg", "x", "10AD0B1C2D", (1080, 2400)).is_err());
    }
}
