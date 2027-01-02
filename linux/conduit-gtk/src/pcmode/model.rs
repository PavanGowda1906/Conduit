//! What the PC Mode shell shows ([`ShellModel`]), what it asks for ([`ShellAction`]) and the pure
//! rules behind it: dock items, launcher search, Alt+Tab order, task view rows, key combinations.
//! No GTK widgets, no phone code; unit-tested.

use super::osd::Kind;
use super::quick_more::{ExtraAction, Extras};
use crate::scrcpy_ui::pcmode::desktop_model::category_for;
pub use crate::scrcpy_ui::pcmode::desktop_model::{age_text, badge, monogram, Category, DesktopIcon, Wallpaper, MAX_ICONS};
pub use conduit_scrcpy::system::{RingerMode, SystemState, SystemToggle};
pub use conduit_scrcpy::tile::{TileLayout, TileSnap};
use gtk::{gdk, glib};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// One launchable app of the phone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppEntry {
    pub package: String,
    pub label: String,
    pub category: Category,
}

impl AppEntry {
    /// An entry with its category guessed from the names. An empty label shows the package.
    pub fn new(package: &str, label: &str, is_system: bool) -> AppEntry {
        let label = if label.trim().is_empty() { package } else { label.trim() };
        AppEntry { package: package.to_owned(), label: label.to_owned(), category: category_for(label, package, is_system) }
    }

    /// The phone knows its games; their names seldom tell.
    pub fn game(mut self, is_game: bool) -> AppEntry {
        if is_game {
            self.category = Category::Games;
        }
        self
    }
}

/// Where the app list stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AppsState {
    /// Not asked for yet, or on its way.
    #[default]
    Loading,
    Ready,
    /// The list cannot be read now (no Conduit link).
    Unavailable,
}

/// A window's frame on the phone's display, in display pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Bounds {
    pub fn area(&self) -> i64 {
        i64::from(self.width.max(0)) * i64::from(self.height.max(0))
    }

    pub fn contains(&self, (x, y): (i32, i32)) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }

    pub fn meets(&self, o: &Bounds) -> bool {
        self.overlap(o) > 0
    }

    fn overlap(&self, o: &Bounds) -> i64 {
        let w = (self.x + self.width).min(o.x + o.width) - self.x.max(o.x);
        let h = (self.y + self.height).min(o.y + o.height) - self.y.max(o.y);
        i64::from(w.max(0)) * i64::from(h.max(0))
    }
}

/// One window on the phone's desktop display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowInfo {
    /// The Android task id.
    pub id: u32,
    pub package: String,
    /// The window's own title, when known; the app's label otherwise.
    pub title: Option<String>,
    /// It has the phone display's focus. At most one window does.
    pub focused: bool,
    pub minimized: bool,
    pub maximized: bool,
    /// Used for the live preview in the task view; `None` shows the app icon instead.
    pub bounds: Option<Bounds>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LinkKind {
    Usb,
    Wifi,
    #[default]
    Lost,
}

/// How the phone is connected.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Link {
    pub kind: LinkKind,
    /// A short line for Quick Settings, for example "Cable, 4 ms". Empty: just the kind.
    pub detail: String,
    /// Of Conduit's own link, for the taskbar.
    pub latency_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatteryLevel {
    pub percent: u8,
    pub charging: bool,
}

/// What the taskbar clock shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Clock {
    /// This computer's time; the taskbar keeps it current by itself.
    System { hours_24: bool },
    /// Fixed text (design pictures).
    Fixed { time: String, date: String },
}

impl Default for Clock {
    fn default() -> Clock {
        Clock::System { hours_24: true }
    }
}

/// The first day of the week in the calendar: 1 is Monday, 7 Sunday.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WeekStart(pub i32);

impl Default for WeekStart {
    fn default() -> WeekStart {
        WeekStart(1)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationButton {
    pub index: u8,
    pub title: String,
    /// The action takes a text: the shell shows a field and sends [`ShellAction::ReplyNotification`].
    pub reply: bool,
}

/// One phone notification. No `Debug`: its text must never reach a log.
#[derive(Clone, PartialEq, Eq)]
pub struct NotificationEntry {
    pub key: String,
    pub package: String,
    pub app: String,
    pub title: String,
    pub text: String,
    pub posted_ms: i64,
    /// It cannot be dismissed (a call, a playing track).
    pub ongoing: bool,
    /// The user hides this app's content.
    pub hidden: bool,
    pub buttons: Vec<NotificationButton>,
}

/// What became of the user's answers to notifications, and why the list may be old. No `Debug`, like the
/// notifications themselves.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct NoteState {
    /// Keys whose dismissal, button or reply is on its way to the phone.
    pub busy: Vec<String>,
    /// Why the last answer did not reach the phone, by key.
    pub problems: HashMap<String, String>,
    /// "Clear all" is on its way.
    pub clearing: bool,
    pub clear_problem: Option<String>,
    /// Why the phone's notifications are not shown as they are now.
    pub note: Option<String>,
}

/// The bell's count: notifications nobody looked at yet. A changed one counts again.
#[derive(Default)]
pub struct Unread {
    /// By key, the time it had when it was on screen.
    seen: HashMap<String, i64>,
}

impl Unread {
    /// How many of `shown` are new; none while they are being looked at.
    pub fn count(&mut self, shown: &[NotificationEntry], viewing: bool) -> usize {
        self.seen.retain(|k, _| shown.iter().any(|n| n.key == *k));
        if viewing {
            self.seen.extend(shown.iter().map(|n| (n.key.clone(), n.posted_ms)));
            return 0;
        }
        shown.iter().filter(|n| self.seen.get(&n.key).is_none_or(|at| *at < n.posted_ms)).count()
    }
}

/// A slider's value and range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Level {
    pub value: u32,
    pub min: u32,
    pub max: u32,
}

