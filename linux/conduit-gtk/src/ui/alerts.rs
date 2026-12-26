//! Alerts: the phone's notification centre, laid out as in the Mac app (`AlertsView.swift`).
//!
//! Top to bottom: the head with the count, the chips (Floating Alerts, Hide Sensitive, Test Alert,
//! the phone's Do Not Disturb when an adb route exists), honest banners (a stale feed, the last
//! action error), the list with its actions and inline reply, "Ongoing & silent" and "Earlier this
//! session" (memory only) as closed parts under it, and over its end the count and Clear all.
//! What the Mac app does not have stays small: search and the app filter open from the head's
//! round button, Ctrl+F or by typing; its menu groups the list by app; a row's menu mutes or
//! clears its app.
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
use crate::design::widgets::pixel::{self, PageHead, PillButton, Role};
use crate::design::widgets::set_accessible_label;
use crate::features::notifications::{self, otp_for, HistoryEntry, NotificationStore};
use crate::features::transfers::is_private;
use crate::features::{self, policy, Features};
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

/// Every word of the search is in the app's name, its package, the title or the text, whatever the
/// case or accents. A hidden alert is found by its app only.
pub fn matches_search(item: &NotificationItem, query: &str) -> bool {
    let (title, text) = if item.redacted { ("", "") } else { (item.title.as_str(), item.text.as_str()) };
    policy::search_matches(query, &[notifications::app_name(item), &item.package, title, text])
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

/// Icon and word of a chip.
fn chip_child(symbol: &str, text: &str) -> (gtk::Box, gtk::Widget) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let ic = icon::icon(symbol, 16, false);
    row.append(&ic);
    row.append(&gtk::Label::new(Some(text)));
    (row, ic)
}

/// A chip that switches something; its icon is a check mark while on.
fn chip(symbol: &'static str, text: &str) -> gtk::ToggleButton {
    let (row, ic) = chip_child(symbol, text);
    let b = gtk::ToggleButton::builder().child(&row).build();
    b.add_css_class("cg-chip");
    b.connect_toggled(move |b| icon::set_symbol(&ic, if b.is_active() { sym::CHECK } else { symbol }));
    b
}

/// A round "more" button; the menu is only made when it opens.
fn menu_button(name: &str, menu: gio::Menu) -> gtk::MenuButton {
    let b = gtk::MenuButton::new();
    b.add_css_class("nf-more");
    b.set_child(Some(&icon::icon(sym::MORE, 18, false)));
    b.set_valign(gtk::Align::Center);
    b.set_create_popup_func(move |b| {
        if b.popover().is_none() {
            b.set_popover(Some(&gtk::PopoverMenu::from_model(Some(&menu))));
        }
    });
    set_accessible_label(&b, name, true);
    b
}

/// One entry per muted app, which shows its floating alerts again.
fn muted_menu(apps: &[(String, String)]) -> gio::Menu {
    let menu = gio::Menu::new();
    for (package, name) in apps {
        let i = gio::MenuItem::new(Some(&format!("Show Floating Alerts from {name}")), None);
        i.set_action_and_target_value(Some("alerts.mute-app"), Some(&package.to_variant()));
        menu.append_item(&i);
    }
    menu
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
    symbol: String,
    what: &'static str,
    /// The words on screen.
    said: RefCell<(String, String)>,
    actions: gtk::Box,
    pair: gtk::Button,
    code: gtk::Button,
    connect: PillButton,
    settings: gtk::Button,
}

impl OfflineView {
    /// `what` completes "its … show up here".
    pub(crate) fn new(ctx: &Ctx, symbol: &str, what: &'static str) -> OfflineView {
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        actions.set_halign(gtk::Align::Center);
        actions.set_margin_top(6);
        let pair = PillButton::new("qr_code_2", "Pair via QR", Role::Primary).button;
        let code = PillButton::new(sym::KEYBOARD, "Pair via code", Role::Tonal).button;
        let connect = PillButton::new(sym::LINK, "Connect", Role::Primary);
        let settings = PillButton::new("", "Connection settings", Role::Tonal).button;
        let c = ctx.clone();
        pair.connect_clicked(move |_| pairing::present_qr(&c));
        let c = ctx.clone();
        code.connect_clicked(move |_| pairing::present_code(&c));
        let c = ctx.clone();
        connect.button.connect_clicked(move |_| run_step(&c));
        let c = ctx.clone();
        settings.connect_clicked(move |_| crate::ui::settings::show_category(&c, "connection"));
        for b in [&pair, &code, &connect.button, &settings] {
            actions.append(b);
        }
        OfflineView {
            root: gtk::Box::new(gtk::Orientation::Vertical, 0),
            ctx: ctx.clone(),
            symbol: symbol.to_owned(),
            what,
            said: RefCell::default(),
            actions,
            pair,
            code,
            connect,
            settings,
        }
    }

    pub(crate) fn update(&self, link: Link) {
        self.root.set_opacity(if link == Link::Starting { 0.0 } else { 1.0 });
        let (title, body, step) = self.ctx.state.with(|d| offline_copy(d, link, self.what));
        let said = (title, body);
        if *self.said.borrow() != said {
            if let Some(old) = self.root.first_child().and_downcast::<gtk::Box>() {
                old.remove(&self.actions);
                self.root.remove(&old);
            }
            let view = pixel::empty(&self.symbol, &said.0, &said.1);
            view.append(&self.actions);
            self.root.append(&view);
            self.said.replace(said);
        }
        let label = self.ctx.state.with(step_label).filter(|_| step != NextStep::Pair);
        self.pair.set_visible(step == NextStep::Pair);
        self.code.set_visible(step == NextStep::Pair);
        self.connect.button.set_visible(label.is_some());
        if let Some(text) = label {
            self.connect.set(sym::LINK, text, Role::Primary);
        }
        self.settings.set_visible(step != NextStep::Pair);
    }
}

// MARK: Page

/// Settings key: rows of one app stand together.
const BY_APP_KEY: &str = "alerts_by_app";

/// The list's blocks: one with everything, or one per app.
pub fn blocks(items: Vec<NotificationItem>, by_app: bool) -> Vec<(String, Vec<NotificationItem>)> {
    match (items.is_empty(), by_app) {
        (true, _) => Vec::new(),
        (_, true) => group_by_app(&items),
        (_, false) => vec![(String::new(), items)],
    }
}

/// The pill under the list.
pub fn count_line(n: usize, narrow: bool) -> String {
    match (n, narrow) {
        (n, true) => format!("{n} active"),
        (1, _) => "1 active notification".to_owned(),
        (n, _) => format!("{n} active notifications"),
    }
}

/// What stands for an app without a known icon.
pub fn tile_symbol(redacted: bool, code: bool) -> &'static str {
    match (redacted, code) {
        (true, _) => sym::LOCK,
        (_, true) => "security",
        _ => "notifications_active",
    }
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
        // A bound listener proves that access is on, even if the last permissions answer is older.
        (Some(true), _) => Access::Fine,
        (_, Some(false)) => Access::Missing,
        (Some(false), Some(true)) => Access::NotRunning,
        // Not bound and the phone did not say why: missing access is by far the usual reason.
        (Some(false), None) => Access::Missing,
        _ => Access::Fine,
    }
}

