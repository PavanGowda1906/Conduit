//! The phone's apps, without a look: the list, icons, sizes, pins and recents, opening, and every
//! action on the phone (App info, Force stop, Clear cache, Uninstall, Install). Both Apps pages
//! read one shared [`Catalog`] and draw what it says; it holds no page widget.
//!
//! Every phone command goes to [`Catalog::phone_target`] only, and every question or queued install
//! is bound to the phone it was asked about (`ClientHub::for_this_phone`).
//!
//! Privacy: labels, paths and adb output stay in memory; nothing here is logged.

use crate::client::{error_text, HubEvent, SWITCHED};
use crate::design::icon::sym;
use crate::features::app_windows::Orientation;
use crate::features::{self, policy, Features, Observers};
use crate::ui::alerts::{one_phone, Link, LinkWatch};
use crate::ui::Ctx;
use adw::prelude::*;
use conduit_adb::{Adb, AdbError, AdbOutput, Serial};
use conduit_ffi::{AppInfo, ConduitError};
use conduit_scrcpy::shell;
use conduit_scrcpy::shell::apps::{AppSizes, PackageDetails};
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Icons per `fetch_app_icons` request (macOS `iconBatchSize`).
pub const ICON_BATCH: usize = 24;
/// Icon batches that may fail in a row before the rest waits for the next load.
const ICON_FAILURES: usize = 2;
/// `Settings::extra` key: a JSON array of pinned package names.
pub const KEY_PINNED: &str = "apps_pinned";
/// `Settings::extra` key: recently opened apps, `[{"p": package, "t": unix ms}]`, newest first.
pub const KEY_RECENT: &str = "apps_recent";
/// `Settings::extra` key: the catalogue sort (`name`, `recent`, `size`).
pub const KEY_SORT: &str = "apps_sort";
/// `Settings::extra` key: the catalogue filter (`all`, `user`, `system`).
pub const KEY_FILTER: &str = "apps_filter";
/// Most pinned apps.
pub const MAX_PINNED: usize = 8;
/// Most remembered recently opened apps.
pub const MAX_RECENT: usize = 12;

/// Deadlines for the app actions (Install covers large APKs over USB 2).
const APP_INFO_TIMEOUT: Duration = Duration::from_secs(10);
const DETAILS_TIMEOUT: Duration = Duration::from_secs(12);
const SIZES_TIMEOUT: Duration = Duration::from_secs(20);
const MANAGE_TIMEOUT: Duration = Duration::from_secs(20);
const UNINSTALL_TIMEOUT: Duration = Duration::from_secs(60);
const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);

/// Catalogue filters.
pub(crate) const FILTER_ALL: usize = 0;
pub(crate) const FILTER_USER: usize = 1;
pub(crate) const FILTER_SYSTEM: usize = 2;
/// Not remembered: at the next start nothing runs.
pub(crate) const FILTER_RUNNING: usize = 3;
pub(crate) const FILTER_KEYS: [&str; 3] = ["all", "user", "system"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SortMode {
    Name,
    Recent,
    Size,
}

impl SortMode {
    pub(crate) const ALL: [SortMode; 3] = [SortMode::Name, SortMode::Recent, SortMode::Size];

    pub(crate) fn key(self) -> &'static str {
        match self {
            SortMode::Name => "name",
            SortMode::Recent => "recent",
            SortMode::Size => "size",
        }
    }

    pub(crate) fn from_key(k: Option<&str>) -> SortMode {
        SortMode::ALL.into_iter().find(|m| Some(m.key()) == k).unwrap_or(SortMode::Name)
    }
}

/// Where the per-app sizes stand (one `dumpsys diskstats` per app list).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SizesState {
    NotLoaded,
    Loading,
    Loaded,
    Failed,
}


type SizesWaiter = Box<dyn FnOnce(&Rc<Catalog>)>;
type IconListener = Rc<dyn Fn(&HashSet<String>)>;

/// Where an install or uninstall stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JobState {
    /// In progress, with the action's symbol; the elapsed-time counter shows it is alive.
    Running(&'static str),
    Done,
    Failed,
}

/// What the page shows about the running or last install or uninstall.
#[derive(Clone, Debug)]
pub(crate) struct Job {
    pub(crate) state: JobState,
    pub(crate) title: String,
    pub(crate) body: String,
    /// Seconds since it started.
    pub(crate) elapsed: u64,
}

/// What a search, the filter and the sort leave of the list.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Listing {
    /// Packages in the order they show.
    pub(crate) packages: Vec<String>,
    pub(crate) total: usize,
    pub(crate) system: usize,
    /// Open in a window.
    pub(crate) running: usize,
    pub(crate) in_filter: usize,
}

pub(crate) struct Catalog {
    pub(crate) ctx: Ctx,
    pub(crate) f: Rc<Features>,
    pub(crate) demo: bool,
    pub(crate) link: Rc<LinkWatch>,
    demo_open: RefCell<HashSet<String>>,
    demo_pins: RefCell<Vec<String>>,
    demo_recent: RefCell<Vec<(String, i64)>>,
    /// Every launchable app (system ones included), by label.
    pub(crate) apps: RefCell<Vec<AppInfo>>,
    /// Package -> index in `apps`.
    pub(crate) index: RefCell<HashMap<String, usize>>,
    /// Icons with the update stamp they belong to.
    pub(crate) icons: RefCell<HashMap<String, (gdk::Texture, i64)>>,
    pub(crate) sizes: RefCell<HashMap<String, AppSizes>>,
    pub(crate) sizes_state: Cell<SizesState>,
    /// Only the newest measurement may land.
    sizes_gen: Cell<u64>,
    sizes_waiters: RefCell<Vec<SizesWaiter>>,
    /// Package -> when it was last opened from Conduit (for sorting).
    recent_at: RefCell<HashMap<String, i64>>,
    load_gen: Cell<u64>,
    pub(crate) loading: Cell<bool>,
    pub(crate) error: RefCell<Option<String>>,
    pub(crate) loaded_for: RefCell<Option<String>>,
    pub(crate) sort: Cell<SortMode>,
    pub(crate) filter: Cell<usize>,
    /// The packages on screen: their icons are fetched first.
    pub(crate) shown: RefCell<Vec<String>>,
    /// An install or uninstall is running (one at a time).
    pub(crate) busy: Cell<bool>,
    job_gen: Cell<u64>,
    pub(crate) job: RefCell<Option<Job>>,
    /// Whether somebody sees the page's status panel right now.
    pub(crate) job_seen: RefCell<Option<Box<dyn Fn() -> bool>>>,
    /// APKs waiting to be installed, in order.
    install_queue: RefCell<VecDeque<PathBuf>>,
    /// The list, the link, pins, windows or sizes changed.
    pub(crate) changed: Observers,
    /// `job` changed (once a second while one runs).
    pub(crate) job_changed: Observers,
    /// Another phone is the active one: what was typed for this one goes too.
    pub(crate) forgotten: Observers,
    icon_listeners: RefCell<Vec<IconListener>>,
}

thread_local!(static SHARED: RefCell<Option<Rc<Catalog>>> = const { RefCell::new(None) });

/// The one catalogue, made when it is first needed.
pub(crate) fn shared(ctx: &Ctx) -> Rc<Catalog> {
    if let Some(c) = SHARED.with(|s| s.borrow().clone()) {
        return c;
    }
    let c = Catalog::start(ctx);
    SHARED.with(|s| *s.borrow_mut() = Some(Rc::clone(&c)));
    c
}