/// The phone's state for Quick Settings. Unknown values stay `None` and show as unavailable.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct QuickState {
    pub system: SystemState,
    pub volume: Option<Level>,
    pub brightness: Option<Level>,
    pub adaptive_brightness: bool,
    /// The phone's own screen is off (PC Mode keeps running).
    pub screen_off: bool,
    /// Asked for and not confirmed by the phone yet; `system` has them as asked.
    pub busy: Vec<SystemToggle>,
}

/// Switches as the user asked for them, until the phone says the same.
#[derive(Clone, Debug, Default)]
pub struct Asked {
    toggles: Vec<(SystemToggle, bool, Instant)>,
    ringer: Option<(RingerMode, Instant)>,
}

impl Asked {
    /// From then on the phone is right, whatever it says. Radios take their time.
    pub const KEEP: Duration = Duration::from_secs(8);

    pub fn toggle(&mut self, t: SystemToggle, on: bool, now: Instant) {
        self.forget(t);
        self.toggles.push((t, on, now));
    }

    pub fn ringer(&mut self, mode: RingerMode, now: Instant) {
        self.ringer = Some((mode, now));
    }

    /// The change did not happen.
    pub fn forget(&mut self, t: SystemToggle) {
        self.toggles.retain(|a| a.0 != t);
    }

    pub fn forget_ringer(&mut self) {
        self.ringer = None;
    }

    /// The phone told how its switches stand.
    pub fn answered(&mut self, s: &SystemState) {
        self.toggles.retain(|(t, on, _)| s.get(*t) != Some(*on));
        self.ringer = self.ringer.filter(|(mode, _)| s.ringer != Some(*mode));
    }

    /// The switches to show for what the phone said last, and the ones it has not confirmed.
    pub fn show(&mut self, mut s: SystemState, now: Instant) -> (SystemState, Vec<SystemToggle>) {
        let recent = |at: &Instant| now.duration_since(*at) < Self::KEEP;
        self.toggles.retain(|(_, _, at)| recent(at));
        self.ringer = self.ringer.filter(|(_, at)| recent(at));
        for (t, on, _) in &self.toggles {
            s.set(*t, Some(*on));
        }
        if let Some((mode, _)) = self.ringer {
            s.ringer = Some(mode);
        }
        (s, self.toggles.iter().map(|a| a.0).collect())
    }
}

/// The wait before the next look at the switches while Quick Settings is open. A phone that does not answer is
/// asked less often.
pub fn poll_after(failures: u32) -> Duration {
    Duration::from_secs(3 << failures.min(3)).min(Duration::from_secs(8))
}

/// What the start / stop screen says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Phone settings are being prepared.
    Preparing,
    /// The virtual display is being created.
    CreatingDisplay,
    /// The display exists; the first picture has not arrived.
    WaitingForPicture,
    /// The link dropped while running; it is being set up again.
    Reconnecting,
    /// Stopping: the phone's settings are being put back.
    Restoring,
    /// Starting failed. Offers to try again and to close.
    Failed(String),
    /// The running desktop ended by itself. Offers the same.
    Ended(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Splash {
    pub stage: Stage,
    /// Real progress, `0.0..=1.0`; `None` shows a moving bar.
    pub progress: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MessageKind {
    #[default]
    Info,
    Done,
    Problem,
}

/// A short line above the taskbar. A new `id` shows it (again); it leaves by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub id: u64,
    pub text: String,
    pub kind: MessageKind,
    /// A button; pressing it sends [`ShellAction::MessageButton`] with `id`.
    pub button: Option<String>,
}

/// A question that must be answered first (for example Wi-Fi off while linked over Wi-Fi).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub title: String,
    pub body: String,
    pub accept: String,
}

/// Everything the shell shows. Cheap to clone (the big parts are shared); send a whole new value to
/// [`super::Shell::update`], or change the current one with [`super::Shell::edit`]. Parts that did
/// not change are not touched on screen.
#[derive(Clone, Default)]
pub struct ShellModel {
    pub phone: String,
    pub apps: Rc<[AppEntry]>,
    pub apps_state: AppsState,
    /// Launcher icons by package. Put a new `Rc` here when icons were added.
    pub icons: Rc<HashMap<String, gdk::Texture>>,
    pub pinned: Vec<String>,
    /// Recently opened, newest first.
    pub recents: Vec<String>,
    /// Windows on the display, top first.
    pub windows: Vec<WindowInfo>,
    /// `None` is free placement.
    pub layout: Option<TileLayout>,
    pub link: Link,
    pub battery: Option<BatteryLevel>,
    pub clock: Clock,
    pub week_start: WeekStart,
    /// The alerts, newest first. Quiet and ongoing ones are on Conduit's Alerts page only.
    pub notifications: Rc<[NotificationEntry]>,
    pub notes: Rc<NoteState>,
    /// The number on the bell.
    pub unread: usize,
    pub quick: QuickState,
    /// What Quick Settings shows besides the phone's own switches.
    pub extras: Extras,
    /// `None`: the app on the phone draws its own picture only, with a clock.
    pub wallpaper: Option<Wallpaper>,
    /// The apps on the desktop.
    pub desktop: Vec<DesktopIcon>,
    /// What else is on the desktop above it (a picture-in-picture video).
    pub others: Vec<Bounds>,
    /// A game is in front: whether game mode is on.
    pub game: Option<bool>,
    /// `Some` covers everything until the desktop is ready (or closed).
    pub splash: Option<Splash>,
    pub message: Option<Message>,
    pub question: Option<Question>,
    /// The user wants desktop shortcuts (Alt+Tab, Super, ...) to go to PC Mode while it has focus.
    pub capture_keys: bool,
    /// The setting "True mouse".
    pub true_mouse: bool,
    /// Show the line that says how to leave. The shell sends [`ShellAction::HintSeen`] once it is
    /// closed; remember that and never set this again.
    pub leave_hint: bool,
}

