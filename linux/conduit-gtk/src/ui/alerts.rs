//! Alerts: the phone's notification centre.
//!
//! Top to bottom: the header (live count, Clear all, a menu with Test alert and Forget history),
//! the controls (search, app filter, "On phone" / "Earlier", banners on this computer, Hide
//! sensitive, the phone's Do Not Disturb when an adb route exists), honest banners (notification
//! access missing with the Android 15/16 Restricted Settings steps, a stale feed, the last action
//! error) and the list: one card per app with its icon, a mute toggle and Clear, and rows with
//! phone actions, inline reply, a masked one-time code with Copy, and dismiss. Silent and ongoing
//! rows sit in their own collapsible card. "Earlier" lists alerts that left the phone this session
//! (memory only).
//!
//! Data lives in `features::notifications` (always running); this page renders it. Updates are
//! applied in place: a row is rebuilt only when its own content changes, so scrolling, hover,
//! keyboard focus and a half-typed reply survive live updates and the ticking ages.
//!
//! The page also holds what Files and Apps share with it: [`LinkWatch`] (is this phone's data
//! current?) and [`OfflineView`].
//!
//! Privacy: content is shown, never logged or persisted. Drafts live in memory and go with their
//! alert.

use crate::client::HubEvent;
use crate::design::icon::{self, sym};
use crate::design::widgets::lens::{action_pill, icon_btn, PillKind};
use crate::design::widgets::set_accessible_label;
use crate::design::widgets::surface::EmptyState;
use crate::features::notifications::{self, otp_for, NotificationStore};
use crate::features::{self, policy};
use crate::state::{Changes, NextStep, StateData};
use crate::ui::{home, pairing, Ctx, Section};
use adw::prelude::*;
use conduit_ffi::{ConnState, NotificationItem};
use conduit_scrcpy::system::SystemToggle;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

// MARK: Pure helpers (tested)

/// Groups items by package, in the order each app first appears (callers pass newest first).
pub fn group_by_app(items: &[NotificationItem]) -> Vec<(String, Vec<NotificationItem>)> {
    let mut groups: Vec<(String, Vec<NotificationItem>)> = Vec::new();
    for i in items {
        match groups.iter_mut().find(|(p, _)| *p == i.package) {
            Some((_, v)) => v.push(i.clone()),
            None => groups.push((i.package.clone(), vec![i.clone()])),
        }
    }
    groups
}

/// Case-insensitive search over the app name, title and text (redacted rows match by app only).
pub fn matches_search(item: &NotificationItem, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let app = notifications::app_name(item).to_lowercase();
    app.contains(&q)
        || item.package.to_lowercase().contains(&q)
        || (!item.redacted && (item.title.to_lowercase().contains(&q) || item.text.to_lowercase().contains(&q)))
}

/// Distinct `(package, app name)` pairs in order of appearance.
pub fn apps_of(items: &[NotificationItem]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for i in items {
        if !out.iter().any(|(p, _)| *p == i.package) {
            out.push((i.package.clone(), notifications::app_name(i).to_owned()));
        }
    }
    out
}

/// The header's second line.
pub fn summary_line(alerting: usize, quiet: usize, apps: usize, live: bool) -> String {
    let mut s = match alerting {
        0 => "Nothing new".to_owned(),
        1 => "1 notification".to_owned(),
        n => format!("{n} notifications"),
    };
    if alerting > 0 && apps > 1 {
        s.push_str(&format!(" from {apps} apps"));
    }
    if quiet > 0 {
        s.push_str(&format!(" · {quiet} silent"));
    }
    if !live {
        s.push_str(" · not live");
    }
    s
}

/// `4 min`, or `left 2 min ago` for an alert that is no longer on the phone.
pub(crate) fn age_line(removed_ms: Option<i64>, post_ms: i64, now_ms: i64) -> String {
    match removed_ms {
        None => home::age_text(now_ms, post_ms),
        Some(t) => match home::age_text(now_ms, t).as_str() {
            "now" => "left just now".to_owned(),
            ago => format!("left {ago} ago"),
        },
    }
}

pub(crate) fn mute_label(muted: bool) -> &'static str {
    if muted {
        "Show banners from this app again"
    } else {
        "No banners from this app (it stays listed here)"
    }
}

/// Stable hue bucket (0..8) for an app's letter avatar.
pub fn hue_of(package: &str) -> usize {
    let mut h: u32 = 2_166_136_261;
    for b in package.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(16_777_619);
    }
    (h % 8) as usize
}

/// The first letter or digit of the app name, upper-cased (`?` when there is none).
pub fn initial_of(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "?".into())
}

// MARK: Shared widgets (Home uses them too)

/// An app avatar: the app's icon when known, else its initial on a stable colour.
pub(crate) fn app_avatar(store: Option<&Rc<NotificationStore>>, package: &str, name: &str, px: i32) -> gtk::Widget {
    install_css();
    if let Some(tex) = store.and_then(|s| s.app_icon(package)) {
        let img = gtk::Image::from_paintable(Some(&tex));
        img.set_pixel_size(px);
        img.set_size_request(px, px);
        img.add_css_class("nf-avatar-icon");
        img.set_valign(gtk::Align::Center);
        img.set_accessible_role(gtk::AccessibleRole::Presentation);
        return img.upcast();
    }
    let l = gtk::Label::new(Some(&initial_of(name)));
    l.add_css_class("nf-avatar");
    l.add_css_class(&format!("nf-hue-{}", hue_of(package)));
    if px <= 28 {
        l.add_css_class("nf-avatar-small");
    }
    l.set_size_request(px, px);
    l.set_valign(gtk::Align::Center);
    l.set_halign(gtk::Align::Center);
    l.set_accessible_role(gtk::AccessibleRole::Presentation);
    l.upcast()
}

fn label(s: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(s));
    l.set_xalign(0.0);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

fn wrapped(s: &str, classes: &[&str]) -> gtk::Label {
    let l = label(s, classes);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l
}

fn pill(text: &str, primary: bool) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    b.add_css_class("pill");
    b.add_css_class("nf-pill");
    if primary {
        b.add_css_class("suggested-action");
    }
    b.set_valign(gtk::Align::Center);
    b
}

fn toggle_chip(symbol: &str, text: &str) -> gtk::ToggleButton {
    let b = gtk::ToggleButton::new();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.append(&icon::icon(symbol, 16, false));
    row.append(&gtk::Label::new(Some(text)));
    b.set_child(Some(&row));
    b.add_css_class("nf-chip");
    b.set_valign(gtk::Align::Center);
    b
}

/// Makes `parent`'s children exactly `want`, in order, touching only what differs (a child that
/// stays keeps its focus, hover and scroll position).
pub(crate) fn sync_children(parent: &gtk::Box, want: &[gtk::Widget]) {
    let keep: HashSet<&gtk::Widget> = want.iter().collect();
    let mut c = parent.first_child();
    while let Some(w) = c {
        c = w.next_sibling();
        if !keep.contains(&w) {
            parent.remove(&w);
        }
    }
    let mut prev: Option<gtk::Widget> = None;
    for w in want {
        let here = match &prev {
            Some(p) => p.next_sibling(),
            None => parent.first_child(),
        };
        if here.as_ref() != Some(w) {
            if w.parent().is_some() {
                parent.reorder_child_after(w, prev.as_ref());
            } else {
                parent.insert_child_after(w, prev.as_ref());
            }
        }
        prev = Some(w.clone());
    }
}

// MARK: Is the phone's data current?

/// How long a dropped session keeps its page: a cable pulled for Wi-Fi, or a short sleep, is
/// back well inside this, and the page must not blink for it.
pub(crate) const LINK_GRACE_MS: i64 = 6_000;

/// What a page may claim about the phone's data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Link {
    /// The secret store has not answered yet: say nothing rather than "no phone".
    Starting,
    Unpaired,
    Live,
    /// The session dropped a moment ago and is being reached again.
    Waiting,
    Offline,
}

pub(crate) fn link_of(paired: Option<bool>, active: bool, dropped_ms: Option<i64>, now_ms: i64) -> Link {
    match paired {
        None => Link::Starting,
        Some(false) => Link::Unpaired,
        Some(true) if active => Link::Live,
        Some(true) if dropped_ms.is_some_and(|t| now_ms - t < LINK_GRACE_MS) => Link::Waiting,
        Some(true) => Link::Offline,
    }
}

type LinkListener = Rc<dyn Fn(Link)>;

/// Follows the session for one page. Demo runs are always [`Link::Live`].
pub(crate) struct LinkWatch {
    ctx: Ctx,
    demo: bool,
    active: Cell<bool>,
    dropped: Cell<Option<i64>>,
    /// What the listeners were last told: battery and signal updates must not redraw a page.
    told: RefCell<String>,
    listeners: RefCell<Vec<LinkListener>>,
}

impl LinkWatch {
    pub(crate) fn new(ctx: &Ctx, demo: bool) -> Rc<LinkWatch> {
        let this = Rc::new(LinkWatch {
            ctx: ctx.clone(),
            demo,
            active: Cell::new(false),
            dropped: Cell::new(None),
            told: RefCell::default(),
            listeners: RefCell::new(Vec::new()),
        });
        let weak = Rc::downgrade(&this);
        ctx.state.listen(move |d, ch| {
            if !ch.contains(Changes::SESSION | Changes::PAIRING | Changes::PHONE_INFO) {
                return;
            }
            let Some(this) = weak.upgrade() else { return };
            this.observe(d.is_active());
            // Deferred: a page may write settings or state while it renders.
            let weak = Rc::downgrade(&this);
            glib::idle_add_local_once(move || {
                if let Some(this) = weak.upgrade() {
                    this.notify();
                }
            });
        });
        this
    }

    fn observe(self: &Rc<Self>, active: bool) {
        if self.active.replace(active) == active {
            return;
        }
        if active {
            self.dropped.set(None);
            return;
        }
        self.dropped.set(Some(policy::now_ms()));
        let weak = Rc::downgrade(self);
        let grace = std::time::Duration::from_millis(LINK_GRACE_MS as u64 + 50);
        glib::timeout_add_local_once(grace, move || {
            if let Some(this) = weak.upgrade() {
                this.notify();
            }
        });
    }