impl Catalog {
    fn start(ctx: &Ctx) -> Rc<Catalog> {
        let f = features::start(ctx);
        f.app_windows.link();
        let demo = crate::design::demo::enabled();
        let link = LinkWatch::new(ctx, demo);
        let (filter, sort) = {
            let s = ctx.settings.borrow();
            let filter = s
                .extra
                .get(KEY_FILTER)
                .and_then(|v| v.as_str())
                .and_then(|k| FILTER_KEYS.iter().position(|f| *f == k))
                .unwrap_or(FILTER_ALL);
            (filter, SortMode::from_key(s.extra.get(KEY_SORT).and_then(|v| v.as_str())))
        };
        let this = Rc::new(Catalog {
            ctx: ctx.clone(),
            f,
            demo,
            link: Rc::clone(&link),
            demo_open: RefCell::default(),
            demo_pins: RefCell::default(),
            demo_recent: RefCell::default(),
            apps: RefCell::default(),
            index: RefCell::default(),
            icons: RefCell::default(),
            sizes: RefCell::default(),
            sizes_state: Cell::new(SizesState::NotLoaded),
            sizes_gen: Cell::new(0),
            sizes_waiters: RefCell::default(),
            recent_at: RefCell::default(),
            load_gen: Cell::new(0),
            loading: Cell::new(false),
            error: RefCell::new(None),
            loaded_for: RefCell::new(None),
            sort: Cell::new(sort),
            filter: Cell::new(filter),
            shown: RefCell::default(),
            busy: Cell::new(false),
            job_gen: Cell::new(0),
            job: RefCell::new(None),
            job_seen: RefCell::new(None),
            install_queue: RefCell::default(),
            changed: Observers::default(),
            job_changed: Observers::default(),
            forgotten: Observers::default(),
            icon_listeners: RefCell::default(),
        });
        if demo {
            *this.demo_open.borrow_mut() = demo::OPEN.iter().map(|s| (*s).to_owned()).collect();
            *this.demo_pins.borrow_mut() = demo::PINNED.iter().map(|s| (*s).to_owned()).collect();
            let now = now_ms();
            *this.demo_recent.borrow_mut() = demo::RECENT
                .iter()
                .enumerate()
                .map(|(i, p)| ((*p).to_owned(), now - (i as i64 + 1) * 3_600_000))
                .collect();
        }
        this.reload_recent_map();
        let weak = Rc::downgrade(&this);
        this.f.app_windows.changed.add(move || {
            if let Some(c) = weak.upgrade() {
                c.changed.notify();
            }
        });
        let weak = Rc::downgrade(&this);
        ctx.hub.subscribe(move |ev| {
            if let (HubEvent::PhoneChanged, Some(c)) = (ev, weak.upgrade()) {
                c.forget_phone();
            }
        });
        let weak = Rc::downgrade(&this);
        link.connect(move |l| {
            let Some(c) = weak.upgrade().filter(|c| !c.demo) else { return };
            // Load once per phone session (the list rarely changes; Refresh reloads it).
            let key = c.ctx.state.with(|d| (l == Link::Live).then(|| format!("{}:{}", d.phone_name(), d.session.epoch)));
            if key.is_some() && *c.loaded_for.borrow() != key {
                c.loaded_for.replace(key);
                c.refresh();
            } else {
                c.changed.notify();
            }
        });
        if demo {
            this.refresh();
        }
        this
    }

    /// `f` runs with the packages whose icon just arrived.
    pub(crate) fn connect_icons(&self, f: impl Fn(&HashSet<String>) + 'static) {
        self.icon_listeners.borrow_mut().push(Rc::new(f));
    }

    fn tell_icons(&self, fresh: &HashSet<String>) {
        let fs: Vec<IconListener> = self.icon_listeners.borrow().iter().map(Rc::clone).collect();
        for f in fs {
            f(fresh);
        }
    }

    /// The launcher icon, once it is known.
    pub(crate) fn icon(&self, package: &str) -> Option<gdk::Texture> {
        self.icons.borrow().get(package).map(|(t, _)| t.clone())
    }