impl ShellModel {
    pub fn icon(&self, package: &str) -> Option<&gdk::Texture> {
        self.icons.get(package)
    }

    pub fn label(&self, package: &str) -> String {
        self.apps.iter().find(|a| a.package == package).map_or_else(|| package_name(package), |a| a.label.clone())
    }

    pub fn window_title(&self, w: &WindowInfo) -> String {
        w.title.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| self.label(&w.package))
    }

    pub fn is_pinned(&self, package: &str) -> bool {
        self.pinned.iter().any(|p| p == package)
    }

    pub fn is_on_desktop(&self, package: &str) -> bool {
        self.desktop.iter().any(|i| i.package == package)
    }

    pub fn focused_window(&self) -> Option<&WindowInfo> {
        self.windows.iter().find(|w| w.focused && !w.minimized)
    }
}

/// A readable name for a package without a label: its last useful part, capitalised.
fn package_name(package: &str) -> String {
    let part = package.rsplit('.').find(|p| p.len() > 2 && !matches!(*p, "android" | "app" | "apps")).unwrap_or(package);
    let mut c = part.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// The display's exact size in physical pixels: what a 1:1 phone display must have.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplaySize {
    pub width: u32,
    pub height: u32,
    /// Physical pixels per logical pixel (1.25 on a 125 % monitor), for picking the density.
    pub scale: f64,
}

/// Everything the user can ask for. No `Debug`: replies carry text ([`ShellAction::name`] is safe).
#[derive(Clone, PartialEq)]
pub enum ShellAction {
    Launch(String),
    Focus(u32),
    Minimize(u32),
    Close(u32),
    Maximize(u32),
    /// Back from maximized to a normal frame.
    Restore(u32),
    Snap(u32, TileSnap),
    CloseAll,
    /// Minimize every window.
    ShowDesktop,
    /// Android's Back.
    Back,
    SetLayout(Option<TileLayout>),
    TogglePin(String),
    /// The icons on the desktop, all of them, after a change.
    SetDesktop(Vec<DesktopIcon>),
    /// Read the phone's app list (the launcher opened and has none).
    LoadApps,
    /// Read the phone's switches and levels again, and the switches every few seconds (Quick Settings opened).
    ReadQuick,
    /// A volume or brightness key needs the phone's level first.
    ReadLevel(Kind),
    Toggle(SystemToggle),
    ToggleScreen,
    CycleRinger,
    /// What plays, and PC Mode's and Conduit's own switches.
    Extra(ExtraAction),
    SetVolume(u32),
    SetBrightness(u32),
    Screenshot,
    /// An Android key, pressed and released.
    Press(u32),
    /// Lock this computer's screen.
    Lock,
    /// Android's own settings for the attached keyboard, on the phone.
    KeyboardLayout,
    SetWallpaper(Wallpaper),
    /// The setting behind `capture_keys` changed.
    SetCapture(bool),
    /// Game mode, once the panels are closed.
    GameMode,
    /// The setting "True mouse".
    SetTrueMouse(bool),
    /// The keyboard was really captured or released (compositor's answer).
    Captured(bool),
    OpenNotification(String),
    DismissNotification(String),
    NotificationButton(String, u8),
    ReplyNotification(String, u8, String),
    ClearNotifications,
    /// The panel with the notifications opened.
    SeenNotifications,
    MessageButton(u64),
    Answer(bool),
    HintSeen,
    OpenConduit,
    /// Leave PC Mode.
    Exit,
    /// Try again after [`Stage::Failed`].
    Retry,
    /// The display's size changed (settled). Also sent once before the display exists.
    Resized(DisplaySize),
    Fullscreen(bool),
}

/// Where the shell sends what the user asked for. Runs on the main thread, right inside the click:
/// start slow work elsewhere.
#[derive(Clone)]
pub struct ShellActions(Rc<dyn Fn(ShellAction)>);

impl ShellActions {
    pub fn new(f: impl Fn(ShellAction) + 'static) -> ShellActions {
        ShellActions(Rc::new(f))
    }

    pub fn send(&self, a: ShellAction) {
        (self.0)(a);
    }
}

// MARK: Dock

/// One app on the taskbar: pinned, running, being started, or several of these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DockItem {
    pub package: String,
    pub pinned: bool,
    /// Its windows, top first.
    pub windows: Vec<u32>,
    pub focused: bool,
    /// It has windows and all are minimized.
    pub minimized: bool,
    /// Opened a moment ago; no window yet.
    pub starting: bool,
}

/// What a click on a dock item does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockClick {
    Launch,
    Focus(u32),
    Minimize(u32),
    /// Several windows: let the user pick.
    Choose,
}

/// Pinned apps in pin order, then running ones ordered by their oldest window (task ids grow), so
/// buttons keep their place whatever is focused, then apps being started.
pub fn dock_items(pinned: &[String], windows: &[WindowInfo], starting: &[String]) -> Vec<DockItem> {
    let blank = |package: &str, pinned: bool| DockItem {
        package: package.to_owned(),
        pinned,
        windows: Vec::new(),
        focused: false,
        minimized: false,
        starting: false,
    };
    let mut items: Vec<DockItem> = pinned.iter().map(|p| blank(p, true)).collect();
    let mut by_age: Vec<&WindowInfo> = windows.iter().filter(|w| !w.package.is_empty()).collect();
    by_age.sort_by_key(|w| w.id);
    for w in by_age {
        if !items.iter().any(|i| i.package == w.package) {
            items.push(blank(&w.package, false));
        }
    }
    for p in starting {
        if !items.iter().any(|i| i.package == *p) {
            items.push(blank(p, false));
        }
    }
    for item in &mut items {
        let own: Vec<&WindowInfo> = windows.iter().filter(|w| w.package == item.package).collect();
        item.windows = own.iter().map(|w| w.id).collect();
        item.focused = own.iter().any(|w| w.focused && !w.minimized);
        item.minimized = !own.is_empty() && own.iter().all(|w| w.minimized);
        item.starting = own.is_empty() && starting.contains(&item.package);
    }
    items
}