    pub(crate) fn get(&self) -> Link {
        if self.demo {
            return Link::Live;
        }
        let (paired, active) = self.ctx.state.with(|d| (d.paired.as_ref().map(|p| p.is_some()), d.is_active()));
        link_of(paired, active, self.dropped.get(), policy::now_ms())
    }

    /// `f` runs on the main loop after every session or pairing change, and when the grace ends.
    pub(crate) fn connect(&self, f: impl Fn(Link) + 'static) {
        self.listeners.borrow_mut().push(Rc::new(f));
    }

    fn notify(&self) {
        let link = self.get();
        let now = self.ctx.state.with(|d| {
            format!("{link:?}{:?}{}{}{:?}{}", d.session.state, d.session.epoch, d.phone_name(), d.problem_text(), d.client_alive)
        });
        if self.told.replace(now.clone()) == now {
            return;
        }
        let fs: Vec<LinkListener> = self.listeners.borrow().iter().map(Rc::clone).collect();
        for f in fs {
            f(link);
        }
    }
}

/// `(title, guidance, step)` for a page without a phone. `what` names the page's content.
pub(crate) fn offline_copy(d: &StateData, link: Link, what: &str) -> (String, String, NextStep) {
    if matches!(link, Link::Unpaired | Link::Starting) {
        return (
            "No phone paired".to_owned(),
            format!("Pair it once with a QR code and its {what} show up here. Nothing leaves your own devices."),
            NextStep::Pair,
        );
    }
    let name = d.phone_name();
    let trying = d.client_alive && d.session.state != ConnState::Disconnected;
    let why = d.problem_text().unwrap_or_else(|| {
        format!("Plug it in over USB, or keep it on the same Wi-Fi. Its {what} show up here by themselves.")
    });
    let title = match (trying, d.problem_label()) {
        (true, Some(label)) => format!("{name} · {}", label.to_lowercase()),
        (true, None) => format!("Looking for {name}"),
        _ => format!("{name} is not connected"),
    };
    (title, why, d.next_step())
}

/// Runs the step an offline view offers.
pub(crate) fn run_step(ctx: &Ctx) {
    match ctx.state.with(|d| d.next_step()) {
        NextStep::Pair => pairing::present_qr(ctx),
        NextStep::PairAgain => {
            if let Some(p) = ctx.state.with(|d| d.paired_summary().map(|p| p.peer_id.clone())) {
                pairing::present_again(ctx, &p);
            }
        }
        NextStep::Connect => crate::session::toggle_connection(ctx),
        NextStep::TryNow => crate::session::try_now(ctx),
        NextStep::Wait => {}
    }
}

/// The label of that step's button (`None`: no button).
pub(crate) fn step_label(d: &StateData) -> Option<&'static str> {
    match d.next_step() {
        NextStep::Pair => Some("Pair a phone"),
        NextStep::PairAgain => Some("Pair again"),
        NextStep::Connect => Some(d.connect_label()),
        NextStep::TryNow => Some("Try now"),
        NextStep::Wait => None,
    }
}

/// A page without a phone: what is missing, why, and the one step that helps.
pub(crate) struct OfflineView {
    pub(crate) root: gtk::Box,
    ctx: Ctx,
    what: &'static str,
    title: gtk::Label,
    body: gtk::Label,
    pair: gtk::Button,
    code: gtk::Button,
    connect: gtk::Button,
    settings: gtk::Button,
}

impl OfflineView {
    /// `what` completes "its … show up here".
    pub(crate) fn new(ctx: &Ctx, symbol: &str, what: &'static str) -> OfflineView {
        let e = EmptyState::new(symbol, "", "", None);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        actions.set_halign(gtk::Align::Center);
        actions.set_margin_top(24);
        let pair = action_pill(Some(sym::LINK), "Pair a phone", PillKind::Primary);
        let code = action_pill(Some(sym::KEYBOARD), "Pair via code", PillKind::Glass);
        let connect = action_pill(Some(sym::LINK), "Connect", PillKind::Primary);
        let settings = action_pill(None, "Connection settings", PillKind::Glass);
        let c = ctx.clone();
        pair.connect_clicked(move |_| pairing::present_qr(&c));
        let c = ctx.clone();
        code.connect_clicked(move |_| pairing::present_code(&c));
        let c = ctx.clone();
        connect.connect_clicked(move |_| run_step(&c));
        let c = ctx.clone();
        settings.connect_clicked(move |_| crate::ui::settings::show_category(&c, "connection"));
        for b in [&pair, &code, &connect, &settings] {
            actions.append(b);
        }
        e.root.append(&actions);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        e.root.set_vexpand(true);
        root.append(&e.root);
        OfflineView { root, ctx: ctx.clone(), what, title: e.title, body: e.guidance, pair, code, connect, settings }
    }

    pub(crate) fn update(&self, link: Link) {
        self.root.set_opacity(if link == Link::Starting { 0.0 } else { 1.0 });
        let (title, body, step) = self.ctx.state.with(|d| offline_copy(d, link, self.what));
        self.title.set_text(&title);
        self.body.set_text(&body);
        let label = self.ctx.state.with(step_label).filter(|_| step != NextStep::Pair);
        self.pair.set_visible(step == NextStep::Pair);
        self.code.set_visible(step == NextStep::Pair);
        self.connect.set_visible(label.is_some());
        // The pill's label, next to its icon.
        let shown = self.connect.child().and_then(|c| c.last_child()).and_downcast::<gtk::Label>();
        if let (Some(l), Some(text)) = (shown, label) {
            l.set_text(text);
            crate::design::widgets::set_accessible_label(&self.connect, text, false);
        }
        self.settings.set_visible(step != NextStep::Pair);
    }
}

// MARK: Page

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    Live,
    Earlier,
}

/// What Android allows the phone's listener to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    Fine,
    /// Notification access is off.
    Missing,
    /// Access is on, yet Android has not started the listener.
    NotRunning,
}

pub(crate) fn access_of(bound: Option<bool>, granted: Option<bool>) -> Access {
    match (bound, granted) {
        (_, Some(false)) => Access::Missing,
        (Some(false), Some(true)) => Access::NotRunning,
        // Not bound and the phone did not say why: missing access is by far the usual reason.
        (Some(false), None) => Access::Missing,
        _ => Access::Fine,
    }
}

/// One alert on screen.
struct Row {
    root: gtk::Box,
    age: gtk::Label,
    /// Set for alerts that left the phone: when they did.
    removed_ms: Option<i64>,
    post_ms: i64,
    sig: u64,
}

/// One app's section.
struct Group {
    root: gtk::Box,
    avatar: gtk::Box,
    has_icon: Cell<bool>,
    count: gtk::Label,
    muted: gtk::Label,
    mute: gtk::Button,
    is_muted: Rc<Cell<bool>>,
    clear: gtk::Button,
    rows: gtk::Box,
}

/// How a row is drawn.
#[derive(Clone, Copy, Hash)]
struct RowLook {
    /// Actions and Dismiss reach the phone.
    live: bool,
    /// Lead with the app (rows outside an app section).
    show_app: bool,
}

struct Page {
    ctx: Ctx,
    store: Rc<NotificationStore>,
    demo: bool,
    link: Rc<LinkWatch>,
    tab: Cell<Tab>,
    /// The package the feed is narrowed to (`None` = all apps).
    app_filter: RefCell<Option<String>>,
    quiet_open: Cell<bool>,
    drafts: RefCell<HashMap<String, String>>,
    reply_open: RefCell<HashSet<String>>,
    sending: RefCell<HashSet<String>>,
    /// The alert whose reply entry has focus: its row is left alone.
    typing: RefCell<Option<String>>,
    pending: Cell<bool>,
    syncing: Cell<bool>,
    dnd: Cell<Option<bool>>,
    /// The status-bar note last set (counts only, never content).
    note: RefCell<String>,
    notice_sig: Cell<u64>,
    rows: RefCell<HashMap<String, Row>>,
    groups: RefCell<HashMap<String, Group>>,
    filter_apps: RefCell<Vec<(String, String)>>,
    // Widgets.
    offline: OfflineView,
    /// The hero title ("5 alerts"), the meta line above it and the summary under it.
    title: gtk::Label,
    meta: gtk::Label,
    subtitle: gtk::Label,
    clear_all: gtk::Button,
    more: gtk::MenuButton,
    controls: gtk::Box,
    tabs_row: gtk::Box,
    search: gtk::SearchEntry,
    filter: gtk::DropDown,
    banners: gtk::ToggleButton,
    sensitive: gtk::ToggleButton,
    phone_dnd: gtk::ToggleButton,
    tab_live: gtk::ToggleButton,
    tab_earlier: gtk::ToggleButton,
    notices: gtk::Box,
    list: gtk::Box,
    quiet: gtk::Box,
    quiet_title: gtk::Label,
    quiet_chevron: gtk::Widget,
    quiet_head: gtk::Button,
    quiet_reveal: gtk::Revealer,
    quiet_rows: gtk::Box,
    earlier: gtk::Box,
    earlier_rows: gtk::Box,
    empty: gtk::Box,
    empty_sig: RefCell<(String, String)>,
}