    /// The sample's symbol in a demo run.
    pub(crate) fn sample_symbol(&self, package: &str) -> Option<&'static str> {
        if self.demo { demo::symbol(package) } else { None }
    }

    /// Chooses which apps show (all, downloaded, system, running) and remembers it.
    pub(crate) fn set_filter(&self, filter: usize) {
        self.filter.set(filter);
        self.save(KEY_FILTER, FILTER_KEYS.get(filter).copied().unwrap_or("all"));
        self.changed.notify();
    }

    /// Chooses the order and remembers it.
    pub(crate) fn set_sort(self: &Rc<Self>, sort: SortMode) {
        self.sort.set(sort);
        self.save(KEY_SORT, sort.key());
        if sort == SortMode::Size {
            self.load_sizes(None);
        }
        self.changed.notify();
    }

    fn save(&self, key: &'static str, value: &str) {
        if !self.demo {
            let value = serde_json::Value::String(value.to_owned());
            self.ctx.update_settings(|s| {
                s.extra.insert(key.to_owned(), value);
            });
        }
    }

    /// The apps that `query` (lower case), the filter and the sort leave.
    pub(crate) fn listing(&self, query: &str) -> Listing {
        let (mode, filter) = (self.sort.get(), self.filter.get());
        let mut l = Listing::default();
        let apps = self.apps.borrow();
        let mut v: Vec<&AppInfo> = Vec::new();
        for a in apps.iter() {
            l.total += 1;
            l.system += usize::from(a.is_system);
            let running = self.is_open(&a.package);
            l.running += usize::from(running);
            if filter_matches(a, filter, running) {
                l.in_filter += 1;
                if policy::app_matches(&a.label, &a.package, query) {
                    v.push(a);
                }
            }
        }
        // `apps` is sorted by name already.
        if mode != SortMode::Name {
            let (recent, sizes) = (self.recent_at.borrow(), self.sizes.borrow());
            v.sort_by(|a, b| compare_apps(a, b, mode, &recent, &sizes));
        }
        l.packages = v.into_iter().map(|a| a.package.clone()).collect();
        l
    }

    /// Nothing in the filter matches `query`, but another app on the phone does.
    pub(crate) fn hidden_by_filter(&self, query: &str) -> bool {
        self.filter.get() != FILTER_ALL && self.apps.borrow().iter().any(|a| policy::app_matches(&a.label, &a.package, query))
    }

    /// The phone's own view of `package`; `done` gets it, or a line that says why not.
    pub(crate) fn load_details(&self, app: &AppInfo, done: impl FnOnce(Result<PackageDetails, &'static str>) + 'static) {
        if self.demo {
            return done(Ok(demo::details(app)));
        }
        let (Ok(cmd), Ok((adb, serial))) = (shell::apps::package_details(&app.package), self.phone_target()) else {
            return done(Err("Plug in the cable, or turn on Screen over Wi-Fi in Settings."));
        };
        let pkg = app.package.clone();
        self.ctx.hub.spawn(
            async move {
                conduit_scrcpy::phone::run(&adb, &serial, &cmd, DETAILS_TIMEOUT, conduit_scrcpy::phone::RefusalCheck::Off)
                    .await
                    .map(|out| PackageDetails::parse(&out, &pkg))
            },
            move |r| {
                done(match r {
                    Ok(Some(d)) => Ok(d),
                    Ok(None) => Err("The phone no longer lists this app. It may have been uninstalled."),
                    Err(_) => Err("The phone didn't answer. Check the connection and try again."),
                })
            },
        );
    }

    pub(crate) fn connected(&self) -> bool {
        self.link.get() == Link::Live
    }

    pub(crate) fn phone_name(&self) -> String {
        if self.demo {
            let new = crate::design::mac::enabled();
            (if new { crate::design::demo::MAC_PHONE } else { crate::design::demo::DEVICE_NAME }).to_owned()
        } else {
            self.ctx.state.with(|d| d.phone_name())
        }
    }

    pub(crate) fn app(&self, package: &str) -> Option<AppInfo> {
        let i = *self.index.borrow().get(package)?;
        self.apps.borrow().get(i).cloned()
    }

    pub(crate) fn is_open(&self, package: &str) -> bool {
        if self.demo {
            self.demo_open.borrow().contains(package)
        } else {
            self.f.app_windows.is_open(package)
        }
    }

    pub(crate) fn is_launching(&self, package: &str) -> bool {
        !self.demo && self.f.app_windows.is_launching(package)
    }

    pub(crate) fn pc_mode_running(&self) -> bool {
        !self.demo && self.f.app_windows.pc_mode_running()
    }

    /// Pinned packages, valid names only, in pin order.
    pub(crate) fn pinned(&self) -> Vec<String> {
        if self.demo {
            return self.demo_pins.borrow().clone();
        }
        let s = self.ctx.settings.borrow();
        parse_pins(s.extra.get(KEY_PINNED))
    }

    pub(crate) fn toggle_pin(self: &Rc<Self>, package: &str) {
        let pins = self.pinned();
        if !pins.iter().any(|p| p == package) && pins.len() >= MAX_PINNED {
            self.ctx.toast(&format!("You can pin up to {MAX_PINNED} apps"));
            return;
        }
        let next = toggle_pin_list(&pins, package, MAX_PINNED);
        if self.demo {
            *self.demo_pins.borrow_mut() = next;
        } else {
            self.ctx.update_settings(|s| {
                s.extra.insert(
                    KEY_PINNED.to_owned(),
                    serde_json::Value::Array(next.into_iter().map(serde_json::Value::String).collect()),
                );
            });
        }
        self.changed.notify();
    }

    /// Recently opened apps, newest first.
    pub(crate) fn recent(&self) -> Vec<(String, i64)> {
        if self.demo {
            return self.demo_recent.borrow().clone();
        }
        let s = self.ctx.settings.borrow();
        parse_recent(s.extra.get(KEY_RECENT))
    }

    pub(crate) fn reload_recent_map(&self) {
        *self.recent_at.borrow_mut() = self.recent().into_iter().collect();
    }

    /// Remembers that `package` was just opened.
    pub(crate) fn note_recent(self: &Rc<Self>, package: &str) {
        let next = push_recent(&self.recent(), package, now_ms(), MAX_RECENT);
        if self.demo {
            *self.demo_recent.borrow_mut() = next;
        } else {
            self.ctx.update_settings(|s| {
                s.extra.insert(KEY_RECENT.to_owned(), recent_value(&next));
            });
        }
        self.reload_recent_map();
        self.changed.notify();
    }

    /// The default action: the app's window, opened or brought to the front.
    pub(crate) fn open_or_show(self: &Rc<Self>, app: &AppInfo) {
        if self.is_open(&app.package) {
            self.show_window(&app.package);
        } else if !self.is_launching(&app.package) {
            self.open_window(&app.package, display_name(app), Orientation::Portrait);
        }
    }

    pub(crate) fn open_window(self: &Rc<Self>, package: &str, label: &str, orientation: Orientation) {
        if self.demo {
            self.demo_open.borrow_mut().insert(package.to_owned());
            self.note_recent(package);
            self.f.app_windows.changed.notify();
            return;
        }
        if !self.connected() {
            return self.ctx.toast("The phone isn't connected right now");
        }
        if !self.is_open(package) {
            self.note_recent(package);
        }
        self.f.app_windows.open_window(package, label, orientation);
    }

    /// The app among this computer's own.
    pub(crate) fn add_to_menu(self: &Rc<Self>, package: &str, label: &str) {
        if self.demo {
            return self.ctx.toast("Sample app: nothing to add");
        }
        let png = self.icon(package).map(|t| t.save_to_png_bytes().to_vec());
        self.f.phone_apps.add(package, label, png);
    }

    pub(crate) fn open_on_phone(self: &Rc<Self>, package: &str) {
        if self.demo {
            return self.ctx.toast("Sample app: nothing to open");
        }
        self.note_recent(package);
        self.f.app_windows.open_on_phone(package);
    }

    pub(crate) fn open_in_pc_mode(self: &Rc<Self>, package: &str) {
        if self.demo {
            return self.ctx.toast("Sample app: nothing to open");
        }
        self.note_recent(package);
        self.f.app_windows.open_in_pc_mode(package);
    }

    pub(crate) fn show_window(self: &Rc<Self>, package: &str) {
        if self.demo {
            return self.ctx.toast("Sample app window");
        }
        self.f.app_windows.focus(package);
    }

    /// Closing its window hands the app back to the phone.
    pub(crate) fn goes_back_to_phone(&self, package: &str) -> bool {
        self.f.app_windows.goes_back_to_phone(package)
    }

    pub(crate) fn close_window(&self, package: &str) {
        if self.demo {
            self.demo_open.borrow_mut().remove(package);
            self.f.app_windows.changed.notify();
        } else {
            self.f.app_windows.close_window(package);
        }
    }

    /// `None` when there is no home folder: icons are then fetched but not cached on disk.
    pub(crate) fn cache_dir(&self) -> Option<PathBuf> {
        let name = self.ctx.state.with(|d| d.phone_name());
        let base = conduit_platform::paths::cache_dir().ok()?;
        Some(base.join("AppIcons").join(policy::sanitized_device_name(Some(&name))))
    }

    pub(crate) fn set_apps(self: &Rc<Self>, mut list: Vec<AppInfo>) {
        list.sort_by_cached_key(|a| (display_name(a).to_lowercase(), a.package.clone()));
        if *self.apps.borrow() == list {
            // The usual case after a reconnect: nothing to do, nothing to flash.
            return self.changed.notify();
        }
        let keep: HashSet<String> = list.iter().map(|a| a.package.clone()).collect();
        self.icons.borrow_mut().retain(|k, _| keep.contains(k));
        *self.index.borrow_mut() = list.iter().enumerate().map(|(i, a)| (a.package.clone(), i)).collect();
        *self.apps.borrow_mut() = list;
        // Sizes belong to one app list: the last ones stay on screen until new ones are in.
        let asked = self.sizes_state.replace(SizesState::NotLoaded) == SizesState::Loading;
        if asked || self.sort.get() == SortMode::Size {
            self.load_sizes(None);
        }
        self.changed.notify();
    }

    /// Another phone is the active one: this list was the previous phone's.
    pub(crate) fn forget_phone(self: &Rc<Self>) {
        if self.demo {
            return;
        }
        self.load_gen.set(self.load_gen.get() + 1);
        self.loading.set(false);
        self.loaded_for.borrow_mut().take();
        self.error.borrow_mut().take();
        self.icons.borrow_mut().clear();
        self.sizes_gen.set(self.sizes_gen.get() + 1);
        self.sizes.borrow_mut().clear();
        self.sizes_state.set(SizesState::Failed);
        self.finish_sizes();
        self.sizes_state.set(SizesState::NotLoaded);
        self.install_queue.borrow_mut().clear();
        self.apps.borrow_mut().clear();
        self.index.borrow_mut().clear();
        self.shown.borrow_mut().clear();
        self.forgotten.notify();
        self.changed.notify();
    }

    pub(crate) fn refresh(self: &Rc<Self>) {
        if self.demo {
            self.set_apps(demo::apps());
            return;
        }
        if !self.connected() {
            return self.changed.notify();
        }
        let gen = self.load_gen.get() + 1;
        self.load_gen.set(gen);
        self.loading.set(true);
        self.error.borrow_mut().take();
        self.changed.notify();
        let weak = Rc::downgrade(self);
        // Always the full list (system apps included): the filter works on it without a reload.
        self.ctx.hub.call(
            move |c| async move { c.list_apps(true).await },
            move |r: Result<Vec<AppInfo>, ConduitError>| {
                let Some(p) = weak.upgrade() else { return };
                if p.load_gen.get() != gen {
                    return;
                }
                p.loading.set(false);
                match r {
                    Ok(list) => {
                        p.set_apps(list);
                        p.load_icons(gen);
                    }
                    Err(e) => {
                        *p.error.borrow_mut() = Some(match e {
                            ConduitError::Remote { status: 404 } => "Update the Conduit app on the phone".to_owned(),
                            other => error_text(&other),
                        });
                        p.changed.notify();
                    }
                }
            },
        );
    }

    /// Disk cache first, then the phone for missing or stale icons, in batches: the apps on
    /// screen first. A batch the phone can't answer does not stop the others.
    pub(crate) fn load_icons(self: &Rc<Self>, gen: u64) {
        let dir = self.cache_dir();
        let wanted: Vec<(String, i64)> = {
            let icons = self.icons.borrow();
            let fresh = |a: &AppInfo| icons.get(&a.package).is_some_and(|(_, stamp)| *stamp == a.last_update_ms);
            // Pinned and recent first: they are on the first screen.
            let (pins, recent) = (self.pinned(), self.recent());
            let (shown, apps, index) = (self.shown.borrow(), self.apps.borrow(), self.index.borrow());
            let first = pins.iter().chain(recent.iter().map(|(p, _)| p)).chain(shown.iter());
            let mut seen = HashSet::new();
            first
                .filter_map(|p| index.get(p).and_then(|i| apps.get(*i)))
                .chain(apps.iter())
                .filter(|a| conduit_scrcpy::names::is_valid_package(&a.package) && !fresh(a) && seen.insert(a.package.clone()))
                .map(|a| (a.package.clone(), a.last_update_ms))
                .collect()
        };
        let Some(client) = self.ctx.hub.client().filter(|_| !wanted.is_empty()) else { return };
        let (tx, rx) = async_channel::bounded::<Vec<(String, i64, gdk::Texture)>>(4);
        self.ctx.hub.runtime().spawn(async move {
            let stamps: HashMap<String, i64> = wanted.iter().cloned().collect();
            let mut have: HashSet<String> = HashSet::new();
            if let Some(d) = dir.clone() {
                for part in wanted.chunks(ICON_BATCH * 2) {
                    let (d, part) = (d.clone(), part.to_vec());
                    let got = tokio::task::spawn_blocking(move || {
                        let stamps: HashMap<&str, i64> = part.iter().map(|(p, s)| (p.as_str(), *s)).collect();
                        decode_icons(read_cached(&d, &part), |p| stamps.get(p).copied().unwrap_or_default())
                    })
                    .await
                    .unwrap_or_default();
                    have.extend(got.iter().map(|(p, _, _)| p.clone()));
                    if !got.is_empty() && tx.send(got).await.is_err() {
                        return;
                    }
                }
            }
            let missing: Vec<String> = wanted.into_iter().map(|(p, _)| p).filter(|p| !have.contains(p)).collect();
            let mut failures = 0;
            for batch in missing.chunks(ICON_BATCH) {
                let fetched = match client.fetch_app_icons(batch.to_vec()).await {
                    Ok(f) => {
                        failures = 0;
                        f
                    }
                    Err(_) => {
                        failures += 1;
                        if failures >= ICON_FAILURES {
                            return;
                        }
                        continue;
                    }
                };
                let icons: Vec<(String, Vec<u8>)> = fetched
                    .into_iter()
                    .filter(|i| policy::is_png_icon(&i.png_bytes))
                    .map(|i| (i.package, i.png_bytes))
                    .collect();
                let to_write: Vec<(String, Vec<u8>, i64)> =
                    icons.iter().filter_map(|(p, b)| stamps.get(p).map(|s| (p.clone(), b.clone(), *s))).collect();
                let (dir, stamps) = (dir.clone(), stamps.clone());
                let got = tokio::task::spawn_blocking(move || {
                    if let Some(d) = dir {
                        write_cache(&d, &to_write);
                    }
                    decode_icons(icons, |p| stamps.get(p).copied().unwrap_or_default())
                })
                .await
                .unwrap_or_default();
                if tx.send(got).await.is_err() {
                    return;
                }
            }
        });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(batch) = rx.recv().await {
                let Some(p) = weak.upgrade().filter(|p| p.load_gen.get() == gen) else { return };
                let mut fresh = HashSet::new();
                for (pkg, stamp, tex) in batch {
                    fresh.insert(pkg.clone());
                    p.icons.borrow_mut().insert(pkg, (tex, stamp));
                }
                p.tell_icons(&fresh);
            }
        });
    }

    /// Per-app sizes from one `dumpsys diskstats`; `then` runs once they are in (or failed).
    pub(crate) fn load_sizes(self: &Rc<Self>, then: Option<SizesWaiter>) {
        if let Some(f) = then {
            self.sizes_waiters.borrow_mut().push(f);
        }
        match self.sizes_state.get() {
            SizesState::Loading => return,
            SizesState::Loaded => return self.finish_sizes(),
            // A failed measurement is retried when asked for again.
            SizesState::NotLoaded | SizesState::Failed => {}
        }
        if self.demo {
            *self.sizes.borrow_mut() = self.apps.borrow().iter().map(|a| (a.package.clone(), demo::sizes(&a.package))).collect();
            self.sizes_state.set(SizesState::Loaded);
            return self.finish_sizes();
        }
        let Ok((adb, serial)) = self.phone_target() else {
            self.sizes_state.set(SizesState::Failed);
            return self.finish_sizes();
        };
        self.sizes_state.set(SizesState::Loading);
        let gen = self.sizes_gen.get() + 1;
        self.sizes_gen.set(gen);
        let weak = Rc::downgrade(self);
        self.ctx.hub.spawn(
            async move {
                conduit_scrcpy::phone::run(
                    &adb,
                    &serial,
                    &shell::apps::disk_stats(),
                    SIZES_TIMEOUT,
                    conduit_scrcpy::phone::RefusalCheck::Off,
                )
                .await
                .map(|out| shell::apps::parse_disk_stats(&out))
            },
            move |r| {
                // Superseded: the newer run answers everyone who waits.
                let Some(p) = weak.upgrade().filter(|p| p.sizes_gen.get() == gen) else { return };
                match r {
                    Ok(map) if !map.is_empty() => {
                        *p.sizes.borrow_mut() = map;
                        p.sizes_state.set(SizesState::Loaded);
                    }
                    _ => p.sizes_state.set(SizesState::Failed),
                }
                p.finish_sizes();
            },
        );
    }

    pub(crate) fn finish_sizes(self: &Rc<Self>) {
        let waiters: Vec<SizesWaiter> = self.sizes_waiters.borrow_mut().drain(..).collect();
        for w in waiters {
            w(self);
        }
        if self.sort.get() == SortMode::Size {
            self.changed.notify();
        }
    }

    /// adb and the paired phone's serial (USB or bridge), or why there are none. Never a plain `adb`.
    pub(crate) fn phone_target(&self) -> Result<(Adb, Serial), &'static str> {
        let adb = self.ctx.adb().ok_or("adb was not found; install android-tools")?;
        // USB, or the armed encrypted Wi-Fi bridge.
        let serial = crate::scrcpy_ui::get(&self.ctx)
            .stream_target()
            .ok_or("Plug in the cable, or turn on Screen over Wi-Fi in Settings.")?;
        Ok((adb, serial))
    }

    /// Opens the app's Android "App info" page on the phone screen.
    pub(crate) fn open_app_info(self: &Rc<Self>, package: &str, label: &str) {
        let name = name_or_package(label, package).to_owned();
        if self.demo {
            return self.ctx.toast("Sample app: nothing to open");
        }
        let Ok(cmd) = shell::app_info(package) else {
            return self.ctx.toast("Invalid app identifier");
        };
        let (adb, serial) = match self.phone_target() {
            Ok(t) => t,
            Err(why) => return self.ctx.toast(why),
        };
        let line = cmd.to_shell_line();
        let ctx = self.ctx.clone();
        self.ctx.hub.spawn(
            async move { adb.shell(&serial, &line, APP_INFO_TIMEOUT).await },
            move |r: Result<AdbOutput, AdbError>| match r {
                Ok(out) => {
                    let text = output_text(&out);
                    match shell::refusal(&text) {
                        None if out.success() => ctx.toast(&format!("Opened App info for {name} on the phone.")),
                        refused => ctx.toast(&format!(
                            "The phone couldn't open App info: {}",
                            refused.map(str::to_owned).unwrap_or_else(|| format!("adb exited with status {}", out.status))
                        )),
                    }
                }
                Err(AdbError::Timeout) => ctx.toast("The phone did not answer in time"),
                Err(e) => ctx.toast(&format!("Couldn't open App info: {e}")),
            },
        );
    }

    /// `am force-stop`: every process of the app ends; its window (if any) shows the app closed.
    pub(crate) fn force_stop(self: &Rc<Self>, package: &str, label: &str) {
        let name = name_or_package(label, package).to_owned();
        if self.demo {
            return self.ctx.toast(&format!("Sample app: {name} stopped"));
        }
        let cmd = match shell::apps::force_stop(package) {
            Ok(cmd) => cmd,
            Err(shell::ShellError::InvalidArgument(why)) => return self.ctx.toast(why),
        };
        let (adb, serial) = match self.phone_target() {
            Ok(t) => t,
            Err(why) => return self.ctx.toast(why),
        };
        let ctx = self.ctx.clone();
        self.ctx.hub.spawn(
            async move {
                conduit_scrcpy::phone::run(&adb, &serial, &cmd, MANAGE_TIMEOUT, conduit_scrcpy::phone::RefusalCheck::On).await
            },
            move |r| match r {
                Ok(_) => ctx.toast(&format!("Stopped {name}")),
                Err(e) => ctx.toast(&format!("Couldn't stop {name}: {e}")),
            },
        );
    }

    /// `pm clear --cache-only`, Android 14 and later: only the cache goes; `done` runs on success.
    pub(crate) fn clear_cache(self: &Rc<Self>, package: &str, label: &str, done: impl FnOnce(&Rc<Catalog>) + 'static) {
        let name = name_or_package(label, package).to_owned();
        if self.demo {
            return self.ctx.toast(&format!("Sample app: {name}'s cache cleared"));
        }
        if shell::apps::clear_cache(package, "").is_err() {
            return self.ctx.toast("Invalid app identifier");
        }
        let (adb, serial) = match self.phone_target() {
            Ok(t) => t,
            Err(why) => return self.ctx.toast(why),
        };
        let package = package.to_owned();
        let weak = Rc::downgrade(self);
        self.ctx.hub.spawn(
            async move {
                // Asked of this very phone, right before: an older one would delete all of the app's data.
                let sdk = adb.shell(&serial, &shell::apps::sdk_level().to_shell_line(), MANAGE_TIMEOUT).await?;
                match shell::apps::clear_cache(&package, &output_text(&sdk)) {
                    Ok(Some(cmd)) => adb.shell(&serial, &cmd.to_shell_line(), MANAGE_TIMEOUT).await.map(Some),
                    _ => Ok(None),
                }
            },
            move |r: Result<Option<AdbOutput>, AdbError>| {
                let Some(p) = weak.upgrade() else { return };
                let answer = match r.transpose() {
                    Some(r) => verdict(r, "The phone did not answer in time"),
                    None => return p.ctx.toast("Clearing only the cache needs Android 14 or later on the phone."),
                };
                match answer {
                    Ok(()) => {
                        p.ctx.toast(&format!("Cleared {name}'s cache"));
                        done(&p);
                    }
                    Err(why) => p.ctx.toast(&format!("Couldn't clear {name}'s cache: {why}")),
                }
            },
        );
    }

    /// Asks before uninstalling, naming the app and the phone. Cancel is the default.
    pub(crate) fn confirm_uninstall(self: &Rc<Self>, package: &str, label: &str, card: impl FnOnce(&str) -> gtk::Widget) {
        if !shell::can_uninstall(package, false) {
            return self.ctx.toast("Conduit's phone companion can't be uninstalled from here");
        }
        let name = name_or_package(label, package).to_owned();
        let phone = self.phone_name();
        let dialog = adw::AlertDialog::new(
            Some(&format!("Uninstall {name}?")),
            Some(&format!(
                "{name} and all of its data will be removed from {phone}. This can't be undone from this computer."
            )),
        );
        dialog.add_css_class("cg-apps-confirm");
        crate::ui::mac::apps_css::question(&dialog);
        dialog.set_extra_child(Some(&card(&name)));
        dialog.add_responses(&[("cancel", "Cancel"), ("uninstall", "Uninstall")]);
        dialog.set_response_appearance("uninstall", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        one_phone(&self.ctx, &dialog);
        let window = self.ctx.window();
        let weak = Rc::downgrade(self);
        let pkg = package.to_owned();
        self.ctx.hub.for_this_phone().when(async move { dialog.choose_future(window.as_ref()).await }, move |answer| {
            if answer == "uninstall" {
                if let Some(p) = weak.upgrade() {
                    p.uninstall(&pkg, &name);
                }
            }
        });
    }

    pub(crate) fn uninstall(self: &Rc<Self>, package: &str, name: &str) {
        if self.demo {
            return self.ctx.toast("Sample app: nothing to uninstall");
        }
        let cmd = match shell::uninstall_user0(package) {
            Ok(c) => c,
            Err(_) => return self.ctx.toast("Invalid app identifier"),
        };
        let (adb, serial) = match self.phone_target() {
            Ok(t) => t,
            Err(why) => return self.ctx.toast(why),
        };
        let phone = self.phone_name();
        let Some(gen) = self.begin_job(
            sym::DELETE,
            &format!("Uninstalling {name}"),
            &format!("Removing it and its data from {phone}."),
        ) else {
            return;
        };
        if self.is_open(package) {
            self.close_window(package);
        }
        let line = cmd.to_shell_line();
        let (weak, bound) = (Rc::downgrade(self), self.ctx.hub.for_this_phone());
        let (pkg, name) = (package.to_owned(), name.to_owned());
        self.ctx.hub.spawn(
            async move { adb.shell(&serial, &line, UNINSTALL_TIMEOUT).await },
            move |r: Result<AdbOutput, AdbError>| {
                let Some(p) = weak.upgrade() else { return };
                match verdict(r, "The phone did not answer within a minute. Check the phone's screen.") {
                    Ok(()) => {
                        p.end_job(gen, true, &format!("Uninstalled {name}"), &format!("It's gone from {phone}, along with its data."));
                        // The pins on screen are the active phone's.
                        if bound.is_current() && p.pinned().contains(&pkg) {
                            p.toggle_pin(&pkg);
                        }
                        if bound.is_current() && p.f.phone_apps.has(&pkg) {
                            p.f.phone_apps.remove(&pkg);
                        }
                        p.refresh();
                    }
                    Err(why) => p.end_job(gen, false, &format!("Couldn't uninstall {name}"), &why),
                }
                p.next_install();
            },
        );
    }

    /// A file chooser for one or more `.apk` files; they install one after the other.
    pub(crate) fn choose_apks(self: &Rc<Self>) {
        if self.demo {
            return self.ctx.toast("Sample apps: installing needs a real phone");
        }
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Android apps (.apk)"));
        filter.add_mime_type("application/vnd.android.package-archive");
        filter.add_suffix("apk");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::new();
        dialog.set_title("Choose an app file (.apk)");
        dialog.set_accept_label(Some("Install"));
        dialog.set_modal(true);
        dialog.set_filters(Some(&filters));
        dialog.set_default_filter(Some(&filter));
        let window = self.ctx.window();
        let weak = Rc::downgrade(self);
        self.ctx.hub.for_this_phone().when(async move { dialog.open_multiple_future(window.as_ref()).await }, move |picked| {
            let (Ok(files), Some(p)) = (picked, weak.upgrade()) else { return };
            let paths: Vec<PathBuf> = (0..files.n_items())
                .filter_map(|i| files.item(i).and_downcast::<gio::File>())
                .filter_map(|f| f.path())
                .collect();
            p.queue_apks(paths);
        });
    }

    /// Adds `paths` to the install queue (only `.apk` files) and starts it if idle.
    pub(crate) fn queue_apks(self: &Rc<Self>, paths: Vec<PathBuf>) {
        if self.demo {
            return self.ctx.toast("Sample apps: installing needs a real phone");
        }
        let total = paths.len();
        let apks: Vec<PathBuf> = paths
            .into_iter()
            .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("apk")))
            .collect();
        if apks.is_empty() {
            return self.ctx.toast("Only .apk files can be installed on the phone");
        }
        if apks.len() < total {
            self.ctx.toast(&format!("Skipped {} file(s) that aren't .apk", total - apks.len()));
        }
        let n = apks.len();
        self.install_queue.borrow_mut().extend(apks);
        if self.busy.get() {
            self.ctx.toast(&format!("{} queued; it installs after the current job", count_text(n, "app", "apps")));
        } else {
            self.next_install();
        }
    }

    /// Starts the next queued install, if any and if nothing runs.
    pub(crate) fn next_install(self: &Rc<Self>) {
        if self.busy.get() {
            return;
        }
        let Some(path) = self.install_queue.borrow_mut().pop_front() else { return };
        let (weak, bound) = (Rc::downgrade(self), self.ctx.hub.for_this_phone());
        self.ctx.hub.spawn_blocking(
            move || check_apk(&path),
            move |r| {
                let Some(p) = weak.upgrade() else { return };
                if !bound.is_current() {
                    // What is queued by now was dropped for the phone that is active now.
                    p.ctx.toast(SWITCHED);
                    return p.next_install();
                }
                match r {
                    Ok(apk) => p.install(apk),
                    Err(why) => {
                        p.ctx.toast(why);
                        p.next_install();
                    }
                }
            },
        );
    }

    pub(crate) fn install(self: &Rc<Self>, apk: ApkFile) {
        let argv = match shell::install_replace_args(&apk.path) {
            Ok(a) => a,
            Err(_) => {
                self.ctx.toast("Choose an .apk file");
                return self.next_install();
            }
        };
        let (adb, serial) = match self.phone_target() {
            Ok(t) => t,
            Err(why) => {
                self.install_queue.borrow_mut().clear();
                return self.ctx.toast(why);
            }
        };
        let phone = self.phone_name();
        let queued = self.install_queue.borrow().len();
        let more = if queued > 0 { format!(" {} more after this.", count_text(queued, "app", "apps")) } else { String::new() };
        let Some(gen) = self.begin_job(
            sym::UPLOAD,
            &format!("Installing {}", apk.name),
            &format!(
                "Sending {} to {phone}. If the phone asks, confirm the install on its screen.{more}",
                human_size(apk.size)
            ),
        ) else {
            return;
        };
        let weak = Rc::downgrade(self);
        let name = apk.name;
        self.ctx.hub.spawn(
            async move {
                let args: Vec<&str> = argv.iter().map(String::as_str).collect();
                adb.run(Some(&serial), &args, INSTALL_TIMEOUT).await
            },
            move |r: Result<AdbOutput, AdbError>| {
                let Some(p) = weak.upgrade() else { return };
                match verdict(r, "The phone did not finish within 10 minutes. Check the phone's screen.") {
                    Ok(()) => {
                        p.end_job(gen, true, &format!("Installed {name}"), &format!("{phone} has it now; it's in the list below."));
                        if p.install_queue.borrow().is_empty() {
                            p.refresh();
                        }
                    }
                    Err(why) => p.end_job(gen, false, &format!("Couldn't install {name}"), &why),
                }
                p.next_install();
            },
        );
    }

    /// Shows the running state and starts the elapsed-time counter; `None` while another job
    /// runs.
    fn begin_job(self: &Rc<Self>, symbol: &'static str, title: &str, body: &str) -> Option<u64> {
        if self.busy.replace(true) {
            self.ctx.toast("Wait for the current install or uninstall to finish");
            return None;
        }
        let gen = self.job_gen.get() + 1;
        self.job_gen.set(gen);
        self.set_job(JobState::Running(symbol), title, body);
        let started = std::time::Instant::now();
        let weak = Rc::downgrade(self);
        glib::timeout_add_seconds_local(1, move || {
            let Some(p) = weak.upgrade() else { return glib::ControlFlow::Break };
            if !p.busy.get() || p.job_gen.get() != gen {
                return glib::ControlFlow::Break;
            }
            if let Some(j) = p.job.borrow_mut().as_mut() {
                j.elapsed = started.elapsed().as_secs();
            }
            p.job_changed.notify();
            glib::ControlFlow::Continue
        });
        Some(gen)
    }

    fn end_job(&self, gen: u64, ok: bool, title: &str, body: &str) {
        if self.job_gen.get() != gen {
            return;
        }
        self.busy.set(false);
        self.set_job(if ok { JobState::Done } else { JobState::Failed }, title, body);
        // Installed from the mirrored phone: nobody looks at this page.
        let seen = self.job_seen.borrow().as_ref().is_some_and(|f| f());
        if !seen {
            self.ctx.toast(title);
        }
    }

    fn set_job(&self, state: JobState, title: &str, body: &str) {
        *self.job.borrow_mut() = Some(Job { state, title: title.to_owned(), body: body.to_owned(), elapsed: 0 });
        self.job_changed.notify();
    }

    /// The finished job's message was closed.
    pub(crate) fn dismiss_job(&self) {
        if !self.busy.get() {
            self.job.borrow_mut().take();
            self.job_changed.notify();
        }
    }
}