pub fn dock_click(item: &DockItem) -> DockClick {
    match item.windows.as_slice() {
        [] => DockClick::Launch,
        [id] if item.focused => DockClick::Minimize(*id),
        [id] => DockClick::Focus(*id),
        _ => DockClick::Choose,
    }
}

// MARK: What was asked for

/// What a click on a window's button asks the phone for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    Front,
    Hidden,
    Gone,
}

/// Clicks the phone has not confirmed yet. The shell shows them as done at once; the phone needs a
/// moment (or never answers, and then they are taken back).
#[derive(Default)]
pub struct Wishes(Vec<(u32, Want, Instant)>);

impl Wishes {
    /// A little longer than an action may take.
    pub const KEEP: Duration = Duration::from_secs(6);

    pub fn ask(&mut self, id: u32, want: Want, now: Instant) {
        self.0.retain(|(i, w, _)| *i != id && !(want == Want::Front && *w == Want::Front));
        self.0.push((id, want, now));
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// The phone's windows (top first) as they will be. What came true is forgotten.
    pub fn show(&mut self, mut windows: Vec<WindowInfo>, now: Instant) -> Vec<WindowInfo> {
        self.0.retain(|(id, want, at)| {
            let w = windows.iter().find(|w| w.id == *id);
            let done = match (want, w) {
                (_, None) => true,
                (Want::Gone, Some(_)) => false,
                (Want::Front, Some(w)) => w.focused && !w.minimized,
                (Want::Hidden, Some(w)) => w.minimized,
            };
            !done && now.duration_since(*at) < Self::KEEP
        });
        if self.0.is_empty() {
            return windows;
        }
        for (id, want, _) in &self.0 {
            let Some(i) = windows.iter().position(|w| w.id == *id) else { continue };
            match want {
                Want::Gone => {
                    windows.remove(i);
                }
                Want::Hidden => windows[i].minimized = true,
                Want::Front => {
                    let mut w = windows.remove(i);
                    w.minimized = false;
                    windows.insert(0, w);
                }
            }
        }
        let front = windows.iter().position(|w| !w.minimized);
        for (i, w) in windows.iter_mut().enumerate() {
            w.focused = front == Some(i);
        }
        windows
    }
}

// MARK: Desktop

type Cell = (u16, u16);

/// Icons for a desktop nobody arranged yet: the pinned apps, then one everyday app of each kind.
pub fn first_icons(pinned: &[String], apps: &[AppEntry]) -> Vec<DesktopIcon> {
    const KINDS: [Category; 8] = [
        Category::Internet,
        Category::Communication,
        Category::Media,
        Category::Productivity,
        Category::Social,
        Category::Travel,
        Category::Tools,
        Category::Games,
    ];
    let known = pinned.iter().filter(|p| apps.iter().any(|a| a.package == **p));
    let mut out: Vec<&str> = known.map(String::as_str).take(8).collect();
    for k in KINDS {
        let next = apps.iter().find(|a| a.category == k && !out.contains(&a.package.as_str()));
        if let Some(a) = next.filter(|_| out.len() < 8) {
            out.push(&a.package);
        }
    }
    out.into_iter().map(DesktopIcon::new).collect()
}

/// Where each icon goes on a desktop of `cols` x `rows` cells: its own cell, or else the next free one
/// from the top left, column by column. `None`: no room.
pub fn icon_cells(icons: &[DesktopIcon], cols: u16, rows: u16) -> Vec<Option<Cell>> {
    let mut taken: Vec<Cell> = Vec::new();
    let mut out: Vec<Option<Cell>> = icons
        .iter()
        .map(|i| {
            let c = i.cell.filter(|c| c.0 < cols && c.1 < rows && !taken.contains(c))?;
            taken.push(c);
            Some(c)
        })
        .collect();
    let mut free = (0..cols).flat_map(|c| (0..rows).map(move |r| (c, r))).filter(|c| !taken.contains(c));
    for o in out.iter_mut().filter(|o| o.is_none()) {
        *o = free.next();
    }
    out
}

/// The icons after number `index` was dropped on `to`. Everything stays where it is shown; an icon that
/// was there takes the old place of the dropped one.
pub fn drop_icon(icons: &[DesktopIcon], shown: &[Option<Cell>], index: usize, to: Cell) -> Vec<DesktopIcon> {
    let from = shown.get(index).copied().flatten();
    icons
        .iter()
        .enumerate()
        .map(|(i, icon)| {
            let now = shown.get(i).copied().flatten();
            let cell = match now {
                _ if i == index => Some(to),
                Some(c) if c == to => from,
                // One without room keeps what the user chose for a larger window.
                None => icon.cell,
                c => c,
            };
            DesktopIcon { package: icon.package.clone(), cell }
        })
        .collect()
}

/// Sorted by name, without gaps.
pub fn arranged(icons: &[DesktopIcon], label: impl Fn(&str) -> String) -> Vec<DesktopIcon> {
    let mut out: Vec<DesktopIcon> = icons.iter().map(|i| DesktopIcon::new(&i.package)).collect();
    out.sort_by_key(|i| label(&i.package).to_lowercase());
    out
}

/// The top window whose frame is at most `reach` from this point.
pub fn window_near(windows: &[WindowInfo], at: (i32, i32), reach: i32) -> Option<&WindowInfo> {
    let near = |b: &Bounds| Bounds { x: b.x - reach, y: b.y - reach, width: b.width + 2 * reach, height: b.height + 2 * reach }.contains(at);
    // One that really is there first: a border only reaches out over the desktop.
    let on = windows.iter().find(|w| !w.minimized && w.bounds.is_some_and(|b| b.contains(at)));
    on.or_else(|| windows.iter().find(|w| !w.minimized && w.bounds.is_some_and(|b| near(&b))))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    Top,
}

pub fn edge_at(x: f64, y: f64, width: f64) -> Option<Edge> {
    const NEAR: f64 = 3.0;
    match () {
        () if width < 200.0 => None,
        () if x <= NEAR => Some(Edge::Left),
        () if x >= width - NEAR => Some(Edge::Right),
        () if y <= NEAR => Some(Edge::Top),
        () => None,
    }
}

// MARK: Launcher search

/// `text` for comparing: lower case, without accents and character widths ("cafe" finds "Café"), each character
/// with the end of the one it came from in `text` (one can become several, or none).
fn folded(text: &str) -> Vec<(usize, char)> {
    let mark = |c: &char| matches!(c, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}');
    let mut out: Vec<(usize, char)> = Vec::with_capacity(text.len());
    for (at, c) in text.char_indices() {
        let end = at + c.len_utf8();
        if c.is_ascii() {
            out.push((end, c.to_ascii_lowercase()));
            continue;
        }
        let plain = glib::normalize(c.to_lowercase().to_string(), glib::NormalizeMode::All);
        let before = out.len();
        out.extend(plain.chars().filter(|c| !mark(c)).flat_map(char::to_lowercase).map(|c| (end, c)));
        if let Some(last) = out.last_mut().filter(|_| before > 0 && plain.chars().all(|c| mark(&c))) {
            // An accent written behind its letter belongs to it.
            last.0 = end;
        }
    }
    out
}

fn fold(text: &str) -> String {
    folded(text).into_iter().map(|f| f.1).collect()
}

/// How well `query` (folded, trimmed) matches an app; smaller is better, `None` is no match.
/// Name start, then a word's start, then initials, then anywhere in the name, then the package.
pub fn match_rank(label: &str, package: &str, query: &str) -> Option<u8> {
    if query.is_empty() {
        return Some(0);
    }
    let name = fold(label);
    if name.starts_with(query) {
        return Some(0);
    }
    let words = || name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    if words().any(|w| w.starts_with(query)) {
        return Some(1);
    }
    let initials: String = words().filter_map(|w| w.chars().next()).collect();
    if query.chars().count() > 1 && initials.starts_with(query) {
        return Some(2);
    }
    // "goma" finds "Google Maps": every query word starts a name word, in any order.
    if query.contains(' ') && query.split_whitespace().all(|q| words().any(|w| w.starts_with(q))) {
        return Some(2);
    }
    if name.contains(query) {
        return Some(3);
    }
    (query.chars().count() > 2 && package.to_lowercase().contains(query)).then_some(4)
}

/// The matching apps, best first; recently opened ones win ties, then the alphabet.
pub fn search(apps: &[AppEntry], recents: &[String], query: &str, limit: usize) -> Vec<AppEntry> {
    let q = fold(query.trim());
    if q.is_empty() {
        return Vec::new();
    }
    let recent = |p: &str| recents.iter().position(|r| r == p).unwrap_or(usize::MAX);
    let mut hits: Vec<(u8, usize, String, &AppEntry)> = apps
        .iter()
        .filter_map(|a| match_rank(&a.label, &a.package, &q).map(|r| (r, recent(&a.package), a.label.to_lowercase(), a)))
        .collect();
    hits.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    hits.into_iter().take(limit).map(|h| h.3.clone()).collect()
}

/// The byte range of `query` in `label` to highlight, by the same rules as the search.
pub fn match_range(label: &str, query: &str) -> Option<(usize, usize)> {
    let q: Vec<char> = fold(query.trim()).chars().collect();
    if q.is_empty() {
        return None;
    }
    let name = folded(label);
    // Where the character at `i` begins in the label: where the one before it ended.
    let start = |i: usize| i.checked_sub(1).map_or(0, |b| name[b].0);
    let hit = |i: usize| {
        let part = name.get(i..i + q.len())?;
        part.iter().map(|p| p.1).eq(q.iter().copied()).then(|| (start(i), part[q.len() - 1].0))
    };
    // A word's start is what the ranking prefers.
    let at_word = |i: &usize| i.checked_sub(1).is_none_or(|b| !name[b].1.is_alphanumeric());
    (0..name.len()).filter(at_word).find_map(hit).or_else(|| (0..name.len()).find_map(hit))
}

// MARK: Task view

/// The next (or previous) index of `len` items, wrapping.
pub fn step(current: usize, len: usize, forward: bool) -> usize {
    match (len, forward) {
        (0, _) => 0,
        (_, true) => (current + 1) % len,
        (_, false) => (current + len - 1) % len,
    }
}

/// Where Alt+Tab starts: the window behind the focused one, or the top one when none has focus.
pub fn switch_start(windows: &[WindowInfo], forward: bool) -> usize {
    let has_focus = windows.first().is_some_and(|w| w.focused && !w.minimized);
    match (has_focus, forward) {
        (true, _) => step(0, windows.len(), forward),
        (false, true) => 0,
        (false, false) => windows.len().saturating_sub(1),
    }
}

/// How the previews are arranged.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskRows {
    /// Indexes per row.
    pub rows: Vec<Vec<usize>>,
    /// Preview size per window.
    pub sizes: Vec<(i32, i32)>,
}

