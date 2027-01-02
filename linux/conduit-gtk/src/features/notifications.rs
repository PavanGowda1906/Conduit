//! Phone notifications for the Alerts section (port of `NotificationStore.swift`).
//!
//! The store keeps the phone's active notifications in memory, fed by the core's notification
//! stream (`HubEvent::Notification`): `Toast`/`Changed` upsert, `Removed` drops, a bound `Synced`
//! replaces the whole list. When the feed goes stale (disconnect, failed sync, listener unbound)
//! the rows stay visible and the page shows a "not live" banner once [`STALE_GRACE_MS`] passes.
//!
//! Floating alerts are shown by the shell (`session::handle_event` -> `Toasts::alert`, which
//! honours the Floating Alerts setting and routes daemon actions and inline replies back to the
//! phone). Redaction for sensitive apps happens in the core (`set_hide_sensitive_apps`); switching it
//! covers what is listed already and reads the list again ([`shelf`]).
//! One-time codes are registered with the clipboard as private so Auto-Sync never sends them.
//!
//! Privacy: content is never logged or persisted; logs carry counts only.

mod shelf;

use crate::client::{error_text, HubEvent};
use crate::features::clipboard::ClipboardSync;
use crate::features::running::{self, Running};
use crate::features::{policy, Observers};
use crate::state::Changes;
use crate::toasts::AlertLooks;
use crate::ui::Ctx;
use conduit_ffi::{
    ConduitError, LiveItem, LiveItemKind, NotificationActionItem, NotificationEvent, NotificationItem,
    NotificationStaleReason,
};
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use shelf::AlertShelf;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// A dropped feed is shown as "not live" only after this long (macOS `NotificationFeedHealth`).
pub const STALE_GRACE_MS: i64 = 5_000;
pub const TEST_KEY_PREFIX: &str = "conduit.test.";
/// Most removed alerts kept in the session history (memory only, never written to disk).
pub const MAX_HISTORY: usize = 100;
/// The settings key (`Settings::extra`) holding the package names whose banners are muted.
/// Package names only: never notification content.
pub const MUTED_KEY: &str = "muted_alert_apps";

/// The pages hear of the steps of a download no more often than this.
const STEPS: Duration = Duration::from_secs(1);
/// As long as a new alert waits for its pictures. The phone usually answers in a tenth of it.
const LOOKS_WAIT: Duration = Duration::from_millis(700);

/// An app's icon from the Apps page's cache on disk.
fn cached_icon(dir: &std::path::Path, package: &str) -> Option<Vec<u8>> {
    std::fs::read(policy::icon_path(dir, package)?).ok().filter(|b| policy::is_png_icon(b))
}

/// Package names whose floating alerts are muted on this computer (pure, for tests).
pub fn muted_apps(extra: &serde_json::Map<String, serde_json::Value>) -> Vec<String> {
    extra
        .get(MUTED_KEY)
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str())
                .filter(|p| conduit_scrcpy::names::is_valid_package(p))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Adds or removes `package` in the muted list (sorted, unique). Invalid names are ignored.
pub fn write_muted(extra: &mut serde_json::Map<String, serde_json::Value>, package: &str, muted: bool) {
    let mut list = muted_apps(extra);
    list.retain(|p| p != package);
    if muted && conduit_scrcpy::names::is_valid_package(package) {
        list.push(package.to_owned());
    }
    list.sort();
    list.dedup();
    if list.is_empty() {
        extra.remove(MUTED_KEY);
    } else {
        extra.insert(MUTED_KEY.to_owned(), serde_json::Value::from(list));
    }
}

/// One alert that left the phone's list during this session.
#[derive(Clone)]
pub struct HistoryEntry {
    pub item: NotificationItem,
    pub removed_ms: i64,
    /// It arrived while "Hide Sensitive Apps" was on, so its app is known not to be one of them or
    /// its content is already hidden.
    pub checked: bool,
}

/// How a sentence about several alerts starts.
const NOT_CLEARED: &str = "Some alerts weren't cleared";
/// For what the phone is told when the app ends.
const LAST_WORD: std::time::Duration = std::time::Duration::from_secs(1);
/// How long "Clear all" can be undone.
const UNDO_S: u32 = 5;

/// A "Clear all" the phone has not heard of yet.
struct Held {
    keys: Vec<String>,
    /// `None` once it has gone off.
    timer: Option<glib::SourceId>,
    toast: Option<adw::Toast>,
}

impl Held {
    fn end(&mut self) {
        if let Some(t) = self.timer.take() {
            t.remove();
        }
        if let Some(t) = self.toast.take() {
            t.dismiss();
        }
    }
}

/// What the answer to a dismissal comes to: an alert that is no longer on the phone is what was
/// wanted (pure, for tests).
pub fn settled(r: Result<(), ConduitError>) -> Result<(), ConduitError> {
    match r {
        Err(ConduitError::NotFound | ConduitError::Remote { status: 404 }) => Ok(()),
        other => other,
    }
}

/// Why something about one alert went wrong, as the Mac words it (pure, for tests).
pub fn alert_error(e: &ConduitError) -> String {
    match e {
        ConduitError::NotFound | ConduitError::Remote { status: 404 } => "No longer on the phone",
        ConduitError::PermissionDenied { .. } => "Not allowed on the phone",
        ConduitError::Remote { status: 409 } => "This notification can't be dismissed",
        ConduitError::Remote { status: 410 } => "The app cancelled this action",
        ConduitError::Remote { status: 503 } => "Notification access is off on the phone",
        other => return error_text(other),
    }
    .to_owned()
}

/// Why the list is not live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Staleness {
    Disconnected,
    SyncFailed,
    ListenerOff,
}