/// Checks the chosen file: an absolute UTF-8 `.apk` path to a readable, non-empty regular file
/// that starts like a ZIP archive. Reads 4 bytes; never logs the path.
pub(crate) fn check_apk(path: &Path) -> Result<ApkFile, &'static str> {
    use std::io::Read;
    let s = path
        .to_str()
        .ok_or("This file's path isn't valid UTF-8; rename or move it first")?;
    if !shell::is_installable_apk_path(s) {
        return Err("Choose an .apk file");
    }
    let meta = std::fs::metadata(path).map_err(|_| "Couldn't read that file")?;
    if !meta.is_file() {
        return Err("That isn't a regular file; choose an .apk file");
    }
    if meta.len() == 0 {
        return Err("That file is empty");
    }
    let mut magic = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .map_err(|_| "Couldn't read that file")?;
    if &magic != b"PK\x03\x04" {
        return Err("This file isn't an Android app");
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("the app")
        .to_owned();
    Ok(ApkFile { path: s.to_owned(), name, size: meta.len() })
}

/// stdout then stderr, as text, for the verdict (in memory only).
pub(crate) fn output_text(out: &AdbOutput) -> String {
    let mut t = String::from_utf8_lossy(&out.stdout).into_owned();
    t.push('\n');
    t.push_str(&String::from_utf8_lossy(&out.stderr));
    t
}