pub fn build(ctx: &Ctx) -> gtk::Widget {
    install_css();
    let f = features::start(ctx);
    let demo = crate::design::demo::enabled();
    let link = LinkWatch::new(ctx, demo);

    // Header.
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let titles = gtk::Box::new(gtk::Orientation::Vertical, 0);
    titles.set_hexpand(true);
    let meta = label("", &["cg-label", "cg-ink-muted"]);
    let title = label("Alerts", &["cg-hero-title", "cg-ink-strong"]);
    title.set_margin_top(10);
    title.set_accessible_role(gtk::AccessibleRole::Heading);
    let subtitle = label("", &["cg-body-large", "cg-ink-body"]);
    subtitle.set_wrap(true);
    subtitle.set_margin_top(12);
    titles.append(&meta);
    titles.append(&title);
    titles.append(&subtitle);
    header.append(&titles);
    let clear_all = pill("Clear all", false);
    clear_all.add_css_class("destructive-action");
    set_accessible_label(&clear_all, "Dismiss every notification on the phone", true);
    clear_all.set_valign(gtk::Align::Start);
    header.append(&clear_all);
    let menu = gio::Menu::new();
    menu.append(Some("Send a test alert"), Some("alerts.test"));
    menu.append(Some("Forget session history"), Some("alerts.forget"));
    menu.append(Some("Notification settings…"), Some("alerts.settings"));
    let more = gtk::MenuButton::new();
    more.set_icon_name("view-more-symbolic");
    more.add_css_class("flat");
    more.add_css_class("circular");
    more.set_valign(gtk::Align::Start);
    more.set_menu_model(Some(&menu));
    set_accessible_label(&more, "More", true);
    header.append(&more);

    // Controls.
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let search = search_entry("Search notifications");
    search.set_hexpand(true);
    let filter = gtk::DropDown::from_strings(&["All apps"]);
    filter.add_css_class("nf-filter");
    filter.set_valign(gtk::Align::Center);
    set_accessible_label(&filter, "Show notifications from", true);
    controls.append(&search);
    controls.append(&filter);
    let toggles = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let banners = toggle_chip(sym::ALERTS, "Banners");
    set_accessible_label(&banners, "Show phone notifications as banners on this computer", true);
    let sensitive = toggle_chip(sym::SHIELD, "Hide sensitive");
    set_accessible_label(&sensitive, "Hide the content of banking, wallet and authenticator alerts", true);
    let phone_dnd = toggle_chip("do_not_disturb_on", "Phone DND");
    set_accessible_label(&phone_dnd, "The phone's Do Not Disturb (changes the phone itself, over adb)", true);
    phone_dnd.set_visible(false);
    toggles.append(&banners);
    toggles.append(&sensitive);
    toggles.append(&phone_dnd);

    // Tabs.
    let tabs_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let tabs = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tabs.add_css_class("linked");
    tabs.add_css_class("nf-tabs");
    tabs.set_halign(gtk::Align::Start);
    let tab_live = gtk::ToggleButton::with_label("On phone");
    let tab_earlier = gtk::ToggleButton::with_label("Earlier");
    tab_earlier.set_group(Some(&tab_live));
    tab_live.set_active(true);
    tabs.append(&tab_live);
    tabs.append(&tab_earlier);
    tabs_row.append(&tabs);
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    tabs_row.append(&spacer);
    tabs_row.append(&toggles);

    let notices = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let list = gtk::Box::new(gtk::Orientation::Vertical, 14);
    let quiet = gtk::Box::new(gtk::Orientation::Vertical, 0);
    quiet.add_css_class("nf-card");
    let quiet_head = gtk::Button::new();
    quiet_head.add_css_class("flat");
    quiet_head.add_css_class("nf-quiet-head");
    let qrow = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    qrow.append(&icon::icon("notifications_paused", 20, false));
    let quiet_title = label("", &["nf-app"]);
    quiet_title.set_hexpand(true);
    qrow.append(&quiet_title);
    let quiet_chevron = icon::icon("expand_more", 20, false);
    qrow.append(&quiet_chevron);
    quiet_head.set_child(Some(&qrow));
    let quiet_reveal = gtk::Revealer::new();
    quiet_reveal.set_transition_type(gtk::RevealerTransitionType::SlideDown);
    quiet_reveal.set_transition_duration(180);
    let quiet_rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
    quiet_reveal.set_child(Some(&quiet_rows));
    quiet.append(&quiet_head);
    quiet.append(&quiet_reveal);
    let earlier = gtk::Box::new(gtk::Orientation::Vertical, 0);
    earlier.add_css_class("nf-card");
    let ehead = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    ehead.add_css_class("nf-group-head");
    let t = label("This session", &["nf-app"]);
    t.set_hexpand(true);
    ehead.append(&t);
    let forget = gtk::Button::with_label("Forget");
    forget.add_css_class("flat");
    forget.add_css_class("nf-small");
    set_accessible_label(&forget, "Forget the session history (it is never written to disk)", true);
    ehead.append(&forget);
    let earlier_rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
    earlier.append(&ehead);
    earlier.append(&earlier_rows);
    let empty = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let offline = OfflineView::new(ctx, sym::ALERTS, "notifications");

    let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
    body.set_margin_top(24);
    body.set_margin_bottom(crate::design::tokens::PAGE_BOTTOM);
    body.set_margin_start(28);
    body.set_margin_end(28);
    body.append(&header);
    body.append(&controls);
    body.append(&tabs_row);
    body.append(&notices);
    body.append(&list);
    body.append(&quiet);
    body.append(&earlier);
    body.append(&empty);
    body.append(&offline.root);
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(920);
    clamp.set_tightening_threshold(700);
    clamp.set_child(Some(&body));
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&clamp));

    // Narrow pages: smaller gutters, then the toggles take their own row under the tabs.
    let bin = adw::BreakpointBin::new();
    bin.set_size_request(360, 300);
    bin.set_child(Some(&scroll));
    for (max, stacked) in [(720.0, false), (700.0, true)] {
        let bp = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            max,
            adw::LengthUnit::Px,
        ));
        bp.add_setter(&body, "margin-start", Some(&16.to_value()));
        bp.add_setter(&body, "margin-end", Some(&16.to_value()));
        if stacked {
            bp.add_setter(&tabs_row, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
        }
        bin.add_breakpoint(bp);
    }

    let page = Rc::new(Page {
        ctx: ctx.clone(),
        store: Rc::clone(&f.notifications),
        demo,
        link: Rc::clone(&link),
        tab: Cell::new(Tab::Live),
        app_filter: RefCell::new(None),
        quiet_open: Cell::new(false),
        drafts: RefCell::new(HashMap::new()),
        reply_open: RefCell::new(HashSet::new()),
        sending: RefCell::new(HashSet::new()),
        typing: RefCell::new(None),
        pending: Cell::new(false),
        syncing: Cell::new(false),
        dnd: Cell::new(None),
        note: RefCell::new(String::new()),
        notice_sig: Cell::new(0),
        rows: RefCell::new(HashMap::new()),
        groups: RefCell::new(HashMap::new()),
        filter_apps: RefCell::new(Vec::new()),
        offline,
        title,
        meta,
        subtitle,
        clear_all: clear_all.clone(),
        more,
        controls,
        tabs_row,
        search: search.clone(),
        filter: filter.clone(),
        banners: banners.clone(),
        sensitive: sensitive.clone(),
        phone_dnd: phone_dnd.clone(),
        tab_live: tab_live.clone(),
        tab_earlier: tab_earlier.clone(),
        notices,
        list,
        quiet,
        quiet_title,
        quiet_chevron,
        quiet_head: quiet_head.clone(),
        quiet_reveal,
        quiet_rows,
        earlier,
        earlier_rows,
        empty,
        empty_sig: RefCell::new((String::new(), String::new())),
    });
    // Typing anywhere on the page searches.
    search.set_key_capture_widget(Some(&bin));

    // The store forgets the previous phone's alerts; what was typed or chosen for it goes too.
    let weak = Rc::downgrade(&page);
    ctx.hub.subscribe(move |ev| {
        if let (HubEvent::PhoneChanged, Some(p)) = (ev, weak.upgrade()) {
            p.drafts.borrow_mut().clear();
            p.app_filter.replace(None);
            p.dnd.set(None);
            p.search.set_text("");
            p.render();
        }
    });
    {
        let ctx = ctx.clone();
        let store = Rc::clone(&page.store);
        forget.connect_clicked(move |_| {
            store.clear_history();
            ctx.toast("Session history forgotten");
        });
    }

    // Menu actions.
    let group = gio::SimpleActionGroup::new();
    {
        let weak = Rc::downgrade(&page);
        let a = gio::SimpleAction::new("test", None);
        a.connect_activate(move |_, _| {
            if let Some(p) = weak.upgrade() {
                p.store.show_test_alert();
            }
        });
        group.add_action(&a);
    }
    {
        let weak = Rc::downgrade(&page);
        let a = gio::SimpleAction::new("forget", None);
        a.connect_activate(move |_, _| {
            if let Some(p) = weak.upgrade() {
                p.store.clear_history();
                p.ctx.toast("Session history forgotten");
            }
        });
        group.add_action(&a);
    }
    {
        let ctx = ctx.clone();
        let a = gio::SimpleAction::new("settings", None);
        a.connect_activate(move |_, _| ctx.navigate(Section::Settings));
        group.add_action(&a);
    }
    bin.insert_action_group("alerts", Some(&group));

    {
        let weak = Rc::downgrade(&page);
        clear_all.connect_clicked(move |_| {
            let Some(p) = weak.upgrade() else { return };
            let n = p.store.sections().0.iter().filter(|i| !i.is_ongoing).count();
            let weak = Rc::downgrade(&p);
            confirm(
                &p.ctx,
                "Clear all notifications?",
                &format!(
                    "This dismisses {n} notification{} on the phone too. Ongoing ones stay.",
                    if n == 1 { "" } else { "s" }
                ),
                "Clear all",
                move || {
                    if let Some(p) = weak.upgrade() {
                        p.store.clear_all();
                    }
                },
            );
        });
    }
    {
        let weak = Rc::downgrade(&page);
        search.connect_search_changed(move |_| {
            if let Some(p) = weak.upgrade() {
                p.render();
            }
        });
    }
    {
        let weak = Rc::downgrade(&page);
        filter.connect_selected_notify(move |d| {
            let Some(p) = weak.upgrade() else { return };
            if p.syncing.get() {
                return;
            }
            let i = d.selected() as usize;
            let pkg = if i == 0 { None } else { p.filter_apps.borrow().get(i - 1).map(|(pkg, _)| pkg.clone()) };
            p.app_filter.replace(pkg);
            p.render();
        });
    }
    {
        let weak = Rc::downgrade(&page);
        banners.connect_toggled(move |b| {
            let Some(p) = weak.upgrade() else { return };
            if p.syncing.get() {
                return;
            }
            let on = b.is_active();
            p.ctx.update_settings(move |s| s.floating_alerts = on);
            p.ctx.toast(if on { "Banners on" } else { "Banners paused on this computer" });
        });
    }
    {
        let weak = Rc::downgrade(&page);
        sensitive.connect_toggled(move |b| {
            let Some(p) = weak.upgrade() else { return };
            if p.syncing.get() {
                return;
            }
            let on = b.is_active();
            p.ctx.update_settings(move |s| s.hide_sensitive_apps = on);
            p.ctx.hub.set_hide_sensitive_apps(on);
            p.ctx.toast(if on {
                "Sensitive apps are hidden from new alerts"
            } else {
                "Sensitive apps are shown in new alerts"
            });
        });
    }
    {
        let weak = Rc::downgrade(&page);
        phone_dnd.connect_toggled(move |b| {
            let Some(p) = weak.upgrade() else { return };
            if p.syncing.get() {
                return;
            }
            p.toggle_phone_dnd(b.is_active());
        });
    }
    for (b, tab) in [(&tab_live, Tab::Live), (&tab_earlier, Tab::Earlier)] {
        let weak = Rc::downgrade(&page);
        b.connect_toggled(move |b| {
            if !b.is_active() {
                return;
            }
            if let Some(p) = weak.upgrade() {
                p.tab.set(tab);
                p.render();
            }
        });
    }

    {
        let weak = Rc::downgrade(&page);
        quiet_head.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.quiet_open.set(!p.quiet_open.get());
                p.render_quiet_head();
            }
        });
    }
    // Ctrl+F finds; Escape in the field clears it and returns to the feed.
    {
        let keys = gtk::ShortcutController::new();
        keys.set_scope(gtk::ShortcutScope::Managed);
        let entry = search.downgrade();
        keys.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("<Control>f"),
            Some(gtk::CallbackAction::new(move |_, _| {
                if let Some(e) = entry.upgrade() {
                    e.grab_focus();
                }
                glib::Propagation::Stop
            })),
        ));
        bin.add_controller(keys);
        search.connect_stop_search(|e| e.set_text(""));
    }

    // Live sources.
    for obs in [&f.notifications.changed, &f.notifications.icons_changed] {
        let weak = Rc::downgrade(&page);
        obs.add(move || {
            if let Some(p) = weak.upgrade() {
                p.schedule();
            }
        });
    }
    {
        let weak = Rc::downgrade(&page);
        link.connect(move |_| {
            if let Some(p) = weak.upgrade() {
                p.schedule();
            }
        });
        let weak = Rc::downgrade(&page);
        ctx.state.listen(move |_, ch| {
            if ch.contains(Changes::SETTINGS | Changes::USB) {
                if let Some(p) = weak.upgrade() {
                    p.schedule();
                }
            }
        });
    }
    {
        // Ages ("4 min") and the stale notice's grace period, only while someone looks.
        let weak = Rc::downgrade(&page);
        glib::timeout_add_seconds_local(30, move || match weak.upgrade() {
            Some(p) => {
                if p.title.is_mapped() {
                    p.schedule();
                }
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
    }
    {
        let weak = Rc::downgrade(&page);
        bin.connect_map(move |_| {
            if let Some(p) = weak.upgrade() {
                p.read_phone_dnd();
                p.schedule();
            }
        });
    }
    page.render();
    bin.connect_destroy(move |_| {
        let _ = &page;
    });
    bin.upcast()
}

/// The pages' search field.
pub(crate) fn search_entry(placeholder: &str) -> gtk::SearchEntry {
    let s = gtk::SearchEntry::new();
    s.set_placeholder_text(Some(placeholder));
    s.add_css_class("nf-search");
    s.set_width_chars(24);
    s.set_valign(gtk::Align::Center);
    set_accessible_label(&s, placeholder, false);
    s
}

impl Page {
    fn schedule(self: &Rc<Self>) {
        if self.pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(p) = weak.upgrade() {
                p.pending.set(false);
                p.render();
            }
        });
    }

    /// Status-bar quick actions: Clear all, Banners on/off, Test alert.
    fn publish_bar(self: &Rc<Self>, live: bool, floating: bool, clearable: bool) {
        use crate::ui::PageAction;
        let clear = self.clear_all.clone();
        let ctx = self.ctx.clone();
        let store = Rc::clone(&self.store);
        self.ctx.set_page_actions(
            Section::Alerts,
            vec![
                PageAction::new(sym::DELETE, "Clear all", move || clear.emit_clicked())
                    .tooltip("Dismiss every notification on the phone")
                    .sensitive(live && clearable),
                PageAction::new(sym::ALERTS, if floating { "Banners on" } else { "Banners paused" }, move || {
                    let on = !ctx.settings.borrow().floating_alerts;
                    ctx.update_settings(move |s| s.floating_alerts = on);
                })
                .tooltip("Show phone notifications as banners on this computer")
                .active(floating),
                PageAction::new(sym::INFO, "Test alert", move || store.show_test_alert())
                    .tooltip("Show a local sample alert (never sent to the phone)"),
            ],
        );
    }

    /// Alerting and quiet rows (labelled samples in a demo run without a phone).
    fn sections(&self) -> (Vec<NotificationItem>, Vec<NotificationItem>) {
        let (a, q) = self.store.sections();
        if self.demo && a.is_empty() && q.is_empty() {
            let items = notifications::sample_items(policy::now_ms());
            return policy::split_sections(items, notifications::is_quiet, |i| i.post_time_ms, |i| i.key.clone());
        }
        (a, q)
    }

    fn render(self: &Rc<Self>) {
        let link = self.link.get();
        let (alerting, quiet) = self.sections();
        let history = self.store.history();
        // An alert that is gone takes its draft with it.
        {
            let here = |k: &String| alerting.iter().chain(&quiet).any(|i| i.key == *k);
            self.drafts.borrow_mut().retain(|k, _| here(k));
            self.reply_open.borrow_mut().retain(here);
        }
        let known = !alerting.is_empty() || !quiet.is_empty() || !history.is_empty();
        let offline = match link {
            Link::Live => false,
            Link::Starting | Link::Unpaired => true,
            // The last known alerts stay readable, and say so.
            Link::Waiting | Link::Offline => !known,
        };
        self.offline.update(link);
        self.offline.root.set_visible(offline);
        for w in [self.controls.upcast_ref::<gtk::Widget>(), self.tabs_row.upcast_ref(), self.notices.upcast_ref(), self.list.upcast_ref()] {
            w.set_visible(!offline);
        }
        self.clear_all.set_visible(!offline);
        self.more.set_visible(!offline);
        let phone = if self.demo { crate::design::demo::DEVICE_NAME.to_owned() } else { self.ctx.state.with(|d| d.phone_name()) };
        if offline {
            self.set_note("");
            self.ctx.clear_page_actions(Section::Alerts);
            self.title.set_text("Alerts");
            // The view below says what is missing and what helps.
            self.meta.set_text(match link {
                Link::Starting => "",
                Link::Unpaired => "No phone paired",
                Link::Waiting => "Reconnecting",
                _ => "Not connected",
            });
            self.subtitle.set_visible(false);
            for w in [&self.quiet, &self.earlier, &self.empty] {
                w.set_visible(false);
            }
            return;
        }
        let live = link == Link::Live;
        let clearable = live && alerting.iter().any(|i| !i.is_ongoing);
        let tab = self.tab.get();
        self.render_controls();
        self.publish_bar(live, self.ctx.settings.borrow().floating_alerts, clearable);

        let muted = self.store.muted();
        let query = self.search.text().to_string();
        let old: Vec<NotificationItem> = history.iter().map(|e| e.item.clone()).collect();
        let present: Vec<NotificationItem> = match tab {
            Tab::Live => alerting.iter().chain(&quiet).cloned().collect(),
            Tab::Earlier => old,
        };
        self.render_filter(&present, alerting.len(), history.len());

        // Header.
        self.title.set_text(&match alerting.len() {
            0 => "No alerts".to_owned(),
            1 => "1 alert".to_owned(),
            n => format!("{n} alerts"),
        });
        self.meta.set_text(&match link {
            _ if self.demo => format!("{phone} · demo data, not real alerts"),
            Link::Waiting => format!("{phone} · reconnecting"),
            Link::Offline => format!("{phone} · not connected"),
            _ => format!("{phone} · live"),
        });
        let summary = summary_line(alerting.len(), quiet.len(), apps_of(&alerting).len(), live);
        self.subtitle.set_text(&if !self.demo && live && self.store.listener_bound() != Some(true) {
            // "Waiting for the phone", or why its listener is silent.
            self.store.status_line()
        } else {
            summary.clone()
        });
        self.subtitle.set_visible(true);
        self.clear_all.set_sensitive(clearable);
        self.set_note(&summary);

        self.render_notices(link);
        let now = policy::now_ms();
        let mut used: HashSet<String> = HashSet::new();
        let look = |show_app| RowLook { live: live && tab == Tab::Live, show_app };
        match tab {
            Tab::Live => {
                let shown: Vec<NotificationItem> = alerting.iter().filter(|i| self.visible(i, &query)).cloned().collect();
                let hushed: Vec<NotificationItem> = quiet.iter().filter(|i| self.visible(i, &query)).cloned().collect();
                let sections: Vec<gtk::Widget> = group_by_app(&shown)
                    .iter()
                    .map(|(pkg, items)| self.section(pkg, items, muted.contains(pkg), look(false), now, &mut used))
                    .collect();
                sync_children(&self.list, &sections);
                let rows: Vec<gtk::Widget> =
                    hushed.iter().map(|i| self.row(i, None, look(true), now, &mut used).upcast()).collect();
                sync_children(&self.quiet_rows, &rows);
                self.quiet.set_visible(!hushed.is_empty());
                self.quiet_title.set_text(&format!("Silent and ongoing · {}", hushed.len()));
                self.render_quiet_head();
                self.earlier.set_visible(false);
                self.show_empty(&query, shown.is_empty() && hushed.is_empty());
            }
            Tab::Earlier => {
                let rows: Vec<gtk::Widget> = history
                    .iter()
                    .filter(|e| self.visible(&e.item, &query))
                    .map(|e| self.row(&e.item, Some(e.removed_ms), look(true), now, &mut used).upcast())
                    .collect();
                sync_children(&self.list, &[]);
                sync_children(&self.earlier_rows, &rows);
                self.quiet.set_visible(false);
                self.earlier.set_visible(!rows.is_empty());
                self.show_empty(&query, rows.is_empty());
            }
        }
        self.rows.borrow_mut().retain(|k, _| used.contains(k));
        self.groups.borrow_mut().retain(|_, g| g.root.parent().is_some());
    }

    fn set_note(&self, note: &str) {
        if *self.note.borrow() != note {
            self.ctx.set_page_note(Section::Alerts, Some(note));
            self.note.replace(note.to_owned());
        }
    }

    fn render_controls(&self) {
        let (floating, hide) = {
            let s = self.ctx.settings.borrow();
            (s.floating_alerts, s.hide_sensitive_apps)
        };
        self.syncing.set(true);
        self.banners.set_active(floating);
        self.sensitive.set_active(hide);
        // Only once the phone said what it is: a switch that guesses would lie.
        self.phone_dnd.set_visible(self.dnd.get().is_some() && home::adb_available(&self.ctx));
        if let Some(on) = self.dnd.get().filter(|_| self.phone_dnd.is_sensitive()) {
            self.phone_dnd.set_active(on);
        }
        self.syncing.set(false);
    }

    /// The tabs' counts and the app filter, which follows the apps present.
    fn render_filter(&self, items: &[NotificationItem], alerting: usize, earlier: usize) {
        let count = |name: &str, n: usize| if n == 0 { name.to_owned() } else { format!("{name} · {n}") };
        self.tab_live.set_label(&count("On phone", alerting));
        self.tab_earlier.set_label(&count("Earlier", earlier));
        let mut apps = apps_of(items);
        apps.sort_by_key(|(_, n)| n.to_lowercase());
        // The chosen app left the list: widen again instead of showing nothing.
        let gone = self.app_filter.borrow().as_ref().is_some_and(|f| !apps.iter().any(|(p, _)| p == f));
        if gone {
            self.app_filter.replace(None);
        }
        let chosen = self.app_filter.borrow().clone();
        let at = chosen.and_then(|c| apps.iter().position(|(p, _)| *p == c)).map_or(0, |i| i + 1);
        self.syncing.set(true);
        if *self.filter_apps.borrow() != apps {
            let names: Vec<String> =
                std::iter::once("All apps".to_owned()).chain(apps.iter().map(|(_, n)| short_name(n))).collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            self.filter.set_model(Some(&gtk::StringList::new(&refs)));
            self.filter_apps.replace(apps);
        }
        let at = u32::try_from(at).unwrap_or(0);
        if self.filter.selected() != at {
            self.filter.set_selected(at);
        }
        self.syncing.set(false);
    }

    fn render_quiet_head(&self) {
        // A search looks inside too, so its matches are never behind a closed lid.
        let open = self.quiet_open.get() || !self.search.text().trim().is_empty() || self.app_filter.borrow().is_some();
        self.quiet_reveal.set_reveal_child(open);
        icon::set_symbol(&self.quiet_chevron, if open { "expand_less" } else { "expand_more" });
        set_accessible_label(&self.quiet_head, if open { "Hide silent and ongoing" } else { "Show silent and ongoing" }, false);
    }

    fn render_notices(self: &Rc<Self>, link: Link) {
        use std::hash::{Hash, Hasher};
        let access = if self.demo || link != Link::Live {
            Access::Fine
        } else {
            let granted = self.ctx.state.with(|d| d.permissions.map(|p| p.notification_listener_granted));
            access_of(self.store.listener_bound(), granted)
        };
        let stale = match link {
            Link::Live if access == Access::Fine => self.store.stale_banner(),
            Link::Offline => Some("These alerts are from before the phone disconnected.".to_owned()),
            _ => None,
        };
        let error = self.store.last_error();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (access as u8, &stale, &error).hash(&mut h);
        let sig = h.finish();
        if self.notice_sig.replace(sig) == sig {
            return;
        }
        while let Some(c) = self.notices.first_child() {
            self.notices.remove(&c);
        }
        match access {
            Access::Missing => self.notices.append(&access_card()),
            Access::NotRunning => self.notices.append(&notice(
                "info",
                "Notification access is on, but Android has not started Conduit's listener. On the phone, turn the access off and on again.",
                false,
                None,
            )),
            Access::Fine => {}
        }
        if let Some(s) = stale {
            self.notices.append(&notice(sym::LINK_OFF, &s, false, None));
        }
        if let Some(e) = error {
            let close = icon_btn(sym::CLOSE, "Dismiss this message", false);
            let store = Rc::clone(&self.store);
            close.connect_clicked(move |_| store.clear_error());
            self.notices.append(&notice("error", &e, true, Some(&close)));
        }
    }

    fn visible(&self, item: &NotificationItem, query: &str) -> bool {
        let app_ok = self.app_filter.borrow().as_ref().is_none_or(|p| *p == item.package);
        app_ok && matches_search(item, query)
    }

    fn show_empty(self: &Rc<Self>, query: &str, nothing: bool) {
        // With a notice on screen (access missing, an error) the notice is the message.
        let filtered = !query.trim().is_empty() || self.app_filter.borrow().is_some();
        let show = nothing && (filtered || self.notices.first_child().is_none());
        self.empty.set_visible(show);
        if !show {
            return;
        }
        let (symbol, title, text) = if filtered {
            (sym::SEARCH, "No matches", "Nothing here matches this search or app.")
        } else if self.tab.get() == Tab::Earlier {
            (
                "history",
                "Nothing earlier",
                "Notifications you dismiss or clear, or that leave the phone, are kept here until Conduit quits. Nothing is written to disk.",
            )
        } else {
            (
                sym::CHECK,
                "You're all caught up",
                "New phone notifications appear here and, unless paused, as banners on this computer.",
            )
        };
        let sig = (title.to_owned(), text.to_owned());
        if self.empty_sig.replace(sig.clone()) == sig {
            return;
        }
        while let Some(c) = self.empty.first_child() {
            self.empty.remove(&c);
        }
        let weak = Rc::downgrade(self);
        let action = if filtered {
            let b = pill("Show everything", false);
            b.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.search.set_text("");
                    p.filter.set_selected(0);
                }
            });
            Some(b)
        } else if self.tab.get() == Tab::Live {
            let b = pill("Send a test alert", false);
            b.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.store.show_test_alert();
                }
            });
            Some(b)
        } else {
            None
        };
        self.empty.append(&empty_state(symbol, title, text, action.as_ref()));
    }

    /// The section of one app, updated in place.
    fn section(
        self: &Rc<Self>,
        package: &str,
        items: &[NotificationItem],
        muted: bool,
        look: RowLook,
        now: i64,
        used: &mut HashSet<String>,
    ) -> gtk::Widget {
        let rows: Vec<gtk::Widget> = items.iter().map(|i| self.row(i, None, look, now, used).upcast()).collect();
        let name = items.first().map(|i| notifications::app_name(i).to_owned()).unwrap_or_default();
        let mut groups = self.groups.borrow_mut();
        let g = groups.entry(package.to_owned()).or_insert_with(|| self.new_group(package, &name));
        let has_icon = self.store.app_icon(package).is_some();
        if g.has_icon.replace(has_icon) != has_icon || g.avatar.first_child().is_none() {
            while let Some(c) = g.avatar.first_child() {
                g.avatar.remove(&c);
            }
            g.avatar.append(&app_avatar(Some(&self.store), package, &name, 28));
        }
        g.count.set_text(&items.len().to_string());
        g.muted.set_visible(muted);
        let local = items.iter().all(|i| notifications::is_local_key(&i.key));
        g.mute.set_visible(!local && conduit_scrcpy::names::is_valid_package(package));
        if g.is_muted.replace(muted) != muted {
            if let Some(i) = g.mute.child() {
                icon::set_symbol(&i, if muted { sym::ALERTS_OFF } else { sym::ALERTS });
            }
            set_accessible_label(&g.mute, mute_label(muted), true);
        }
        g.clear.set_visible(look.live && items.iter().filter(|i| !i.is_ongoing).count() > 1);
        g.clear.set_sensitive(true);
        sync_children(&g.rows, &rows);
        g.root.clone().upcast()
    }

    fn new_group(self: &Rc<Self>, package: &str, name: &str) -> Group {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("nf-card");
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        head.add_css_class("nf-group-head");
        let avatar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        avatar.set_valign(gtk::Align::Center);
        avatar.set_size_request(28, 28);
        head.append(&avatar);
        let t = label(name, &["nf-app"]);
        t.set_ellipsize(gtk::pango::EllipsizeMode::End);
        head.append(&t);
        let count = label("", &["nf-count", "numeric"]);
        count.set_xalign(0.5);
        count.set_valign(gtk::Align::Center);
        head.append(&count);
        let muted = label("Banners muted", &["nf-muted-tag"]);
        muted.set_valign(gtk::Align::Center);
        head.append(&muted);
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        head.append(&spacer);
        let clear = gtk::Button::with_label("Clear");
        clear.add_css_class("flat");
        clear.add_css_class("nf-small");
        clear.set_valign(gtk::Align::Center);
        set_accessible_label(&clear, &format!("Dismiss every {name} notification on the phone"), true);
        let store = Rc::clone(&self.store);
        let pkg = package.to_owned();
        clear.connect_clicked(move |b| {
            b.set_sensitive(false);
            store.dismiss_app(&pkg);
        });
        let mute = icon_btn(sym::ALERTS, mute_label(false), false);
        mute.add_css_class("nf-icon-btn");
        let is_muted = Rc::new(Cell::new(false));
        let (store, pkg, state) = (Rc::clone(&self.store), package.to_owned(), Rc::clone(&is_muted));
        let (ctx, app) = (self.ctx.clone(), name.to_owned());
        mute.connect_clicked(move |_| {
            let mute = !state.get();
            store.set_muted(&pkg, mute);
            ctx.toast(&format!("{app}: banners {}", if mute { "muted" } else { "on" }));
        });
        head.append(&mute);
        head.append(&clear);
        root.append(&head);
        let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&rows);
        root.set_accessible_role(gtk::AccessibleRole::Group);
        root.update_property(&[gtk::accessible::Property::Label(name)]);
        Group { root, avatar, has_icon: Cell::new(false), count, muted, mute, is_muted, clear, rows }
    }

    fn row_sig(&self, item: &NotificationItem, look: RowLook) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&item.app_label, &item.title, &item.text, &item.otp, item.redacted, item.is_ongoing, look).hash(&mut h);
        for a in &item.actions {
            (a.index, &a.title, a.has_reply).hash(&mut h);
        }
        self.sending.borrow().contains(&item.key).hash(&mut h);
        (look.show_app && self.store.app_icon(&item.package).is_some()).hash(&mut h);
        h.finish()
    }

    /// The widget of one alert: the existing one when nothing it shows has changed.
    fn row(
        self: &Rc<Self>,
        item: &NotificationItem,
        removed_ms: Option<i64>,
        look: RowLook,
        now: i64,
        used: &mut HashSet<String>,
    ) -> gtk::Box {
        let id = if removed_ms.is_some() { format!("old:{}", item.key) } else { item.key.clone() };
        used.insert(id.clone());
        let sig = self.row_sig(item, look);
        let typing = self.typing.borrow().as_deref() == Some(item.key.as_str());
        if let Some(r) = self.rows.borrow_mut().get_mut(&id) {
            if r.sig == sig || typing {
                r.post_ms = item.post_time_ms;
                r.removed_ms = removed_ms;
                r.age.set_text(&age_line(r.removed_ms, r.post_ms, now));
                return r.root.clone();
            }
        }
        let (root, age) = self.alert_row(item, look);
        age.set_text(&age_line(removed_ms, item.post_time_ms, now));
        self.rows.borrow_mut().insert(id, Row { root: root.clone(), age, removed_ms, post_ms: item.post_time_ms, sig });
        root
    }

    fn alert_row(self: &Rc<Self>, item: &NotificationItem, look: RowLook) -> (gtk::Box, gtk::Label) {
        let row = gtk::Box::new(gtk::Orientation::Vertical, 6);
        row.add_css_class("nf-row");
        let app = notifications::app_name(item);
        let code = otp_for(item);
        let untitled = item.redacted || item.title.trim().is_empty();
        let title_text = match (&code, untitled) {
            (_, true) => app.to_owned(),
            (Some(c), _) => notifications::mask_code_in(&item.title, c),
            (None, _) => item.title.clone(),
        };
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        if look.show_app {
            top.append(&app_avatar(Some(&self.store), &item.package, app, 22));
        }
        let title = label(&title_text, &["nf-row-title"]);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        top.append(&title);
        if look.show_app && title_text != app {
            let a = label(app, &["nf-age"]);
            a.set_ellipsize(gtk::pango::EllipsizeMode::End);
            top.append(&a);
        }
        let age = label("", &["nf-age", "dim-label", "numeric"]);
        age.set_valign(gtk::Align::Center);
        age.set_hexpand(true);
        age.set_halign(gtk::Align::End);
        top.append(&age);
        if look.live && !item.is_ongoing {
            let x = icon_btn(sym::CLOSE, "Dismiss on the phone", false);
            x.add_css_class("nf-icon-btn");
            x.add_css_class("nf-dismiss");
            let store = Rc::clone(&self.store);
            let key = item.key.clone();
            x.connect_clicked(move |b| {
                b.set_sensitive(false);
                store.dismiss(&key);
                // Refused by the phone: the button must work again.
                let b = b.downgrade();
                glib::timeout_add_local_once(std::time::Duration::from_secs(4), move || {
                    if let Some(b) = b.upgrade() {
                        b.set_sensitive(true);
                    }
                });
            });
            top.append(&x);
        }
        row.append(&top);

        let body = if item.redacted {
            "Content hidden: this app is treated as sensitive (Hide sensitive).".to_owned()
        } else {
            match &code {
                Some(c) => notifications::mask_code_in(&item.text, c),
                None => item.text.clone(),
            }
        };
        if !body.trim().is_empty() {
            let b = wrapped(&body, &["nf-row-body"]);
            b.set_lines(4);
            b.set_ellipsize(gtk::pango::EllipsizeMode::End);
            row.append(&b);
        }

        // Code, actions and reply. The line wraps: Android action names can be long.
        let bar = gtk::FlowBox::new();
        bar.add_css_class("nf-actions");
        bar.set_selection_mode(gtk::SelectionMode::None);
        bar.set_max_children_per_line(6);
        bar.set_column_spacing(6);
        bar.set_row_spacing(6);
        bar.set_halign(gtk::Align::Start);
        let add = |w: &gtk::Widget| {
            bar.append(w);
            if let Some(c) = w.parent() {
                c.set_focusable(false);
            }
        };
        if let Some(c) = &code {
            let chip = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            chip.add_css_class("nf-code");
            chip.set_valign(gtk::Align::Center);
            chip.append(&icon::icon(sym::SHIELD, 16, true));
            chip.append(&label(&notifications::mask_code(c), &["nf-code-text", "numeric"]));
            add(chip.upcast_ref());
            let copy = pill("Copy code", true);
            let store = Rc::clone(&self.store);
            let code = c.clone();
            copy.connect_clicked(move |b| {
                store.copy_code(&code);
                b.set_label("Copied");
                let b = b.downgrade();
                glib::timeout_add_local_once(std::time::Duration::from_secs(2), move || {
                    if let Some(b) = b.upgrade() {
                        b.set_label("Copy code");
                    }
                });
            });
            set_accessible_label(&copy, "Copy the one-time code (never synced to the phone)", true);
            add(copy.upcast_ref());
        }
        let mut reply: Option<gtk::Revealer> = None;
        if look.live && !item.redacted {
            for a in item.actions.iter().filter(|a| !a.has_reply && !a.title.trim().is_empty()).take(3) {
                let b = pill(&a.title, false);
                let store = Rc::clone(&self.store);
                let key = item.key.clone();
                let index = a.index;
                let ctx = self.ctx.clone();
                let title = a.title.clone();
                b.connect_clicked(move |_| {
                    store.invoke(&key, index);
                    if !notifications::is_local_key(&key) {
                        ctx.toast(&format!("“{title}” sent to the phone"));
                    }
                });
                add(b.upcast_ref());
            }
            if item.actions.iter().any(|a| a.has_reply) {
                let open = self.reply_open.borrow().contains(&item.key);
                let rb = gtk::ToggleButton::with_label("Reply");
                rb.add_css_class("pill");
                rb.add_css_class("nf-pill");
                rb.set_active(open);
                add(rb.upcast_ref());
                let (rev, entry) = self.reply_box(item);
                rev.set_reveal_child(open);
                let weak = Rc::downgrade(self);
                let key = item.key.clone();
                let rev2 = rev.clone();
                rb.connect_toggled(move |b| {
                    let Some(p) = weak.upgrade() else { return };
                    let on = b.is_active();
                    rev2.set_reveal_child(on);
                    if on {
                        p.reply_open.borrow_mut().insert(key.clone());
                        entry.grab_focus();
                    } else {
                        p.reply_open.borrow_mut().remove(&key);
                    }
                });
                reply = Some(rev);
            }
        }
        if bar.first_child().is_some() {
            row.append(&bar);
        }
        if let Some(rev) = reply {
            row.append(&rev);
        }
        row.set_accessible_role(gtk::AccessibleRole::Group);
        set_accessible_label(&row, &format!("{app}, {title_text}"), false);
        (row, age)
    }

    fn reply_box(self: &Rc<Self>, item: &NotificationItem) -> (gtk::Revealer, gtk::Entry) {
        let rev = gtk::Revealer::new();
        rev.set_transition_type(gtk::RevealerTransitionType::SlideDown);
        rev.set_transition_duration(160);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        line.set_margin_top(4);
        let entry = gtk::Entry::new();
        entry.set_hexpand(true);
        entry.add_css_class("nf-reply");
        entry.set_placeholder_text(Some(&format!("Reply to {}", notifications::app_name(item))));
        entry.set_max_length(4096);
        if let Some(d) = self.drafts.borrow().get(&item.key) {
            entry.set_text(d);
        }
        let sending = self.sending.borrow().contains(&item.key);
        entry.set_sensitive(!sending);
        let send = gtk::Button::new();
        send.set_child(Some(&icon::icon(sym::SEND, 18, true)));
        send.add_css_class("cg-ibtn");
        send.add_css_class("cg-accent-fill");
        send.add_css_class("nf-icon-btn");
        send.set_valign(gtk::Align::Center);
        set_accessible_label(&send, "Send reply", true);
        send.set_sensitive(!sending && !entry.text().trim().is_empty());
        line.append(&entry);
        if sending {
            let sp = gtk::Spinner::new();
            sp.start();
            line.append(&sp);
        }
        line.append(&send);
        rev.set_child(Some(&line));
        {
            let weak = Rc::downgrade(self);
            let key = item.key.clone();
            let send = send.clone();
            entry.connect_changed(move |e| {
                let t = e.text().to_string();
                send.set_sensitive(!t.trim().is_empty());
                if let Some(p) = weak.upgrade() {
                    if t.is_empty() {
                        p.drafts.borrow_mut().remove(&key);
                    } else {
                        p.drafts.borrow_mut().insert(key.clone(), t);
                    }
                }
            });
        }
        {
            // While typing, this row waits with its updates until focus leaves the entry.
            let focus = gtk::EventControllerFocus::new();
            let weak = Rc::downgrade(self);
            let key = item.key.clone();
            focus.connect_enter(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.typing.replace(Some(key.clone()));
                }
            });
            let weak = Rc::downgrade(self);
            focus.connect_leave(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.typing.replace(None);
                    p.schedule();
                }
            });
            entry.add_controller(focus);
        }
        let submit: Rc<dyn Fn()> = {
            let weak = Rc::downgrade(self);
            let key = item.key.clone();
            let entry = entry.clone();
            Rc::new(move || {
                let Some(p) = weak.upgrade() else { return };
                let text = entry.text().to_string();
                if text.trim().is_empty() || p.sending.borrow().contains(&key) {
                    return;
                }
                p.sending.borrow_mut().insert(key.clone());
                let weak = Rc::downgrade(&p);
                let key2 = key.clone();
                p.store.reply(&key, text, move |ok| {
                    let Some(p) = weak.upgrade() else { return };
                    p.sending.borrow_mut().remove(&key2);
                    if ok {
                        p.drafts.borrow_mut().remove(&key2);
                        p.reply_open.borrow_mut().remove(&key2);
                        if !notifications::is_local_key(&key2) {
                            p.ctx.toast("Reply sent");
                        }
                    }
                    p.typing.replace(None);
                    p.schedule();
                });
                // Show the spinner (the entry is rebuilt insensitive).
                p.typing.replace(None);
                p.schedule();
            })
        };
        {
            let submit = Rc::clone(&submit);
            entry.connect_activate(move |_| submit());
        }
        send.connect_clicked(move |_| submit());
        (rev, entry)
    }

    // MARK: Phone Do Not Disturb (adb)

    fn read_phone_dnd(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        read_dnd(&self.ctx, move |on| {
            if let Some(p) = weak.upgrade() {
                p.dnd.set(on);
                p.schedule();
            }
        });
    }

    fn toggle_phone_dnd(self: &Rc<Self>, want: bool) {
        let show = |p: &Page, on: bool| {
            p.syncing.set(true);
            p.phone_dnd.set_active(on);
            p.syncing.set(false);
        };
        let weak = Rc::downgrade(self);
        self.phone_dnd.set_sensitive(false);
        let asked = toggle_dnd(&self.ctx, move |state| {
            let Some(p) = weak.upgrade() else { return };
            p.phone_dnd.set_sensitive(true);
            p.dnd.set(state);
            if let Some(on) = state {
                show(&p, on);
            }
        });
        if !asked {
            self.phone_dnd.set_sensitive(true);
            show(self, !want);
        }
    }
}

