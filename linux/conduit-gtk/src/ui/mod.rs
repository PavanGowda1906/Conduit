//! The window and its sections, plus [`Ctx`], the handle every section builder receives.
//!
//! Feature sections (`files`, `apps`, `alerts`, `mirror`, `pcmode`) each expose
//! `pub fn build(ctx: &Ctx) -> gtk::Widget` and reach the core, state, settings, toasts and the adb
//! handle only through `Ctx`.

pub mod alerts;
pub mod apps;
pub mod files;
pub mod home;
pub mod mac;
pub mod mirror;
pub mod now_playing;
pub mod pairing;
pub mod pcmode;
pub(crate) mod phonefs;
pub mod phones;
pub mod settings;
pub mod widgets;
pub mod window;

pub use crate::design::widgets::shell::{BarAction as PageAction, Immersion};

use crate::client::ClientHub;
use crate::design::widgets::header::PhonePill;
use crate::design::widgets::shell::AppFrame;
use crate::state::{AppState, Changes};
use crate::toasts::Toasts;
use conduit_platform::settings::Settings;
use gtk::{glib, prelude::*};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// The pages (Ctrl+1..9, Ctrl+0). Camera, PC Mode, Photos and Clipboard are pages of their own in the
/// new look; in the old one they open where the same thing is ([`Section::in_old_look`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Home,
    Files,
    Apps,
    Alerts,
    /// The phone's screen: "Phone" in the new look, "Mirror & Camera" in the old.
    Mirror,
    Settings,
    Camera,
    PcMode,
    Photos,
    Clipboard,
}

impl Section {
    /// Every page. The first six are [`Section::ALL`], so their numbers never change.
    pub const EVERY: [Section; 10] = [
        Section::Home,
        Section::Files,
        Section::Apps,
        Section::Alerts,
        Section::Mirror,
        Section::Settings,
        Section::Camera,
        Section::PcMode,
        Section::Photos,
        Section::Clipboard,
    ];

    /// The pages of the old look.
    pub const ALL: [Section; 6] =
        [Section::Home, Section::Files, Section::Apps, Section::Alerts, Section::Mirror, Section::Settings];

    pub fn index(self) -> usize {
        Self::EVERY.iter().position(|s| *s == self).unwrap_or(0)
    }

    pub fn from_index(i: i32) -> Option<Section> {
        usize::try_from(i).ok().and_then(|i| Self::EVERY.get(i).copied())
    }

    pub fn id(self) -> &'static str {
        match self {
            Section::Home => "home",
            Section::Files => "files",
            Section::Apps => "apps",
            Section::Alerts => "alerts",
            Section::Mirror => "mirror",
            Section::Settings => "settings",
            Section::Camera => "camera",
            Section::PcMode => "pcmode",
            Section::Photos => "photos",
            Section::Clipboard => "clipboard",
        }
    }

    pub fn title(self) -> &'static str {
        let new = crate::design::mac::enabled();
        match self {
            Section::Home => "Home",
            Section::Files => "Files",
            Section::Apps => "Apps",
            Section::Alerts if new => "Notifications",
            Section::Alerts => "Alerts",
            Section::Mirror if new => "Phone",
            Section::Mirror => "Mirror & Camera",
            Section::Settings => "Settings",
            Section::Camera => "Camera",
            Section::PcMode => "PC Mode",
            Section::Photos => "Photos",
            Section::Clipboard => "Clipboard",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Section::Home => "go-home-symbolic",
            Section::Files => "folder-symbolic",
            Section::Apps => "view-app-grid-symbolic",
            Section::Alerts => "preferences-system-notifications-symbolic",
            Section::Mirror => "camera-video-symbolic",
            Section::Settings => "emblem-system-symbolic",
            Section::Camera => "camera-photo-symbolic",
            Section::PcMode => "video-display-symbolic",
            Section::Photos => "image-x-generic-symbolic",
            Section::Clipboard => "edit-paste-symbolic",
        }
    }

    /// The page with an id ("photos"), for deep links.
    pub fn from_id(id: &str) -> Option<Section> {
        Self::EVERY.into_iter().find(|s| s.id() == id)
    }

    /// The key that opens it with Ctrl.
    pub fn digit(self) -> usize {
        (self.index() + 1) % 10
    }

    /// Where the old look has the same thing.
    pub fn in_old_look(self) -> Section {
        match self {
            Section::Camera | Section::PcMode => Section::Mirror,
            Section::Photos => Section::Files,
            Section::Clipboard => Section::Home,
            s => s,
        }
    }
}

