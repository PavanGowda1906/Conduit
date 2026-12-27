//! The window: sidebar | page | phone pane. The sidebar can be folded away (remembered) and lies over
//! the page in a narrow window. The toolbar shows the visible page's title and tools; the pane
//! (`mirror::dock::MirrorHost`) is beside the content column and belongs to the mirror.

use crate::design::mac::{ic, icon, tinted, tokens, Icon, Page, Side, Tint, ToolGroup, WindowButtons};
use crate::design::widgets::command::CommandBar;
use crate::design::widgets::{set_accessible_label, text};
use crate::design::demo;
use crate::ui::window as old;
use crate::ui::{Ctx, Immersion, Section};
use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// `Settings::extra`: the sidebar is folded away.
const KEY_FOLDED: &str = "mac_sidebar_folded";
/// The least size of the page beside the sidebar.
const LEAST: (i32, i32) = (320, 420);

/// The sidebar: `(head, pages)`; Settings and the phone are at its foot.
const NAV: [(&str, &[Section]); 2] = [
    ("", &[Section::Home, Section::Mirror, Section::Camera, Section::PcMode]),
    ("On your phone", &[Section::Files, Section::Photos, Section::Apps, Section::Alerts, Section::Clipboard]),
];

/// Icon and colour of a page in the sidebar.
pub fn look(s: Section) -> (&'static str, Tint) {
    match s {
        Section::Home => (ic::HOME, Tint::Home),
        Section::Mirror => (ic::PHONE, Tint::Phone),
        Section::Camera => (ic::CAMERA, Tint::Camera),
        Section::PcMode => (ic::DESKTOP, Tint::Desktop),
        Section::Files => (ic::FOLDER, Tint::Files),
        Section::Photos => (ic::PHOTO, Tint::Photos),
        Section::Apps => (ic::APPS, Tint::Apps),
        Section::Alerts => (ic::BELL, Tint::Red),
        Section::Clipboard => (ic::CLIPBOARD, Tint::Orange),
        Section::Settings | Section::Activity => (ic::SETTINGS, Tint::Muted),
    }
}

/// The key the phone's pane knows a page by.
fn pane_key(s: Section) -> &'static str {
    if s == Section::Mirror { "phone" } else { s.id() }
}

thread_local!(static SPLIT: glib::WeakRef<adw::OverlaySplitView> = glib::WeakRef::new());

/// Shows or hides the sidebar (F9), for whoever draws a toolbar where the shell's own is covered.
pub fn toggle_sidebar() {
    if let Some(s) = SPLIT.with(|s| s.upgrade()) {
        s.set_show_sidebar(!s.shows_sidebar());
    }
}

struct Item {
    section: Section,
    icon: Icon,
    button: gtk::Button,
    badge: gtk::Label,
}

struct Shell {
    ctx: Ctx,
    win: glib::WeakRef<adw::ApplicationWindow>,
    split: adw::OverlaySplitView,
    toolbar: gtk::Widget,
    titles: gtk::Stack,
    stack: gtk::Stack,
    pages: RefCell<HashMap<&'static str, Rc<Page>>>,
    items: Vec<Item>,
    /// Window buttons, in the sidebar's head and in the toolbar at both ends.
    lights: [gtk::Widget; 3],
    side: Cell<Side>,
    sidebar_button: gtk::Widget,
    phone_button: gtk::Widget,
    current: Cell<Section>,
    narrow: Cell<bool>,
    /// What the user chose for the wide window.
    folded: Cell<bool>,
    /// The sidebar moves because the window did, not the user.
    following: Cell<bool>,
    immersion: Cell<Immersion>,
}