/// The phone's Do Not Disturb, `None` when it did not say. `done` never runs without adb.
pub(crate) fn read_dnd(ctx: &Ctx, done: impl FnOnce(Option<bool>) + 'static) {
    let Some((_, q, serial)) = home::adb_target(ctx, false) else { return };
    ctx.hub.spawn(async move { q.system_state(&serial).await }, move |r| {
        if let Ok(s) = r {
            done(s.do_not_disturb);
        }
    });
}

/// Switches the phone's Do Not Disturb and says how it went; `done` gets what the phone has now.
/// `false`: there is no way to ask the phone (the user was told).
pub(crate) fn toggle_dnd(ctx: &Ctx, done: impl FnOnce(Option<bool>) + 'static) -> bool {
    let Some((s, q, serial)) = home::adb_target(ctx, true) else {
        ctx.toast("Phone Do Not Disturb needs USB or the wireless adb bridge (Mirror over Wi-Fi)");
        return false;
    };
    let link = s.pcmode.link_context(&serial);
    let c = ctx.clone();
    ctx.hub.spawn(
        async move {
            let r = q.toggle_system(&serial, SystemToggle::DoNotDisturb, link).await;
            let state = q.system_state(&serial).await.ok().and_then(|s| s.do_not_disturb);
            (r, state)
        },
        move |(r, state)| {
            match r {
                Ok(m) => c.toast(&m.title),
                Err(e) => c.toast(&format!("Do Not Disturb not changed: {}", crate::scrcpy_ui::tasks::error_text(&e))),
            }
            done(state);
        },
    );
    true
}