/// The result of `pm uninstall` / `pm clear` / `adb install`: `Ok` only on exit status 0 with a
/// `Success` line; otherwise a short, honest reason.
pub(crate) fn verdict(r: Result<AdbOutput, AdbError>, timeout: &str) -> Result<(), String> {
    let out = match r {
        Ok(out) => out,
        Err(AdbError::Timeout) => return Err(timeout.to_owned()),
        Err(e) => return Err(e.to_string()),
    };
    match shell::package_manager_outcome(&output_text(&out)) {
        Ok(()) if out.success() => Ok(()),
        Ok(()) => Err(format!("adb exited with status {}", out.status)),
        Err(why) => Err(why),
    }
}

pub(crate) fn name_or_package<'a>(label: &'a str, package: &'a str) -> &'a str {
    if label.trim().is_empty() {
        package
    } else {
        label
    }
}

pub(crate) fn filter_matches(app: &AppInfo, filter: usize, running: bool) -> bool {
    match filter {
        FILTER_RUNNING => running,
        FILTER_USER => !app.is_system,
        FILTER_SYSTEM => app.is_system,
        _ => true,
    }
}

pub(crate) fn name_key(app: &AppInfo) -> String {
    display_name(app).to_lowercase()
}

/// Catalogue order. Name: A to Z. Recent: opened from Conduit (newest first), then updated
/// (newest first). Size: largest first, unmeasured apps last. Ties go by name, then package.
pub(crate) fn compare_apps(
    a: &AppInfo,
    b: &AppInfo,
    mode: SortMode,
    recent: &HashMap<String, i64>,
    sizes: &HashMap<String, AppSizes>,
) -> Ordering {
    let by_name = || name_key(a).cmp(&name_key(b)).then_with(|| a.package.cmp(&b.package));
    match mode {
        SortMode::Name => by_name(),
        SortMode::Recent => {
            let ra = recent.get(&a.package).copied();
            let rb = recent.get(&b.package).copied();
            rb.cmp(&ra)
                .then_with(|| b.last_update_ms.cmp(&a.last_update_ms))
                .then_with(by_name)
        }
        SortMode::Size => {
            let sa = sizes.get(&a.package).map(AppSizes::total);
            let sb = sizes.get(&b.package).map(AppSizes::total);
            sb.cmp(&sa).then_with(by_name)
        }
    }
}