/// Arranges previews with these aspect ratios in as few rows as keep them large, like Exposé: every
/// preview has the same height. `gap` is between cards, `chrome` is each card's extra height.
pub fn task_rows(aspects: &[f64], width: i32, height: i32, gap: i32, chrome: i32, max_h: i32) -> TaskRows {
    let clean: Vec<f64> = aspects.iter().map(|a| if a.is_finite() { a.clamp(0.45, 2.2) } else { 1.0 }).collect();
    let mut best: Option<(i32, TaskRows)> = None;
    for count in 1..=clean.len().clamp(1, 5) {
        // The height the vertical space allows, then shrink until every row fits.
        let per = clean.len().div_ceil(count);
        if per == 0 {
            break;
        }
        let rows: Vec<Vec<usize>> = (0..clean.len()).collect::<Vec<_>>().chunks(per).map(<[usize]>::to_vec).collect();
        let n = i32::try_from(rows.len()).unwrap_or(1).max(1);
        let mut h = f64::from(((height - gap * (n - 1)) / n - chrome).clamp(48, max_h));
        for row in &rows {
            let gaps = f64::from(gap) * (row.len().saturating_sub(1)) as f64;
            let total: f64 = row.iter().map(|i| clean[*i]).sum();
            h = h.min((f64::from(width) - gaps) / total.max(0.1));
        }
        let h = h.max(48.0).floor();
        let sizes = clean.iter().map(|a| ((a * h).round() as i32, h as i32)).collect();
        if best.as_ref().is_none_or(|(b, _)| h as i32 > *b) {
            best = Some((h as i32, TaskRows { rows, sizes }));
        }
    }
    best.map(|b| b.1).unwrap_or(TaskRows { rows: Vec::new(), sizes: Vec::new() })
}

