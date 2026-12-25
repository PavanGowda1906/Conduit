//! Notifications: what the phone shows now, by app, and what left it during this session. The apps
//! at the left narrow the list (a menu in a narrow window).
//!
//! The data and every action are [`NotificationStore`]'s; the pure helpers (grouping, search, access,
//! ages) are shared with the old page, `ui::alerts`. Codes stay masked, replies being typed survive
//! every update, and nothing here is logged or written to disk.

use super::offline::Offline;
use crate::design::mac::{
    button, ic, icon, icon_button, menu, menu_popover, search_field, set_button, small, strong, value, wrapped,
    AppTile, Icon, Kind, MenuItem, Notice, NoticeKind, Page, Segmented, ToolGroup,
};
use crate::design::widgets::set_accessible_label;
use crate::features::notifications::{self, otp_for, HistoryEntry, NotificationStore};
use crate::features::{self, policy};
use crate::client::HubEvent;
use crate::state::Changes;
use crate::ui::alerts::{
    access_of, age_line, apps_of, confirm, group_by_app, matches_search, mute_label, read_dnd, sync_children, toggle_dnd,
    Access, Link, LinkWatch, ACCESS_STEPS,
};
use crate::ui::{home, Ctx};
use adw::prelude::*;
use conduit_ffi::NotificationItem;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::{Rc, Weak};
use std::time::Duration;

const APPS_W: i32 = 216;
/// Up to this width the apps are a menu.
const LIST_FROM: f64 = 760.0;
/// Up to this width the head takes two lines.
const STACK_W: f64 = 460.0;
/// An app shows this many, then "Show 4 more".
const AT_ONCE: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    Now,
    Earlier,
}

/// How many of an app's `n` notifications show, and how many wait behind "Show … more".
/// Hiding a single one would save nothing.
fn split(n: usize, all: bool) -> (usize, usize) {
    if all || n <= AT_ONCE + 1 { (n, 0) } else { (AT_ONCE, n - AT_ONCE) }
}

/// An app in the list at the left.
struct Pick {
    button: gtk::Button,
    count: gtk::Label,
    muted: gtk::Widget,
}

/// One app's notifications.
struct Group {
    root: gtk::Box,
    tile: AppTile,
    real: Cell<bool>,
    count: gtk::Label,
    muted: Rc<Cell<bool>>,
    mute: gtk::Button,
    clear: gtk::Button,
    rows: gtk::Box,
    more: gtk::Button,
}

struct Note {
    root: gtk::Box,
    age: gtk::Label,
    sig: u64,
}

struct View {
    ctx: Ctx,
    store: Rc<NotificationStore>,
    demo: bool,
    link: Rc<LinkWatch>,
    tab: Cell<Tab>,
    /// Only this app (`None`: all).
    only: RefCell<Option<String>>,
    /// Apps that show everything.
    open: RefCell<HashSet<String>>,
    quiet_open: Cell<bool>,
    drafts: RefCell<HashMap<String, String>>,
    reply_open: RefCell<HashSet<String>>,
    sending: RefCell<HashSet<String>>,
    /// The notification whose reply has the keyboard: its row is left alone.
    typing: RefCell<Option<String>>,
    pending: Cell<bool>,
    dnd: Cell<Option<bool>>,
    notes: RefCell<HashMap<String, Note>>,
    groups: RefCell<HashMap<String, Group>>,
    picks: RefCell<HashMap<String, Pick>>,
    narrow: Cell<bool>,
    // Widgets.
    offline: Offline,
    main: gtk::Box,
    apps: gtk::ScrolledWindow,
    apps_list: gtk::Box,
    which: gtk::MenuButton,
    which_label: gtk::Label,
    which_menu: gtk::Popover,
    count: gtk::Label,
    clear: gtk::Button,
    search: gtk::SearchEntry,
    options: gtk::Popover,
    tools: gtk::Box,
    stale: Notice,
    error: Notice,
    access: gtk::Box,
    now: gtk::ScrolledWindow,
    list: gtk::Box,
    quiet: gtk::Box,
    quiet_head: gtk::Button,
    quiet_title: gtk::Label,
    quiet_arrow: Icon,
    quiet_rows: gtk::Box,
    earlier: gtk::ScrolledWindow,
    earlier_model: gio::ListStore,
    earlier_shown: RefCell<Vec<(String, i64, bool)>>,
    nothing: gtk::Box,
    nothing_said: RefCell<String>,
}