type Navigator = Rc<dyn Fn(Section)>;

/// A command of a surface that is not a page button: shortcuts (`shortcuts::handlers`) run these
/// and whoever owns the surface connects them with [`Ctx::connect_surface`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SurfaceCommand {
    /// Put the phone's screen on the whole display, or back into its page.
    MirrorFullscreen,
    /// Show or hide the stream's statistics.
    MirrorStats,
    /// Send every key to the phone, or stop doing so.
    MirrorKeyboardCapture,
    /// Open the phone switcher.
    PhoneSwitcher,
    /// Make the nth paired phone the active one (1..=9).
    Phone(u8),
}

impl SurfaceCommand {
    /// What to say while nobody is connected.
    fn unavailable(self) -> String {
        match self {
            SurfaceCommand::MirrorFullscreen => "Full screen needs the phone's screen in this window".to_owned(),
            SurfaceCommand::MirrorStats => "There is no stream in this window to measure".to_owned(),
            SurfaceCommand::MirrorKeyboardCapture => "Keyboard capture needs the phone's screen in this window".to_owned(),
            SurfaceCommand::PhoneSwitcher => "The phone switcher is not available yet".to_owned(),
            SurfaceCommand::Phone(n) => format!("Switching to phone {n} is not available yet"),
        }
    }
}

type SurfaceHandler = Rc<dyn Fn() -> Result<(), String>>;
type Listeners<T> = RefCell<Vec<Rc<dyn Fn(T)>>>;

/// The window frame's side of [`Ctx`]: immersion per section and the surface commands.
#[derive(Default)]
struct Shell {
    frame: RefCell<Weak<AppFrame>>,
    pill: RefCell<Weak<PhonePill>>,
    /// A switcher set before the window was built.
    switcher: RefCell<Option<gtk::Popover>>,
    /// The new look: opens the switcher.
    opener: RefCell<Option<Rc<dyn Fn() -> bool>>>,
    /// The new look: hides everything around the page's video.
    stage: RefCell<Option<Rc<dyn Fn(Immersion)>>>,
    immersion: Cell<Immersion>,
    section: Cell<usize>,
    wanted: RefCell<HashMap<&'static str, Immersion>>,
    listeners: Listeners<Immersion>,
    surfaces: RefCell<HashMap<SurfaceCommand, SurfaceHandler>>,
}

/// What each page puts in the window header (see [`Ctx::set_page_actions`]).
#[derive(Default)]
pub struct Footer {
    actions: RefCell<HashMap<&'static str, Vec<PageAction>>>,
    notes: RefCell<HashMap<&'static str, String>>,
    listeners: Listeners<Section>,
}

impl Footer {
    fn changed(&self, s: Section) {
        let fs: Vec<Rc<dyn Fn(Section)>> = self.listeners.borrow().clone();
        for f in fs {
            f(s);
        }
    }
}

/// Shared handles for every section. Cheap to clone (all `Rc`).
#[derive(Clone)]
pub struct Ctx {
    pub app: adw::Application,
    pub hub: Rc<ClientHub>,
    pub state: Rc<AppState>,
    pub settings: Rc<RefCell<Settings>>,
    pub toasts: Rc<Toasts>,
    /// The adb binary, once located (off the main thread at startup or after a path change).
    pub adb: Rc<RefCell<Option<conduit_adb::Adb>>>,
    window: Rc<RefCell<glib::WeakRef<adw::ApplicationWindow>>>,
    navigator: Rc<RefCell<Option<Navigator>>>,
    footer: Rc<Footer>,
    shell: Rc<Shell>,
    save_gen: Arc<AtomicU64>,
}

impl Ctx {
    pub fn new(
        app: &adw::Application,
        hub: Rc<ClientHub>,
        state: Rc<AppState>,
        settings: Rc<RefCell<Settings>>,
        toasts: Rc<Toasts>,
    ) -> Ctx {
        Ctx {
            app: app.clone(),
            hub,
            state,
            settings,
            toasts,
            adb: Rc::new(RefCell::new(None)),
            window: Rc::new(RefCell::new(glib::WeakRef::new())),
            navigator: Rc::new(RefCell::new(None)),
            footer: Rc::new(Footer::default()),
            shell: Rc::new(Shell::default()),
            save_gen: Arc::new(AtomicU64::new(0)),
        }
    }

