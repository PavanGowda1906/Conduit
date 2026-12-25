//! Phone notifications for the Alerts section (port of `NotificationStore.swift`).
//!
//! The store keeps the phone's active notifications in memory, fed by the core's notification
//! stream (`HubEvent::Notification`): `Toast`/`Changed` upsert, `Removed` drops, a bound `Synced`
//! replaces the whole list. When the feed goes stale (disconnect, failed sync, listener unbound)
//! the rows stay visible and the page shows a "not live" banner once [`STALE_GRACE_MS`] passes.
//!
//! Floating alerts are shown by the shell (`session::handle_event` -> `Toasts::alert`, which
//! honours the Floating Alerts setting and routes daemon actions and inline replies back to the
//! phone). Redaction for sensitive apps happens in the core (`set_hide_sensitive_apps`).
//! One-time codes are registered with the clipboard as private so Auto-Sync never sends them.
//!
//! Privacy: content is never logged or persisted; logs carry counts only.

use crate::client::{error_text, HubEvent};
use crate::features::clipboard::ClipboardSync;
use crate::features::{policy, Observers};
use crate::ui::Ctx;
use conduit_ffi::{
    ConduitError, NotificationActionItem, NotificationEvent, NotificationItem,
    NotificationStaleReason,
};
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::time::Duration;

/// A dropped feed is shown as "not live" only after this long (macOS `NotificationFeedHealth`).
pub const STALE_GRACE_MS: i64 = 5_000;
pub const TEST_KEY_PREFIX: &str = "conduit.test.";
/// Most removed alerts kept in the session history (memory only, never written to disk).
pub const MAX_HISTORY: usize = 100;
/// The settings key (`Settings::extra`) holding the package names whose banners are muted.
/// Package names only: never notification content.
pub const MUTED_KEY: &str = "muted_alert_apps";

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
}