/// The feed's health line (pure, for tests). `None` while live or still inside the grace period. `time` words the
/// moment it went stale.
pub fn stale_banner(stale: Option<(Staleness, i64)>, now_ms: i64, time: impl Fn(i64) -> String) -> Option<String> {
    let (reason, since) = stale.filter(|(_, since)| now_ms - since >= STALE_GRACE_MS)?;
    let why = match reason {
        Staleness::Disconnected => "the phone is disconnected",
        Staleness::SyncFailed => "couldn't read the phone's notifications; retrying",
        Staleness::ListenerOff => "Conduit's notification access is not connected on the phone",
    };
    Some(format!("Not live: {why}. Showing notifications as of {}.", time(since)))
}

/// "3 alerts · 1 ongoing or silent": the same words on Home and on the Alerts page.
pub fn count_text(alerts: usize, quiet: usize) -> String {
    let first = match alerts {
        0 => "No alerts".to_owned(),
        1 => "1 alert".to_owned(),
        n => format!("{n} alerts"),
    };
    if quiet == 0 { first } else { format!("{first} · {quiet} ongoing or silent") }
}

/// The phone's screenshot tools: their "Screenshot saved" says what Screenshot Handoff's preview shows, and lies
/// on top of it. Android's own comes from the system UI, which says many other things too.
const SCREENSHOT_TOOLS: [&str; 8] = [
    "com.vivo.smartshot",
    "com.miui.screenshot",
    "com.samsung.android.app.smartcapture",
    "com.oplus.screenshot",
    "com.coloros.screenshot",
    "com.oneplus.screenshot",
    "com.realme.screenshot",
    "com.huawei.screenrecorder",
];

pub fn repeats_screenshot(package: &str) -> bool {
    SCREENSHOT_TOOLS.contains(&package)
}

/// The summary line above the list (pure): why the list is not live, else what is there. `count`: alerts, and
/// ongoing or silent ones.
pub fn status_line(
    stale: Option<(Staleness, i64)>,
    now_ms: i64,
    listener_bound: Option<bool>,
    count: (usize, usize),
    access_granted: Option<bool>,
) -> String {
    match (stale.filter(|(_, since)| now_ms - since >= STALE_GRACE_MS), listener_bound) {
        (Some((Staleness::Disconnected, _)), _) => "The phone is not connected.",
        (Some((Staleness::SyncFailed, _)), _) => "The phone's alerts couldn't be read. Trying again.",
        (None, None) => "Waiting for the phone's alerts.",
        (None, Some(true)) => return count_text(count.0, count.1),
        _ if access_granted == Some(false) => "Notification access is off on the phone.",
        _ => "The alerts service on the phone is not running.",
    }
    .to_owned()
}

/// The one-time code to offer for `item`: the core's, else a fresh extraction (never for
/// redacted items).
pub fn otp_for(item: &NotificationItem) -> Option<String> {
    if item.redacted {
        return None;
    }
    item.otp
        .clone()
        .or_else(|| conduit_ffi::extract_otp(item.title.clone(), item.text.clone()))
}

/// Ongoing, silent or running: listed apart from alerts, and never counted as unread.
pub fn is_quiet(item: &NotificationItem) -> bool {
    item.is_ongoing || item.is_silent || item.live.is_some()
}

/// The app's display name: its label, else the package.
pub fn app_name(item: &NotificationItem) -> &str {
    if item.app_label.trim().is_empty() {
        item.package.as_str()
    } else {
        item.app_label.as_str()
    }
}

/// Whether `key` is a local test or sample alert (never sent to the phone).
pub fn is_local_key(key: &str) -> bool {
    key.starts_with(TEST_KEY_PREFIX)
}

/// A one-time code with all but its first two characters hidden (`482913` -> `48••••`).
/// Codes of four characters or fewer are hidden completely. Separators stay visible.
pub fn mask_code(code: &str) -> String {
    let significant = code.chars().filter(|c| c.is_alphanumeric()).count();
    let keep = if significant > 4 { 2 } else { 0 };
    let mut seen = 0;
    code.chars()
        .map(|c| {
            if !c.is_alphanumeric() {
                return c;
            }
            seen += 1;
            if seen <= keep {
                c
            } else {
                '•'
            }
        })
        .collect()
}

/// A one-time code as the pages draw it: as it came (the Mac shows it in its button), masked only while
/// Privacy Blur is on.
pub fn drawn_code(code: &str, private: bool) -> String {
    if private { mask_code(code) } else { code.to_owned() }
}

/// An alert's title or text by the same rule.
pub fn drawn_text(text: &str, code: Option<&str>, private: bool) -> String {
    match code {
        Some(c) if private => mask_code_in(text, c),
        _ => text.to_owned(),
    }
}