    /// The adb handle, if adb was found.
    pub fn adb(&self) -> Option<conduit_adb::Adb> {
        self.adb.borrow().clone()
    }

    /// The paired phone's USB serial as reported by the core's adb watcher (attached,
    /// authorized, companion installed). `None` means "no phone": never fall back to plain adb.
    pub fn phone_serial(&self) -> Option<conduit_adb::Serial> {
        let raw = self.state.with(|d| d.usb_serial().map(str::to_owned))?;
        conduit_adb::Serial::parse(&raw).ok()
    }

    /// The scrcpy binary: the Settings override when it is an executable file, else `PATH`.
    pub fn scrcpy_program(&self) -> Option<PathBuf> {
        let configured = self.settings.borrow().scrcpy_path.clone();
        if let Some(p) = configured.filter(|p| !p.trim().is_empty()) {
            let p = PathBuf::from(p.trim());
            return is_executable(&p).then_some(p);
        }
        find_in_path("scrcpy", std::env::var_os("PATH").as_deref())
    }

    pub fn window(&self) -> Option<adw::ApplicationWindow> {
        self.window.borrow().upgrade()
    }

    pub(crate) fn set_window(&self, w: &adw::ApplicationWindow) {
        self.window.borrow().set(Some(w));
    }

    pub(crate) fn set_navigator(&self, f: impl Fn(Section) + 'static) {
        *self.navigator.borrow_mut() = Some(Rc::new(f));
    }

    /// Shows `section` in the main window.
    pub fn navigate(&self, section: Section) {
        let nav = self.navigator.borrow().clone();
        if let Some(f) = nav {
            f(section);
        }
    }

    // ---- The frame around the page ----

    pub(crate) fn set_frame(&self, frame: &Rc<AppFrame>, pill: &Rc<PhonePill>) {
        *self.shell.frame.borrow_mut() = Rc::downgrade(frame);
        *self.shell.pill.borrow_mut() = Rc::downgrade(pill);
        if let Some(p) = self.shell.switcher.take() {
            pill.set_popover(Some(&p));
        }
    }

    /// The frame, once the window exists.
    pub(crate) fn frame(&self) -> Option<Rc<AppFrame>> {
        self.shell.frame.borrow().upgrade()
    }

    /// The section on screen.
    pub fn section(&self) -> Section {
        Section::EVERY.get(self.shell.section.get()).copied().unwrap_or(Section::Home)
    }

    /// Called by the window after it switched pages.
    pub(crate) fn section_shown(&self, s: Section) {
        let left = self.section();
        self.shell.section.set(s.index());
        if left != s {
            // Coming back to a page never throws the window into full screen by itself.
            if let Some(m) = self.shell.wanted.borrow_mut().get_mut(left.id()) {
                if *m == Immersion::Fullscreen {
                    *m = Immersion::Stage;
                }
            }
        }
        self.apply_immersion();
    }

    /// Gives the window to `section`'s video, or takes it back ([`Immersion`]). Remembered per
    /// section and in effect only while that section is on screen, so a page can set it at any
    /// time and other pages always keep their header and navigation.
    ///
    /// * `Stage`: header and navigation hide (and return at the window edges), the page fills the
    ///   window, quiet glass is on.
    /// * `Fullscreen`: the same, with the window full screen. If the user leaves full screen
    ///   another way, the mode falls back to `Off` and [`Ctx::connect_immersion_changed`] tells.
    pub fn set_immersion(&self, section: Section, mode: Immersion) {
        self.shell.wanted.borrow_mut().insert(section.id(), mode);
        if self.section() == section {
            self.apply_immersion();
        }
    }

    /// The mode in effect now.
    pub fn immersion(&self) -> Immersion {
        self.frame().map(|f| f.immersion()).unwrap_or(self.shell.immersion.get())
    }

    /// The new look's window: how it opens the switcher and gives its room to a video.
    pub(crate) fn set_mac_shell(&self, opener: impl Fn() -> bool + 'static, stage: impl Fn(Immersion) + 'static) {
        self.shell.opener.replace(Some(Rc::new(opener)));
        self.shell.stage.replace(Some(Rc::new(stage)));
    }