/// Pushes `entry` to the front of `history`, replacing an older copy of the same key, and keeps at
/// most [`MAX_HISTORY`] entries (pure, for tests).
pub fn push_history(history: &mut VecDeque<HistoryEntry>, entry: HistoryEntry) {
    history.retain(|h| h.item.key != entry.item.key);
    history.push_front(entry);
    history.truncate(MAX_HISTORY);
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

/// The summary line above the list (pure): why the list is not live, else what the listener says.
pub fn status_line(
    stale: Option<(Staleness, i64)>,
    now_ms: i64,
    listener_bound: Option<bool>,
    count: usize,
    access_granted: Option<bool>,
) -> String {
    let words = match (stale.filter(|(_, since)| now_ms - since >= STALE_GRACE_MS), listener_bound) {
        (Some((Staleness::Disconnected, _)), _) => "not live (phone disconnected)".to_owned(),
        (Some((Staleness::ListenerOff, _)), _) if access_granted != Some(false) => {
            "not live (listener not connected on phone)".to_owned()
        }
        (Some((Staleness::SyncFailed, _)), _) => "not live (retrying)".to_owned(),
        (_, None) => "waiting for phone".to_owned(),
        (_, Some(true)) => format!("{count} active"),
        (_, Some(false)) if access_granted == Some(false) => "access not granted on phone".to_owned(),
        (_, Some(false)) => "listener not connected on phone".to_owned(),
    };
    format!("Phone notifications: {words}")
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

pub fn is_quiet(item: &NotificationItem) -> bool {
    item.is_ongoing || item.is_silent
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
    vec![bank, chat, cal, team, wallet, music, backup]
}

pub struct NotificationStore {
    ctx: Ctx,
    clipboard: Rc<ClipboardSync>,
    active: RefCell<HashMap<String, NotificationItem>>,
    listener_bound: Cell<Option<bool>>,
    stale: Cell<Option<(Staleness, i64)>>,
    grace_timer: RefCell<Option<glib::SourceId>>,
    last_error: RefCell<Option<String>>,
    /// Alerts removed during this session, newest first (memory only).
    history: RefCell<VecDeque<HistoryEntry>>,
    /// App icons by package: `None` once known to be unavailable.
    icons: RefCell<HashMap<String, Option<gdk::Texture>>>,
    icon_queue: RefCell<HashSet<String>>,
    icon_timer: Cell<bool>,
    pub changed: Observers,
    /// An app icon arrived (pages repaint their avatars, no full re-render needed).
    pub icons_changed: Observers,
}

impl NotificationStore {
    pub fn start(ctx: &Ctx, clipboard: Rc<ClipboardSync>) -> Rc<Self> {
        let this = Rc::new(Self {
            ctx: ctx.clone(),
            clipboard,
            active: RefCell::new(HashMap::new()),
            listener_bound: Cell::new(None),
            stale: Cell::new(None),
            grace_timer: RefCell::new(None),
            last_error: RefCell::new(None),
            history: RefCell::new(VecDeque::new()),
            icons: RefCell::new(HashMap::new()),
            icon_queue: RefCell::new(HashSet::new()),
            icon_timer: Cell::new(false),
            changed: Observers::default(),
            icons_changed: Observers::default(),
        });
        let weak = Rc::downgrade(&this);
        ctx.hub.subscribe(move |ev| {
            let Some(this) = weak.upgrade() else { return };
            match ev {
                HubEvent::Notification(e) => this.handle(e),
                HubEvent::ClientChanged(false) => {
                    if !this.active.borrow().is_empty() {
                        this.mark_stale(Staleness::Disconnected);
                    }
                    this.listener_bound.set(None);
                    this.changed.notify();
                }
                HubEvent::PhoneChanged => this.forget_phone(),
                _ => {}
            }
        });
        this
    }

    /// Another phone is the active one: this phone's alerts are not that phone's.
    fn forget_phone(&self) {
        self.ctx.toasts.retract_all();
        self.active.borrow_mut().clear();
        self.history.borrow_mut().clear();
        self.stale.set(None);
        if let Some(id) = self.grace_timer.borrow_mut().take() {
            id.remove();
        }
        self.last_error.borrow_mut().take();
        self.changed.notify();
    }

    fn handle(self: &Rc<Self>, e: &NotificationEvent) {
        match e {
            NotificationEvent::Toast { item } | NotificationEvent::Changed { item } => {
                self.upsert(item.clone())
            }
            NotificationEvent::Removed { key } => {
                let gone = self.active.borrow_mut().remove(key);
                if let Some(item) = gone {
                    self.remember(item);
                }
            }
            NotificationEvent::Synced { list } => {
                self.listener_bound.set(Some(list.listener_bound));
                if list.listener_bound {
                    // Alerts that vanished while the feed was away go to the session history.
                    let fresh: HashSet<&str> = list.items.iter().map(|i| i.key.as_str()).collect();
                    let gone: Vec<NotificationItem> = self
                        .active
                        .borrow()
                        .values()
                        .filter(|i| !is_local_key(&i.key) && !fresh.contains(i.key.as_str()))
                        .cloned()
                        .collect();
                    for item in gone {
                        self.remember(item);
                    }
                    let mut map = HashMap::with_capacity(list.items.len());
                    for item in &list.items {
                        if let Some(code) = otp_for(item) {
                            self.clipboard.mark_private(&code);
                        }
                        map.insert(item.key.clone(), item.clone());
                    }
                    // Keep local test alerts across a re-sync.
                    for (k, v) in self.active.borrow().iter() {
                        if k.starts_with(TEST_KEY_PREFIX) {
                            map.insert(k.clone(), v.clone());
                        }
                    }
                    *self.active.borrow_mut() = map;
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
        self.changed.notify();
    }

    /// Keeps a removed alert in the session history (never ongoing rows or local test alerts).
    fn remember(&self, item: NotificationItem) {
        if item.is_ongoing || is_local_key(&item.key) {
            return;
        }
        push_history(&mut self.history.borrow_mut(), HistoryEntry { item, removed_ms: policy::now_ms() });
    }

    /// Alerts removed this session, newest first (memory only).
    pub fn history(&self) -> Vec<HistoryEntry> {
        self.history.borrow().iter().cloned().collect()
    }

    /// Forgets the session history.
    pub fn clear_history(&self) {
        self.history.borrow_mut().clear();
        self.changed.notify();
    }

    /// Mutes or unmutes floating alerts from `package` (the list still shows them).
    pub fn set_muted(&self, package: &str, muted: bool) {
        let package = package.to_owned();
        self.ctx.update_settings(move |s| write_muted(&mut s.extra, &package, muted));
        self.changed.notify();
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
        let name = self.ctx.state.with(|d| d.phone_name());
        let dir = conduit_platform::paths::cache_dir()
            .ok()
            .map(|b| b.join("AppIcons").join(policy::sanitized_device_name(Some(&name))));
        let weak = Rc::downgrade(self);
        self.ctx.hub.spawn_blocking(
            move || {
                let mut found: Vec<(String, Vec<u8>)> = Vec::new();
                let mut missing: Vec<String> = Vec::new();
                for pkg in wanted {
                    let bytes = dir
                        .as_deref()
                        .and_then(|d| policy::icon_path(d, &pkg))
                        .and_then(|p| std::fs::read(p).ok())
                        .filter(|b| policy::is_png_icon(b));
                    match bytes {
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
        self.active.borrow_mut().insert(item.key.clone(), item);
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
                    this.changed.notify();
                }
            },
        );
        *self.grace_timer.borrow_mut() = Some(id);
    }

    /// Alerting rows and quiet (ongoing / silent) rows, newest first.
    pub fn sections(&self) -> (Vec<NotificationItem>, Vec<NotificationItem>) {
        let items: Vec<NotificationItem> = self.active.borrow().values().cloned().collect();
        policy::split_sections(items, is_quiet, |i| i.post_time_ms, |i| i.key.clone())
    }

    /// Whether the phone's listener is bound (`None` until the phone reports it).
    pub fn listener_bound(&self) -> Option<bool> {
        self.listener_bound.get()
    }

    pub fn count(&self) -> usize {
        self.active.borrow().len()
    }

    pub fn status_line(&self) -> String {
        let granted = self
            .ctx
            .state
            .with(|d| d.permissions.map(|p| p.notification_listener_granted));
        status_line(self.stale.get(), policy::now_ms(), self.listener_bound.get(), self.count(), granted)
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
        let why = format!("{what}: {}", error_text(e));
        *self.last_error.borrow_mut() = Some(why.clone());
        self.changed.notify();
        why
    }

    fn is_test(key: &str) -> bool {
        is_local_key(key)
    }

    /// Runs the phone action `index` of `key`.
    pub fn invoke(self: &Rc<Self>, key: &str, index: u8) {
        self.invoke_then(key, index, |_| {});
    }

    /// `done` gets why it did not work, or `None`. The same for the others that end in `_then`.
    pub fn invoke_then(self: &Rc<Self>, key: &str, index: u8, done: impl FnOnce(Option<String>) + 'static) {
        if Self::is_test(key) {
            self.ctx.toast("Test alert: actions run on the phone for real alerts");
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
            self.ctx
                .toast("Test alert: replies go to the phone for real alerts");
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
            self.active.borrow_mut().remove(key);
            self.ctx.toasts.retract(key);
            self.changed.notify();
            return done(None);
        }
        let key = key.to_owned();
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            {
                let key = key.clone();
                move |c| async move { c.dismiss_notification(key).await }
            },
            move |r| {
                let Some(this) = weak.upgrade() else { return };
                match r {
                    Ok(()) => {
                        let gone = this.active.borrow_mut().remove(&key);
                        if let Some(item) = gone {
                            this.remember(item);
                        }
                        this.last_error.borrow_mut().take();
                        this.changed.notify();
                        done(None);
                    }
                    Err(e) => done(Some(this.fail("Couldn't dismiss", &e))),
                }
            },
        );
    }

    /// Dismisses every clearable (not ongoing) alert; test alerts are dropped locally.
    pub fn clear_all(self: &Rc<Self>) {
        self.clear_all_then(|_| {});
    }

    pub fn clear_all_then(self: &Rc<Self>, done: impl FnOnce(Option<String>) + 'static) {
        let keys: Vec<String> = {
            let mut active = self.active.borrow_mut();
            active.retain(|k, _| !Self::is_test(k));
            active
                .values()
                .filter(|i| !i.is_ongoing)
                .map(|i| i.key.clone())
                .collect()
        };
        self.changed.notify();
        if keys.is_empty() {
            return done(None);
        }
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            move |c| async move {
                let mut cleared = Vec::new();
                let mut first_err = None;
                for k in keys {
                    match c.dismiss_notification(k.clone()).await {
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
                let gone: Vec<NotificationItem> = {
                    let mut active = this.active.borrow_mut();
                    cleared.iter().filter_map(|k| active.remove(k)).collect()
                };
                for item in gone {
                    this.remember(item);
                }
                let why = err.map(|e| this.fail("Some alerts weren't cleared", &e));
                this.changed.notify();
                done(why);
            },
        );
    }

    /// Dismisses every clearable alert of one app on the phone.
    pub fn dismiss_app(self: &Rc<Self>, package: &str) {
        let keys: Vec<String> = self
            .active
            .borrow()
            .values()
            .filter(|i| i.package == package && !i.is_ongoing)
            .map(|i| i.key.clone())
            .collect();
        for k in keys {
            self.dismiss(&k);
        }
    }

    /// Clears the last action error (the page's banner close button).
    pub fn clear_error(&self) {
        if self.last_error.borrow_mut().take().is_some() {
            self.changed.notify();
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
            package: "com.google.android.apps.messaging".into(),
            app_label: "Conduit test".into(),
            post_time_ms: policy::now_ms(),
            is_ongoing: false,
            is_silent: false,
            is_sensitive: false,
            redacted: false,
            title,
            text,
            otp,
            // No phone actions: the daemon would route them to the phone, which has no such alert.
            actions: Vec::<NotificationActionItem>::new(),
        };
        self.upsert(item.clone());
        self.ctx.toasts.alert(&item);
        self.changed.notify();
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
        assert_eq!(live(None, 0, None), "Phone notifications: waiting for phone");
        assert_eq!(live(Some(true), 0, None), "Phone notifications: 0 active");
        assert_eq!(live(Some(true), 3, None), "Phone notifications: 3 active");
        assert_eq!(live(Some(false), 0, Some(false)), "Phone notifications: access not granted on phone");
        assert_eq!(live(Some(false), 0, Some(true)), "Phone notifications: listener not connected on phone");
        let stale = |why, now| status_line(Some((why, 0)), now, Some(true), 2, Some(true));
        assert_eq!(stale(Staleness::Disconnected, 4_900), "Phone notifications: 2 active", "a quick failover is never shown");
        assert_eq!(stale(Staleness::Disconnected, 30_000), "Phone notifications: not live (phone disconnected)");
        assert_eq!(stale(Staleness::SyncFailed, 21_000), "Phone notifications: not live (retrying)");
        assert_eq!(stale(Staleness::ListenerOff, 21_000), "Phone notifications: not live (listener not connected on phone)");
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
    fn history_is_capped_newest_first_and_unique() {
        let mut h = VecDeque::new();
        for n in 0..(MAX_HISTORY + 5) {
            let mut i = item(None, false);
            i.key = format!("k{n}");
            push_history(&mut h, HistoryEntry { item: i, removed_ms: n as i64 });
        }
        assert_eq!(h.len(), MAX_HISTORY);
        assert_eq!(h.front().map(|e| e.item.key.as_str()), Some("k104"));
        let mut again = item(None, false);
        again.key = "k50".into();
        push_history(&mut h, HistoryEntry { item: again, removed_ms: 999 });
        assert_eq!(h.len(), MAX_HISTORY);
        assert_eq!(h.iter().filter(|e| e.item.key == "k50").count(), 1);
        assert_eq!(h.front().map(|e| e.removed_ms), Some(999));
    }

    #[test]
    fn otp_is_never_offered_for_redacted_items() {
        assert_eq!(otp_for(&item(Some("999"), false)), Some("999".into()));
        assert_eq!(otp_for(&item(None, true)), None);
        assert_eq!(otp_for(&item(None, false)), Some("123456".into()));
    }
}