/// Recently opened apps from the settings value: valid names, newest first, no duplicates.
pub(crate) fn parse_recent(v: Option<&serde_json::Value>) -> Vec<(String, i64)> {
    let mut out: Vec<(String, i64)> = Vec::new();
    if let Some(serde_json::Value::Array(items)) = v {
        for item in items {
            let Some(p) = item.get("p").and_then(|p| p.as_str()) else { continue };
            let t = item.get("t").and_then(|t| t.as_i64()).unwrap_or(0);
            if conduit_scrcpy::names::is_valid_package(p) && !out.iter().any(|(o, _)| o == p) && out.len() < MAX_RECENT {
                out.push((p.to_owned(), t));
            }
        }
    }
    out.sort_by_key(|e| std::cmp::Reverse(e.1));
    out
}

/// `package` moved to the front with time `now`, at most `max` entries.
pub(crate) fn push_recent(list: &[(String, i64)], package: &str, now: i64, max: usize) -> Vec<(String, i64)> {
    if !conduit_scrcpy::names::is_valid_package(package) {
        return list.to_vec();
    }
    let mut v = vec![(package.to_owned(), now)];
    v.extend(list.iter().filter(|(p, _)| p != package).cloned());
    v.truncate(max);
    v
}

pub(crate) fn recent_value(list: &[(String, i64)]) -> serde_json::Value {
    serde_json::Value::Array(
        list.iter()
            .map(|(p, t)| serde_json::json!({ "p": p, "t": t }))
            .collect(),
    )
}

/// The app's display name: its label, or the package when the label is blank.
pub(crate) fn display_name(app: &AppInfo) -> &str {
    if app.label.trim().is_empty() {
        &app.package
    } else {
        &app.label
    }
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// The `n` most recently updated apps, preferring downloaded apps over system ones.
pub(crate) fn recently_updated(apps: &[AppInfo], n: usize) -> Vec<AppInfo> {
    let mut v: Vec<&AppInfo> = apps.iter().filter(|a| a.last_update_ms > 0).collect();
    v.sort_by(|a, b| a.is_system.cmp(&b.is_system).then(b.last_update_ms.cmp(&a.last_update_ms)));
    v.truncate(n);
    v.into_iter().cloned().collect()
}

pub(crate) fn parse_pins(v: Option<&serde_json::Value>) -> Vec<String> {
    parse_list(v, MAX_PINNED)
}

/// Valid package names from a settings value, each once (unknown shapes read as none).
pub(crate) fn parse_list(v: Option<&serde_json::Value>, max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(serde_json::Value::Array(items)) = v {
        for s in items.iter().filter_map(|i| i.as_str()) {
            if conduit_scrcpy::names::is_valid_package(s) && !out.iter().any(|o| o == s) && out.len() < max {
                out.push(s.to_owned());
            }
        }
    }
    out
}

/// Pins or unpins `package`. Pinning appends; a full list is returned unchanged.
pub(crate) fn toggle_pin_list(pins: &[String], package: &str, max: usize) -> Vec<String> {
    if pins.iter().any(|p| p == package) {
        return pins.iter().filter(|p| *p != package).cloned().collect();
    }
    let mut v = pins.to_vec();
    if v.len() < max && conduit_scrcpy::names::is_valid_package(package) {
        v.push(package.to_owned());
    }
    v
}

/// A byte count as "512 KB", "48.2 MB", "1.3 GB" (decimal units).
pub(crate) fn human_size(bytes: u64) -> String {
    const KB: f64 = 1_000.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} bytes")
    } else if b < KB * KB {
        format!("{:.0} KB", b / KB)
    } else if b < KB * KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else {
        format!("{:.1} GB", b / (KB * KB * KB))
    }
}

pub(crate) fn count_text(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// What is known about an app, as name and value; more once the phone answered (`d`).
pub(crate) fn about_rows(app: &AppInfo, d: Option<&PackageDetails>) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    let version = match d {
        Some(d) => match (d.version_name.as_deref(), d.version_code) {
            (Some(n), Some(c)) => format!("{n} ({c})"),
            (Some(n), None) => n.to_owned(),
            (None, Some(c)) => format!("build {c}"),
            (None, None) => app.version_name.clone(),
        },
        None => app.version_name.clone(),
    };
    if !version.trim().is_empty() {
        rows.push(("Version", version.trim().to_owned()));
    }
    let ago = ago_text(app.last_update_ms, now_ms());
    rows.push(("Updated", match d.and_then(|d| d.last_update.as_deref()).map(date_part) {
        Some(date) => format!("{ago} · {date}"),
        None => ago,
    }));
    let Some(d) = d else { return rows };
    if let Some(first) = d.first_install.as_deref() {
        rows.push(("Installed", date_part(first).to_owned()));
    }
    rows.push(("Source", installer_name(d.installer.as_deref(), d.system || app.is_system)));
    if let Some(t) = d.target_sdk {
        let min = d.min_sdk.map(|m| format!(", runs on {} and later", android_name(m))).unwrap_or_default();
        rows.push(("Made for", format!("{}{min}", android_name(t))));
    }
    let status = if d.disabled {
        "Disabled"
    } else if d.stopped {
        "Stopped (starts when opened)"
    } else {
        "Ready"
    };
    rows.push(("Status", status.to_owned()));
    rows
}

/// When an app was last updated, short: "Today", "3 days ago", "2 months ago".
pub(crate) fn ago_text(last_ms: i64, now_ms: i64) -> String {
    if last_ms <= 0 {
        return "Installed".to_owned();
    }
    let days = (now_ms - last_ms).max(0) / 86_400_000;
    match days {
        0 => "Today".to_owned(),
        1 => "Yesterday".to_owned(),
        2..=6 => format!("{days} days ago"),
        7..=29 => format!("{} ago", count_text((days / 7) as usize, "week", "weeks")),
        30..=364 => format!("{} ago", count_text((days / 30) as usize, "month", "months")),
        _ => "Over a year ago".to_owned(),
    }
}