fn nav_button(s: Section) -> Item {
    let (path, tint) = look(s);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 13);
    let icon = tinted(path, 20, tint).weight(1.7);
    row.append(&icon);
    let l = text(s.title(), &[]);
    l.set_hexpand(true);
    row.append(&l);
    let badge = text("", &["mac-badge", "mac-tnum"]);
    badge.set_valign(gtk::Align::Center);
    badge.set_visible(false);
    row.append(&badge);
    let button = gtk::Button::builder().child(&row).build();
    button.add_css_class("mac-nav");
    button.set_tooltip_text(Some(&format!("Ctrl+{}", s.digit())));
    set_accessible_label(&button, s.title(), false);
    Item { section: s, icon, button, badge }
}

pub fn build(ctx: &Ctx) -> adw::ApplicationWindow {
    let win = adw::ApplicationWindow::new(&ctx.app);
    win.set_title(Some("Conduit"));
    win.set_default_size(1280, 820);
    win.set_size_request(360, 480);
    win.add_css_class("mac-window");

    // ---- Sidebar ----
    let side = gtk::Box::builder().orientation(gtk::Orientation::Vertical).accessible_role(gtk::AccessibleRole::Navigation).build();
    side.add_css_class("mac-side");
    set_accessible_label(&side, "Main", false);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    head.set_size_request(-1, tokens::TOOLBAR_H);
    let head_lights = WindowButtons::left().root;
    let name = text("Conduit", &["mac-brand"]);
    name.set_margin_start(14);
    let gap = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    gap.set_hexpand(true);
    let fold = crate::design::mac::icon_button(ic::SIDEBAR, "Hide the sidebar (F9)");
    fold.add_css_class("mac-fold");
    fold.connect_clicked(|_| toggle_sidebar());
    head.append(&head_lights);
    head.append(&name);
    head.append(&gap);
    head.append(&fold);
    let handle = gtk::WindowHandle::new();
    handle.set_child(Some(&head));
    side.append(&handle);

    let search = gtk::Button::new();
    search.add_css_class("mac-search-btn");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 11);
    row.append(&icon(ic::SEARCH, 18));
    row.append(&text("Search", &[]));
    search.set_child(Some(&row));
    search.set_tooltip_text(Some("Search and commands (Ctrl+K)"));
    set_accessible_label(&search, "Search and commands", false);
    side.append(&search);

    let mut items: Vec<Item> = Vec::new();
    let nav = gtk::Box::new(gtk::Orientation::Vertical, 0);
    for (title, sections) in NAV {
        if !title.is_empty() {
            nav.append(&text(title, &["mac-side-head"]));
        }
        for s in sections {
            let i = nav_button(*s);
            nav.append(&i.button);
            items.push(i);
        }
    }
    let scroll = gtk::ScrolledWindow::new();
    scroll.add_css_class("mac-scroll");
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&nav));
    side.append(&scroll);
    let settings = nav_button(Section::Settings);
    side.append(&settings.button);
    items.push(settings);

    // ---- Toolbar and pages ----
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    bar.add_css_class("mac-toolbar");
    bar.set_size_request(-1, tokens::TOOLBAR_H);
    let left_lights = WindowButtons::left().root;
    let right_lights = WindowButtons::new().root;
    let show_side = ToolGroup::new();
    show_side.button(ic::SIDEBAR, "Show the sidebar (F9)", toggle_sidebar);
    let titles = gtk::Stack::new();
    titles.set_hexpand(true);
    titles.set_hhomogeneous(false);
    let phone = ToolGroup::new();
    {
        let ctx = ctx.clone();
        phone.button(ic::PANE, "Show the phone", move || crate::mirror::toggle_pane(&ctx));
    }
    bar.append(&left_lights);
    bar.append(&show_side.root);
    bar.append(&titles);
    // Hidden unless the phone controls this computer ("Controlled by …" with Stop).
    bar.append(&crate::features::start(ctx).remote_pc.indicator());
    bar.append(&phone.root);
    bar.append(&right_lights);
    let toolbar = gtk::WindowHandle::new();
    toolbar.set_child(Some(&bar));

    let stack = gtk::Stack::new();
    stack.set_hhomogeneous(false);
    stack.set_vhomogeneous(false);
    stack.set_vexpand(true);
    stack.set_hexpand(true);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.add_css_class("mac-shell");
    content.append(&toolbar);
    content.append(&stack);

    let host = crate::mirror::dock::MirrorHost::wrap(&content, LEAST);
    let split = adw::OverlaySplitView::new();
    split.add_css_class("mac-split");
    split.set_sidebar(Some(&side));
    split.set_content(Some(&host));
    split.set_min_sidebar_width(f64::from(tokens::SIDEBAR_W));
    split.set_max_sidebar_width(f64::from(tokens::SIDEBAR_W));
    split.set_sidebar_width_unit(adw::LengthUnit::Px);
    split.set_enable_show_gesture(false);
    SPLIT.with(|s| s.set(Some(&split)));

    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&split));
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&toasts));
    win.set_content(Some(&overlay));
    ctx.toasts.set_overlay(&toasts);
    ctx.set_window(&win);
    old::follow_contrast(&win);
    if let Err(e) = conduit_platform::paths::config_dir() {
        log::error!("no private config folder: {e}");
        ctx.toasts.info("HOME is not set: settings, shortcuts and pairing can't be saved");
    }

    let folded = ctx.settings.borrow().extra.get(KEY_FOLDED).and_then(|v| v.as_bool()).unwrap_or(false);
    split.set_show_sidebar(!folded);
    let shell = Rc::new(Shell {
        ctx: ctx.clone(),
        win: win.downgrade(),
        split: split.clone(),
        toolbar: toolbar.upcast(),
        titles,
        stack,
        pages: RefCell::default(),
        items,
        lights: [head_lights, left_lights, right_lights],
        side: Cell::new(Side::Right),
        sidebar_button: show_side.root.clone().upcast(),
        phone_button: phone.root.clone().upcast(),
        current: Cell::new(Section::Home),
        narrow: Cell::new(false),
        folded: Cell::new(folded),
        following: Cell::new(false),
        immersion: Cell::new(Immersion::Off),
    });

    // ---- Sidebar behaviour ----
    let bp = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        tokens::NARROW_W,
        adw::LengthUnit::Sp,
    ));
    for narrow in [true, false] {
        let weak = Rc::downgrade(&shell);
        let f = move |_: &adw::Breakpoint| {
            if let Some(s) = weak.upgrade() {
                s.set_narrow(narrow);
            }
        };
        if narrow {
            bp.connect_apply(f);
        } else {
            bp.connect_unapply(f);
        }
    }
    win.add_breakpoint(bp);
    let weak = Rc::downgrade(&shell);
    split.connect_show_sidebar_notify(move |_| {
        if let Some(s) = weak.upgrade() {
            s.sidebar_moved();
        }
    });
    let weak = Rc::downgrade(&shell);
    WindowButtons::follow_side(move |side| {
        if let Some(s) = weak.upgrade() {
            s.side.set(side);
            s.chrome();
        }
    });

    let weak = Rc::downgrade(&shell);
    WindowButtons::connect_shown(move || {
        if let Some(s) = weak.upgrade() {
            s.chrome();
        }
    });

    // ---- Navigation ----
    for i in &shell.items {
        let (weak, s) = (Rc::downgrade(&shell), i.section);
        i.button.connect_clicked(move |_| {
            if let Some(sh) = weak.upgrade() {
                sh.show(s);
                if sh.narrow.get() {
                    sh.split.set_show_sidebar(false);
                }
            }
        });
    }
    let weak = Rc::downgrade(&shell);
    ctx.set_navigator(move |s| {
        if let Some(sh) = weak.upgrade() {
            sh.show(s);
        }
    });
    let weak = Rc::downgrade(&shell);
    let section = gio::ActionEntry::builder("section")
        .parameter_type(Some(glib::VariantTy::INT32))
        .activate(move |_: &adw::ApplicationWindow, _, param| {
            let s = param.and_then(|p| p.get::<i32>()).and_then(Section::from_index);
            if let (Some(sh), Some(s)) = (weak.upgrade(), s) {
                sh.show(s);
            }
        })
        .build();
    let fold = gio::ActionEntry::builder("toggle-sidebar").activate(|_: &adw::ApplicationWindow, _, _| toggle_sidebar()).build();
    win.add_action_entries([section, fold]);
    for s in Section::second_look() {
        ctx.app.set_accels_for_action(&format!("win.section({})", s.index()), &[&format!("<Control>{}", s.digit())]);
    }
    ctx.app.set_accels_for_action("window.close", &["<Control>w"]);
    ctx.app.set_accels_for_action("win.toggle-sidebar", &["F9"]);

    // ---- Search and commands ----
    let commands = CommandBar::new();
    old::add_commands(ctx, &commands);
    commands.attach(&overlay);
    commands.install_shortcut(&win);
    old::install_bar_actions(&win, &commands);
    {
        let commands = Rc::clone(&commands);
        search.connect_clicked(move |_| {
            if SPLIT.with(|s| s.upgrade()).is_some_and(|s| s.is_collapsed()) {
                toggle_sidebar();
            }
            commands.open();
        });
    }

    // ---- The phone: its row, the switcher, the pane ----
    crate::ui::phones::install(ctx);
    // Without a pill to hang it on, the switcher opens as a dialog; Home has a button with its own.
    let (weak2, c) = (Rc::downgrade(&shell), ctx.clone());
    ctx.set_mac_shell(
        move || {
            crate::ui::phones::present(&c);
            true
        },
        move |m| {
            if let Some(sh) = weak2.upgrade() {
                sh.stage(m);
            }
        },
    );
    let c = ctx.clone();
    win.connect_fullscreened_notify(move |w| {
        if !w.is_fullscreen() && c.immersion() == Immersion::Fullscreen {
            c.set_immersion(c.section(), Immersion::Off);
        }
    });

    shell.show(Section::Home);
    if let Some(home) = shell.items.first() {
        gtk::prelude::GtkWindowExt::set_focus(&win, Some(&home.button));
    }
    {
        let weak = Rc::downgrade(&shell);
        let apply = move |open: bool| {
            if let Some(s) = weak.upgrade() {
                s.phone_button.set_visible(!open);
                s.chrome();
            }
        };
        apply(crate::mirror::pane_open());
        crate::mirror::connect_pane_changed(ctx, apply);
    }

    // ---- Live parts: the phone and the badge ----
    if demo::enabled() {
        shell.set_badge(demo::MAC_UNREAD);
    } else {
        let store = crate::features::start(ctx).notifications.clone();
        let (weak, weak_store) = (Rc::downgrade(&shell), Rc::downgrade(&store));
        let update = move || {
            if let (Some(sh), Some(s)) = (weak.upgrade(), weak_store.upgrade()) {
                sh.set_badge(s.sections().0.len());
            }
        };
        update();
        store.changed.add(update);
    }

    // ---- Close: hide to the tray, or quit ----
    {
        let ctx = ctx.clone();
        win.connect_close_request(move |w| {
            if ctx.state.with(|d| d.tray_active) {
                w.set_visible(false);
                glib::Propagation::Stop
            } else {
                gtk::prelude::ActionGroupExt::activate_action(&ctx.app, "quit", None);
                glib::Propagation::Proceed
            }
        });
    }
    // The closures hold these weakly: they live as long as the window.
    let keep = RefCell::new(Some((shell, commands)));
    win.connect_destroy(move |_| {
        keep.take();
    });
    win
}