/// The window's own pixels are (nearly) all visible, so cutting them out of the live picture shows
/// this window and not one above it.
pub fn is_uncovered(windows: &[WindowInfo], index: usize) -> bool {
    let Some(w) = windows.get(index) else { return false };
    let Some(b) = w.bounds.filter(|b| b.area() > 0 && !w.minimized) else { return false };
    let covered: i64 = windows
        .iter()
        .take(index)
        .filter(|o| !o.minimized)
        .filter_map(|o| o.bounds)
        .map(|o| b.overlap(&o))
        .sum();
    covered * 100 <= b.area() * 3
}

// MARK: Keys

#[cfg(test)]
pub use super::keys::combo;
pub use super::keys::Combo;

#[cfg(test)]
mod tests {
    use super::*;

    fn note(key: &str, posted_ms: i64) -> NotificationEntry {
        NotificationEntry {
            key: key.into(),
            package: "a.b".into(),
            app: "A".into(),
            title: String::new(),
            text: String::new(),
            posted_ms,
            ongoing: false,
            hidden: false,
            buttons: vec![],
        }
    }

    #[test]
    fn the_bell_counts_what_was_not_seen() {
        let mut u = Unread::default();
        assert_eq!(u.count(&[note("a", 1), note("b", 2)], false), 2);
        assert_eq!(u.count(&[note("a", 1), note("b", 2)], true), 0, "they are on screen");
        assert_eq!(u.count(&[note("a", 1), note("b", 2)], false), 0, "and were seen");
        assert_eq!(u.count(&[note("a", 5), note("b", 2), note("c", 3)], false), 2, "changed, and new");
        // Gone and back: new again.
        assert_eq!(u.count(&[note("a", 5)], true), 0);
        assert_eq!(u.count(&[], false), 0);
        assert_eq!(u.count(&[note("a", 5)], false), 1);
    }

    #[test]
    fn a_switch_shows_what_was_asked_until_the_phone_agrees() {
        let t = Instant::now();
        let after = |s: f64| t + Duration::from_secs_f64(s);
        let off = SystemState { wifi: Some(true), bluetooth: Some(false), ringer: Some(RingerMode::Normal), ..SystemState::default() };
        let mut a = Asked::default();
        assert_eq!(a.show(off, t), (off, vec![]));
        a.toggle(SystemToggle::Bluetooth, true, t);
        a.ringer(RingerMode::Vibrate, t);
        let on = SystemState { bluetooth: Some(true), ringer: Some(RingerMode::Vibrate), ..off };
        assert_eq!(a.show(off, after(1.0)), (on, vec![SystemToggle::Bluetooth]));
        // The radio still switches: the answer does not flip the tile back.
        a.answered(&off);
        assert_eq!(a.show(off, after(7.9)).0, on);
        assert_eq!(a.clone().show(off, after(8.0)), (off, vec![]), "then the phone is right");
        a.answered(&on);
        assert_eq!(a.show(on, after(2.0)), (on, vec![]));
        // Asked again meanwhile: the last wish counts; a failure ends it at once.
        a.toggle(SystemToggle::Wifi, false, t);
        a.toggle(SystemToggle::Wifi, true, after(1.0));
        assert_eq!(a.show(off, after(8.5)).1, vec![SystemToggle::Wifi]);
        a.forget(SystemToggle::Wifi);
        a.ringer(RingerMode::Silent, t);
        a.forget_ringer();
        assert_eq!(a.show(off, after(1.0)), (off, vec![]));
    }

    #[test]
    fn a_silent_phone_is_asked_less_often() {
        assert_eq!([0, 1, 2, 9].map(|n| poll_after(n).as_secs()), [3, 6, 8, 8]);
    }

    fn sample(id: u32, focused: bool, minimized: bool) -> WindowInfo {
        let bounds = Some(Bounds { x: 0, y: 0, width: 100, height: 80 });
        WindowInfo { id, package: format!("a.b{id}"), title: None, focused, minimized, maximized: false, bounds }
    }