fn empty_state(symbol: &str, title: &str, body: &str, action: Option<&gtk::Button>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 10);
    b.add_css_class("nf-empty");
    let orb = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    orb.add_css_class("nf-empty-orb");
    orb.set_halign(gtk::Align::Center);
    orb.set_size_request(64, 64);
    let ic = icon::icon(symbol, 28, false);
    ic.set_hexpand(true);
    orb.append(&ic);
    b.append(&orb);
    let t = gtk::Label::new(Some(title));
    t.add_css_class("nf-empty-title");
    t.set_accessible_role(gtk::AccessibleRole::Heading);
    b.append(&t);
    let p = gtk::Label::new(Some(body));
    p.add_css_class("dim-label");
    p.set_wrap(true);
    p.set_justify(gtk::Justification::Center);
    p.set_max_width_chars(56);
    b.append(&p);
    if let Some(a) = action {
        a.set_halign(gtk::Align::Center);
        a.set_margin_top(6);
        b.append(a);
    }
    b
}

/// An app name for the filter button, which must not push the search field away.
fn short_name(name: &str) -> String {
    if name.chars().count() <= 22 {
        return name.to_owned();
    }
    let head: String = name.chars().take(21).collect();
    format!("{}…", head.trim_end())
}

/// A line about the page itself (missing access, an error), with an optional button.
pub(crate) fn notice(symbol: &str, line: &str, error: bool, trailing: Option<&gtk::Button>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    b.add_css_class("nf-notice");
    if error {
        b.add_css_class("nf-error");
    }
    let ic = icon::icon(symbol, 18, false);
    ic.set_valign(gtk::Align::Center);
    b.append(&ic);
    let l = wrapped(line, &[]);
    l.set_hexpand(true);
    b.append(&l);
    if let Some(t) = trailing {
        t.add_css_class("nf-icon-btn");
        b.append(t);
    }
    b
}