pub fn build(ctx: &Ctx) -> Rc<Page> {
    super::apps_css::install();
    let f = features::start(ctx);
    let demo = crate::design::demo::enabled();
    let link = LinkWatch::new(ctx, demo);

    let apps_list = gtk::Box::new(gtk::Orientation::Vertical, 1);
    set_accessible_label(&apps_list, "Show notifications from", false);
    let apps = gtk::ScrolledWindow::new();
    apps.add_css_class("mac-scroll");
    apps.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    apps.set_size_request(APPS_W, -1);
    apps.set_margin_top(7);
    // Set, so the names in it do not make it grow.
    apps.set_hexpand(false);
    apps.set_child(Some(&apps_list));

    let head = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    head.set_margin_top(7);
    let tabs = Segmented::new(&["On phone", "Earlier"], 0);
    let count = small("");
    count.set_hexpand(true);
    count.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let which_label = gtk::Label::new(None);
    which_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    which_label.set_max_width_chars(16);
    let which_row = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    which_row.append(&which_label);
    which_row.append(&icon(ic::DOWN, 13).weight(2.0));
    let which_menu = menu_popover(&[]);
    let which = gtk::MenuButton::builder().child(&which_row).popover(&which_menu).valign(gtk::Align::Center).build();
    which.add_css_class("mac-which");
    set_accessible_label(&which, "Show notifications from", true);
    let clear = button("Clear all", None, Kind::Normal);
    let tail = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    tail.set_hexpand(true);
    tail.append(&count);
    tail.append(&which);
    tail.append(&clear);
    tabs.root.set_halign(gtk::Align::Start);
    head.append(&tabs.root);
    head.append(&tail);

    let access = access_card();
    let list = gtk::Box::new(gtk::Orientation::Vertical, 16);
    let quiet = gtk::Box::new(gtk::Orientation::Vertical, 0);
    quiet.add_css_class("mac-card");
    quiet.add_css_class("mac-quiet");
    quiet.set_overflow(gtk::Overflow::Hidden);
    let quiet_title = value("");
    quiet_title.set_hexpand(true);
    let quiet_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let m = icon(ic::MOON, 16);
    m.add_css_class("mac-mut");
    quiet_row.append(&m);
    quiet_row.append(&quiet_title);
    let quiet_arrow = icon(ic::CHEVRON, 14).weight(2.0);
    quiet_arrow.add_css_class("mac-mut");
    quiet_row.append(&quiet_arrow);
    let quiet_head = gtk::Button::builder().child(&quiet_row).build();
    quiet_head.add_css_class("mac-fold-row");
    let quiet_rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
    quiet.append(&quiet_head);
    quiet.append(&quiet_rows);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 16);
    col.set_margin_bottom(24);
    col.append(&access);
    col.append(&list);
    col.append(&quiet);
    let now = scroller(&col);

    let earlier_model = gio::ListStore::new::<glib::BoxedAnyObject>();
    let earlier_list = gtk::ListView::new(Some(gtk::NoSelection::new(Some(earlier_model.clone()))), None::<gtk::SignalListItemFactory>);
    earlier_list.add_css_class("mac-list");
    set_accessible_label(&earlier_list, "Earlier notifications", false);
    let earlier = scroller(&earlier_list);
    earlier.set_propagate_natural_height(true);
    earlier.set_vexpand(false);
    earlier.set_valign(gtk::Align::Start);
    earlier.set_margin_bottom(18);

    let nothing = gtk::Box::new(gtk::Orientation::Vertical, 0);
    nothing.set_vexpand(true);
    nothing.set_valign(gtk::Align::Center);
    let right = gtk::Box::new(gtk::Orientation::Vertical, 12);
    right.set_hexpand(true);
    right.append(&head);
    right.append(&now);
    right.append(&earlier);
    right.append(&nothing);
    let main = gtk::Box::new(gtk::Orientation::Horizontal, 20);
    main.append(&apps);
    main.append(&right);
    let offline = Offline::new(ctx, ic::BELL, "notifications");
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    main.set_vexpand(true);
    root.append(&main);
    root.append(&offline.root);
    // By the page's own width: the phone may stand beside it in a wide window.
    let bin = adw::BreakpointBin::builder().child(&root).width_request(280).height_request(200).build();
    let page = Page::fill("Notifications", &bin, false);

    let search = search_field("Search");
    search.set_width_chars(1);
    search.set_max_width_chars(18);
    page.add_tool(&search);
    let tools = ToolGroup::new();
    let options = menu_popover(&[]);
    tools.menu(ic::MORE, "Banners, privacy and more", &options);
    page.add_group(&tools);
    let stale = Notice::new(|| {});
    let error = {
        let store = Rc::clone(&f.notifications);
        Notice::new(move || store.clear_error())
    };
    page.add_top(&stale.root);
    page.add_top(&error.root);

    let v = Rc::new(View {
        ctx: ctx.clone(),
        store: Rc::clone(&f.notifications),
        demo,
        link: Rc::clone(&link),
        tab: Cell::new(Tab::Now),
        only: RefCell::default(),
        open: RefCell::default(),
        quiet_open: Cell::new(false),
        drafts: RefCell::default(),
        reply_open: RefCell::default(),
        sending: RefCell::default(),
        typing: RefCell::default(),
        pending: Cell::new(false),
        dnd: Cell::new(None),
        notes: RefCell::default(),
        groups: RefCell::default(),
        picks: RefCell::default(),
        narrow: Cell::new(false),
        offline,
        main,
        apps,
        apps_list,
        which,
        which_label,
        which_menu,
        count,
        clear: clear.clone(),
        search: search.clone(),
        options: options.clone(),
        tools: tools.root.clone(),
        stale,
        error,
        access,
        now,
        list,
        quiet,
        quiet_head: quiet_head.clone(),
        quiet_title,
        quiet_arrow,
        quiet_rows,
        earlier,
        earlier_model,
        earlier_shown: RefCell::default(),
        nothing,
        nothing_said: RefCell::default(),
    });
    earlier_list.set_factory(Some(&earlier_factory(&Rc::downgrade(&v))));

    // ---- Input ----
    search.set_key_capture_widget(Some(&root));
    let on = |f: fn(&Rc<View>)| {
        let weak = Rc::downgrade(&v);
        move || {
            if let Some(v) = weak.upgrade() {
                f(&v);
            }
        }
    };
    let go = on(View::render);
    search.connect_search_changed(move |_| go());
    search.connect_stop_search(|e| e.set_text(""));
    let go = on(View::ask_clear);
    clear.connect_clicked(move |_| go());
    let go = on(|v| {
        v.quiet_open.set(!v.quiet_open.get());
        v.render();
    });
    quiet_head.connect_clicked(move |_| go());
    let go = on(View::fill_options);
    options.connect_show(move |_| go());
    let weak = Rc::downgrade(&v);
    tabs.connect_changed(move |i| {
        if let Some(v) = weak.upgrade() {
            v.tab.set(if i == 0 { Tab::Now } else { Tab::Earlier });
            v.render();
        }
    });
    let keys = gtk::ShortcutController::new();
    keys.set_scope(gtk::ShortcutScope::Managed);
    let entry = search.downgrade();
    keys.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("<Control>f"),
        Some(gtk::CallbackAction::new(move |_, _| match entry.upgrade().filter(|e| e.is_mapped()) {
            Some(e) => {
                e.grab_focus();
                glib::Propagation::Stop
            }
            None => glib::Propagation::Proceed,
        })),
    ));
    root.add_controller(keys);
    for width in [LIST_FROM, STACK_W] {
        let bp = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            width,
            adw::LengthUnit::Px,
        ));
        if width == STACK_W {
            bp.add_setter(&head, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
        }
        bin.add_breakpoint(bp);
    }
    // The last one that fits applies, so the narrowest comes last.
    let weak = Rc::downgrade(&v);
    bin.connect_current_breakpoint_notify(move |b| {
        if let Some(v) = weak.upgrade() {
            v.narrow.set(b.current_breakpoint().is_some());
            v.schedule();
        }
    });

    // ---- Live sources ----
    for obs in [&f.notifications.changed, &f.notifications.icons_changed] {
        obs.add(on(View::schedule));
    }
    let go = on(View::schedule);
    link.connect(move |_| go());
    let go = on(View::schedule);
    ctx.state.listen(move |_, ch| {
        if ch.contains(Changes::SETTINGS | Changes::USB) {
            go();
        }
    });
    // The store forgets the previous phone's notifications; what was typed or chosen for it goes too.
    let weak = Rc::downgrade(&v);
    ctx.hub.subscribe(move |ev| {
        if let (HubEvent::PhoneChanged, Some(v)) = (ev, weak.upgrade()) {
            v.drafts.borrow_mut().clear();
            v.reply_open.borrow_mut().clear();
            v.open.borrow_mut().clear();
            v.only.replace(None);
            v.dnd.set(None);
            v.search.set_text("");
            v.render();
        }
    });
    let weak = Rc::downgrade(&v);
    glib::timeout_add_seconds_local(30, move || match weak.upgrade() {
        Some(v) => {
            // Ages, only while someone looks.
            if v.main.is_mapped() {
                v.schedule();
            }
            glib::ControlFlow::Continue
        }
        None => glib::ControlFlow::Break,
    });
    let weak = Rc::downgrade(&v);
    root.connect_map(move |_| {
        if let Some(v) = weak.upgrade() {
            v.read_dnd();
            v.schedule();
        }
    });
    v.render();
    let keep = RefCell::new(Some(v));
    root.connect_destroy(move |_| {
        keep.take();
    });
    page
}