/// `2026-12-01 10:00:00` -> `2026-12-01`.
pub(crate) fn date_part(s: &str) -> &str {
    s.split_whitespace().next().unwrap_or(s)
}

/// Who installed the app, in words.
pub(crate) fn installer_name(installer: Option<&str>, system: bool) -> String {
    match installer {
        Some("com.android.vending") => "Google Play Store".to_owned(),
        Some("com.bbk.appstore") | Some("com.vivo.appstore") => "vivo App Store".to_owned(),
        Some("com.sec.android.app.samsungapps") => "Galaxy Store".to_owned(),
        Some("org.fdroid.fdroid") => "F-Droid".to_owned(),
        Some("com.android.shell") => "Installed over adb".to_owned(),
        Some("com.android.packageinstaller") | Some("com.google.android.packageinstaller") => {
            "Installed from a file".to_owned()
        }
        Some(other) => other.to_owned(),
        None if system => "Preinstalled".to_owned(),
        None => "Unknown".to_owned(),
    }
}

/// An Android API level as its release name.
pub(crate) fn android_name(sdk: u32) -> String {
    let v = match sdk {
        37 => "17",
        36 => "16",
        35 => "15",
        34 => "14",
        33 => "13",
        32 => "12L",
        31 => "12",
        30 => "11",
        29 => "10",
        28 => "9",
        27 => "8.1",
        26 => "8.0",
        25 => "7.1",
        24 => "7.0",
        23 => "6.0",
        22 => "5.1",
        21 => "5.0",
        _ => return format!("API {sdk}"),
    };
    format!("Android {v}")
}

/// Decodes icons (worker thread only); ones GTK cannot read are left out.
pub(crate) fn decode_icons(raw: Vec<(String, Vec<u8>)>, stamp: impl Fn(&str) -> i64) -> Vec<(String, i64, gdk::Texture)> {
    raw.into_iter()
        .filter_map(|(p, bytes)| {
            let t = gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).ok()?;
            Some((p.clone(), stamp(&p), t))
        })
        .collect()
}

pub(crate) fn millis_to_time(ms: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(ms.max(0) as u64)
}

pub(crate) fn mtime_ms(path: &Path) -> Option<i64> {
    let m = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(m.duration_since(UNIX_EPOCH).ok()?.as_millis() as i64)
}