/// How notification access is turned on, including Android 15/16 Restricted Settings.
pub(crate) const ACCESS_STEPS: [(&str, &str); 4] = [
    (
        "1",
        "On the phone open Settings › Apps › Special app access › Notification access (on vivo / OriginOS: search Settings for “Notification access”).",
    ),
    ("2", "Turn on Conduit and confirm."),
    (
        "3",
        "Switch greyed out? On Android 15 and 16 it is a Restricted Setting: open Settings › Apps › Conduit, tap ⋮ › Allow restricted settings, confirm, then repeat step 1.",
    ),
    ("4", "This card disappears as soon as the phone reports access is on."),
];

/// Notification access is off: the exact steps, including Android 15/16 Restricted Settings.
fn access_card() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 10);
    b.add_css_class("nf-card");
    b.add_css_class("nf-access");
    b.set_accessible_role(gtk::AccessibleRole::Group);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    head.append(&icon::icon(sym::ALERTS_OFF, 22, true));
    let t = wrapped("Notification access is off on the phone", &["nf-app"]);
    t.set_accessible_role(gtk::AccessibleRole::Heading);
    t.set_hexpand(true);
    head.append(&t);
    b.append(&head);
    b.append(&wrapped(
        "Conduit's listener on the phone needs it before any notification can reach this computer.",
        &["dim-label"],
    ));
    for (n, line) in ACCESS_STEPS {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let num = gtk::Label::new(Some(n));
        num.add_css_class("nf-step");
        num.set_valign(gtk::Align::Start);
        num.set_size_request(24, 24);
        row.append(&num);
        let l = wrapped(line, &[]);
        l.set_hexpand(true);
        row.append(&l);
        b.append(&row);
    }
    b.append(&wrapped(
        "Conduit can't flip this switch for you; Android only allows it on the phone.",
        &["dim-label", "nf-small-text"],
    ));
    b
}