fn scroller(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let s = gtk::ScrolledWindow::new();
    s.add_css_class("mac-scroll");
    s.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    s.set_vexpand(true);
    s.set_child(Some(child));
    s
}

fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        w.as_ref().add_css_class(class);
    } else {
        w.as_ref().remove_css_class(class);
    }
}

impl View {
    fn schedule(self: &Rc<Self>) {
        if self.pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(v) = weak.upgrade() {
                v.pending.set(false);
                v.render();
            }
        });
    }

    /// Alerting and quiet ones (labelled samples in a demo run without a phone).
    fn sections(&self) -> (Vec<NotificationItem>, Vec<NotificationItem>) {
        let (a, q) = self.store.sections();
        if self.demo && a.is_empty() && q.is_empty() {
            let items = notifications::sample_items(policy::now_ms());
            return policy::split_sections(items, notifications::is_quiet, |i| i.post_time_ms, |i| i.key.clone());
        }
        (a, q)
    }

    fn visible(&self, i: &NotificationItem, query: &str) -> bool {
        self.only.borrow().as_ref().is_none_or(|p| *p == i.package) && matches_search(i, query)
    }

    fn render(self: &Rc<Self>) {
        let link = self.link.get();
        let (alerting, quiet) = self.sections();
        let history = self.store.history();
        // One that is gone takes its draft with it.
        {
            let here = |k: &String| alerting.iter().chain(&quiet).any(|i| i.key == *k);
            self.drafts.borrow_mut().retain(|k, _| here(k));
            self.reply_open.borrow_mut().retain(here);
        }
        let known = !alerting.is_empty() || !quiet.is_empty() || !history.is_empty();
        let offline = match link {
            Link::Live => false,
            Link::Starting | Link::Unpaired => true,
            // The last known ones stay readable, and say so.
            Link::Waiting | Link::Offline => !known,
        };
        self.offline.update(link);
        self.offline.root.set_visible(offline);
        for w in [self.main.upcast_ref::<gtk::Widget>(), self.search.upcast_ref(), self.tools.upcast_ref()] {
            w.set_visible(!offline);
        }
        let access = self.render_notices(link, offline);
        if offline {
            return;
        }
        let live = link == Link::Live;
        let tab = self.tab.get();
        let query = self.search.text().to_string();
        let present: Vec<NotificationItem> = match tab {
            Tab::Now => alerting.iter().chain(&quiet).cloned().collect(),
            Tab::Earlier => history.iter().map(|e| e.item.clone()).collect(),
        };
        let muted = self.store.muted();
        self.render_apps(&present, &muted);

        let now = policy::now_ms();
        let shown = match tab {
            Tab::Now => self.render_now(&alerting, &quiet, &muted, &query, live, now),
            Tab::Earlier => self.render_earlier(&history, &query),
        };
        self.now.set_visible(tab == Tab::Now && (shown > 0 || access));
        self.earlier.set_visible(tab == Tab::Earlier && shown > 0);
        self.count.set_text(&match (shown, live) {
            (0, _) => String::new(),
            (1, true) => "1 notification".to_owned(),
            (n, true) => format!("{n} notifications"),
            (n, false) => format!("{n}, not live"),
        });
        let filtered = !query.trim().is_empty() || self.only.borrow().is_some();
        let clearable = match tab {
            Tab::Now => live && alerting.iter().any(|i| !i.is_ongoing),
            Tab::Earlier => !history.is_empty(),
        };
        set_button(&self.clear, if tab == Tab::Now { "Clear all" } else { "Forget" }, None);
        self.clear.set_tooltip_text(Some(match tab {
            Tab::Now => "Dismiss every notification on the phone",
            Tab::Earlier => "Forget this session's notifications. They are never written to disk.",
        }));
        self.clear.set_visible(clearable);
        // With the access card on screen, that is the message.
        self.say_nothing(shown == 0 && (filtered || !access), filtered);
    }

    fn render_now(
        self: &Rc<Self>,
        alerting: &[NotificationItem],
        quiet: &[NotificationItem],
        muted: &[String],
        query: &str,
        live: bool,
        now: i64,
    ) -> usize {
        let mut used: HashSet<String> = HashSet::new();
        let shown: Vec<NotificationItem> = alerting.iter().filter(|i| self.visible(i, query)).cloned().collect();
        let hushed: Vec<NotificationItem> = quiet.iter().filter(|i| self.visible(i, query)).cloned().collect();
        // A search or a chosen app looks inside everything.
        let all = !query.trim().is_empty() || self.only.borrow().is_some();
        let groups: Vec<gtk::Widget> = group_by_app(&shown)
            .iter()
            .map(|(p, items)| self.group(p, items, muted.contains(p), all, live, now, &mut used))
            .collect();
        sync_children(&self.list, &groups);
        self.list.set_visible(!groups.is_empty());
        let open = all || self.quiet_open.get();
        let rows: Vec<gtk::Widget> =
            if open { hushed.iter().map(|i| self.note(i, true, live, now, &mut used)).collect() } else { Vec::new() };
        sync_children(&self.quiet_rows, &rows);
        self.quiet.set_visible(!hushed.is_empty());
        self.quiet_title.set_text(&format!("Silent and ongoing, {}", hushed.len()));
        self.quiet_arrow.set_path(if open { ic::DOWN } else { ic::CHEVRON });
        self.quiet_head.update_state(&[gtk::accessible::State::Expanded(Some(open))]);
        self.notes.borrow_mut().retain(|k, _| used.contains(k));
        self.groups.borrow_mut().retain(|_, g| g.root.parent().is_some());
        shown.len() + hushed.len()
    }

    // ---- Notices ----

    /// `true` while the card about missing access shows.
    fn render_notices(&self, link: Link, offline: bool) -> bool {
        let access = if self.demo || link != Link::Live || offline {
            Access::Fine
        } else {
            let granted = self.ctx.state.with(|d| d.permissions.map(|p| p.notification_listener_granted));
            access_of(self.store.listener_bound(), granted)
        };
        self.access.set_visible(access == Access::Missing);
        let line = match link {
            _ if offline => None,
            _ if access == Access::NotRunning => Some(
                "Notification access is on, but Android has not started Conduit's listener. On the phone, turn the access off and on again.".to_owned(),
            ),
            Link::Live if access == Access::Fine && !self.demo => self.store.stale_banner(),
            Link::Waiting => Some("Reconnecting to the phone".to_owned()),
            Link::Offline => Some("The phone is not connected. These are from before.".to_owned()),
            _ => None,
        };
        match line {
            Some(l) => self.stale.show(if link == Link::Waiting { NoticeKind::Wait } else { NoticeKind::Info }, &l, ""),
            None => self.stale.hide(),
        }
        match self.store.last_error() {
            Some(e) => self.error.show(NoticeKind::Bad, &e, "Dismiss"),
            None => self.error.hide(),
        }
        access == Access::Missing
    }

    fn say_nothing(self: &Rc<Self>, show: bool, filtered: bool) {
        self.nothing.set_visible(show);
        if !show {
            return;
        }
        let (path, title, line, action) = if filtered {
            (ic::SEARCH, "No matches", "Nothing here matches this search or app.", "Show everything")
        } else if self.tab.get() == Tab::Earlier {
            (
                ic::CLOCK,
                "Nothing earlier",
                "What you dismiss, or what leaves the phone, is kept here until Conduit quits. It is never written to disk.",
                "",
            )
        } else {
            (ic::BELL, "No notifications", "New ones appear here and, unless paused, as banners on this computer.", "")
        };
        if self.nothing_said.replace(title.to_owned()) == title {
            return;
        }
        while let Some(c) = self.nothing.first_child() {
            self.nothing.remove(&c);
        }
        let b = (!action.is_empty()).then(|| {
            let b = button(action, None, Kind::Normal);
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(v) = weak.upgrade() {
                    v.search.set_text("");
                    v.only.replace(None);
                    v.render();
                }
            });
            b
        });
        self.nothing.append(&crate::design::mac::empty(path, title, line, b));
    }

    // ---- The apps at the left ----

    fn choose(self: &Rc<Self>, package: Option<String>) {
        self.only.replace(package);
        self.now.vadjustment().set_value(0.0);
        self.render();
    }

    fn render_apps(self: &Rc<Self>, present: &[NotificationItem], muted: &[String]) {
        let mut apps = apps_of(present);
        apps.sort_by_key(|(_, n)| n.to_lowercase());
        // The chosen app left the list: widen again instead of showing nothing.
        if self.only.borrow().as_ref().is_some_and(|o| !apps.iter().any(|(p, _)| p == o)) {
            self.only.replace(None);
        }
        let only = self.only.borrow().clone();
        let narrow = self.narrow.get();
        let choice = apps.len() > 1;
        self.apps.set_visible(!narrow && choice);
        self.which.set_visible(narrow && choice);
        let chosen = only.as_ref().and_then(|o| apps.iter().find(|(p, _)| p == o)).map(|(_, n)| n.clone());
        self.which_label.set_text(chosen.as_deref().unwrap_or("All apps"));

        if narrow {
            if !self.which_menu.is_visible() {
                let all = [(None, "All apps".to_owned())].into_iter();
                let items: Vec<MenuItem> = all
                    .chain(apps.iter().map(|(p, n)| (Some(p.clone()), n.clone())))
                    .map(|(p, n)| {
                        let (weak, on) = (Rc::downgrade(self), p == only);
                        MenuItem::new(&n, None, move || {
                            if let Some(v) = weak.upgrade() {
                                v.choose(p.clone());
                            }
                        })
                        .checked(on)
                    })
                    .collect();
                menu(&self.which_menu, &items);
            }
            return;
        }
        let mut picks = self.picks.borrow_mut();
        let mut widgets: Vec<gtk::Widget> = Vec::new();
        let everything = (String::new(), "All apps".to_owned());
        for (package, name) in std::iter::once(&everything).chain(&apps) {
            let p = picks.entry(package.clone()).or_insert_with(|| self.pick(package, name));
            let n = if package.is_empty() { present.len() } else { present.iter().filter(|i| i.package == *package).count() };
            p.count.set_text(&n.to_string());
            p.muted.set_visible(muted.contains(package));
            let on = only.as_deref().unwrap_or("") == package;
            set_class(&p.button, "on", on);
            p.button.update_state(&[gtk::accessible::State::Selected(Some(on))]);
            widgets.push(p.button.clone().upcast());
        }
        sync_children(&self.apps_list, &widgets);
        picks.retain(|_, p| p.button.parent().is_some());
    }

    fn pick(self: &Rc<Self>, package: &str, name: &str) -> Pick {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 9);
        if package.is_empty() {
            let i = icon(ic::BELL, 18);
            i.set_size_request(20, 20);
            row.append(&i);
        } else {
            let t = AppTile::new(20);
            self.dress(&t, package, name);
            row.append(&t);
        }
        let l = gtk::Label::builder().label(name).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build();
        row.append(&l);
        let muted = icon(ic::MUTE, 14);
        muted.add_css_class("mac-mut");
        row.append(&muted);
        let count = gtk::Label::new(None);
        count.add_css_class("mac-tiny");
        count.add_css_class("mac-tnum");
        row.append(&count);
        let b = gtk::Button::builder().child(&row).build();
        b.add_css_class("mac-pick");
        set_accessible_label(&b, name, false);
        let (weak, p) = (Rc::downgrade(self), package.to_owned());
        b.connect_clicked(move |_| {
            if let Some(v) = weak.upgrade() {
                v.choose(Some(p.clone()).filter(|p| !p.is_empty()));
            }
        });
        Pick { button: b, count, muted: muted.upcast() }
    }

    /// The app's icon, or its letter. `true`: the real one.
    fn dress(&self, t: &AppTile, package: &str, name: &str) -> bool {
        if let Some(i) = self.store.app_icon(package) {
            t.set_picture(&i);
            return true;
        }
        match super::apps::sample_tile(package).filter(|_| self.demo) {
            Some((path, colour)) => t.set_symbol(path, colour),
            None => t.set_letter(name),
        }
        false
    }

    // ---- An app and its notifications ----

    #[allow(clippy::too_many_arguments)]
    fn group(
        self: &Rc<Self>,
        package: &str,
        items: &[NotificationItem],
        muted: bool,
        all: bool,
        live: bool,
        now: i64,
        used: &mut HashSet<String>,
    ) -> gtk::Widget {
        let opened = self.open.borrow().contains(package);
        let (n, rest) = split(items.len(), all || opened);
        let rows: Vec<gtk::Widget> = items.iter().take(n).map(|i| self.note(i, false, live, now, used)).collect();
        let name = items.first().map(|i| notifications::app_name(i).to_owned()).unwrap_or_default();
        let mut groups = self.groups.borrow_mut();
        let g = groups.entry(package.to_owned()).or_insert_with(|| self.new_group(package, &name));
        if !g.real.get() {
            g.real.set(self.dress(&g.tile, package, &name));
        }
        g.count.set_text(&match (items.len(), muted) {
            (1, false) => String::new(),
            (n, false) => n.to_string(),
            (1, true) => "Banners muted".to_owned(),
            (n, true) => format!("{n}, banners muted"),
        });
        let local = items.iter().all(|i| notifications::is_local_key(&i.key));
        g.mute.set_visible(!local && conduit_scrcpy::names::is_valid_package(package));
        if g.muted.replace(muted) != muted {
            if let Some(i) = g.mute.child().and_downcast::<Icon>() {
                i.set_path(if muted { ic::MUTE } else { ic::SOUND });
            }
            set_accessible_label(&g.mute, mute_label(muted), true);
        }
        g.clear.set_visible(live && items.iter().filter(|i| !i.is_ongoing).count() > 1);
        g.clear.set_sensitive(true);
        sync_children(&g.rows, &rows);
        g.more.set_visible(rest > 0 || (opened && !all && items.len() > AT_ONCE + 1));
        g.more.set_label(&if rest > 0 { format!("Show {rest} more") } else { "Show fewer".to_owned() });
        g.root.clone().upcast()
    }

    fn new_group(self: &Rc<Self>, package: &str, name: &str) -> Group {
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).accessible_role(gtk::AccessibleRole::Group).build();
        root.update_property(&[gtk::accessible::Property::Label(name)]);
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.set_margin_start(4);
        head.set_size_request(-1, 28);
        let tile = AppTile::new(20);
        head.append(&tile);
        let t = gtk::Label::builder().label(name).ellipsize(gtk::pango::EllipsizeMode::End).accessible_role(gtk::AccessibleRole::Heading).build();
        t.add_css_class("mac-h2");
        head.append(&t);
        let count = small("");
        count.set_hexpand(true);
        head.append(&count);
        let mute = icon_button(ic::SOUND, mute_label(false));
        let is_muted = Rc::new(Cell::new(false));
        let (store, p, state, ctx, app) =
            (Rc::clone(&self.store), package.to_owned(), Rc::clone(&is_muted), self.ctx.clone(), name.to_owned());
        mute.connect_clicked(move |_| {
            let mute = !state.get();
            store.set_muted(&p, mute);
            ctx.toast(&format!("{app}: banners {}", if mute { "muted" } else { "on" }));
        });
        let clear = button("Clear", None, Kind::Normal);
        clear.add_css_class("compact");
        set_accessible_label(&clear, &format!("Dismiss every {name} notification on the phone"), true);
        let (store, p) = (Rc::clone(&self.store), package.to_owned());
        clear.connect_clicked(move |b| {
            b.set_sensitive(false);
            store.dismiss_app(&p);
        });
        head.append(&mute);
        head.append(&clear);
        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("mac-card");
        card.set_overflow(gtk::Overflow::Hidden);
        let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let more = gtk::Button::with_label("");
        more.add_css_class("mac-more-row");
        let (weak, p) = (Rc::downgrade(self), package.to_owned());
        more.connect_clicked(move |_| {
            let Some(v) = weak.upgrade() else { return };
            if !v.open.borrow_mut().remove(&p) {
                v.open.borrow_mut().insert(p.clone());
            }
            v.render();
        });
        card.append(&rows);
        card.append(&more);
        root.append(&head);
        root.append(&card);
        Group { root, tile, real: Cell::new(false), count, muted: is_muted, mute, clear, rows, more }
    }

    /// The row of one notification: the existing one while nothing it shows has changed.
    fn note(self: &Rc<Self>, i: &NotificationItem, show_app: bool, live: bool, now: i64, used: &mut HashSet<String>) -> gtk::Widget {
        used.insert(i.key.clone());
        let sig = {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (&i.app_label, &i.title, &i.text, &i.otp, i.redacted, i.is_ongoing, live, show_app).hash(&mut h);
            for a in &i.actions {
                (a.index, &a.title, a.has_reply).hash(&mut h);
            }
            self.sending.borrow().contains(&i.key).hash(&mut h);
            (show_app && self.store.app_icon(&i.package).is_some()).hash(&mut h);
            h.finish()
        };
        let typing = self.typing.borrow().as_deref() == Some(i.key.as_str());
        let age = age_line(None, i.post_time_ms, now);
        if let Some(n) = self.notes.borrow().get(&i.key).filter(|n| n.sig == sig || typing) {
            n.age.set_text(&age);
            return n.root.clone().upcast();
        }
        let n = self.new_note(i, show_app, live, sig);
        n.age.set_text(&age);
        let root = n.root.clone();
        self.notes.borrow_mut().insert(i.key.clone(), n);
        root.upcast()
    }

    fn new_note(self: &Rc<Self>, i: &NotificationItem, show_app: bool, live: bool, sig: u64) -> Note {
        let app = notifications::app_name(i);
        let (title, body) = texts(i);
        let root = gtk::Box::builder().spacing(12).accessible_role(gtk::AccessibleRole::Group).build();
        root.add_css_class("mac-note");
        set_accessible_label(&root, &format!("{app}, {title}"), false);
        if show_app {
            let t = AppTile::new(28);
            t.set_valign(gtk::Align::Start);
            self.dress(&t, &i.package, app);
            root.append(&t);
        }
        let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
        col.set_hexpand(true);
        col.set_valign(gtk::Align::Center);
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let t = strong(&title);
        t.set_ellipsize(gtk::pango::EllipsizeMode::End);
        top.append(&t);
        if show_app && title != app {
            let a = small(app);
            a.set_ellipsize(gtk::pango::EllipsizeMode::End);
            top.append(&a);
        }
        let age = gtk::Label::builder().halign(gtk::Align::End).build();
        for c in ["mac-tiny", "mac-tnum", "mac-age"] {
            age.add_css_class(c);
        }
        // The cross takes the place of the time under the pointer.
        let end = gtk::Overlay::builder().child(&age).hexpand(true).halign(gtk::Align::End).valign(gtk::Align::Center).build();
        if live && !i.is_ongoing {
            root.add_css_class("can");
            let x = icon_button(ic::CLOSE, "Dismiss on the phone");
            x.add_css_class("mac-x");
            x.set_halign(gtk::Align::End);
            end.add_overlay(&x);
            let (store, key) = (Rc::clone(&self.store), i.key.clone());
            x.connect_clicked(move |b| {
                b.set_sensitive(false);
                store.dismiss(&key);
                // Refused by the phone: the button must work again.
                let b = b.downgrade();
                glib::timeout_add_local_once(Duration::from_secs(4), move || {
                    if let Some(b) = b.upgrade() {
                        b.set_sensitive(true);
                    }
                });
            });
        }
        top.append(&end);
        col.append(&top);
        if !body.trim().is_empty() {
            let b = wrapped(small(&body));
            b.set_lines(4);
            b.set_ellipsize(gtk::pango::EllipsizeMode::End);
            col.append(&b);
        }
        self.add_actions(&col, i, live);
        root.append(&col);
        Note { root, age, sig }
    }

    /// The code, the phone's buttons and the reply. The line wraps: their names can be long.
    fn add_actions(self: &Rc<Self>, col: &gtk::Box, i: &NotificationItem, live: bool) {
        let bar = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .max_children_per_line(6)
            .column_spacing(8)
            .row_spacing(6)
            .halign(gtk::Align::Start)
            .margin_top(6)
            .build();
        let add = |w: &gtk::Widget| {
            bar.append(w);
            if let Some(c) = w.parent() {
                c.set_focusable(false);
            }
        };
        let small_button = |label: &str| {
            let b = button(label, None, Kind::Normal);
            b.add_css_class("compact");
            b
        };
        if let Some(c) = otp_for(i) {
            let l = gtk::Label::new(Some(&notifications::mask_code(&c)));
            l.add_css_class("mac-code");
            add(l.upcast_ref());
            add(self.copy_button(c).upcast_ref());
        }
        let mut reply = None;
        if live && !i.redacted {
            for a in i.actions.iter().filter(|a| !a.has_reply && !a.title.trim().is_empty()).take(3) {
                let b = small_button(&a.title);
                let (store, key, index, ctx, title) =
                    (Rc::clone(&self.store), i.key.clone(), a.index, self.ctx.clone(), a.title.clone());
                b.connect_clicked(move |_| {
                    store.invoke(&key, index);
                    if !notifications::is_local_key(&key) {
                        ctx.toast(&format!("“{title}” sent to the phone"));
                    }
                });
                add(b.upcast_ref());
            }
            if i.actions.iter().any(|a| a.has_reply) {
                let b = button("Reply", Some(ic::REPLY), Kind::Normal);
                b.add_css_class("compact");
                let open = self.reply_open.borrow().contains(&i.key);
                let (line, entry) = self.reply_line(i);
                line.set_visible(open);
                b.update_state(&[gtk::accessible::State::Expanded(Some(open))]);
                let (weak, key, l) = (Rc::downgrade(self), i.key.clone(), line.clone());
                b.connect_clicked(move |b| {
                    let Some(v) = weak.upgrade() else { return };
                    let on = !l.is_visible();
                    l.set_visible(on);
                    b.update_state(&[gtk::accessible::State::Expanded(Some(on))]);
                    if on {
                        v.reply_open.borrow_mut().insert(key.clone());
                        entry.grab_focus();
                    } else {
                        v.reply_open.borrow_mut().remove(&key);
                    }
                });
                add(b.upcast_ref());
                reply = Some(line);
            }
        }
        if bar.first_child().is_some() {
            col.append(&bar);
        }
        if let Some(l) = reply {
            col.append(&l);
        }
    }

    fn copy_button(&self, code: String) -> gtk::Button {
        let b = button("Copy code", None, Kind::Normal);
        b.add_css_class("compact");
        set_accessible_label(&b, "Copy the one-time code (never synced to the phone)", true);
        let store = Rc::clone(&self.store);
        b.connect_clicked(move |b| {
            store.copy_code(&code);
            set_button(b, "Copied", None);
            let b = b.downgrade();
            glib::timeout_add_local_once(Duration::from_secs(2), move || {
                if let Some(b) = b.upgrade() {
                    set_button(&b, "Copy code", None);
                }
            });
        });
        b
    }

    fn reply_line(self: &Rc<Self>, i: &NotificationItem) -> (gtk::Box, gtk::Entry) {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        line.set_margin_top(8);
        let entry = crate::design::mac::text_field(&format!("Reply to {}", notifications::app_name(i)));
        entry.set_hexpand(true);
        entry.set_max_length(4096);
        if let Some(d) = self.drafts.borrow().get(&i.key) {
            entry.set_text(d);
        }
        let sending = self.sending.borrow().contains(&i.key);
        entry.set_sensitive(!sending);
        let send = button("Send", None, Kind::Primary);
        set_accessible_label(&send, "Send reply", false);
        send.set_sensitive(!sending && !entry.text().trim().is_empty());
        line.append(&entry);
        if sending {
            let s = gtk::Spinner::new();
            s.add_css_class("mac-spin");
            s.start();
            line.append(&s);
        }
        line.append(&send);

        let (weak, key, s) = (Rc::downgrade(self), i.key.clone(), send.downgrade());
        entry.connect_changed(move |e| {
            let t = e.text().to_string();
            if let Some(s) = s.upgrade() {
                s.set_sensitive(!t.trim().is_empty());
            }
            if let Some(v) = weak.upgrade() {
                if t.is_empty() {
                    v.drafts.borrow_mut().remove(&key);
                } else {
                    v.drafts.borrow_mut().insert(key.clone(), t);
                }
            }
        });
        // While typing, this row waits with its updates until the keyboard leaves it.
        let focus = gtk::EventControllerFocus::new();
        let (weak, key) = (Rc::downgrade(self), i.key.clone());
        focus.connect_enter(move |_| {
            if let Some(v) = weak.upgrade() {
                v.typing.replace(Some(key.clone()));
            }
        });
        let weak = Rc::downgrade(self);
        focus.connect_leave(move |_| {
            if let Some(v) = weak.upgrade() {
                v.typing.replace(None);
                v.schedule();
            }
        });
        entry.add_controller(focus);

        let submit: Rc<dyn Fn()> = {
            let (weak, key, entry) = (Rc::downgrade(self), i.key.clone(), entry.downgrade());
            Rc::new(move || {
                let Some((v, e)) = weak.upgrade().zip(entry.upgrade()) else { return };
                v.send_reply(&key, e.text().to_string());
            })
        };
        let s = Rc::clone(&submit);
        entry.connect_activate(move |_| s());
        send.connect_clicked(move |_| submit());
        (line, entry)
    }

    fn send_reply(self: &Rc<Self>, key: &str, text: String) {
        if text.trim().is_empty() || !self.sending.borrow_mut().insert(key.to_owned()) {
            return;
        }
        let (weak, k) = (Rc::downgrade(self), key.to_owned());
        self.store.reply(key, text, move |ok| {
            let Some(v) = weak.upgrade() else { return };
            v.sending.borrow_mut().remove(&k);
            if ok {
                v.drafts.borrow_mut().remove(&k);
                v.reply_open.borrow_mut().remove(&k);
                if !notifications::is_local_key(&k) {
                    v.ctx.toast("Reply sent");
                }
            }
            v.typing.replace(None);
            v.schedule();
        });
        // Shows the spinner: the line is rebuilt, insensitive.
        self.typing.replace(None);
        self.schedule();
    }

    // ---- Earlier ----

    fn render_earlier(&self, history: &[HistoryEntry], query: &str) -> usize {
        let shown: Vec<&HistoryEntry> = history.iter().filter(|e| self.visible(&e.item, query)).collect();
        let sig: Vec<(String, i64, bool)> =
            shown.iter().map(|e| (e.item.key.clone(), e.removed_ms, self.store.app_icon(&e.item.package).is_some())).collect();
        let minute = policy::now_ms() / 60_000;
        let sig: Vec<(String, i64, bool)> = std::iter::once((String::new(), minute, false)).chain(sig).collect();
        if *self.earlier_shown.borrow() != sig {
            let rows: Vec<glib::BoxedAnyObject> = shown.iter().map(|e| glib::BoxedAnyObject::new((*e).clone())).collect();
            self.earlier_model.splice(0, self.earlier_model.n_items(), &rows);
            self.earlier_shown.replace(sig);
        }
        shown.len()
    }

    // ---- Menu ----

    fn fill_options(self: &Rc<Self>) {
        let (banners, hide) = {
            let s = self.ctx.settings.borrow();
            (s.floating_alerts, s.hide_sensitive_apps)
        };
        let ctx = self.ctx.clone();
        let mut items = vec![MenuItem::new("Show as banners here", None, move || {
            ctx.update_settings(move |s| s.floating_alerts = !banners);
            ctx.toast(if banners { "Banners paused on this computer" } else { "Banners on" });
        })
        .checked(banners)];
        let ctx = self.ctx.clone();
        items.push(
            MenuItem::new("Hide bank, wallet and code apps", None, move || {
                ctx.update_settings(move |s| s.hide_sensitive_apps = !hide);
                ctx.hub.set_hide_sensitive_apps(!hide);
                ctx.toast(if hide { "Sensitive apps are shown in new alerts" } else { "Sensitive apps are hidden from new alerts" });
            })
            .checked(hide),
        );
        // Only once the phone said what it is: a switch that guesses would lie.
        if let Some(on) = self.dnd.get().filter(|_| home::adb_available(&self.ctx)) {
            let weak = Rc::downgrade(self);
            items.push(
                MenuItem::new("Do Not Disturb on the phone", None, move || {
                    let Some(v) = weak.upgrade() else { return };
                    let weak = Rc::downgrade(&v);
                    toggle_dnd(&v.ctx, move |state| {
                        if let Some(v) = weak.upgrade() {
                            v.dnd.set(state);
                        }
                    });
                })
                .checked(on),
            );
        }
        items.push(MenuItem::Separator);
        let store = Rc::clone(&self.store);
        items.push(MenuItem::new("Show a test notification", None, move || store.show_test_alert()));
        let (store, ctx) = (Rc::clone(&self.store), self.ctx.clone());
        items.push(
            MenuItem::new("Forget earlier ones", None, move || {
                store.clear_history();
                ctx.toast("Session history forgotten");
            })
            .enabled(!self.store.history().is_empty()),
        );
        let ctx = self.ctx.clone();
        items.push(MenuItem::new("Notification settings", None, move || ctx.navigate(crate::ui::Section::Settings)));
        menu(&self.options, &items);
    }

    fn ask_clear(self: &Rc<Self>) {
        if self.tab.get() == Tab::Earlier {
            self.store.clear_history();
            return self.ctx.toast("Session history forgotten");
        }
        let n = self.store.sections().0.iter().filter(|i| !i.is_ongoing).count();
        let store = Rc::clone(&self.store);
        confirm(
            &self.ctx,
            "Clear all notifications?",
            &format!("This dismisses {n} notification{} on the phone too. Ongoing ones stay.", if n == 1 { "" } else { "s" }),
            "Clear all",
            move || store.clear_all(),
        );
    }

    fn read_dnd(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        read_dnd(&self.ctx, move |on| {
            if let Some(v) = weak.upgrade() {
                v.dnd.set(on);
            }
        });
    }
}