/// `text` with every occurrence of `code` masked by [`mask_code`]. An occurrence may carry a
/// single space or dash between characters (`482 913`, `482-913`).
pub fn mask_code_in(text: &str, code: &str) -> String {
    let want: Vec<char> = code
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    if want.is_empty() {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if let Some(end) = match_code_at(&chars, i, &want) {
            let span: String = chars[i..end].iter().collect();
            out.push_str(&mask_code(&span));
            i = end;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// The end index of `want` matched at `start` (one optional separator between characters), when
/// the match is not glued to a neighbouring alphanumeric.
fn match_code_at(chars: &[char], start: usize, want: &[char]) -> Option<usize> {
    if start > 0 && chars[start - 1].is_alphanumeric() {
        return None;
    }
    let mut i = start;
    for (n, w) in want.iter().enumerate() {
        if n > 0 && matches!(chars.get(i), Some(' ' | '-')) && chars.get(i + 1) == Some(w) {
            i += 1;
        }
        if chars.get(i) != Some(w) {
            return None;
        }
        i += 1;
    }
    if chars.get(i).is_some_and(|c| c.is_alphanumeric()) {
        return None;
    }
    Some(i)
}

/// Labelled sample alerts for demo and screenshot runs (`CONDUIT_DEMO=1`). Keys carry the local
/// test prefix, so replies, actions and dismissals never reach a phone.
pub fn sample_items(now_ms: i64) -> Vec<NotificationItem> {
    let min = 60_000;
    let item =
        |n: u32, app: &str, package: &str, ago: i64, title: &str, text: &str| NotificationItem {
            key: format!("{TEST_KEY_PREFIX}sample-{n}"),
            package: package.into(),
            app_label: app.into(),
            post_time_ms: now_ms - ago,
            is_ongoing: false,
            is_silent: false,
            is_call: false,
            live: None,
            is_sensitive: false,
            redacted: false,
            title: title.into(),
            text: text.into(),
            otp: None,
            actions: Vec::new(),
        };
    let reply = |index: u8| NotificationActionItem {
        index,
        title: "Reply".into(),
        has_reply: true,
    };
    let action = |index: u8, title: &str| NotificationActionItem {
        index,
        title: title.into(),
        has_reply: false,
    };

    let mut bank = item(
        1,
        "Bank",
        "com.example.bank",
        20_000,
        "Sign-in code",
        "482913 is your sample sign-in code. Don't share it with anyone.",
    );
    bank.otp = Some("482913".into());
    let mut chat = item(
        2,
        "Chat",
        "com.example.chat",
        4 * min,
        "Ana (sample)",
        "Review moved to 10:30. Still good for you?",
    );
    chat.actions = vec![reply(0), action(1, "Mark read")];
    let mut cal = item(
        3,
        "Calendar",
        "com.example.calendar",
        12 * min,
        "Stand-up in 15 minutes",
        "Sample event · Room 4",
    );
    cal.actions = vec![action(0, "Snooze")];
    let mut team = item(
        4,
        "Chat",
        "com.example.chat",
        26 * min,
        "Design team (sample)",
        "3 new messages: the mockups are ready for review.",
    );
    team.actions = vec![reply(0), action(1, "Mark read")];
    let mut wallet = item(5, "Wallet", "com.example.wallet", 48 * min, "", "");
    wallet.is_sensitive = true;
    wallet.redacted = true;
    let mut music = item(
        6,
        "Music",
        "com.example.music",
        31 * min,
        "Night Drive",
        "Sample Artist · playing on the phone",
    );
    music.is_ongoing = true;
    let mut backup = item(
        7,
        "Files",
        "com.example.files",
        95 * min,
        "Backup finished",
        "Sample: 214 photos backed up.",
    );
    backup.is_silent = true;
    let mut timer = item(8, "Clock", "com.example.clock", 2 * min, "Tea", "");
    let live = |kind| LiveItem { kind, permille: None, is_under_way: false, clock_at_ms: None, counts_down: false, short: String::new() };
    timer.live = Some(LiveItem { clock_at_ms: Some(now_ms + 245_000), counts_down: true, ..live(LiveItemKind::Timer) });
    let mut download = item(9, "Files", "com.example.files", min, "holiday-pictures.zip", "132 MB of 410 MB");
    download.live = Some(LiveItem { permille: Some(322), ..live(LiveItemKind::Progress) });
    for (i, title) in [(&mut timer, "Pause"), (&mut download, "Cancel")] {
        i.is_ongoing = true;
        i.actions = vec![NotificationActionItem { index: 0, title: title.into(), has_reply: false }];
    }
    vec![bank, chat, cal, team, wallet, music, backup, timer, download]
}

pub struct NotificationStore {
    ctx: Ctx,
    clipboard: Rc<ClipboardSync>,
    /// What is on the phone now, and what left it during this session (memory only).
    shelf: RefCell<AlertShelf>,
    held: RefCell<Option<Held>>,
    /// "Hide Sensitive Apps" as it was last seen.
    hiding: Cell<bool>,
    /// The newest reading of the list after that switch; older ones may not land.
    reading: Cell<u64>,
    listener_bound: Cell<Option<bool>>,
    stale: Cell<Option<(Staleness, i64)>>,
    grace_timer: RefCell<Option<glib::SourceId>>,
    last_error: RefCell<Option<String>>,
    /// App icons by package: `None` once known to be unavailable.
    icons: RefCell<HashMap<String, Option<gdk::Texture>>>,
    icon_queue: RefCell<HashSet<String>>,
    icon_timer: Cell<bool>,
    pub changed: Observers,
    /// What runs on the phone right now, told at once: `changed` hears of its steps once a second.
    running: RefCell<Vec<Running>>,
    pub running_changed: Observers,
    last_step: Cell<Option<Instant>>,
    is_told_soon: Cell<bool>,
    /// An app icon arrived (pages repaint their avatars, no full re-render needed).
    pub icons_changed: Observers,
}

impl NotificationStore {
    pub fn start(ctx: &Ctx, clipboard: Rc<ClipboardSync>) -> Rc<Self> {
        let this = Rc::new(Self {
            ctx: ctx.clone(),
            clipboard,
            shelf: RefCell::default(),
            held: RefCell::default(),
            hiding: Cell::new(ctx.settings.borrow().hide_sensitive_apps),
            reading: Cell::new(0),
            listener_bound: Cell::new(None),
            stale: Cell::new(None),
            grace_timer: RefCell::new(None),
            last_error: RefCell::new(None),
            icons: RefCell::new(HashMap::new()),
            icon_queue: RefCell::new(HashSet::new()),
            icon_timer: Cell::new(false),
            changed: Observers::default(),
            running: RefCell::default(),
            running_changed: Observers::default(),
            last_step: Cell::new(None),
            is_told_soon: Cell::new(false),
            icons_changed: Observers::default(),
        });
        let weak = Rc::downgrade(&this);
        ctx.hub.subscribe(move |ev| {
            let Some(this) = weak.upgrade() else { return };
            match ev {
                HubEvent::Notification(e) => this.handle(e),
                HubEvent::ClientChanged(false) => {
                    if this.count() > 0 {
                        this.mark_stale(Staleness::Disconnected);
                    }
                    this.listener_bound.set(None);
                    this.tell();
                }
                HubEvent::PhoneChanged => this.forget_phone(),
                _ => {}
            }
        });
        // Whoever changed it: the page, Settings or the menu of the status icon.
        let weak = Rc::downgrade(&this);
        ctx.state.listen(move |_, ch| {
            if let Some(this) = weak.upgrade().filter(|_| ch.contains(Changes::SETTINGS)) {
                let now = this.ctx.settings.borrow().hide_sensitive_apps;
                this.follow_hiding(now);
            }
        });
        this
    }

    /// "Hide Sensitive Apps" may have changed. Switched on, it also holds for what is listed: that is
    /// covered at once and its bubbles close. Both ways the phone's list is read again, which opens
    /// the rows that need not be hidden.
    fn follow_hiding(self: &Rc<Self>, hiding: bool) {
        if self.hiding.replace(hiding) == hiding {
            return;
        }
        // The answer below has to be read with the new choice.
        self.ctx.hub.set_hide_sensitive_apps(hiding);
        if hiding {
            let covered = self.shelf.borrow_mut().cover_unchecked();
            for key in covered {
                self.ctx.toasts.retract(&key);
            }
        }
        let reading = self.reading.get() + 1;
        self.reading.set(reading);
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            |c| async move { c.list_notifications().await },
            move |r| {
                let Some(this) = weak.upgrade().filter(|t| t.reading.get() == reading) else { return };
                if let Ok(list) = r {
                    if list.listener_bound {
                        this.shelf.borrow_mut().show_again(list.items, hiding);
                        this.tell();
                    }
                }
            },
        );
        self.tell();
    }

    /// Another phone is the active one: this phone's alerts are not that phone's.
    fn forget_phone(&self) {
        self.ctx.toasts.retract_all();
        if let Some(mut held) = self.held.take() {
            held.end();
        }
        self.shelf.take();
        self.reading.set(self.reading.get() + 1);
        self.stale.set(None);
        if let Some(id) = self.grace_timer.borrow_mut().take() {
            id.remove();
        }
        self.last_error.borrow_mut().take();
        self.tell();
    }

    fn handle(self: &Rc<Self>, e: &NotificationEvent) {
        match e {
            NotificationEvent::Changed { item } if self.is_step(item) => {
                self.upsert(item.clone());
                self.tell_running();
                return self.tell_soon();
            }
            NotificationEvent::Toast { item } | NotificationEvent::Changed { item } => {
                self.upsert(item.clone())
            }
            NotificationEvent::Removed { key } => {
                self.shelf.borrow_mut().retire(key, policy::now_ms());
            }
            NotificationEvent::Synced { list } => {
                self.listener_bound.set(Some(list.listener_bound));
                if list.listener_bound {
                    for code in list.items.iter().filter_map(otp_for) {
                        self.clipboard.mark_private(&code);
                    }
                    self.shelf.borrow_mut().sync(&list.items, self.hiding.get(), policy::now_ms());
                    self.stale.set(None);
                    if let Some(id) = self.grace_timer.borrow_mut().take() {
                        id.remove();
                    }
                } else {
                    self.mark_stale(Staleness::ListenerOff);
                }
            }
            NotificationEvent::ListenerChanged { bound } => {
                self.listener_bound.set(Some(*bound));
                if !bound {
                    self.mark_stale(Staleness::ListenerOff);
                }
            }
            NotificationEvent::Stale { reason } => self.mark_stale(match reason {
                NotificationStaleReason::Disconnected => Staleness::Disconnected,
                NotificationStaleReason::SyncFailed => Staleness::SyncFailed,
            }),
        }
        self.tell();
    }

    pub fn running(&self) -> Vec<Running> {
        self.running.borrow().clone()
    }

    fn tell_running(&self) {
        let now = running::list(self.shelf.borrow().active().values());
        if *self.running.borrow() != now {
            self.running.replace(now);
            self.running_changed.notify();
        }
    }

    fn tell(&self) {
        self.tell_running();
        self.changed.notify();
    }

    /// Nobody's attention is asked for: a download at its next percent.
    fn is_step(&self, item: &NotificationItem) -> bool {
        is_quiet(item) && !item.is_call && self.shelf.borrow().active().get(&item.key).is_some_and(is_quiet)
    }

    /// A download changes its words four times a second; the pages draw themselves anew for it once a second.
    fn tell_soon(self: &Rc<Self>) {
        if self.is_told_soon.get() {
            return;
        }
        let left = self.last_step.get().map_or(Duration::ZERO, |t| STEPS.saturating_sub(t.elapsed()));
        if left.is_zero() {
            self.last_step.set(Some(Instant::now()));
            return self.changed.notify();
        }
        self.is_told_soon.set(true);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(left, move || {
            if let Some(this) = weak.upgrade() {
                this.is_told_soon.set(false);
                this.last_step.set(Some(Instant::now()));
                this.changed.notify();
            }
        });
    }

    /// Alerts removed this session, newest first (memory only).
    pub fn history(&self) -> Vec<HistoryEntry> {
        self.shelf.borrow().earlier().iter().cloned().collect()
    }

    /// Forgets the session history.
    pub fn clear_history(&self) {
        self.shelf.borrow_mut().forget_earlier();
        self.tell();
    }

    /// Mutes or unmutes floating alerts from `package` (the list still shows them). Muting closes the
    /// ones that are up.
    pub fn set_muted(&self, package: &str, muted: bool) {
        if muted {
            for key in self.keys(|i| i.package == package && !is_local_key(&i.key)) {
                self.ctx.toasts.retract(&key);
            }
        }
        let package = package.to_owned();
        self.ctx.update_settings(move |s| write_muted(&mut s.extra, &package, muted));
        self.tell();
    }

    /// Package names whose banners are muted.
    pub fn muted(&self) -> Vec<String> {
        muted_apps(&self.ctx.settings.borrow().extra)
    }

    /// The app's icon, if known. Unknown packages are looked up once per session: first in the
    /// Apps page's icon cache on disk, then on the phone; `icons_changed` fires when one arrives.
    pub fn app_icon(self: &Rc<Self>, package: &str) -> Option<gdk::Texture> {
        if let Some(t) = self.icons.borrow().get(package) {
            return t.clone();
        }
        if !conduit_scrcpy::names::is_valid_package(package) {
            return None;
        }
        self.icons.borrow_mut().insert(package.to_owned(), None);
        self.icon_queue.borrow_mut().insert(package.to_owned());
        if !self.icon_timer.replace(true) {
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(Duration::from_millis(250), move || {
                if let Some(this) = weak.upgrade() {
                    this.icon_timer.set(false);
                    this.load_icons();
                }
            });
        }
        None
    }

    fn load_icons(self: &Rc<Self>) {
        let wanted: Vec<String> = self.icon_queue.borrow_mut().drain().collect();
        if wanted.is_empty() {
            return;
        }
        let dir = self.icon_dir();
        let weak = Rc::downgrade(self);
        self.ctx.hub.spawn_blocking(
            move || {
                let mut found: Vec<(String, Vec<u8>)> = Vec::new();
                let mut missing: Vec<String> = Vec::new();
                for pkg in wanted {
                    match dir.as_deref().and_then(|d| cached_icon(d, &pkg)) {
                        Some(b) => found.push((pkg, b)),
                        None => missing.push(pkg),
                    }
                }
                (found, missing)
            },
            move |(found, missing): (Vec<(String, Vec<u8>)>, Vec<String>)| {
                let Some(this) = weak.upgrade() else { return };
                this.store_icons(found);
                if missing.is_empty() || !this.ctx.state.with(|d| d.is_active()) {
                    // Offline: try again on a later render once linked.
                    for p in missing {
                        this.icons.borrow_mut().remove(&p);
                    }
                    return;
                }
                let weak = Rc::downgrade(&this);
                this.ctx.hub.call(
                    move |c| async move { c.fetch_app_icons(missing).await },
                    move |r| {
                        let Some(this) = weak.upgrade() else { return };
                        if let Ok(list) = r {
                            this.store_icons(list.into_iter().map(|i| (i.package, i.png_bytes)).collect());
                        }
                    },
                );
            },
        );
    }

    fn icon_dir(&self) -> Option<std::path::PathBuf> {
        let name = self.ctx.state.with(|d| d.phone_name());
        let cache = conduit_platform::paths::cache_dir().ok()?;
        Some(cache.join("AppIcons").join(policy::sanitized_device_name(Some(&name))))
    }

    /// The pictures of a new alert: its app's icon, and its own, such as the sender's. Answers after
    /// [`LOOKS_WAIT`] at the latest, with what is there by then.
    pub fn looks(self: &Rc<Self>, item: &NotificationItem, done: Box<dyn FnOnce(AlertLooks)>) {
        let known = self.icons.borrow().get(&item.package).cloned().flatten();
        let icon = (known.is_none() && conduit_scrcpy::names::is_valid_package(&item.package)).then(|| item.package.clone());
        let own = (!item.redacted).then(|| item.key.clone());
        if is_local_key(&item.key) || (icon.is_none() && own.is_none()) {
            return done(AlertLooks { app: known, picture: None });
        }
        let (dir, weak, package) = (self.icon_dir(), Rc::downgrade(self), item.package.clone());
        self.ctx.hub.call(
            move |c| async move {
                let phone = c.clone();
                let icon = async move {
                    let package = icon?;
                    let name = package.clone();
                    let cached = tokio::task::spawn_blocking(move || cached_icon(&dir?, &name)).await.ok().flatten();
                    match cached {
                        Some(png) => Some(png),
                        None => phone.fetch_app_icons(vec![package]).await.ok()?.pop().map(|i| i.png_bytes),
                    }
                };
                let own = async move { c.notification_picture(own?).await.ok() };
                let (icon, own) = tokio::join!(tokio::time::timeout(LOOKS_WAIT, icon), tokio::time::timeout(LOOKS_WAIT, own));
                Ok((icon.ok().flatten(), own.ok().flatten()))
            },
            move |r| {
                let (icon, own) = r.unwrap_or_default();
                let mut app = known;
                if let (Some(png), Some(this)) = (icon, weak.upgrade()) {
                    this.store_icons(vec![(package.clone(), png)]);
                    app = this.icons.borrow().get(&package).cloned().flatten();
                }
                let picture = own.and_then(|png| gdk::Texture::from_bytes(&glib::Bytes::from_owned(png)).ok());
                done(AlertLooks { app, picture });
            },
        );
    }

    fn store_icons(&self, list: Vec<(String, Vec<u8>)>) {
        if list.is_empty() {
            return;
        }
        {
            let mut icons = self.icons.borrow_mut();
            for (pkg, bytes) in list {
                if let Ok(t) = gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)) {
                    icons.insert(pkg, Some(t));
                }
            }
        }
        self.icons_changed.notify();
    }

    fn upsert(&self, item: NotificationItem) {
        if let Some(code) = otp_for(&item) {
            self.clipboard.mark_private(&code);
        }
        self.shelf.borrow_mut().keep(item, self.hiding.get());
    }

    /// Keys of the listed alerts that `wanted` picks.
    fn keys(&self, wanted: impl Fn(&NotificationItem) -> bool) -> Vec<String> {
        self.shelf.borrow().active().values().filter(|i| wanted(i)).map(|i| i.key.clone()).collect()
    }

    /// Who is on the phone, as its own alert says. Nobody for a hidden alert and under Privacy Blur.
    pub fn caller(&self) -> Option<String> {
        if super::transfers::is_private() {
            return None;
        }
        conduit_ffi::caller_name(self.shelf.borrow().active().values().filter(|i| i.is_call).cloned().collect())
    }

    /// A ringing call has a notice of its own.
    pub fn retract_call_alerts(&self) {
        for key in self.keys(|i| i.is_call) {
            self.ctx.toasts.retract(&key);
        }
    }

    /// It is no longer on the phone: its bubble closes and it moves to Earlier.
    fn retire(&self, key: &str) {
        self.ctx.toasts.retract(key);
        self.shelf.borrow_mut().retire(key, policy::now_ms());
    }

    /// Starts (or keeps) the stale clock and re-renders once the grace period has passed.
    fn mark_stale(self: &Rc<Self>, reason: Staleness) {
        let since = match self.stale.get() {
            Some((_, since)) => since,
            None => policy::now_ms(),
        };
        self.stale.set(Some((reason, since)));
        if self.grace_timer.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(
            Duration::from_millis(STALE_GRACE_MS as u64 + 50),
            move || {
                if let Some(this) = weak.upgrade() {
                    this.grace_timer.borrow_mut().take();
                    this.tell();
                }
            },
        );
        *self.grace_timer.borrow_mut() = Some(id);
    }

    /// Alerting rows and quiet (ongoing / silent) rows, newest first.
    pub fn sections(&self) -> (Vec<NotificationItem>, Vec<NotificationItem>) {
        let items: Vec<NotificationItem> = self.shelf.borrow().active().values().cloned().collect();
        policy::split_sections(items, is_quiet, |i| i.post_time_ms, |i| i.key.clone())
    }

    /// Whether the phone's listener is bound (`None` until the phone reports it).
    pub fn listener_bound(&self) -> Option<bool> {
        self.listener_bound.get()
    }

    pub fn count(&self) -> usize {
        self.shelf.borrow().active().len()
    }

    pub fn status_line(&self) -> String {
        let granted = self
            .ctx
            .state
            .with(|d| d.permissions.map(|p| p.notification_listener_granted));
        let (alerting, quiet) = self.sections();
        status_line(self.stale.get(), policy::now_ms(), self.listener_bound.get(), (alerting.len(), quiet.len()), granted)
    }

    /// Under "No recent alerts" while the phone is connected.
    pub fn no_alerts_line(&self) -> String {
        match (self.not_live(), self.sections().1.len()) {
            (Some(why), _) => why,
            (None, 0) => "New ones show up here".to_owned(),
            (None, quiet) => format!("{quiet} ongoing or silent"),
        }
    }

    /// "Clear all" has something to do; ongoing alerts stay.
    pub fn has_clearable(&self) -> bool {
        self.shelf.borrow().active().values().any(|i| !i.is_ongoing)
    }

    pub fn stale_banner(&self) -> Option<String> {
        stale_banner(self.stale.get(), policy::now_ms(), crate::ui::home::clock)
    }

    /// Whether the phone reported that its listener is unbound and access is missing.
    pub fn needs_access(&self) -> bool {
        let granted = self
            .ctx
            .state
            .with(|d| d.permissions.map(|p| p.notification_listener_granted));
        // A bound listener proves that access is on, even if the last permissions answer is older.
        self.listener_bound.get().map_or(granted == Some(false), |bound| !bound)
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.borrow().clone()
    }

    /// Why the rows are not the phone's as they are now; `None` while they are live.
    pub fn not_live(&self) -> Option<String> {
        let stale = self.stale.get().is_some_and(|(_, since)| policy::now_ms() - since >= STALE_GRACE_MS);
        (stale || self.listener_bound.get() != Some(true)).then(|| self.status_line())
    }

    /// Keeps the reason, and gives it to whoever shows it next to the alert.
    fn fail(&self, what: &str, e: &ConduitError) -> String {
        let why = format!("{what}: {}", alert_error(e));
        *self.last_error.borrow_mut() = Some(why.clone());
        self.tell();
        why
    }

    fn is_test(key: &str) -> bool {
        is_local_key(key)
    }

    /// A test alert that was answered or dismissed is gone, as on the phone.
    fn answered(&self, key: &str) {
        self.shelf.borrow_mut().remove(key);
        self.ctx.toasts.retract(key);
        self.tell();
    }

    /// Runs the phone action `index` of `key`.
    pub fn invoke(self: &Rc<Self>, key: &str, index: u8) {
        self.invoke_then(key, index, |_| {});
    }

    /// `done` gets why it did not work, or `None`. The same for the others that end in `_then`.
    pub fn invoke_then(self: &Rc<Self>, key: &str, index: u8, done: impl FnOnce(Option<String>) + 'static) {
        if Self::is_test(key) {
            self.answered(key);
            return done(None);
        }
        let key = key.to_owned();
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            move |c| async move { c.invoke_notification_action(key, index).await },
            move |r| done(weak.upgrade().zip(r.err()).map(|(this, e)| this.fail("Action failed", &e))),
        );
    }

    /// Sends `text` as the inline reply to `key`. `done(true)` on success.
    pub fn reply(self: &Rc<Self>, key: &str, text: String, done: impl FnOnce(bool) + 'static) {
        self.reply_then(key, text, |why| done(why.is_none()));
    }

    pub fn reply_then(self: &Rc<Self>, key: &str, text: String, done: impl FnOnce(Option<String>) + 'static) {
        if Self::is_test(key) {
            self.answered(key);
            return done(None);
        }
        let key = key.to_owned();
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            move |c| async move { c.reply_notification(key, text).await },
            move |r| done(weak.upgrade().zip(r.err()).map(|(this, e)| this.fail("Reply not sent", &e))),
        );
    }

    /// Dismisses `key` on the phone (test alerts locally).
    pub fn dismiss(self: &Rc<Self>, key: &str) {
        self.dismiss_then(key, |_| {});
    }

    pub fn dismiss_then(self: &Rc<Self>, key: &str, done: impl FnOnce(Option<String>) + 'static) {
        if Self::is_test(key) {
            self.answered(key);
            return done(None);
        }
        self.dismiss_all(vec![key.to_owned()], "Couldn't dismiss", done);
    }

    /// Dismisses every clearable (not ongoing) alert; test alerts are dropped locally.
    pub fn clear_all(self: &Rc<Self>) {
        self.clear_all_then(|_| {});
    }

    pub fn clear_all_then(self: &Rc<Self>, done: impl FnOnce(Option<String>) + 'static) {
        for key in self.keys(|i| is_local_key(&i.key)) {
            self.ctx.toasts.retract(&key);
        }
        self.shelf.borrow_mut().drop_tests();
        self.tell();
        self.dismiss_all(self.keys(|i| !i.is_ongoing), NOT_CLEARED, done);
    }

    /// The same with a way back: they leave the list now, and the phone hears of it after [`UNDO_S`]
    /// seconds, unless "Undo" is clicked.
    pub fn clear_all_undoable(self: &Rc<Self>) {
        // One at a time: the phone hears of the one before now.
        self.tell_cleared();
        let keys = self.shelf.borrow_mut().hold();
        if keys.is_empty() {
            return;
        }
        let words = match keys.len() {
            1 => "1 alert cleared".to_owned(),
            n => format!("{n} alerts cleared"),
        };
        let weak = Rc::downgrade(self);
        let toast = self.ctx.toasts.action(&words, "Undo", UNDO_S, move || {
            if let Some((this, mut held)) = weak.upgrade().and_then(|t| t.held.take().map(|h| (Rc::clone(&t), h))) {
                held.end();
                this.shelf.borrow_mut().give_back(&held.keys);
                this.tell();
            }
        });
        let weak = Rc::downgrade(self);
        let timer = glib::timeout_add_seconds_local_once(UNDO_S, move || {
            if let Some(this) = weak.upgrade() {
                if let Some(h) = &mut *this.held.borrow_mut() {
                    h.timer = None;
                }
                this.tell_cleared();
            }
        });
        self.held.replace(Some(Held { keys, timer: Some(timer), toast }));
        self.tell();
    }

    /// Tells the phone what was cleared. What it does not take is on the list again.
    fn tell_cleared(self: &Rc<Self>) {
        let Some(mut held) = self.held.take() else { return };
        held.end();
        let (tests, keys): (Vec<_>, Vec<_>) =
            self.shelf.borrow().still_held(&held.keys).into_iter().partition(|k| is_local_key(k));
        for key in &tests {
            self.retire(key);
        }
        let weak = Rc::downgrade(self);
        self.dismiss_all(keys.clone(), NOT_CLEARED, move |_| {
            if let Some(this) = weak.upgrade() {
                this.shelf.borrow_mut().give_back(&keys);
                this.tell();
            }
        });
    }

    /// The app ends: the phone still hears what was cleared, "Undo" is gone with the window. Waits a moment for it.
    pub fn tell_cleared_now(&self) {
        let Some(mut held) = self.held.take() else { return };
        held.end();
        let mut keys = self.shelf.borrow().still_held(&held.keys);
        keys.retain(|k| !is_local_key(k));
        let Some(client) = self.ctx.hub.client().filter(|_| !keys.is_empty()) else { return };
        let all = futures_util::future::join_all(keys.into_iter().map(|k| {
            let c = std::sync::Arc::clone(&client);
            async move { c.dismiss_notification(k).await }
        }));
        let _ = self.ctx.hub.runtime().block_on(async { tokio::time::timeout(LAST_WORD, all).await });
    }

    /// Dismisses every clearable alert of one app on the phone.
    pub fn dismiss_app(self: &Rc<Self>, package: &str) {
        self.dismiss_all(self.keys(|i| i.package == package && !i.is_ongoing && !is_local_key(&i.key)), NOT_CLEARED, |_| {});
    }

    /// Dismisses `keys` on the phone; `what` starts the sentence about the first thing that went wrong.
    fn dismiss_all(self: &Rc<Self>, keys: Vec<String>, what: &'static str, done: impl FnOnce(Option<String>) + 'static) {
        if keys.is_empty() {
            return done(None);
        }
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            move |c| async move {
                let mut cleared = Vec::new();
                let mut first_err = None;
                for k in keys {
                    match settled(c.dismiss_notification(k.clone()).await) {
                        Ok(()) => cleared.push(k),
                        Err(e) => {
                            first_err.get_or_insert(e);
                        }
                    }
                }
                Ok::<_, ConduitError>((cleared, first_err))
            },
            move |r| {
                let Some(this) = weak.upgrade() else { return };
                let (cleared, err) = r.unwrap_or_else(|e| (Vec::new(), Some(e)));
                for key in &cleared {
                    this.retire(key);
                }
                done(match err {
                    Some(e) => Some(this.fail(what, &e)),
                    None => {
                        this.last_error.borrow_mut().take();
                        this.tell();
                        None
                    }
                });
            },
        );
    }

    /// Clears the last action error (the page's banner close button).
    pub fn clear_error(&self) {
        if self.last_error.borrow_mut().take().is_some() {
            self.tell();
        }
    }

    /// Copies a one-time code (never auto-synced to the phone).
    pub fn copy_code(&self, code: &str) {
        self.clipboard.copy_private(code);
        self.ctx.toast("Code copied");
    }

    /// A local alert with a sample code, to check how alerts look on this desktop.
    pub fn show_test_alert(self: &Rc<Self>) {
        let title = "Test alert".to_owned();
        let text = "Your Conduit verification code is 482913.".to_owned();
        let otp = conduit_ffi::extract_otp(title.clone(), text.clone());
        let item = NotificationItem {
            key: format!("{TEST_KEY_PREFIX}{}", policy::now_ms()),
            package: crate::ui::settings::COMPANION.into(),
            app_label: "Conduit test".into(),
            post_time_ms: policy::now_ms(),
            is_ongoing: false,
            is_silent: false,
            is_call: false,
            live: None,
            is_sensitive: false,
            redacted: false,
            title,
            text,
            otp,
            // They end the alert here: the phone has no such alert.
            actions: vec![
                NotificationActionItem { index: 0, title: "Reply".into(), has_reply: true },
                NotificationActionItem { index: 1, title: "Mark as read".into(), has_reply: false },
            ],
        };
        self.upsert(item.clone());
        self.ctx.toasts.alert(&item);
        self.tell();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(otp: Option<&str>, redacted: bool) -> NotificationItem {
        NotificationItem {
            key: "k".into(),
            package: "p".into(),
            app_label: "A".into(),
            post_time_ms: 0,
            is_ongoing: false,
            is_silent: false,
            is_call: false,
            live: None,
            is_sensitive: false,
            redacted,
            title: "Bank".into(),
            text: if redacted {
                String::new()
            } else {
                "Your code is 123456".into()
            },
            otp: otp.map(str::to_owned),
            actions: vec![],
        }
    }

    #[test]
    fn banner_waits_for_the_grace_period() {
        let banner = |stale, now| stale_banner(stale, now, |_| "11:47 PM".to_owned());
        assert_eq!(banner(None, 10_000), None);
        assert_eq!(banner(Some((Staleness::Disconnected, 10_000)), 12_000), None);
        assert_eq!(
            banner(Some((Staleness::Disconnected, 10_000)), 40_000).as_deref(),
            Some("Not live: the phone is disconnected. Showing notifications as of 11:47 PM.")
        );
        assert!(banner(Some((Staleness::ListenerOff, 0)), 10_000)
            .is_some_and(|s| s.starts_with("Not live: Conduit's notification access")));
    }

    #[test]
    fn status_lines() {
        let live = |bound, count, granted| status_line(None, 0, bound, count, granted);
        assert_eq!(live(None, (0, 0), None), "Waiting for the phone's alerts.");
        assert_eq!(live(Some(true), (0, 0), None), "No alerts");
        assert_eq!(live(Some(true), (1, 0), None), "1 alert");
        assert_eq!(live(Some(true), (3, 1), None), "3 alerts · 1 ongoing or silent");
        assert_eq!(live(Some(false), (0, 0), Some(false)), "Notification access is off on the phone.");
        assert_eq!(live(Some(false), (0, 0), Some(true)), "The alerts service on the phone is not running.");
        let stale = |why, now| status_line(Some((why, 0)), now, Some(true), (2, 0), Some(true));
        assert_eq!(stale(Staleness::Disconnected, 4_900), "2 alerts", "a quick failover is never shown");
        assert_eq!(stale(Staleness::Disconnected, 30_000), "The phone is not connected.");
        assert_eq!(stale(Staleness::SyncFailed, 21_000), "The phone's alerts couldn't be read. Trying again.");
        assert_eq!(stale(Staleness::ListenerOff, 21_000), "The alerts service on the phone is not running.");
    }

    #[test]
    fn codes_are_drawn_as_they_came_unless_privacy_blur_is_on() {
        let (text, code) = ("Your code is 482913.", "482913");
        assert_eq!(format!("Copy {}", drawn_code(code, false)), "Copy 482913");
        assert_eq!(drawn_text(text, Some(code), false), text);
        assert_eq!(drawn_code(code, true), "48••••");
        assert_eq!(drawn_text(text, Some(code), true), "Your code is 48••••.");
        assert_eq!(drawn_text("Lunch at 1?", None, true), "Lunch at 1?");
    }

    #[test]
    fn only_screenshot_tools_repeat_the_preview() {
        assert!(repeats_screenshot("com.vivo.smartshot"));
        assert!(!repeats_screenshot("com.android.systemui") && !repeats_screenshot(""));
    }

    #[test]
    fn codes_are_masked() {
        assert_eq!(mask_code("482913"), "48••••");
        assert_eq!(mask_code("482 913"), "48• •••");
        assert_eq!(mask_code("1234"), "••••");
        assert_eq!(
            mask_code_in("Your code is 482913.", "482913"),
            "Your code is 48••••."
        );
        assert_eq!(
            mask_code_in("Code 482 913 now", "482913"),
            "Code 48• ••• now"
        );
        assert_eq!(
            mask_code_in("482-913 and 482913", "482913"),
            "48•-••• and 48••••"
        );
        // Not glued into a longer number.
        assert_eq!(mask_code_in("1482913", "482913"), "1482913");
        assert_eq!(mask_code_in("no code here", "482913"), "no code here");
        assert_eq!(mask_code_in("abc", ""), "abc");
    }

    #[test]
    fn samples_are_local_and_labelled() {
        let items = sample_items(1_000_000);
        assert!(items.len() >= 5);
        assert!(items.iter().all(|i| is_local_key(&i.key)));
        assert!(items.iter().any(|i| i.redacted && i.text.is_empty()));
        assert!(items.iter().any(|i| otp_for(i).is_some()));
        assert!(items.iter().any(is_quiet));
    }

    #[test]
    fn muted_list_round_trips_and_validates() {
        let mut extra = serde_json::Map::new();
        assert!(muted_apps(&extra).is_empty());
        write_muted(&mut extra, "com.whatsapp", true);
        write_muted(&mut extra, "com.example.chat", true);
        write_muted(&mut extra, "com.whatsapp", true);
        write_muted(&mut extra, "../bad", true);
        assert_eq!(muted_apps(&extra), vec!["com.example.chat".to_owned(), "com.whatsapp".to_owned()]);
        write_muted(&mut extra, "com.whatsapp", false);
        write_muted(&mut extra, "com.example.chat", false);
        assert!(muted_apps(&extra).is_empty());
        assert!(!extra.contains_key(MUTED_KEY));
    }

    #[test]
    fn an_alert_that_is_already_gone_counts_as_dismissed() {
        assert!(settled(Ok(())).is_ok());
        assert!(settled(Err(ConduitError::NotFound)).is_ok());
        assert!(settled(Err(ConduitError::Remote { status: 404 })).is_ok());
        assert!(settled(Err(ConduitError::Remote { status: 409 })).is_err());
        assert!(settled(Err(ConduitError::Timeout)).is_err());
    }

    #[test]
    fn errors_about_an_alert_read_plainly() {
        assert_eq!(alert_error(&ConduitError::Remote { status: 404 }), "No longer on the phone");
        assert_eq!(alert_error(&ConduitError::Remote { status: 409 }), "This notification can't be dismissed");
        assert_eq!(alert_error(&ConduitError::NotConnected), "Phone not connected");
    }

    #[test]
    fn otp_is_never_offered_for_redacted_items() {
        assert_eq!(otp_for(&item(Some("999"), false)), Some("999".into()));
        assert_eq!(otp_for(&item(None, true)), None);
        assert_eq!(otp_for(&item(None, false)), Some("123456".into()));
    }
}