/// Where a row stands.
#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum Place {
    Alerts,
    Quiet,
    /// It left the phone this session.
    Earlier,
}

/// How a row is drawn.
#[derive(Clone, Copy, Hash)]
struct RowLook {
    place: Place,
    /// Its buttons reach the phone.
    live: bool,
    narrow: bool,
    /// Banners from this app are off on this computer.
    muted: bool,
    /// The app has more than one alert to clear.
    several: bool,
}

/// One alert on screen.
struct Row {
    root: gtk::Box,
    age: gtk::Label,
    place: Place,
    sig: u64,
    /// Buttons that change their words ("Copied", "Cancel Reply"); their clicks hold them weakly.
    _pills: Vec<Rc<PillButton>>,
}

/// A part of the list that starts closed, as the phone's own "Silent" section.
struct Fold {
    root: gtk::Box,
    head: gtk::Button,
    bar: gtk::Box,
    count: gtk::Label,
    arrow: gtk::Widget,
    reveal: gtk::Revealer,
    rows: gtk::Box,
    open: Cell<bool>,
}

impl Fold {
    fn new(title: &str) -> Fold {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        line.append(&label(title, &["cg-row-title", "cg-ink-muted"]));
        let count = label("", &["px-count", "nf-n", "cg-numeric"]);
        line.append(&count);
        let arrow = icon::icon("expand_more", 18, false);
        line.append(&arrow);
        let head = gtk::Button::new();
        head.add_css_class("px-fold");
        head.set_child(Some(&line));
        set_accessible_label(&head, title, false);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        bar.set_margin_start(4);
        bar.append(&head);
        let rows = pixel::group();
        rows.set_margin_top(10);
        let reveal = gtk::Revealer::new();
        reveal.set_transition_type(gtk::RevealerTransitionType::SlideDown);
        reveal.set_transition_duration(180);
        reveal.set_child(Some(&rows));
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&bar);
        root.append(&reveal);
        Fold { root, head, bar, count, arrow, reveal, rows, open: Cell::new(false) }
    }

    /// Whether rows are needed: not for a part nobody has opened yet.
    fn wants_rows(&self, all: bool) -> bool {
        all || self.open.get() || self.rows.first_child().is_some()
    }

    /// Shows `n` of them; `all` opens it without the user's click (a search looks inside too).
    fn set(&self, n: usize, rows: &[gtk::Widget], all: bool) {
        sync_children(&self.rows, rows);
        pixel::mark_ends(&self.rows);
        self.root.set_visible(n > 0);
        self.count.set_text(&n.to_string());
        let open = self.open.get() || all;
        self.reveal.set_reveal_child(open);
        icon::set_symbol(&self.arrow, if open { "expand_less" } else { "expand_more" });
        self.head.update_state(&[gtk::accessible::State::Expanded(Some(open))]);
    }
}

struct Page {
    ctx: Ctx,
    f: Rc<Features>,
    store: Rc<NotificationStore>,
    demo: bool,
    link: Rc<LinkWatch>,
    /// The package the feed is narrowed to (`None` = all apps).
    app_filter: RefCell<Option<String>>,
    drafts: RefCell<HashMap<String, String>>,
    reply_open: RefCell<HashSet<String>>,
    sending: RefCell<HashSet<String>>,
    /// The alert whose reply entry has focus: its row is left alone.
    typing: RefCell<Option<String>>,
    pending: Cell<bool>,
    syncing: Cell<bool>,
    narrow: Cell<bool>,
    dnd: Cell<Option<bool>>,
    notice_sig: Cell<u64>,
    rows: RefCell<HashMap<String, Row>>,
    blocks: RefCell<HashMap<String, gtk::Box>>,
    filter_apps: RefCell<Vec<(String, String)>>,
    by_app: gio::SimpleAction,
    /// The part of the page's menu with "Muted Apps", and what that lists.
    view_menu: gio::Menu,
    muted_names: RefCell<Vec<(String, String)>>,
    // Widgets.
    head: PageHead,
    floating: gtk::ToggleButton,
    sensitive: gtk::ToggleButton,
    phone_dnd: gtk::ToggleButton,
    find: gtk::SearchBar,
    search: gtk::SearchEntry,
    filter: gtk::DropDown,
    notices: gtk::Box,
    feed: gtk::Box,
    access: gtk::Widget,
    offline: OfflineView,
    empty: gtk::Box,
    empty_sig: RefCell<(String, String)>,
    /// Only quiet ones are there.
    calm: gtk::Label,
    list: gtk::Box,
    quiet: Fold,
    earlier: Fold,
    dot: gtk::Box,
    count: gtk::Label,
    clear_all: PillButton,
}