/// Title and text as they may be shown: codes masked, hidden content named as such.
fn texts(i: &NotificationItem) -> (String, String) {
    let code = otp_for(i);
    let mask = |t: &str| match &code {
        Some(c) => notifications::mask_code_in(t, c),
        None => t.to_owned(),
    };
    if i.redacted {
        return (notifications::app_name(i).to_owned(), "Hidden, because this app is treated as sensitive".to_owned());
    }
    let title = if i.title.trim().is_empty() { notifications::app_name(i).to_owned() } else { mask(&i.title) };
    (title, mask(&i.text))
}

/// Rows of "Earlier": app, title, text, when it left. Reused while the list scrolls.
fn earlier_factory(view: &Weak<View>) -> gtk::SignalListItemFactory {
    struct Row {
        tile: AppTile,
        title: gtk::Label,
        body: gtk::Label,
        age: gtk::Label,
        copy: gtk::Button,
        code: RefCell<Option<String>>,
    }
    let rows: Rc<RefCell<HashMap<gtk::ListItem, Rc<Row>>>> = Rc::default();
    let f = gtk::SignalListItemFactory::new();
    let (weak, all) = (view.clone(), Rc::clone(&rows));
    f.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        item.set_activatable(false);
        item.set_focusable(false);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let tile = AppTile::new(34);
        let words = gtk::Box::new(gtk::Orientation::Vertical, 1);
        words.set_hexpand(true);
        words.set_valign(gtk::Align::Center);
        let (title, body) = (strong(""), small(""));
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        body.set_ellipsize(gtk::pango::EllipsizeMode::End);
        words.append(&title);
        words.append(&body);
        let copy = button("Copy code", None, Kind::Normal);
        copy.add_css_class("compact");
        let age = gtk::Label::new(None);
        age.add_css_class("mac-tiny");
        age.add_css_class("mac-tnum");
        line.append(&tile);
        line.append(&words);
        line.append(&copy);
        line.append(&age);
        item.set_child(Some(&line));
        let r = Rc::new(Row { tile, title, body, age, copy: copy.clone(), code: RefCell::default() });
        let (weak, me) = (weak.clone(), Rc::downgrade(&r));
        copy.connect_clicked(move |_| {
            let code = me.upgrade().and_then(|r| r.code.borrow().clone());
            if let (Some(v), Some(c)) = (weak.upgrade(), code) {
                v.store.copy_code(&c);
                v.ctx.toast("Code copied");
            }
        });
        all.borrow_mut().insert(item.clone(), r);
    });
    let (weak, all) = (view.clone(), Rc::clone(&rows));
    f.connect_bind(move |_, item| {
        let (Some(v), Some(item)) = (weak.upgrade(), item.downcast_ref::<gtk::ListItem>()) else { return };
        let Some(r) = all.borrow().get(item).map(Rc::clone) else { return };
        let Some(e) = item.item().and_downcast::<glib::BoxedAnyObject>() else { return };
        let e = e.borrow::<HistoryEntry>();
        let app = notifications::app_name(&e.item);
        let (title, body) = texts(&e.item);
        v.dress(&r.tile, &e.item.package, app);
        r.title.set_text(&title);
        r.body.set_text(&if title == app || body.is_empty() { body.replace('\n', " ") } else { format!("{app}: {}", body.replace('\n', " ")) });
        r.age.set_text(&age_line(Some(e.removed_ms), e.item.post_time_ms, policy::now_ms()));
        let code = otp_for(&e.item);
        r.copy.set_visible(code.is_some());
        r.code.replace(code);
    });
    let all = Rc::clone(&rows);
    f.connect_unbind(move |_, item| {
        // No content stays in rows that are not on screen.
        if let Some(r) = item.downcast_ref::<gtk::ListItem>().and_then(|i| all.borrow().get(i).map(Rc::clone)) {
            r.title.set_text("");
            r.body.set_text("");
            r.code.replace(None);
        }
    });
    f.connect_teardown(move |_, item| {
        if let Some(i) = item.downcast_ref::<gtk::ListItem>() {
            rows.borrow_mut().remove(i);
        }
    });
    f
}