/// Local paths of a `GListModel` of `GFile`s (non-native files are skipped).
pub(crate) fn files_of(model: &gio::ListModel) -> Vec<PathBuf> {
    (0..model.n_items())
        .filter_map(|i| model.item(i).and_downcast::<gio::File>())
        .filter_map(|f| f.path())
        .collect()
}

/// Closes `dialog` (its cancel answer) when another phone becomes the active one: a question about
/// one phone must never be answered for the next.
pub(crate) fn one_phone(ctx: &Ctx, dialog: &impl IsA<adw::Dialog>) {
    let dialog = dialog.upcast_ref::<adw::Dialog>();
    let weak = dialog.downgrade();
    let id = ctx.hub.subscribe(move |ev| {
        if let (HubEvent::PhoneChanged, Some(d)) = (ev, weak.upgrade()) {
            d.force_close();
        }
    });
    let (hub, id) = (Rc::clone(&ctx.hub), Cell::new(Some(id)));
    dialog.connect_closed(move |_| {
        if let Some(id) = id.take() {
            hub.unsubscribe(id);
        }
    });
}

/// A destructive confirmation; `yes` runs only on the confirm response, for the phone it was
/// asked about.
pub(crate) fn confirm(ctx: &Ctx, heading: &str, body: &str, verb: &str, yes: impl FnOnce() + 'static) {
    let dialog = adw::AlertDialog::new(Some(heading), Some(body));
    dialog.add_responses(&[("cancel", "Cancel"), ("ok", verb)]);
    dialog.set_response_appearance("ok", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    crate::ui::mac::apps_css::question(&dialog);
    one_phone(ctx, &dialog);
    let window = ctx.window();
    ctx.hub.for_this_phone().when(async move { dialog.choose_future(window.as_ref()).await }, move |r| {
        if r == "ok" {
            yes();
        }
    });
}

/// Page-local styles. Colours are libadwaita's named colours, so they follow the theme.
const CSS: &str = r#"
.nf-card {
  background-color: @cg_card;
  background-image: linear-gradient(160deg, alpha(white, 0.05), transparent 40%);
  color: @cg_ink;
  border-radius: 24px;
  box-shadow: inset 0 1px @cg_rim, inset 0 0 0 1px @cg_rim_soft, 0 14px 36px -16px @cg_shadow;
  padding: 6px 4px;
}
.nf-group-head { padding: 10px 14px 6px 14px; min-height: 36px; }
.nf-app { font-weight: 700; font-size: 14px; }
.nf-count {
  font-size: 12px; font-weight: 600; min-width: 20px; padding: 1px 7px;
  border-radius: 999px; background-color: alpha(currentColor, 0.08);
}
.nf-muted-tag {
  font-size: 11px; font-weight: 600; padding: 1px 8px; border-radius: 999px;
  background-color: alpha(@warning_color, 0.16); color: @warning_color;
}
.nf-row { padding: 10px 0 12px 0; margin: 0 14px; transition: background-color 150ms ease-out; }
.nf-row:hover { background-color: alpha(currentColor, 0.03); }
.nf-row-title { font-weight: 600; font-size: 14px; }
.nf-row-body { font-size: 13.5px; opacity: 0.88; }
.nf-age { font-size: 12px; }
.nf-row + .nf-row { border-top: 1px solid alpha(@cg_ink, 0.07); }
.nf-actions { margin-top: 2px; }
.nf-actions > flowboxchild { padding: 0; }
button.nf-pill {
  min-height: 34px; padding: 0 16px; font-size: 13px; font-weight: 600; border-radius: 999px;
  background-color: alpha(@cg_ink, 0.08); background-image: none; border: none;
  box-shadow: inset 0 1px @cg_rim_soft; color: @cg_ink;
}
button.nf-pill:hover { background-color: alpha(@cg_ink, 0.13); }
button.nf-pill.destructive-action { background-color: alpha(@cg_error, 0.14); color: @cg_error; }
button.nf-pill.suggested-action { background-color: @cg_lens_accent; color: @cg_on_accent; }
button.nf-icon-btn, button.cg-ibtn.nf-icon-btn { min-width: 30px; min-height: 30px; padding: 0; }
button.nf-dismiss { opacity: 0.55; transition: opacity 150ms ease-out; }
.nf-row:hover button.nf-dismiss, button.nf-dismiss:focus { opacity: 1; }
button.nf-small { min-height: 28px; padding: 0 10px; font-size: 13px; }
.nf-code {
  padding: 4px 12px; border-radius: 999px;
  background-color: alpha(@accent_bg_color, 0.12); color: @accent_color;
}
.nf-code-text { font-weight: 700; letter-spacing: 2px; }
entry.nf-reply { min-height: 34px; border-radius: 999px; padding: 0 14px; }
.nf-notice { padding: 10px 14px; border-radius: 12px; background-color: alpha(@accent_bg_color, 0.10); }
.nf-notice.nf-error { background-color: alpha(@error_color, 0.12); color: @error_color; }
.nf-access { padding: 16px 18px; }
.nf-step {
  min-width: 24px; min-height: 24px; border-radius: 999px; font-size: 12px; font-weight: 700;
  background-color: alpha(@accent_bg_color, 0.16); color: @accent_color;
}
.nf-small-text { font-size: 12px; }
.nf-empty { padding: 40px 24px; }
.nf-empty-orb {
  min-width: 64px; min-height: 64px; border-radius: 999px;
  background-color: alpha(@accent_bg_color, 0.12); color: @accent_color;
}
.nf-empty-title { font-size: 18px; font-weight: 700; }
button.nf-chip {
  min-height: 36px; padding: 0 14px; border-radius: 999px; font-size: 13px; font-weight: 600;
  background-color: alpha(@cg_ink, 0.07); background-image: none; border: none;
  box-shadow: inset 0 1px @cg_rim_soft; color: @cg_ink;
}
button.nf-chip:hover { background-color: alpha(@cg_ink, 0.12); }
button.nf-chip:checked { background-color: @cg_accent_soft; color: @cg_accent_soft_ink; box-shadow: inset 0 0 0 1px @cg_accent_line; }
.nf-filter > button {
  min-height: 44px; border-radius: 999px; padding: 0 16px;
  background-color: @cg_card; background-image: none; border: none;
  box-shadow: inset 0 1px @cg_rim, inset 0 0 0 1px @cg_rim_soft; color: @cg_ink;
}
entry.nf-search, .nf-search {
  min-height: 44px; border-radius: 999px; padding: 0 16px;
  background-color: @cg_card; border: none;
  box-shadow: inset 0 1px @cg_rim, inset 0 0 0 1px @cg_rim_soft; color: @cg_ink;
}
.nf-tabs {
  padding: 4px; border-radius: 999px;
  background-color: alpha(@cg_ink, 0.055);
  box-shadow: inset 0 1px 2px @cg_shade, 0 0 0 1px @cg_rim_soft;
}
.nf-tabs > button {
  min-height: 34px; padding: 0 16px; font-weight: 600; border-radius: 999px;
  background-color: transparent; background-image: none; border: none; box-shadow: none; color: @cg_ink_muted;
}
.nf-tabs > button:hover { color: @cg_ink; }
.nf-tabs > button:checked {
  background-color: @cg_card_inner; color: @cg_ink_strong;
  box-shadow: inset 0 1px @cg_rim, 0 2px 8px -3px @cg_shadow;
}
button.nf-pill:checked { background-color: @cg_accent_soft; color: @cg_accent_soft_ink; }
.nf-search:focus-within { box-shadow: inset 0 0 0 2px @cg_lens_accent; outline: none; }
button.nf-pill:focus-visible, button.nf-small:focus-visible, button.nf-chip:focus-visible,
button.nf-quiet-head:focus-visible, .nf-tabs > button:focus-visible, .nf-filter > button:focus-visible {
  outline: 2px solid @cg_lens_accent; outline-offset: 1px;
}
.nf-drop {
  margin: 10px; border-radius: 24px; border: 2px dashed @cg_lens_accent; background-color: alpha(@cg_solid, 0.72);
  color: @cg_ink_strong; font-size: 18px; font-weight: 600;
}
button.nf-quiet-head { padding: 10px 14px; border-radius: 16px; }
.nf-avatar { border-radius: 999px; font-weight: 700; font-size: 14px; color: white; }
.nf-avatar.nf-avatar-small { font-size: 11px; }
.nf-avatar-icon { border-radius: 8px; }
.nf-hue-0 { background-color: #3584e4; }
.nf-hue-1 { background-color: #2190a4; }
.nf-hue-2 { background-color: #3a944a; }
.nf-hue-3 { background-color: #c88800; }
.nf-hue-4 { background-color: #ed5b00; }
.nf-hue-5 { background-color: #e62d42; }
.nf-hue-6 { background-color: #d56199; }
.nf-hue-7 { background-color: #9141ac; }
"#;

pub(crate) fn install_css() {
    thread_local! {
        static DONE: Cell<bool> = const { Cell::new(false) };
    }
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(key: &str, pkg: &str, app: &str, title: &str, text: &str) -> NotificationItem {
        NotificationItem {
            key: key.into(),
            package: pkg.into(),
            app_label: app.into(),
            post_time_ms: 0,
            is_ongoing: false,
            is_silent: false,
            is_sensitive: false,
            redacted: false,
            title: title.into(),
            text: text.into(),
            otp: None,
            actions: vec![],
        }
    }

    #[test]
    fn groups_keep_first_appearance_order() {
        let items = vec![
            item("1", "a.chat", "Chat", "x", ""),
            item("2", "b.mail", "Mail", "y", ""),
            item("3", "a.chat", "Chat", "z", ""),
        ];
        let g = group_by_app(&items);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].0, "a.chat");
        assert_eq!(g[0].1.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), vec!["1", "3"]);
        assert_eq!(apps_of(&items), vec![("a.chat".into(), "Chat".into()), ("b.mail".into(), "Mail".into())]);
    }

    #[test]
    fn search_matches_app_title_text_but_not_redacted_content() {
        let i = item("1", "com.example.chat", "Chat", "Ana", "Lunch at noon?");
        assert!(matches_search(&i, ""));
        assert!(matches_search(&i, "chat"));
        assert!(matches_search(&i, "ANA"));
        assert!(matches_search(&i, " noon "));
        assert!(!matches_search(&i, "dinner"));
        let mut r = item("2", "com.bank", "Bank", "secret", "secret");
        r.redacted = true;
        assert!(!matches_search(&r, "secret"));
        assert!(matches_search(&r, "bank"));
    }

    #[test]
    fn summary_wording() {
        assert_eq!(summary_line(0, 0, 0, true), "Nothing new");
        assert_eq!(summary_line(1, 0, 1, true), "1 notification");
        assert_eq!(summary_line(5, 2, 3, true), "5 notifications from 3 apps · 2 silent");
        assert_eq!(summary_line(2, 0, 1, false), "2 notifications · not live");
    }

    #[test]
    fn ages_say_when_an_alert_left() {
        assert_eq!(age_line(None, 0, 4 * 60_000), "4 min");
        assert_eq!(age_line(Some(0), 0, 1_000), "left just now");
        assert_eq!(age_line(Some(60_000), 0, 3 * 60_000), "left 2 min ago");
    }

    #[test]
    fn a_short_drop_is_not_offline() {
        assert_eq!(link_of(None, false, None, 0), Link::Starting, "never a false \"no phone\" at startup");
        assert_eq!(link_of(Some(false), false, None, 0), Link::Unpaired);
        assert_eq!(link_of(Some(true), true, None, 0), Link::Live);
        assert_eq!(link_of(Some(true), false, Some(1_000), 1_500), Link::Waiting);
        assert_eq!(link_of(Some(true), false, Some(1_000), 1_000 + LINK_GRACE_MS), Link::Offline);
        assert_eq!(link_of(Some(true), false, None, 0), Link::Offline, "never linked: nothing to wait for");
        assert_eq!(link_of(Some(false), false, Some(1_000), 1_500), Link::Unpaired, "unpaired drops the grace");
    }

    #[test]
    fn connect_is_only_offered_when_it_would_connect() {
        use crate::state::PairedSummary;
        let mut d = StateData {
            paired: Some(Some(PairedSummary { peer_id: "p".into(), name: "Pixel".into(), last_lan_host: None })),
            client_alive: true,
            ..Default::default()
        };
        d.session.state = ConnState::Reconnecting;
        let (title, _, lead) = offline_copy(&d, Link::Offline, "files");
        assert_eq!((title.as_str(), lead), ("Looking for Pixel", NextStep::Wait));
        d.session.state = ConnState::Disconnected;
        let (title, body, lead) = offline_copy(&d, Link::Offline, "files");
        assert_eq!((title.as_str(), lead), ("Pixel is not connected", NextStep::Connect));
        assert!(body.contains("files"));
        assert_eq!(offline_copy(&d, Link::Unpaired, "files").2, NextStep::Pair);
    }

    #[test]
    fn a_listener_that_is_not_running_is_not_missing_access() {
        assert_eq!(access_of(Some(true), Some(true)), Access::Fine);
        assert_eq!(access_of(None, None), Access::Fine);
        assert_eq!(access_of(Some(false), Some(false)), Access::Missing);
        assert_eq!(access_of(Some(false), None), Access::Missing);
        assert_eq!(access_of(Some(false), Some(true)), Access::NotRunning);
    }

    #[test]
    fn avatars_are_stable() {
        assert_eq!(hue_of("com.whatsapp"), hue_of("com.whatsapp"));
        assert!(hue_of("x") < 8);
        assert_eq!(initial_of("whatsApp"), "W");
        assert_eq!(initial_of("  "), "?");
        assert_eq!(initial_of("(1) Mail"), "1");
    }
}