    #[test]
    fn clicks_show_before_the_phone_confirms_them() {
        let phone = || vec![sample(1, true, false), sample(2, false, false), sample(3, false, true)];
        let look = |w: &[WindowInfo]| w.iter().map(|w| (w.id, w.focused, w.minimized)).collect::<Vec<_>>();
        let t = Instant::now();
        let mut w = Wishes::default();
        assert_eq!(look(&w.show(phone(), t)), look(&phone()));
        w.ask(3, Want::Front, t);
        assert_eq!(look(&w.show(phone(), t)), [(3, true, false), (1, false, false), (2, false, false)]);
        // A second thought about the same window counts.
        w.ask(3, Want::Hidden, t);
        assert_eq!(look(&w.show(phone(), t)), look(&phone()));
        w.ask(1, Want::Hidden, t);
        w.ask(2, Want::Gone, t);
        assert_eq!(look(&w.show(phone(), t)), [(1, false, true), (3, false, true)]);
        // The phone did one of them; the other one is taken back when it never does.
        let now = vec![sample(1, false, true), sample(2, true, false), sample(3, false, true)];
        assert_eq!(look(&w.show(now.clone(), t)), [(1, false, true), (3, false, true)]);
        assert_eq!(look(&w.show(now.clone(), t + Duration::from_secs(7))), look(&now));
        w.ask(1, Want::Front, t);
        w.clear();
        assert_eq!(look(&w.show(phone(), t)), look(&phone()));
    }

    #[test]
    fn icons_find_their_cells() {
        let mut icons: Vec<DesktopIcon> = ["a.a", "b.b", "c.c", "d.d"].map(DesktopIcon::new).to_vec();
        icons[2].cell = Some((0, 0));
        let at = icon_cells(&icons, 2, 2);
        assert_eq!(at, [Some((0, 1)), Some((1, 0)), Some((0, 0)), Some((1, 1))]);
        assert_eq!(icon_cells(&icons, 1, 2), [Some((0, 1)), None, Some((0, 0)), None]);
        // Dropped on another one: they change places.
        let next = drop_icon(&icons, &at, 0, (1, 0));
        assert_eq!(icon_cells(&next, 2, 2), [Some((1, 0)), Some((0, 1)), Some((0, 0)), Some((1, 1))]);
        let sorted = arranged(&next, |p| if p == "d.d" { "A".into() } else { p.to_owned() });
        assert_eq!(sorted.iter().map(|i| i.package.as_str()).collect::<Vec<_>>(), ["d.d", "a.a", "b.b", "c.c"]);
        assert!(sorted.iter().all(|i| i.cell.is_none()));
    }

    #[test]
    fn a_new_desktop_has_everyday_apps() {
        let app = |p: &str, l: &str| AppEntry::new(p, l, false);
        let apps = [app("x.browser", "Browser"), app("x.zz", "Zz"), app("x.chess", "Chess Game"), app("x.browser2", "Browser Two")];
        let icons = first_icons(&["x.zz".into(), "gone.app".into()], &apps);
        assert_eq!(icons.iter().map(|i| i.package.as_str()).collect::<Vec<_>>(), ["x.zz", "x.browser", "x.chess"]);
    }

    #[test]
    fn edges_and_hits() {
        assert_eq!(edge_at(0.0, 300.0, 1000.0), Some(Edge::Left));
        assert_eq!(edge_at(1010.0, 300.0, 1000.0), Some(Edge::Right));
        assert_eq!(edge_at(500.0, -4.0, 1000.0), Some(Edge::Top));
        assert_eq!(edge_at(500.0, 300.0, 1000.0), None);
        let w = [sample(1, false, true), sample(2, true, false), sample(3, false, false)];
        assert_eq!(window_near(&w, (50, 50), 0).map(|w| w.id), Some(2));
        assert!(window_near(&w, (100, 50), 0).is_none());
    }
    use gdk::ModifierType as M;

    fn win(id: u32, pkg: &str, focused: bool, minimized: bool) -> WindowInfo {
        WindowInfo { id, package: pkg.into(), title: None, focused, minimized, maximized: false, bounds: None }
    }

    #[test]
    fn dock_keeps_its_order_when_focus_moves() {
        let pinned = vec!["a.mail".to_owned(), "a.maps".to_owned()];
        let one = [win(9, "a.notes", true, false), win(5, "a.mail", false, false), win(7, "a.chat", false, true)];
        let items = dock_items(&pinned, &one, &["a.new".to_owned(), "a.mail".to_owned()]);
        let names: Vec<&str> = items.iter().map(|i| i.package.as_str()).collect();
        assert_eq!(names, ["a.mail", "a.maps", "a.chat", "a.notes", "a.new"]);
        let two = [win(7, "a.chat", true, false), win(9, "a.notes", false, false), win(5, "a.mail", false, false)];
        let again: Vec<String> = dock_items(&pinned, &two, &[]).into_iter().map(|i| i.package).collect();
        assert_eq!(again, ["a.mail", "a.maps", "a.chat", "a.notes"]);
        assert!(items[2].minimized && !items[2].focused);
        assert!(items[3].focused);
        assert!(items[4].starting && !items[0].starting, "a running app is not starting");
        assert_eq!(dock_click(&items[0]), DockClick::Focus(5));
        assert_eq!(dock_click(&items[1]), DockClick::Launch);
        assert_eq!(dock_click(&items[3]), DockClick::Minimize(9));
        let both = dock_items(&[], &[win(1, "a.x", true, false), win(2, "a.x", false, false)], &[]);
        assert_eq!(dock_click(&both[0]), DockClick::Choose);
    }