/// Notification access is off: the exact steps, including Android 15/16 Restricted Settings.
fn access_card() -> gtk::Box {
    let b = crate::design::mac::card();
    b.set_accessible_role(gtk::AccessibleRole::Group);
    b.set_spacing(10);
    let t = strong("Notification access is off on the phone");
    t.set_accessible_role(gtk::AccessibleRole::Heading);
    b.append(&t);
    b.append(&wrapped(small("Conduit needs it on the phone before any notification can reach this computer. Only you can turn it on, and only there.")));
    for (n, line) in ACCESS_STEPS {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let num = gtk::Label::new(Some(n));
        num.add_css_class("mac-step");
        num.set_valign(gtk::Align::Start);
        row.append(&num);
        let l = wrapped(value(line));
        l.set_hexpand(true);
        row.append(&l);
        b.append(&row);
    }
    b.set_visible(false);
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_groups_fold_but_never_for_one() {
        assert_eq!(split(2, false), (2, 0));
        assert_eq!(split(4, false), (4, 0));
        assert_eq!(split(5, false), (3, 2));
        assert_eq!(split(9, true), (9, 0));
    }

    #[test]
    fn hidden_content_and_codes_never_show() {
        let mut found = 0;
        for mut i in notifications::sample_items(1_000_000) {
            let (title, body) = texts(&i);
            if let Some(c) = otp_for(&i) {
                found += 1;
                assert!(!title.contains(&c) && !body.contains(&c));
            }
            let secret = std::mem::take(&mut i.text);
            i.text = secret.clone();
            i.redacted = true;
            let (title, body) = texts(&i);
            assert_eq!(title, notifications::app_name(&i));
            assert!(secret.is_empty() || !body.contains(&secret));
        }
        assert!(found > 0, "the samples have a code");
    }
}