pub fn build(ctx: &Ctx) -> gtk::Widget {
    install_css();
    let f = features::start(ctx);
    let demo = crate::design::demo::enabled();
    let link = LinkWatch::new(ctx, demo);

    // Head. The Mac has no search and no menu here: two quiet round buttons.
    let head = PageHead::new("Alerts", "");
    let find_btn = pixel::round_button(sym::SEARCH, 19, "Search alerts");
    crate::shortcuts::follow(&find_btn, crate::shortcuts::ShortcutAction::FocusSearch, |b, keys| {
        b.set_tooltip_text(Some(&crate::shortcuts::with_keys("Search alerts", keys)));
    });
    find_btn.add_css_class("px-head");
    head.actions.append(&find_btn);
    let menu = gio::Menu::new();
    let view = gio::Menu::new();
    view.append(Some("Group by app"), Some("alerts.by-app"));
    menu.append_section(None, &view);
    let rest = gio::Menu::new();
    rest.append(Some("Forget session history"), Some("alerts.forget"));
    rest.append(Some("Notification settings…"), Some("alerts.settings"));
    menu.append_section(None, &rest);
    let more = menu_button("More", menu);
    more.add_css_class("nf-head-more");
    head.actions.append(&more);

    let chips = crate::design::widgets::controls::chip_box();
    chips.add_css_class("px-tiles");
    chips.set_halign(gtk::Align::Start);
    let floating = chip("flip_to_front", "Floating Alerts");
    floating.set_tooltip_text(Some("Show phone notifications as banners on this computer"));
    let sensitive = chip("visibility_off", "Hide Sensitive");
    sensitive.set_tooltip_text(Some("Hide content from banking, wallet, authenticator, and password-manager apps."));
    let test = gtk::Button::builder().child(&chip_child("notifications_active", "Test Alert").0).build();
    test.add_css_class("cg-chip");
    test.set_tooltip_text(Some("Show a sample alert on this computer (nothing is sent to the phone)"));
    let phone_dnd = chip("do_not_disturb_on", "Phone DND");
    phone_dnd.set_tooltip_text(Some("The phone's Do Not Disturb (changes the phone itself, over adb)"));
    for w in [floating.upcast_ref::<gtk::Widget>(), sensitive.upcast_ref(), test.upcast_ref(), phone_dnd.upcast_ref()] {
        w.set_halign(gtk::Align::Start);
        chips.append(w);
        if let Some(c) = w.parent() {
            c.set_focusable(false);
            // The box keeps a place for a hidden chip otherwise.
            w.bind_property("visible", &c, "visible").sync_create().build();
        }
    }
    phone_dnd.set_visible(false);

    // Search: opened by its button, Ctrl+F or by typing.
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search alerts"));
    search.add_css_class("nf-search");
    search.set_width_chars(12);
    search.set_hexpand(true);
    set_accessible_label(&search, "Search alerts", false);
    let filter = gtk::DropDown::from_strings(&["All apps"]);
    filter.add_css_class("nf-filter");
    filter.set_valign(gtk::Align::Center);
    set_accessible_label(&filter, "Show alerts from", true);
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    line.set_margin_top(12);
    line.set_hexpand(true);
    line.append(&search);
    line.append(&filter);
    let find = gtk::SearchBar::new();
    find.add_css_class("nf-find");
    find.set_child(Some(&line));
    find.connect_entry(&search);
    let tools = gtk::Box::new(gtk::Orientation::Vertical, 0);
    tools.append(&chips);
    tools.append(&find);

    let notices = gtk::Box::new(gtk::Orientation::Vertical, 10);

    // The list.
    let access = access_card();
    let offline = OfflineView::new(ctx, sym::ALERTS_OFF, "notifications");
    let empty = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let calm = label("No new alerts", &["cg-body", "cg-ink-muted"]);
    calm.set_margin_start(4);
    let list = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let quiet = Fold::new("Ongoing & silent");
    let earlier = Fold::new("Earlier this session");
    earlier.head.set_tooltip_text(Some("Alerts that left the phone. Kept in memory until Conduit quits, never on disk."));
    let forget = pixel::link("Forget", true);
    set_accessible_label(&forget, "Forget the session history", false);
    earlier.bar.append(&forget);
    let feed = gtk::Box::new(gtk::Orientation::Vertical, 16);
    feed.set_margin_bottom(crate::design::tokens::PAGE_BOTTOM + 84);
    for w in [&access, offline.root.upcast_ref(), empty.upcast_ref(), calm.upcast_ref(), list.upcast_ref(), quiet.root.upcast_ref(), earlier.root.upcast_ref()] {
        feed.append(w);
    }
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&feed));

    let body = gtk::Box::new(gtk::Orientation::Vertical, 16);
    body.set_margin_top(12);
    body.append(&head.root);
    body.append(&tools);
    body.append(&notices);
    body.append(&scroll);

    // Over the end of the list, above the navigation pill.
    let sum = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    sum.add_css_class("nf-sum");
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("cg-dot");
    dot.set_valign(gtk::Align::Center);
    sum.append(&dot);
    let count = label("", &["cg-label", "cg-numeric", "cg-ink-muted"]);
    sum.append(&count);
    sum.set_halign(gtk::Align::Start);
    let clear_all = PillButton::new("clear_all", "Clear all", Role::Tonal);
    clear_all.button.add_css_class("nf-clear");
    clear_all.button.set_tooltip_text(Some("Dismiss every notification on the phone (ongoing ones stay)"));
    clear_all.button.set_halign(gtk::Align::End);
    let over = gtk::Overlay::new();
    over.set_child(Some(&body));
    for (w, up) in [(sum.upcast_ref::<gtk::Widget>(), 2), (clear_all.button.upcast_ref(), 0)] {
        w.set_valign(gtk::Align::End);
        w.set_margin_bottom(crate::design::tokens::PAGE_BOTTOM + 4 + up);
        over.add_overlay(w);
    }

    let bin = adw::BreakpointBin::new();
    bin.set_size_request(360, 300);
    bin.set_child(Some(&over));
    let bp = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        640.0,
        adw::LengthUnit::Px,
    ));
    for (w, sides) in [
        (body.upcast_ref::<gtk::Widget>(), &["margin-start", "margin-end"][..]),
        (sum.upcast_ref(), &["margin-start"]),
        (clear_all.button.upcast_ref(), &["margin-end"]),
    ] {
        for side in sides {
            w.set_property(side, 28i32);
            bp.add_setter(w, side, Some(&16i32.to_value()));
        }
    }
    bin.add_breakpoint(bp);
    find.set_key_capture_widget(Some(&bin));

    let by_app = {
        let on = ctx.settings.borrow().extra.get(BY_APP_KEY).and_then(serde_json::Value::as_bool).unwrap_or(false);
        gio::SimpleAction::new_stateful("by-app", None, &on.to_variant())
    };
    let page = Rc::new(Page {
        ctx: ctx.clone(),
        store: Rc::clone(&f.notifications),
        f: Rc::clone(&f),
        demo,
        link: Rc::clone(&link),
        app_filter: RefCell::new(None),
        drafts: RefCell::new(HashMap::new()),
        reply_open: RefCell::new(HashSet::new()),
        sending: RefCell::new(HashSet::new()),
        typing: RefCell::new(None),
        pending: Cell::new(false),
        syncing: Cell::new(false),
        narrow: Cell::new(false),
        dnd: Cell::new(None),
        notice_sig: Cell::new(0),
        rows: RefCell::new(HashMap::new()),
        blocks: RefCell::new(HashMap::new()),
        filter_apps: RefCell::new(Vec::new()),
        by_app,
        view_menu: view,
        muted_names: RefCell::default(),
        head,
        floating,
        sensitive,
        phone_dnd,
        find,
        search,
        filter,
        notices,
        feed,
        access,
        offline,
        empty,
        empty_sig: RefCell::new((String::new(), String::new())),
        calm,
        list,
        quiet,
        earlier,
        dot,
        count,
        clear_all,
    });
    page.wire(&bin, &find_btn, &test, &forget);
    page.follow(&bin);
    page.render();
    if demo {
        page.add_scenes();
    }
    let keep = Rc::clone(&page);
    bin.connect_destroy(move |_| {
        let _ = &keep;
    });
    bin.upcast()
}