    #[test]
    fn search_ranks_like_a_person_expects() {
        let apps: Vec<AppEntry> = [("com.g.maps", "Google Maps"), ("com.g.mail", "Gmail"), ("org.m", "Mastodon"), ("com.am", "Amazon")]
            .iter()
            .map(|(p, l)| AppEntry::new(p, l, false))
            .collect();
        let find = |q: &str| search(&apps, &[], q, 9).into_iter().map(|a| a.label).collect::<Vec<_>>();
        assert_eq!(find("ma"), ["Mastodon", "Google Maps", "Amazon", "Gmail"]);
        assert_eq!(find("gm"), ["Gmail", "Google Maps"]);
        assert_eq!(find("goo map"), ["Google Maps"]);
        assert!(find("zzz").is_empty() && find("  ").is_empty());
        let cafe = [AppEntry::new("com.a", "Mon Café", false), AppEntry::new("com.b", "Пётр", false), AppEntry::new("com.c", "हिंदी", false)];
        let find = |q: &str| search(&cafe, &[], q, 9).into_iter().map(|a| a.label).collect::<Vec<_>>();
        assert_eq!((find("cafe"), find("CAFÉ"), find("петр")), (vec!["Mon Café".to_owned()], vec!["Mon Café".to_owned()], vec!["Пётр".to_owned()]));
        assert!(find("हिंदी").len() == 1 && find("हद").is_empty(), "a vowel sign is no accent");
        let recent = search(&apps, &["com.g.maps".into()], "g", 9);
        assert_eq!(recent[0].label, "Google Maps", "recent wins a tie");
    }

    #[test]
    fn highlight_follows_the_match() {
        assert_eq!(match_range("Google Maps", "MA"), Some((7, 9)));
        assert_eq!(match_range("Gmail", "mail"), Some((1, 5)));
        assert_eq!(match_range("Élan", "él"), Some((0, 3)));
        assert_eq!(match_range("Gmail", "x"), None);
        assert_eq!(match_range("Gmail", ""), None);
        // Accents, widths and an accent behind its letter; a character that becomes two stays whole.
        assert_eq!(match_range("Mon Café", "cafe"), Some((4, 9)));
        assert_eq!(match_range("Cafe\u{301} Plus", "café"), Some((0, 6)));
        assert_eq!(match_range("Ｇｍａｉｌ", "gma"), Some((0, 9)));
        assert_eq!(match_range("ﬁt", "f"), Some((0, 3)));
        assert_eq!(match_range("İstanbul", "ist"), Some((0, 4)));
    }

    #[test]
    fn switching_starts_behind_the_focused_window() {
        let w = [win(1, "a", true, false), win(2, "b", false, false), win(3, "c", false, true)];
        assert_eq!(switch_start(&w, true), 1);
        assert_eq!(switch_start(&w, false), 2);
        let none = [win(1, "a", false, true), win(2, "b", false, true)];
        assert_eq!(switch_start(&none, true), 0);
        assert_eq!(switch_start(&[], true), 0);
        assert_eq!(step(2, 3, true), 0);
        assert_eq!(step(0, 3, false), 2);
    }

    #[test]
    fn task_rows_fit_the_space() {
        for n in 1..=14usize {
            let aspects: Vec<f64> = (0..n).map(|i| if i % 3 == 0 { 0.56 } else { 1.6 }).collect();
            let r = task_rows(&aspects, 1200, 600, 24, 44, 340);
            assert_eq!(r.rows.iter().map(Vec::len).sum::<usize>(), n);
            for row in &r.rows {
                let w: i32 = row.iter().map(|i| r.sizes[*i].0).sum::<i32>() + 24 * (row.len() as i32 - 1);
                assert!(w <= 1200 + row.len() as i32, "{n} windows: {w}");
            }
            assert!(r.sizes.iter().all(|s| s.1 <= 340 && s.1 >= 48));
        }
        assert!(task_rows(&[], 800, 600, 24, 44, 340).rows.is_empty());
        assert!(task_rows(&[f64::NAN], 100, 60, 24, 44, 340).sizes[0].1 >= 48);
    }

    #[test]
    fn covered_windows_get_no_live_preview() {
        let b = |x, y, width, height| Some(Bounds { x, y, width, height });
        let mut w = vec![win(1, "a", true, false), win(2, "b", false, false), win(3, "c", false, false)];
        w[0].bounds = b(0, 0, 500, 500);
        w[1].bounds = b(500, 0, 500, 500);
        w[2].bounds = b(300, 0, 500, 500);
        assert!(is_uncovered(&w, 0) && is_uncovered(&w, 1) && !is_uncovered(&w, 2));
        w[0].minimized = true;
        w[1].minimized = true;
        assert!(is_uncovered(&w, 2) && !is_uncovered(&w, 0));
        assert!(!is_uncovered(&w, 9));
    }

    #[test]
    fn combinations() {
        use gdk::Key as K;
        assert_eq!(combo(K::Tab, M::ALT_MASK), Some(Combo::Switch { forward: true }));
        assert_eq!(combo(K::ISO_Left_Tab, M::ALT_MASK | M::SHIFT_MASK), Some(Combo::Switch { forward: false }));
        assert_eq!(combo(K::Escape, M::CONTROL_MASK), Some(Combo::Launcher));
        assert_eq!(combo(K::Escape, M::SUPER_MASK), Some(Combo::Release));
        assert_eq!(combo(K::_3, M::SUPER_MASK), Some(Combo::Dock(2)));
        assert_eq!(combo(K::D, M::SUPER_MASK | M::LOCK_MASK), Some(Combo::Desktop), "Caps Lock changes nothing");
        assert_eq!(combo(K::F11, M::empty()), Some(Combo::Fullscreen));
        for (k, m) in [(K::Escape, M::empty()), (K::Tab, M::empty()), (K::c, M::CONTROL_MASK), (K::Tab, M::CONTROL_MASK), (K::_0, M::SUPER_MASK)] {
            assert_eq!(combo(k, m), None, "{k:?} belongs to the phone");
        }
    }

    #[test]
    fn names_without_a_label() {
        assert_eq!(package_name("com.example.notes.android"), "Notes");
        assert_eq!(package_name("x"), "X");
        assert_eq!(AppEntry::new("com.a", "  ", false).label, "com.a");
        assert_eq!(AppEntry::new("com.kiloo.subwaysurf", "Subway Surfers", false).game(true).category, Category::Games);
        assert_eq!(AppEntry::new("com.whatsapp", "WhatsApp", false).game(false).category, Category::Communication);
    }
}