impl Shell {
    fn show(&self, s: Section) {
        self.current.set(s);
        let new = !self.pages.borrow().contains_key(s.id());
        if new {
            let page = super::build_page(&self.ctx, s);
            page.set_narrow(self.narrow.get());
            self.titles.add_named(&page.toolbar, Some(s.id()));
            self.stack.add_named(&page.root, Some(s.id()));
            self.pages.borrow_mut().insert(s.id(), page);
        }
        let changed = self.stack.visible_child_name().as_deref() != Some(s.id());
        self.stack.set_visible_child_name(s.id());
        self.titles.set_visible_child_name(s.id());
        if let Some(child) = self.stack.visible_child().filter(|_| changed) {
            old::page_in(&child);
        }
        if let Some(w) = self.win.upgrade() {
            w.set_title(Some(&format!("{} · Conduit", s.title())));
        }
        for i in &self.items {
            let on = i.section == s;
            i.icon.set_weight(if on { 2.0 } else { 1.7 });
            if on {
                i.button.add_css_class("on");
            } else {
                i.button.remove_css_class("on");
            }
            i.button.update_state(&[gtk::accessible::State::Selected(Some(on))]);
        }
        self.ctx.section_shown(s);
        crate::mirror::page_shown(&self.ctx, pane_key(s));
    }