impl Page {
    /// What the controls do.
    fn wire(self: &Rc<Self>, bin: &adw::BreakpointBin, find_btn: &gtk::Button, test: &gtk::Button, forget: &gtk::Button) {
        let group = gio::SimpleActionGroup::new();
        let action = |name: &str, f: fn(&Rc<Page>, Option<&str>)| {
            let takes = name.ends_with("-app").then_some(glib::VariantTy::STRING);
            let a = gio::SimpleAction::new(name, takes);
            let weak = Rc::downgrade(self);
            a.connect_activate(move |_, v| {
                if let Some(p) = weak.upgrade() {
                    f(&p, v.and_then(|v| v.str()));
                }
            });
            group.add_action(&a);
        };
        action("forget", |p, _| p.forget());
        action("settings", |p, _| p.ctx.navigate(Section::Settings));
        action("mute-app", |p, pkg| {
            if let Some(pkg) = pkg {
                p.store.set_muted(pkg, !p.store.muted().iter().any(|m| m == pkg));
            }
        });
        action("clear-app", |p, pkg| {
            if let Some(pkg) = pkg {
                p.store.dismiss_app(pkg);
            }
        });
        let weak = Rc::downgrade(self);
        self.by_app.connect_activate(move |a, _| {
            let Some(p) = weak.upgrade() else { return };
            let on = !p.by_app();
            a.set_state(&on.to_variant());
            p.ctx.update_settings(move |s| {
                if on {
                    s.extra.insert(BY_APP_KEY.to_owned(), true.into());
                } else {
                    s.extra.remove(BY_APP_KEY);
                }
            });
            // The rows move to other blocks.
            p.rows.borrow_mut().clear();
            p.render();
        });
        group.add_action(&self.by_app);
        bin.insert_action_group("alerts", Some(&group));

        let click = |b: &gtk::Button, f: fn(&Rc<Page>)| {
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    f(&p);
                }
            });
        };
        click(test, |p| p.store.show_test_alert());
        click(forget, |p| p.forget());
        click(&self.clear_all.button, |p| p.store.clear_all());
        click(find_btn, |p| p.find.set_search_mode(!p.find.is_search_mode()));
        click(&self.quiet.head, |p| {
            p.quiet.open.set(!p.quiet.open.get());
            p.render();
        });
        click(&self.earlier.head, |p| {
            p.earlier.open.set(!p.earlier.open.get());
            p.render();
        });

        let weak = Rc::downgrade(self);
        self.search.connect_search_changed(move |_| {
            if let Some(p) = weak.upgrade() {
                p.render();
            }
        });
        // Closing the search shows everything again.
        let weak = Rc::downgrade(self);
        self.find.connect_search_mode_enabled_notify(move |b| {
            if let Some(p) = weak.upgrade().filter(|_| !b.is_search_mode()) {
                p.app_filter.replace(None);
                p.render();
            }
        });
        let weak = Rc::downgrade(self);
        self.filter.connect_selected_notify(move |d| {
            let Some(p) = weak.upgrade().filter(|p| !p.syncing.get()) else { return };
            let i = d.selected() as usize;
            let pkg = if i == 0 { None } else { p.filter_apps.borrow().get(i - 1).map(|(pkg, _)| pkg.clone()) };
            p.app_filter.replace(pkg);
            p.render();
        });

        let toggle = |b: &gtk::ToggleButton, f: fn(&Rc<Page>, bool)| {
            let weak = Rc::downgrade(self);
            b.connect_toggled(move |b| {
                if let Some(p) = weak.upgrade().filter(|p| !p.syncing.get()) {
                    f(&p, b.is_active());
                }
            });
        };
        toggle(&self.floating, |p, on| p.ctx.update_settings(move |s| s.floating_alerts = on));
        toggle(&self.sensitive, |p, on| {
            // The store covers what is listed and tells the client.
            p.ctx.update_settings(move |s| s.hide_sensitive_apps = on);
            p.ctx.toast(if on {
                "Alerts of sensitive apps are hidden"
            } else {
                "Alerts of sensitive apps are shown"
            });
        });
        toggle(&self.phone_dnd, |p, on| p.toggle_phone_dnd(on));

        let weak = Rc::downgrade(self);
        crate::ui::page_keys::on_search(Section::Alerts, move || {
            if let Some(p) = weak.upgrade() {
                p.find.set_search_mode(true);
                p.search.grab_focus();
            }
        });
    }

    /// The page with its closed parts open, for the design pictures.
    fn add_scenes(self: &Rc<Self>) {
        let scene = |name, f: fn(&Rc<Page>)| {
            let weak = Rc::downgrade(self);
            crate::design::snapshot::scene(Section::Alerts, name, move || {
                if let Some(p) = weak.upgrade() {
                    f(&p);
                    p.render();
                }
            });
        };
        scene("open", |p| {
            let answerable = p.sections().0.into_iter().find(|i| i.actions.iter().any(|a| a.has_reply));
            p.reply_open.borrow_mut().extend(answerable.map(|i| i.key));
            p.rows.borrow_mut().clear();
            p.quiet.open.set(true);
            p.find.set_search_mode(true);
        });
        scene("closed", |p| {
            p.reply_open.borrow_mut().clear();
            p.rows.borrow_mut().clear();
            p.quiet.open.set(false);
            p.find.set_search_mode(false);
        });
        scene("popup", |p| {
            let mut item = p.sections().0.into_iter().find(|i| i.actions.iter().any(|a| a.has_reply));
            if let Some(i) = item.as_mut() {
                i.key = "popup".into();
                p.ctx.toasts.alert(i);
            }
        });
        scene("popup-gone", |p| p.ctx.toasts.retract("popup"));
    }

    /// Everything the page shows by itself.
    fn follow(self: &Rc<Self>, bin: &adw::BreakpointBin) {
        let soon = {
            let weak = Rc::downgrade(self);
            move || {
                if let Some(p) = weak.upgrade() {
                    p.schedule();
                }
            }
        };
        for obs in [&self.store.changed, &self.store.icons_changed] {
            obs.add(soon.clone());
        }
        let s = soon.clone();
        self.link.connect(move |_| s());
        let s = soon.clone();
        self.ctx.state.listen(move |_, ch| {
            if ch.contains(Changes::SETTINGS | Changes::USB) {
                s();
            }
        });
        let weak = Rc::downgrade(self);
        bin.connect_current_breakpoint_notify(move |b| {
            if let Some(p) = weak.upgrade() {
                p.narrow.set(b.current_breakpoint().is_some());
                p.schedule();
            }
        });
        let weak = Rc::downgrade(self);
        bin.connect_map(move |_| {
            if let Some(p) = weak.upgrade() {
                p.read_phone_dnd();
                p.schedule();
            }
        });
        // The store forgets the previous phone's alerts; what was typed or chosen for it goes too.
        let weak = Rc::downgrade(self);
        self.ctx.hub.subscribe(move |ev| {
            if let (HubEvent::PhoneChanged, Some(p)) = (ev, weak.upgrade()) {
                p.drafts.borrow_mut().clear();
                p.dnd.set(None);
                p.show_everything();
                p.render();
            }
        });
        // "left 4 min ago" and the stale notice's grace period, only while someone looks.
        let weak = Rc::downgrade(self);
        glib::timeout_add_seconds_local(30, move || match weak.upgrade() {
            Some(p) => {
                if p.feed.is_mapped() {
                    p.schedule();
                }
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
    }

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

    fn by_app(&self) -> bool {
        self.by_app.state().and_then(|s| s.get::<bool>()).unwrap_or(false)
    }

    fn forget(&self) {
        self.store.clear_history();
        self.ctx.toast("Session history forgotten");
    }

    /// No search, no app chosen.
    fn show_everything(&self) {
        self.app_filter.replace(None);
        self.search.set_text("");
        self.find.set_search_mode(false);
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
        let live = link == Link::Live;
        let (alerting, quiet) = self.sections();
        let history = self.store.history();
        // An alert that is gone takes its draft with it.
        {
            let here = |k: &String| alerting.iter().chain(&quiet).any(|i| i.key == *k);
            self.drafts.borrow_mut().retain(|k, _| here(k));
            self.reply_open.borrow_mut().retain(here);
        }
        let known = !alerting.is_empty() || !quiet.is_empty() || !history.is_empty();
        // The last known alerts stay readable, and say so.
        let offline = !live && !known;
        self.render_chips();
        let present: Vec<NotificationItem> =
            alerting.iter().chain(&quiet).cloned().chain(history.iter().map(|e| e.item.clone())).collect();
        self.render_filter(&present);
        self.render_muted(&present);
        let access = self.render_notices(link);

        let n = alerting.len();
        self.head.set_count(&format!("{n} Active"));
        self.head.subtitle.set_text(&match link {
            _ if self.demo => "Sample data, not real alerts.".to_owned(),
            Link::Starting => String::new(),
            _ if offline => "Connect your phone to receive live notifications.".to_owned(),
            // "Waiting for the phone", or why its listener is silent.
            Link::Live if self.store.listener_bound() != Some(true) => self.store.status_line(),
            _ => summary_line(n, quiet.len(), apps_of(&alerting).len(), live),
        });
        pixel::toggle_class(&self.dot, "cg-route-usb", live);
        pixel::toggle_class(&self.dot, "cg-offline", !live);
        self.count.set_text(&count_line(n, self.narrow.get()));
        // Silent ones count too, as on the Mac.
        let clearable = live && !(alerting.is_empty() && quiet.is_empty());
        self.clear_all.set("clear_all", "Clear all", if clearable { Role::Primary } else { Role::Tonal });
        self.clear_all.button.set_sensitive(clearable);

        self.offline.update(link);
        self.offline.root.set_visible(offline);
        self.feed.set_opacity(if live || offline { 1.0 } else { 0.55 });

        let query = self.search.text().to_string();
        let all = !query.trim().is_empty() || self.app_filter.borrow().is_some();
        let muted = self.store.muted();
        let now = policy::now_ms();
        let mut used: HashSet<String> = HashSet::new();
        let look = |i: &NotificationItem, place| RowLook {
            place,
            live,
            narrow: self.narrow.get(),
            muted: muted.contains(&i.package),
            several: alerting.iter().chain(&quiet).filter(|o| o.package == i.package && !o.is_ongoing).count() > 1,
        };
        let shown: Vec<NotificationItem> = alerting.iter().filter(|i| self.visible(i, &query)).cloned().collect();
        let mut nothing = shown.is_empty();
        let parts: Vec<gtk::Widget> = blocks(shown, self.by_app())
            .iter()
            .map(|(name, items)| {
                let rows: Vec<gtk::Widget> =
                    items.iter().map(|i| self.row(i, None, look(i, Place::Alerts), now, &mut used).upcast()).collect();
                let block = self.blocks.borrow_mut().entry(name.clone()).or_insert_with(pixel::group).clone();
                sync_children(&block, &rows);
                pixel::mark_ends(&block);
                block.upcast()
            })
            .collect();
        sync_children(&self.list, &parts);
        let hushed: Vec<&NotificationItem> = quiet.iter().filter(|i| self.visible(i, &query)).collect();
        let rows: Vec<gtk::Widget> = if self.quiet.wants_rows(all) {
            hushed.iter().map(|i| self.row(i, None, look(i, Place::Quiet), now, &mut used).upcast()).collect()
        } else {
            Vec::new()
        };
        self.quiet.set(hushed.len(), &rows, all);
        self.calm.set_visible(nothing && !hushed.is_empty() && !all);
        nothing &= hushed.is_empty();
        let gone: Vec<&HistoryEntry> = history.iter().filter(|e| self.visible(&e.item, &query)).collect();
        let rows: Vec<gtk::Widget> = if self.earlier.wants_rows(all) {
            let row = |e: &&HistoryEntry| self.row(&e.item, Some(e.removed_ms), look(&e.item, Place::Earlier), now, &mut used).upcast();
            gone.iter().map(row).collect()
        } else {
            Vec::new()
        };
        self.earlier.set(gone.len(), &rows, all);
        self.show_empty(!offline && nothing && (!all || gone.is_empty()) && access != Access::Missing, all);
        self.rows.borrow_mut().retain(|k, _| used.contains(k));
        self.blocks.borrow_mut().retain(|_, b| b.parent().is_some());
    }

    fn render_chips(&self) {
        let (floating, hide) = {
            let s = self.ctx.settings.borrow();
            (s.floating_alerts, s.hide_sensitive_apps)
        };
        self.syncing.set(true);
        self.floating.set_active(floating);
        self.sensitive.set_active(hide);
        // Only once the phone said what it is: a switch that guesses would lie.
        self.phone_dnd.set_visible(self.dnd.get().is_some() && home::adb_available(&self.ctx));
        if let Some(on) = self.dnd.get().filter(|_| self.phone_dnd.is_sensitive()) {
            self.phone_dnd.set_active(on);
        }
        self.syncing.set(false);
    }

    /// The app filter, which follows the apps present.
    fn render_filter(&self, items: &[NotificationItem]) {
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

    /// "Muted Apps" in the page's menu: the way back for an app that has no alert just now.
    fn render_muted(&self, items: &[NotificationItem]) {
        let shown = apps_of(items);
        let muted = self.store.muted();
        let names: Vec<(String, String)> = muted
            .into_iter()
            .map(|pkg| {
                let name = shown.iter().find(|(p, _)| *p == pkg).map(|(_, n)| n.clone());
                let name = name.or_else(|| crate::ui::apps::catalog::shared(&self.ctx).app(&pkg).map(|a| a.label));
                let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| pkg.clone());
                (pkg, name)
            })
            .collect();
        if *self.muted_names.borrow() == names {
            return;
        }
        if self.view_menu.n_items() > 1 {
            self.view_menu.remove(1);
        }
        if !names.is_empty() {
            self.view_menu.append_submenu(Some("Muted Apps"), &muted_menu(&names));
        }
        self.muted_names.replace(names);
    }

    fn render_notices(self: &Rc<Self>, link: Link) -> Access {
        use std::hash::{Hash, Hasher};
        let access = if self.demo || link != Link::Live {
            Access::Fine
        } else {
            let granted = self.ctx.state.with(|d| d.permissions.map(|p| p.notification_listener_granted));
            access_of(self.store.listener_bound(), granted)
        };
        self.access.set_visible(access == Access::Missing);
        let stale = match link {
            Link::Live if access == Access::Fine => self.store.stale_banner(),
            Link::Offline if self.store.count() > 0 => self.store.stale_banner(),
            _ => None,
        };
        let error = self.store.last_error();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (access as u8, &stale, &error).hash(&mut h);
        let sig = h.finish();
        if self.notice_sig.replace(sig) == sig {
            return access;
        }
        while let Some(c) = self.notices.first_child() {
            self.notices.remove(&c);
        }
        if access == Access::NotRunning {
            self.notices.append(&notice(
                sym::INFO,
                "Notification access is on, but Android has not started Conduit's listener. On the phone, turn the access off and on again.",
                false,
                None,
            ));
        }
        if let Some(s) = stale {
            self.notices.append(&notice(sym::LINK_OFF, &s, true, None));
        }
        if let Some(e) = error {
            let close = PillButton::new("", "Dismiss", Role::Surface).button;
            let store = Rc::clone(&self.store);
            close.connect_clicked(move |_| store.clear_error());
            self.notices.append(&notice("error", &e, true, Some(&close)));
        }
        self.notices.set_visible(self.notices.first_child().is_some());
        access
    }

    fn visible(&self, item: &NotificationItem, query: &str) -> bool {
        let app_ok = self.app_filter.borrow().as_ref().is_none_or(|p| *p == item.package);
        app_ok && matches_search(item, query)
    }

    fn show_empty(self: &Rc<Self>, show: bool, filtered: bool) {
        self.empty.set_visible(show);
        if !show {
            return;
        }
        let (symbol, title, text) = if filtered {
            (sym::SEARCH, "No Matches", "Nothing here matches this search or app.".to_owned())
        } else {
            (sym::ALERTS_OFF, "No Active Notifications", self.store.status_line())
        };
        let sig = (title.to_owned(), text.clone());
        if self.empty_sig.replace(sig.clone()) == sig {
            return;
        }
        while let Some(c) = self.empty.first_child() {
            self.empty.remove(&c);
        }
        let view = pixel::empty(symbol, title, &text);
        if filtered {
            let b = PillButton::new("", "Show everything", Role::Tonal).button;
            b.set_halign(gtk::Align::Center);
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.show_everything();
                }
            });
            view.append(&b);
        }
        self.empty.append(&view);
    }

    fn row_sig(&self, item: &NotificationItem, look: RowLook) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&item.app_label, &item.title, &item.text, &item.otp, item.redacted, item.is_ongoing, look).hash(&mut h);
        for a in &item.actions {
            (a.index, &a.title, a.has_reply).hash(&mut h);
        }
        self.sending.borrow().contains(&item.key).hash(&mut h);
        is_private().hash(&mut h);
        self.store.app_icon(&item.package).is_some().hash(&mut h);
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
        let when = match removed_ms {
            None => home::clock(item.post_time_ms),
            gone => age_line(gone, item.post_time_ms, now),
        };
        let sig = self.row_sig(item, look);
        let typing = self.typing.borrow().as_deref() == Some(item.key.as_str());
        if let Some(r) = self.rows.borrow().get(&id).filter(|r| r.place == look.place && (r.sig == sig || typing)) {
            r.age.set_text(&when);
            return r.root.clone();
        }
        let row = self.alert_row(item, look, sig);
        row.age.set_text(&when);
        let root = row.root.clone();
        self.rows.borrow_mut().insert(id, row);
        root
    }

    fn alert_row(self: &Rc<Self>, item: &NotificationItem, look: RowLook, sig: u64) -> Row {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        root.add_css_class("px-row");
        root.add_css_class("nf-row");
        let app = notifications::app_name(item);
        let code = otp_for(item).filter(|_| !item.redacted);
        let drawn = |s: &str| notifications::drawn_text(s, code.as_deref(), is_private());

        // The app's icon when known, else what kind of alert it is.
        if !item.redacted && self.store.app_icon(&item.package).is_some() {
            let a = app_avatar(Some(&self.store), &item.package, app, 42);
            a.set_valign(gtk::Align::Start);
            root.append(&a);
        } else {
            let tile = gtk::CenterBox::new();
            tile.add_css_class("nf-tile");
            pixel::toggle_class(&tile, "px-ink-accent", code.is_some());
            tile.set_valign(gtk::Align::Start);
            tile.set_center_widget(Some(&icon::icon(tile_symbol(item.redacted, code.is_some()), 20, true)));
            root.append(&tile);
        }

        let col = gtk::Box::new(gtk::Orientation::Vertical, 8);
        col.set_hexpand(true);
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let name = label(app, &["cg-section-title", "cg-ink"]);
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        top.append(&name);
        for (on, tag) in [(item.is_ongoing, "Ongoing"), (look.muted, "Banners off")] {
            if on {
                let t = label(tag, &["nf-tag"]);
                t.set_valign(gtk::Align::Center);
                top.append(&t);
            }
        }
        top.append(&label("·", &["cg-ink-muted"]));
        let age = label("", &["cg-caption", "cg-numeric", "cg-ink-muted"]);
        age.set_hexpand(true);
        top.append(&age);
        if let Some(m) = self.app_menu(item, look, app) {
            top.append(&m);
        }
        col.append(&top);

        let title = drawn(&item.title);
        if item.redacted {
            col.append(&label("Hidden for privacy", &["cg-row-title", "cg-ink-muted"]));
            col.append(&wrapped("Content from this app is not shown on this computer.", &["cg-body", "cg-ink-faint"]));
        } else {
            if !title.trim().is_empty() {
                col.append(&wrapped(&title, &["cg-row-title", "cg-ink"]));
            }
            if !item.text.trim().is_empty() {
                col.append(&wrapped(&drawn(&item.text), &["cg-body", "cg-ink-muted"]));
            }
        }
        let pills = self.add_actions(&col, item, code, look);
        root.append(&col);
        root.set_accessible_role(gtk::AccessibleRole::Group);
        set_accessible_label(&root, &format!("{app}, {title}"), false);
        Row { root, age, place: look.place, sig, _pills: pills }
    }

    /// What can be done about the alert's app: banners on this computer, clear them all.
    fn app_menu(&self, item: &NotificationItem, look: RowLook, app: &str) -> Option<gtk::MenuButton> {
        let real = self.demo || !notifications::is_local_key(&item.key);
        if !real || !conduit_scrcpy::names::is_valid_package(&item.package) {
            return None;
        }
        let menu = gio::Menu::new();
        let add = |text: String, action: &str| {
            let i = gio::MenuItem::new(Some(&text), None);
            i.set_action_and_target_value(Some(action), Some(&item.package.to_variant()));
            menu.append_item(&i);
        };
        add(if look.muted { format!("Show banners from {app} again") } else { format!("No banners from {app}") }, "alerts.mute-app");
        if look.several && look.live && look.place != Place::Earlier {
            add(format!("Clear everything from {app}"), "alerts.clear-app");
        }
        let b = menu_button(&format!("More about {app}"), menu);
        b.add_css_class("nf-row-more");
        Some(b)
    }

    /// The reply line and the buttons: what the alert offers, then Open on Phone and Dismiss at the
    /// end (all in one wrapping line in a narrow window).
    fn add_actions(
        self: &Rc<Self>,
        col: &gtk::Box,
        item: &NotificationItem,
        code: Option<String>,
        look: RowLook,
    ) -> Vec<Rc<PillButton>> {
        let mut pills = Vec::new();
        let flow = gtk::FlowBox::new();
        flow.add_css_class("px-tiles");
        flow.set_selection_mode(gtk::SelectionMode::None);
        flow.set_max_children_per_line(8);
        flow.set_column_spacing(8);
        flow.set_row_spacing(8);
        flow.set_halign(gtk::Align::Start);
        let add = |w: &gtk::Button| {
            flow.append(w);
            if let Some(c) = w.parent() {
                c.set_focusable(false);
            }
        };
        if let Some(c) = code {
            let words = format!("Copy {}", notifications::drawn_code(&c, is_private()));
            let copy = Rc::new(PillButton::new(sym::COPY, &words, Role::Primary));
            set_accessible_label(&copy.button, "Copy the one-time code (never synced to the phone)", true);
            add(&copy.button);
            let (store, weak) = (Rc::clone(&self.store), Rc::downgrade(&copy));
            copy.button.connect_clicked(move |_| {
                store.copy_code(&c);
                let Some(p) = weak.upgrade() else { return };
                p.set(sym::CHECK, "Copied", Role::Primary);
                let (weak, words) = (weak.clone(), words.clone());
                glib::timeout_add_local_once(std::time::Duration::from_millis(1_600), move || {
                    if let Some(p) = weak.upgrade() {
                        p.set(sym::COPY, &words, Role::Primary);
                    }
                });
            });
            pills.push(copy);
        }
        let mut ends = Vec::new();
        if look.place != Place::Earlier {
            if !item.redacted {
                if item.actions.iter().any(|a| a.has_reply) {
                    let b = self.add_reply(col, item, look.live);
                    add(&b.button);
                    pills.push(b);
                }
                for a in item.actions.iter().filter(|a| !a.has_reply && !a.title.trim().is_empty()) {
                    let b = PillButton::new("", &a.title, Role::Surface).button;
                    b.set_sensitive(look.live);
                    let (store, ctx) = (Rc::clone(&self.store), self.ctx.clone());
                    let (key, index, title) = (item.key.clone(), a.index, a.title.clone());
                    b.connect_clicked(move |_| {
                        store.invoke(&key, index);
                        if !notifications::is_local_key(&key) {
                            ctx.toast(&format!("“{title}” sent to the phone"));
                        }
                    });
                    add(&b);
                }
            }
            if self.demo || !notifications::is_local_key(&item.key) {
                let open = PillButton::new("open_in_new", if look.narrow { "Open" } else { "Open on Phone" }, Role::Surface).button;
                set_accessible_label(&open, "Open the app on the phone", true);
                open.set_sensitive(look.live);
                let (f, ctx, demo, pkg) = (Rc::clone(&self.f), self.ctx.clone(), self.demo, item.package.clone());
                open.connect_clicked(move |_| {
                    if demo {
                        return ctx.toast("Sample alert: nothing to open");
                    }
                    f.app_windows.open_on_phone(&pkg);
                });
                ends.push(open);
            }
            let dismiss = PillButton::new(sym::CLOSE, "Dismiss", Role::Surface).button;
            dismiss.set_tooltip_text(Some("Dismiss on the phone"));
            dismiss.set_sensitive(look.live && !item.is_ongoing);
            let (store, key) = (Rc::clone(&self.store), item.key.clone());
            dismiss.connect_clicked(move |b| {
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
            ends.push(dismiss);
        }
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        bar.set_margin_top(2);
        if look.narrow {
            ends.iter().for_each(&add);
        }
        if flow.first_child().is_some() {
            bar.append(&flow);
        }
        if !look.narrow {
            let gap = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            gap.set_hexpand(true);
            bar.append(&gap);
            for b in &ends {
                b.set_valign(gtk::Align::Start);
                bar.append(b);
            }
        }
        if flow.first_child().is_some() || !ends.is_empty() {
            col.append(&bar);
        }
        pills
    }

    /// The reply line, opened by the button it returns.
    fn add_reply(self: &Rc<Self>, col: &gtk::Box, item: &NotificationItem, live: bool) -> Rc<PillButton> {
        fn show(b: &PillButton, open: bool) {
            let (words, role) = if open { ("Cancel Reply", Role::Primary) } else { ("Reply", Role::Surface) };
            b.set("reply", words, role);
        }
        let open = self.reply_open.borrow().contains(&item.key);
        let (rev, entry) = self.reply_line(item, live);
        rev.set_reveal_child(open);
        rev.set_visible(open);
        // A closed line takes no space of the row's.
        rev.connect_child_revealed_notify(|r| r.set_visible(r.reveals_child()));
        col.append(&rev);
        let b = Rc::new(PillButton::new("reply", "Reply", Role::Surface));
        show(&b, open);
        b.button.set_sensitive(live);
        let (weak, page, key) = (Rc::downgrade(&b), Rc::downgrade(self), item.key.clone());
        b.button.connect_clicked(move |_| {
            let (Some(b), Some(p)) = (weak.upgrade(), page.upgrade()) else { return };
            let open = p.reply_open.borrow_mut().insert(key.clone());
            if !open {
                p.reply_open.borrow_mut().remove(&key);
            }
            show(&b, open);
            if open {
                rev.set_visible(true);
            }
            rev.set_reveal_child(open);
            if open {
                entry.grab_focus();
            }
        });
        b
    }

    fn reply_line(self: &Rc<Self>, item: &NotificationItem, live: bool) -> (gtk::Revealer, gtk::Entry) {
        let rev = gtk::Revealer::new();
        rev.set_transition_type(gtk::RevealerTransitionType::SlideDown);
        rev.set_transition_duration(160);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        line.add_css_class("nf-reply");
        let entry = gtk::Entry::new();
        entry.set_hexpand(true);
        entry.set_width_chars(8);
        entry.set_placeholder_text(Some("Reply…"));
        set_accessible_label(&entry, &format!("Reply to {}", notifications::app_name(item)), false);
        entry.set_max_length(4096);
        if let Some(d) = self.drafts.borrow().get(&item.key) {
            entry.set_text(d);
        }
        let sending = self.sending.borrow().contains(&item.key);
        entry.set_sensitive(!sending);
        let send = pixel::round_button("arrow_upward", 16, "Send reply");
        send.add_css_class("nf-send");
        send.set_sensitive(live && !sending && !entry.text().trim().is_empty());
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
                send.set_sensitive(live && !t.trim().is_empty());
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
            let entry = entry.downgrade();
            Rc::new(move || {
                let (Some(p), Some(entry)) = (weak.upgrade(), entry.upgrade()) else { return };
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

/// An app name for the filter button, which must not push the search field away.
fn short_name(name: &str) -> String {
    if name.chars().count() <= 22 {
        return name.to_owned();
    }
    let head: String = name.chars().take(21).collect();
    format!("{}…", head.trim_end())
}

/// A line about the page itself (a stale list, an error), with an optional button.
pub(crate) fn notice(symbol: &str, line: &str, error: bool, trailing: Option<&gtk::Button>) -> gtk::Box {
    let b = pixel::banner(symbol, line);
    b.add_css_class("px-note");
    if let Some(ic) = b.first_child() {
        ic.add_css_class(if error { "px-warn" } else { "px-ink-accent" });
    }
    if let Some(t) = trailing {
        t.set_valign(gtk::Align::Center);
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
fn access_card() -> gtk::Widget {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 12);
    b.add_css_class("px-card");
    b.add_css_class("nf-access");
    b.set_accessible_role(gtk::AccessibleRole::Group);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    head.append(&pixel::circle(sym::ALERTS_OFF, 40, 20, true).0);
    let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
    words.set_hexpand(true);
    words.set_valign(gtk::Align::Center);
    let t = wrapped("Notification access is off on the phone", &["cg-section-title", "cg-ink"]);
    t.set_accessible_role(gtk::AccessibleRole::Heading);
    words.append(&t);
    words.append(&wrapped(
        "Conduit's listener on the phone needs it before any notification can reach this computer. Android only allows it on the phone itself:",
        &["cg-body", "cg-ink-muted"],
    ));
    head.append(&words);
    b.append(&head);
    for (n, line) in ACCESS_STEPS {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let num = gtk::Label::new(Some(n));
        num.add_css_class("nf-step");
        num.set_valign(gtk::Align::Start);
        num.set_halign(gtk::Align::Center);
        row.append(&num);
        let l = wrapped(line, &["cg-body", "cg-ink"]);
        l.set_hexpand(true);
        row.append(&l);
        b.append(&row);
    }
    pixel::card(&b, pixel::CARD_RADIUS).upcast()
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

/// Page-local styles; the shared ones are the `px-*` classes.
const CSS: &str = r#"
.nf-row { padding: 16px 18px; }
.nf-row button.px-btn, button.nf-small { min-height: 32px; padding: 0 14px; }
.nf-row button.px-link { font-size: 12px; }
.nf-tile { min-width: 42px; min-height: 42px; border-radius: 14px; background-color: @cg_tile; color: @cg_ink_muted; }
.nf-tile.px-ink-accent { color: @cg_accent_ink; }
.nf-tag { padding: 3px 8px; border-radius: 999px; background-color: @cg_tile; color: @cg_ink_muted; font-size: 11px; font-weight: 500; }
.px-count.nf-n { padding: 2px 8px; color: @cg_ink_muted; }
.nf-reply { min-height: 40px; padding: 0 5px 0 14px; border-radius: 999px; background-color: @cg_tile; }
.nf-reply:focus-within { box-shadow: inset 0 0 0 1px @cg_lens_accent; }
.nf-reply > entry { min-height: 30px; padding: 0; border: none; outline: none; background: none; box-shadow: none; color: @cg_ink; font-size: 14px; }
button.px-icon.nf-send { min-width: 30px; min-height: 30px; background-color: @cg_lens_accent; color: @cg_on_accent; }
button.px-icon.nf-send:hover { background-color: @cg_accent_hover; }
menubutton.nf-more > button { min-width: 36px; min-height: 36px; padding: 0; border: none; border-radius: 999px; background-image: none; background-color: @cg_card; box-shadow: inset 0 1px @cg_rim_soft; color: @cg_ink; }
menubutton.nf-more > button:hover, menubutton.nf-more > button:checked { background-color: @cg_raised; }
menubutton.nf-row-more > button { min-width: 26px; min-height: 26px; background-color: transparent; box-shadow: none; color: @cg_ink_muted; }
.nf-sum { min-height: 40px; padding: 0 16px; border-radius: 999px; background-color: @cg_solid_high; box-shadow: inset 0 0 0 1px @cg_rim_soft, 0 4px 14px -4px @cg_shadow; }
button.px-btn.nf-clear { min-height: 44px; box-shadow: 0 4px 14px -4px @cg_shadow; }
button.px-btn.px-tonal.nf-clear { background-color: @cg_solid_high; }
.nf-access { padding: 20px; }
.nf-step { min-width: 28px; min-height: 28px; margin: 0 6px; border-radius: 999px; font-size: 12px; font-weight: 600; background-color: @cg_tile; color: @cg_accent_ink; }
searchbar.nf-find > revealer > box { padding: 0; border: none; background: none; box-shadow: none; }
.nf-filter > button { min-height: 40px; padding: 0 16px; border: none; border-radius: 999px; background-image: none; background-color: @cg_card; box-shadow: inset 0 1px @cg_rim_soft; color: @cg_ink; font-size: 14px; }
.nf-search { min-height: 40px; padding: 0 16px; border: none; border-radius: 999px; background-color: @cg_card; box-shadow: inset 0 1px @cg_rim_soft; color: @cg_ink; font-size: 14px; }
.nf-search:focus-within { box-shadow: inset 0 0 0 2px @cg_lens_accent; outline: none; }
menubutton.nf-more > button:focus-visible, .nf-filter > button:focus-visible, .nf-row button.px-btn:focus-visible, button.nf-clear:focus-visible {
  outline: 2px solid @cg_lens_accent; outline-offset: 2px;
}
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
mod hide_tests;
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
    fn the_list_is_one_block_or_one_per_app() {
        let items = vec![
            item("1", "a.chat", "Chat", "x", ""),
            item("2", "b.mail", "Mail", "y", ""),
            item("3", "a.chat", "Chat", "z", ""),
        ];
        let keys = |b: Vec<(String, Vec<NotificationItem>)>| -> Vec<Vec<String>> {
            b.into_iter().map(|(_, v)| v.into_iter().map(|i| i.key).collect()).collect()
        };
        assert_eq!(keys(blocks(items.clone(), false)), [["1", "2", "3"]], "newest first, as on the Mac");
        assert_eq!(keys(blocks(items, true)), [vec!["1", "3"], vec!["2"]]);
        assert!(blocks(Vec::new(), false).is_empty() && blocks(Vec::new(), true).is_empty());
    }

    #[test]
    fn the_pill_counts_plainly() {
        assert_eq!((count_line(0, false), count_line(1, false)), ("0 active notifications".into(), "1 active notification".into()));
        assert_eq!((count_line(5, false), count_line(5, true)), ("5 active notifications".into(), "5 active".into()));
    }

    #[test]
    fn a_hidden_alert_shows_a_lock_even_with_a_code() {
        assert_eq!([tile_symbol(true, true), tile_symbol(false, true), tile_symbol(false, false)], [sym::LOCK, "security", "notifications_active"]);
    }

    #[test]
    fn search_matches_app_title_text_but_not_redacted_content() {
        let i = item("1", "com.example.chat", "Chat", "Ana", "Lunch at noon?");
        assert!(matches_search(&i, ""));
        assert!(matches_search(&i, "chat"));
        assert!(matches_search(&i, "ANA"));
        assert!(matches_search(&i, " noon "));
        assert!(matches_search(&i, "noon aná chat"), "words from anywhere, in any order");
        assert!(!matches_search(&i, "lunch dinner"));
        assert!(!matches_search(&i, "dinner"));
        let mut r = item("2", "com.bank", "Bank", "secret", "secret");
        r.redacted = true;
        assert!(!matches_search(&r, "secret"));
        assert!(matches_search(&r, "bank"));
    }

    #[test]
    fn muted_apps_can_be_shown_again_one_by_one() {
        let m = muted_menu(&[("com.example.chat".into(), "Chat".into()), ("com.example.mail".into(), "Mail".into())]);
        assert_eq!(m.n_items(), 2);
        let text = |i, name| m.item_attribute_value(i, name, None).and_then(|v| v.str().map(str::to_owned));
        assert_eq!(text(1, "label").as_deref(), Some("Show Floating Alerts from Mail"));
        assert_eq!(text(1, "action").as_deref(), Some("alerts.mute-app"));
        assert_eq!(text(1, "target").as_deref(), Some("com.example.mail"));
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
        assert_eq!(access_of(Some(true), Some(false)), Access::Fine);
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