/// Fresh cached icons for `apps` (`(package, last_update_ms)`), read from disk.
pub(crate) fn read_cached(dir: &Path, apps: &[(String, i64)]) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    for (pkg, stamp) in apps {
        let Some(path) = policy::icon_path(dir, pkg) else { continue };
        let Some(mtime) = mtime_ms(&path) else { continue };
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

/// Writes icons atomically with the app's update time as mtime. A failure only means the icon
/// is fetched again next time.
pub(crate) fn write_cache(dir: &Path, icons: &[(String, Vec<u8>, i64)]) {
    use std::os::unix::fs::DirBuilderExt;
    if icons.is_empty() || std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).is_err() {
        return;
    }
    for (pkg, bytes, stamp) in icons {
        let Some(path) = policy::icon_path(dir, pkg) else { continue };
        let ok = conduit_platform::paths::write_private_atomic(&path, bytes).is_ok()
            && std::fs::File::options()
                .write(true)
                .open(&path)
                .and_then(|f| f.set_modified(millis_to_time(*stamp)))
                .is_ok();
        if !ok {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// A checked local APK: its path (UTF-8, absolute), file name and size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ApkFile {
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) size: u64,
}

/// Labelled sample apps for demo runs (`com.example.*`, never real data).
pub(crate) mod demo {
    use crate::design::icon::sym;
    use conduit_ffi::AppInfo;
    use conduit_scrcpy::shell::apps::{AppSizes, PackageDetails, RuntimePermission};

    const DAY: i64 = 86_400_000;

    /// (package, label, symbol, system, days since update).
    const APPS: [(&str, &str, &str, bool, i64); 22] = [
        ("com.example.camera", "Camera", sym::CAMERA, true, 3),
        ("com.example.chat", "Chat", sym::CHAT, false, 0),
        ("com.example.calendar", "Calendar", sym::CALENDAR, false, 1),
        ("com.example.bank", "Bank", sym::BANK, false, 2),
        ("com.example.music", "Music", sym::MUSIC, false, 5),
        ("com.example.files", "Files", sym::FILES, true, 40),
        ("com.example.settings", "Settings", sym::SETTINGS, true, 60),
        ("com.example.notes", "Notes", "edit_note", false, 9),
        ("com.example.maps", "Maps", "map", false, 4),
        ("com.example.mail", "Mail", "mail", false, 12),
        ("com.example.photos", "Photos", "photo_library", false, 20),
        ("com.example.weather", "Weather", "partly_cloudy_day", false, 33),
        ("com.example.clock", "Clock", "schedule", true, 90),
        ("com.example.podcasts", "Podcasts", "podcasts", false, 15),
        ("com.example.fitness", "Fitness", "directions_run", false, 7),
        ("com.example.translate", "Translate", "translate", false, 50),
        ("com.example.wallet", "Wallet", "wallet", false, 26),
        ("com.example.recorder", "Recorder", "mic", true, 120),
        ("com.example.contacts", "Contacts", "contacts", true, 200),
        ("com.example.browser", "Browser", "public", false, 6),
        ("com.example.reader", "Long Sample Reader Name", "menu_book", false, 400),
        ("com.example.terminal", "Terminal", sym::DEVELOPER, false, 8),
    ];

    /// Sample apps currently "in a window".
    pub const OPEN: [&str; 2] = ["com.example.chat", "com.example.notes"];
    /// Sample pins.
    pub const PINNED: [&str; 5] = [
        "com.example.chat",
        "com.example.music",
        "com.example.maps",
        "com.example.notes",
        "com.example.camera",
    ];
    /// Sample recently opened apps, newest first.
    pub const RECENT: [&str; 6] = [
        "com.example.notes",
        "com.example.chat",
        "com.example.browser",
        "com.example.maps",
        "com.example.terminal",
        "com.example.photos",
    ];

    pub fn apps() -> Vec<AppInfo> {
        let now = super::now_ms();
        APPS.iter()
            .map(|(pkg, label, _, system, days)| AppInfo {
                package: (*pkg).to_owned(),
                label: (*label).to_owned(),
                version_name: "1.0".to_owned(),
                is_system: *system,
                last_update_ms: now - days * DAY,
                is_game: false,
            })
            .collect()
    }

    pub fn symbol(package: &str) -> Option<&'static str> {
        APPS.iter().find(|a| a.0 == package).map(|a| a.2)
    }

    /// Deterministic sample sizes.
    pub fn sizes(package: &str) -> AppSizes {
        let h = package.bytes().fold(7u64, |h, b| h.wrapping_mul(31).wrapping_add(u64::from(b)));
        AppSizes { app: 8_000_000 + h % 180_000_000, data: h % 90_000_000, cache: h % 12_000_000 }
    }

    pub fn details(app: &AppInfo) -> PackageDetails {
        let perm = |n: &str, granted: bool| RuntimePermission { name: format!("android.permission.{n}"), granted };
        PackageDetails {
            version_name: Some(app.version_name.clone()),
            version_code: Some(100),
            min_sdk: Some(26),
            target_sdk: Some(35),
            first_install: Some("2025-06-01 09:00:00".to_owned()),
            last_update: None,
            installer: (!app.is_system).then(|| "com.android.vending".to_owned()),
            system: app.is_system,
            stopped: false,
            disabled: false,
            requested: vec!["android.permission.INTERNET".to_owned(), "android.permission.CAMERA".to_owned()],
            runtime: vec![perm("CAMERA", true), perm("POST_NOTIFICATIONS", true), perm("ACCESS_FINE_LOCATION", false)],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(p: &str, label: &str, sys: bool, t: i64) -> AppInfo {
        AppInfo { package: p.into(), label: label.into(), version_name: String::new(), is_system: sys, last_update_ms: t, is_game: false }
    }

    #[test]
    fn icon_cache_round_trip_honours_update_stamps() {
        let dir = std::env::temp_dir().join(format!("conduit-gtk-icons-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];
        write_cache(&dir, &[("com.example.a".into(), png.clone(), 1_700_000_000_000), ("../bad".into(), png.clone(), 1)]);
        let hit = read_cached(&dir, &[("com.example.a".into(), 1_700_000_000_000)]);
        assert_eq!(hit, vec![("com.example.a".to_owned(), png)]);
        // An app update on the phone invalidates the icon.
        assert!(read_cached(&dir, &[("com.example.a".into(), 1_700_000_100_000)]).is_empty());
        assert!(read_cached(&dir, &[("com.example.missing".into(), 0)]).is_empty());
        assert!(!dir.join("../bad.png").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pins_parse_validate_and_toggle() {
        let v = serde_json::json!(["com.a.b", "../evil", 3, "com.a.b", "com.c.d"]);
        assert_eq!(parse_pins(Some(&v)), vec!["com.a.b".to_owned(), "com.c.d".to_owned()]);
        assert!(parse_pins(Some(&serde_json::json!("com.a.b"))).is_empty());
        assert!(parse_pins(None).is_empty());
        let pins = vec!["com.a.b".to_owned()];
        assert_eq!(toggle_pin_list(&pins, "com.c.d", 8), vec!["com.a.b".to_owned(), "com.c.d".to_owned()]);
        assert!(toggle_pin_list(&pins, "com.a.b", 8).is_empty());
        assert_eq!(toggle_pin_list(&pins, "com.c.d", 1), pins);
        assert_eq!(toggle_pin_list(&pins, "bad name", 8), pins);
    }

    #[test]
    fn recents_round_trip_dedupe_and_cap() {
        let list = push_recent(&[], "com.a.b", 10, 3);
        let list = push_recent(&list, "com.c.d", 20, 3);
        let list = push_recent(&list, "com.a.b", 30, 3);
        assert_eq!(list, vec![("com.a.b".to_owned(), 30), ("com.c.d".to_owned(), 20)]);
        let list = push_recent(&list, "com.e.f", 40, 2);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].0, "com.e.f");
        assert_eq!(push_recent(&list, "bad name", 50, 2), list);
        let v = recent_value(&list);
        assert_eq!(parse_recent(Some(&v)), list);
        let messy = serde_json::json!([{"p": "../x", "t": 1}, {"p": "com.a.b", "t": 5}, {"p": "com.a.b", "t": 9}, "str", {"t": 3}, {"p": "com.z.z", "t": 7}]);
        assert_eq!(parse_recent(Some(&messy)), vec![("com.z.z".to_owned(), 7), ("com.a.b".to_owned(), 5)]);
        assert!(parse_recent(None).is_empty());
    }

    #[test]
    fn sorting_and_filters() {
        let apps = [
            app("com.b.zebra", "zebra", false, 100),
            app("com.a.alpha", "Alpha", true, 300),
            app("com.c.mid", "Mid", false, 200),
        ];
        let sort = |mode, recent: &HashMap<String, i64>, sizes: &HashMap<String, AppSizes>| -> Vec<String> {
            let mut v: Vec<&AppInfo> = apps.iter().collect();
            v.sort_by(|a, b| compare_apps(a, b, mode, recent, sizes));
            v.iter().map(|a| a.package.clone()).collect()
        };
        let none = HashMap::new();
        let no_sizes = HashMap::new();
        assert_eq!(sort(SortMode::Name, &none, &no_sizes), ["com.a.alpha", "com.c.mid", "com.b.zebra"]);
        assert_eq!(sort(SortMode::Recent, &none, &no_sizes), ["com.a.alpha", "com.c.mid", "com.b.zebra"]);
        let recent: HashMap<String, i64> = [("com.b.zebra".to_owned(), 5)].into_iter().collect();
        assert_eq!(sort(SortMode::Recent, &recent, &no_sizes)[0], "com.b.zebra");
        let sizes: HashMap<String, AppSizes> = [
            ("com.c.mid".to_owned(), AppSizes { app: 10, data: 90, cache: 0 }),
            ("com.b.zebra".to_owned(), AppSizes { app: 50, data: 0, cache: 0 }),
        ]
        .into_iter()
        .collect();
        // Largest first, unmeasured last.
        assert_eq!(sort(SortMode::Size, &none, &sizes), ["com.c.mid", "com.b.zebra", "com.a.alpha"]);
        assert!(filter_matches(&apps[0], FILTER_USER, false) && !filter_matches(&apps[1], FILTER_USER, true));
        assert!(filter_matches(&apps[1], FILTER_SYSTEM, false) && !filter_matches(&apps[0], FILTER_SYSTEM, true));
        assert!(apps.iter().all(|a| filter_matches(a, FILTER_ALL, false)));
        assert!(apps.iter().all(|a| filter_matches(a, FILTER_RUNNING, true) && !filter_matches(a, FILTER_RUNNING, false)));
        // Running is not a filter to start with.
        assert_eq!(FILTER_KEYS.get(FILTER_RUNNING), None);
        for m in SortMode::ALL {
            assert_eq!(SortMode::from_key(Some(m.key())), m);
        }
        assert_eq!(SortMode::from_key(Some("bogus")), SortMode::Name);
    }

    #[test]
    fn details_words_read_naturally() {
        assert_eq!(android_name(36), "Android 16");
        assert_eq!(android_name(32), "Android 12L");
        assert_eq!(android_name(99), "API 99");
        assert_eq!(installer_name(Some("com.android.vending"), false), "Google Play Store");
        assert_eq!(installer_name(None, true), "Preinstalled");
        assert_eq!(installer_name(Some("com.android.shell"), false), "Installed over adb");
        assert_eq!(date_part("2026-12-01 10:00:00"), "2026-12-01");
        assert_eq!(date_part("2026-12-01"), "2026-12-01");
    }

    #[test]
    fn apk_check_accepts_only_regular_zip_apks() {
        let dir = std::env::temp_dir().join(format!("conduit-gtk-apk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("folder.apk")).expect("dir");
        let good = dir.join("My App.APK");
        std::fs::write(&good, b"PK\x03\x04rest of the archive").expect("write");
        let apk = check_apk(&good).expect("valid apk");
        assert_eq!(apk.name, "My App.APK");
        assert_eq!(apk.size, 23);
        assert_eq!(apk.path, good.to_str().unwrap_or_default());
        let not_zip = dir.join("fake.apk");
        std::fs::write(&not_zip, b"#!/bin/sh\n").expect("write");
        assert!(check_apk(&not_zip).is_err());
        let empty = dir.join("empty.apk");
        std::fs::write(&empty, b"").expect("write");
        assert!(check_apk(&empty).is_err());
        let zip = dir.join("x.zip");
        std::fs::write(&zip, b"PK\x03\x04").expect("write");
        assert!(check_apk(&zip).is_err());
        assert!(check_apk(&dir.join("folder.apk")).is_err());
        assert!(check_apk(&dir.join("missing.apk")).is_err());
        assert!(check_apk(Path::new("relative.apk")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn verdicts_need_status_zero_and_success() {
        let out = |status: i32, stdout: &str, stderr: &str| AdbOutput {
            status,
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
        };
        assert_eq!(verdict(Ok(out(0, "Performing Streamed Install\nSuccess\n", "")), "t"), Ok(()));
        assert_eq!(verdict(Ok(out(1, "Success\n", "")), "t"), Err("adb exited with status 1".into()));
        assert_eq!(
            verdict(Ok(out(1, "", "adb: failed to install /a.apk: Failure [INSTALL_FAILED_VERSION_DOWNGRADE]")), "t"),
            Err("The phone has a newer version of this app".into())
        );
        assert_eq!(verdict(Ok(out(0, "", "")), "t"), Err("The phone gave no result".into()));
        assert_eq!(verdict(Err(AdbError::Timeout), "late"), Err("late".into()));
        assert!(verdict(Err(AdbError::NoPhone), "t").is_err());
    }

    #[test]
    fn sizes_and_names_read_naturally() {
        assert_eq!(human_size(512), "512 bytes");
        assert_eq!(human_size(48_200), "48 KB");
        assert_eq!(human_size(48_230_000), "48.2 MB");
        assert_eq!(human_size(1_300_000_000), "1.3 GB");
        assert_eq!(name_or_package("  ", "com.a.b"), "com.a.b");
        assert_eq!(name_or_package("Chat", "com.a.b"), "Chat");
    }

    #[test]
    fn ago_text_reads_naturally() {
        let now = 1_800_000_000_000;
        let day = 86_400_000;
        assert_eq!(ago_text(now - 1000, now), "Today");
        assert_eq!(ago_text(now - day, now), "Yesterday");
        assert_eq!(ago_text(now - 3 * day, now), "3 days ago");
        assert_eq!(ago_text(now - 8 * day, now), "1 week ago");
        assert_eq!(ago_text(now - 61 * day, now), "2 months ago");
        assert_eq!(ago_text(now - 400 * day, now), "Over a year ago");
        assert_eq!(ago_text(0, now), "Installed");
        // A clock behind the phone's never reads as the future.
        assert_eq!(ago_text(now + day, now), "Today");
    }

    #[test]
    fn recent_prefers_downloaded_newest() {
        let apps = vec![app("a.sys", "a", true, 900), app("b.old", "b", false, 100), app("c.new", "c", false, 500), app("d.none", "d", false, 0)];
        let r: Vec<String> = recently_updated(&apps, 2).into_iter().map(|a| a.package).collect();
        assert_eq!(r, vec!["c.new", "b.old"]);
    }

    #[test]
    fn demo_apps_are_samples() {
        for a in demo::apps() {
            assert!(a.package.starts_with("com.example."));
            assert!(conduit_scrcpy::names::is_valid_package(&a.package));
        }
        for p in demo::OPEN.iter().chain(demo::PINNED.iter()).chain(demo::RECENT.iter()) {
            assert!(demo::symbol(p).is_some());
        }
    }
}