    fn set_badge(&self, n: usize) {
        if let Some(i) = self.items.iter().find(|i| i.section == Section::Alerts) {
            i.badge.set_text(&if n > 99 { "99+".to_owned() } else { n.to_string() });
            i.badge.set_visible(n > 0);
            let title = Section::Alerts.title();
            let say = if n > 0 { format!("{title}, {n} new") } else { title.to_owned() };
            set_accessible_label(&i.button, &say, false);
        }
    }

    fn set_narrow(&self, on: bool) {
        self.narrow.set(on);
        self.following.set(true);
        self.split.set_collapsed(on);
        self.split.set_show_sidebar(!on && !self.folded.get());
        self.following.set(false);
        for p in self.pages.borrow().values() {
            p.set_narrow(on);
        }
        self.chrome();
    }

    fn sidebar_moved(&self) {
        if !self.narrow.get() && !self.following.get() {
            let folded = !self.split.shows_sidebar();
            if self.folded.replace(folded) != folded {
                self.ctx.update_settings(|s| {
                    s.extra.insert(KEY_FOLDED.to_owned(), folded.into());
                });
            }
        }
        self.chrome();
    }

    /// Who carries the window buttons, and whether the toolbar offers the sidebar.
    fn chrome(&self) {
        let docked = self.split.shows_sidebar() && !self.split.is_collapsed();
        let side = self.side.get();
        let shown = [
            side == Side::Left,
            side == Side::Left && !docked,
            // The pane's header has them while it is at the window's right end.
            side == Side::Right && !WindowButtons::shown_beside(&self.lights[2]),
        ];
        for (w, on) in self.lights.iter().zip(shown) {
            w.set_visible(on);
        }
        self.sidebar_button.set_visible(!docked);
        if let Some(bar) = self.toolbar.first_child() {
            if docked {
                bar.remove_css_class("narrow");
            } else {
                bar.add_css_class("narrow");
            }
        }
    }

    /// A page's video has the window: nothing else is shown.
    fn stage(&self, m: Immersion) {
        let was = self.immersion.replace(m);
        self.toolbar.set_visible(!m.is_on());
        self.following.set(true);
        self.split.set_show_sidebar(!m.is_on() && !self.narrow.get() && !self.folded.get());
        self.following.set(false);
        if let Some(w) = self.win.upgrade() {
            if m == Immersion::Fullscreen {
                w.fullscreen();
            } else if was == Immersion::Fullscreen && w.is_fullscreen() {
                w.unfullscreen();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_is_in_the_sidebar_once() {
        let mut all: Vec<Section> = NAV.iter().flat_map(|(_, s)| s.iter().copied()).collect();
        all.push(Section::Settings);
        assert_eq!(all.len(), Section::second_look().count());
        for s in Section::second_look() {
            assert_eq!(all.iter().filter(|a| **a == s).count(), 1, "{}", s.id());
            assert!(!look(s).0.is_empty());
        }
    }

    #[test]
    fn the_pane_knows_the_phone_page() {
        assert_eq!(pane_key(Section::Mirror), "phone");
        assert_eq!(pane_key(Section::Camera), "camera");
    }
}