    /// Runs `f` with the mode in effect whenever it changes (also when the user navigates away or
    /// the desktop ends full screen). Hold widgets weakly.
    pub fn connect_immersion_changed(&self, f: impl Fn(Immersion) + 'static) {
        self.shell.listeners.borrow_mut().push(Rc::new(f));
    }

    fn apply_immersion(&self) {
        let mode = self.shell.wanted.borrow().get(self.section().id()).copied().unwrap_or_default();
        if self.immersion() == mode {
            return;
        }
        let stage = self.shell.stage.borrow().clone();
        match (self.frame(), stage) {
            (Some(frame), _) => frame.set_immersion(mode),
            (None, Some(stage)) => {
                self.shell.immersion.set(mode);
                stage(mode);
            }
            (None, None) => return,
        }
        let fs: Vec<Rc<dyn Fn(Immersion)>> = self.shell.listeners.borrow().clone();
        for f in fs {
            f(mode);
        }
    }

    /// Puts the phone switcher in its slot: the connection pill in the dock opens `popover`. Works
    /// before the window exists. The popover must not have a parent.
    pub fn set_phone_switcher(&self, popover: &gtk::Popover) {
        let pill = self.shell.pill.borrow().upgrade();
        match pill {
            Some(p) => p.set_popover(Some(popover)),
            None => {
                self.shell.switcher.replace(Some(popover.clone()));
            }
        }
    }

    /// Connects what `cmd` does (replacing an earlier handler). `Err` is shown as a message, so
    /// say why it cannot run now ("Phone 3 is not paired").
    pub fn connect_surface(&self, cmd: SurfaceCommand, f: impl Fn() -> Result<(), String> + 'static) {
        self.shell.surfaces.borrow_mut().insert(cmd, Rc::new(f));
    }

    /// Runs `cmd`, or says honestly why it can't. Two commands work unconnected: the switcher
    /// opens when its slot is filled, and full screen can always be left.
    pub fn run_surface(&self, cmd: SurfaceCommand) {
        let f = self.shell.surfaces.borrow().get(&cmd).cloned();
        let result = match f {
            Some(f) => f(),
            None => match cmd {
                SurfaceCommand::MirrorFullscreen if self.immersion() == Immersion::Fullscreen => {
                    self.set_immersion(self.section(), Immersion::Off);
                    Ok(())
                }
                SurfaceCommand::MirrorFullscreen if self.window().is_some_and(|w| w.is_fullscreen()) => {
                    if let Some(w) = self.window() {
                        w.unfullscreen();
                    }
                    Ok(())
                }
                SurfaceCommand::PhoneSwitcher if self.open_phone_switcher() => Ok(()),
                _ => Err(cmd.unavailable()),
            },
        };
        if let Err(why) = result {
            self.toast(&why);
        }
    }

    fn open_phone_switcher(&self) -> bool {
        // The pill has to be on screen to anchor the popover.
        if self.immersion().is_on() {
            return false;
        }
        let pill = self.shell.pill.borrow().upgrade();
        if let Some(w) = self.window() {
            w.present();
        }
        let opener = self.shell.opener.borrow().clone();
        if let Some(open) = opener {
            return open();
        }
        pill.is_some_and(|p| p.open_popover())
    }

    /// The quick actions `section` shows in the dock while it is on screen,
    /// replacing the shell's defaults for that page. Call again whenever their state changes
    /// (an identical list is not rebuilt, so calling from a state listener is cheap). An empty
    /// list shows no page actions; [`Ctx::clear_page_actions`] restores the defaults.
    pub fn set_page_actions(&self, section: Section, actions: Vec<PageAction>) {
        self.footer.actions.borrow_mut().insert(section.id(), actions);
        self.footer.changed(section);
    }

    /// Back to the shell's default quick actions for `section` (none: the dock pill hides).
    #[allow(dead_code)] // API for pages
    pub fn clear_page_actions(&self, section: Section) {
        self.footer.actions.borrow_mut().remove(section.id());
        self.footer.changed(section);
    }

    /// A short note on `section`'s quick actions while it is shown ("128 items",
    /// "Uploading 2 files"; their tooltip). Never phone content (notification text, codes, clipboard).
    pub fn set_page_note(&self, section: Section, note: Option<&str>) {
        match note.map(str::trim).filter(|n| !n.is_empty()) {
            Some(n) => self.footer.notes.borrow_mut().insert(section.id(), n.to_owned()),
            None => self.footer.notes.borrow_mut().remove(section.id()),
        };
        self.footer.changed(section);
    }

    /// The actions a page set, if any (`None`: use the shell's defaults).
    pub(crate) fn page_actions(&self, section: Section) -> Option<Vec<PageAction>> {
        self.footer.actions.borrow().get(section.id()).cloned()
    }

    pub(crate) fn page_note(&self, section: Section) -> Option<String> {
        self.footer.notes.borrow().get(section.id()).cloned()
    }

    /// Runs `f(section)` when a page changes its actions or note.
    pub(crate) fn connect_footer_changed(&self, f: impl Fn(Section) + 'static) {
        self.footer.listeners.borrow_mut().push(Rc::new(f));
    }

    /// A short in-window message (never phone content).
    pub fn toast(&self, text: &str) {
        self.toasts.info(text);
    }

    /// Edits the settings, saves them off the main thread and notifies `Changes::SETTINGS`.
    /// Saves are ordered: a slow older write never replaces a newer one.
    pub fn update_settings(&self, f: impl FnOnce(&mut Settings)) {
        f(&mut self.settings.borrow_mut());
        let snapshot = self.settings.borrow().clone();
        let gen = self.save_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let latest = Arc::clone(&self.save_gen);
        let toasts = Rc::clone(&self.toasts);
        self.hub.spawn_blocking(
            move || {
                static WRITE: Mutex<()> = Mutex::new(());
                let _guard = WRITE.lock().unwrap_or_else(|p| p.into_inner());
                if latest.load(Ordering::SeqCst) != gen {
                    return Ok(()); // a newer save follows
                }
                snapshot.save()
            },
            move |r: std::io::Result<()>| {
                if let Err(e) = r {
                    log::warn!("settings not saved: {:?}", e.kind());
                    toasts.info("Settings could not be saved");
                }
            },
        );
        self.state.touch(Changes::SETTINGS);
    }
}

pub(crate) fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

/// First executable `name` in a `PATH`-style list; relative entries are skipped.
pub fn find_in_path(name: &str, path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path?).filter(|d| d.is_absolute()).map(|d| d.join(name)).find(|p| is_executable(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_round_trip_indices() {
        for (i, s) in Section::EVERY.iter().enumerate() {
            assert_eq!(s.index(), i);
            assert_eq!(Section::from_index(i as i32), Some(*s));
            assert_eq!(Section::from_id(s.id()), Some(*s));
            assert!(Section::ALL.contains(&s.in_old_look()));
        }
        // The first six keep their numbers and shortcuts.
        assert_eq!(Section::EVERY[..6], Section::ALL);
        assert_eq!((Section::Home.digit(), Section::Settings.digit(), Section::Clipboard.digit()), (1, 6, 0));
        assert_eq!(Section::from_index(-1), None);
        assert_eq!(Section::from_index(10), None);
    }

    #[test]
    fn unconnected_surfaces_say_what_is_missing() {
        assert!(SurfaceCommand::MirrorFullscreen.unavailable().contains("Full screen"));
        assert!(SurfaceCommand::Phone(3).unavailable().contains("phone 3"));
        for c in [SurfaceCommand::MirrorStats, SurfaceCommand::MirrorKeyboardCapture, SurfaceCommand::PhoneSwitcher] {
            assert!(!c.unavailable().is_empty());
        }
    }

    #[test]
    fn path_lookup_finds_executables_only() {
        let dir = std::env::temp_dir().join(format!("conduit-gtk-path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let exe = dir.join("tool");
        std::fs::write(&exe, b"#!/bin/sh\n").expect("write");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        std::fs::write(dir.join("plain"), b"x").expect("write");
        let path = std::env::join_paths([dir.clone()]).expect("join");
        assert_eq!(find_in_path("tool", Some(&path)), Some(exe));
        assert_eq!(find_in_path("plain", Some(&path)), None);
        assert_eq!(find_in_path("tool", None), None);
        // The same folder spelled relative to the working directory is skipped.
        let cwd = std::env::current_dir().expect("cwd");
        let mut rel = std::path::PathBuf::new();
        for _ in cwd.components().skip(1) {
            rel.push("..");
        }
        rel.push(dir.strip_prefix("/").expect("absolute temp dir"));
        assert!(rel.join("tool").exists() && rel.is_relative());
        let rel_path = std::env::join_paths([rel]).expect("join");
        assert_eq!(find_in_path("tool", Some(&rel_path)), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
