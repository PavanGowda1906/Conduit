//! The main window, in the Lens shell: an [`AmbientLayer`] at the root (the wallpaper or the
//! procedural scene every glass surface refracts), the [`AppFrame`] in it, and the Ctrl+K
//! [`CommandBar`] wired to the app's existing actions.
//!
//! The header holds search and the window controls (and, while the phone controls this computer,
//! the Remote PC indicator). The floating dock at the bottom holds the nav pill, the connection
//! pill ([`PhonePill`]: route and state; it opens the phone switcher) and, when the visible page
//! set any (`Ctx::set_page_actions`), a third pill of small glass buttons with its quick actions.
//! The dock has its own lane: no page content ends up under it. A page with video can take the
//! whole window (`Ctx::set_immersion`).
//!
//! Sections (Home, Files, Apps, Alerts, Mirror & Camera, Settings; Ctrl+1..6) are built on first
//! visit so a feature's setup work only runs when the user opens it. Closing the window hides it
//! when a tray icon exists, else quits.

use crate::design::icon::sym;
use crate::design::widgets::command::CommandBar;
use crate::design::widgets::lens::SegmentedControl;
use crate::design::widgets::header::{HeaderActions, PhonePill, PillState, PillTone};
use crate::design::widgets::nav::NavPill;
use crate::design::widgets::set_accessible_label;
use crate::design::widgets::shell::{trim_page_bottom, AppFrame, FrameLayout, COMPACT_MAX_SP, HEADER_H, NARROW_MAX_SP};
use crate::design::{self, demo, AmbientLayer};
use crate::session;
use crate::state::{battery_icon, battery_line, route_badge, state_label, Changes, StateData};
use crate::ui::{alerts, apps, files, home, mirror, pairing, pcmode, settings, Ctx, Immersion, Section};
use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

/// Sub-page picker of the Mirror & Camera section (`"mirror"` or `"pcmode"`).
type SubPicker = Rc<dyn Fn(&str)>;

thread_local! {
    static MIRROR_PICK: RefCell<Option<SubPicker>> = const { RefCell::new(None) };
}

/// Opens the Mirror & Camera section on `sub` (`"mirror"` or `"pcmode"`).
pub fn show_mirror_page(ctx: &Ctx, sub: &str) {
    if design::mac::enabled() {
        return ctx.navigate(if sub == "pcmode" { Section::PcMode } else { Section::Mirror });
    }
    ctx.navigate(Section::Mirror);
    let pick = MIRROR_PICK.with(|p| p.borrow().clone());
    if let Some(f) = pick {
        f(sub);
    }
}

/// What the dock's connection pill says about `d`.
pub(crate) fn pill_state(d: &StateData) -> PillState {
    let live = d.is_active();
    let (name, detail) = match &d.paired {
        None => ("Conduit".to_owned(), "Starting…".to_owned()),
        Some(None) => ("No phone".to_owned(), "Not paired".to_owned()),
        Some(Some(_)) => {
            let detail = match route_badge(d.session.state, &d.session.route, d.latency_ms) {
                Some(badge) => badge,
                None if !d.client_alive => "Not connected".to_owned(),
                None => d.problem_label().unwrap_or_else(|| state_label(d.session.state)).to_owned(),
            };
            (d.phone_name(), detail)
        }
    };
    let tone = if live {
        PillTone::Live
    } else if d.is_paired() && d.client_alive && d.session.state != conduit_ffi::ConnState::Disconnected {
        PillTone::Busy
    } else {
        PillTone::Idle
    };
    let battery = d.telemetry.as_ref().filter(|_| live).map(|t| (battery_icon(&t.battery), battery_line(&t.battery)));
    PillState { name, detail, tone, several: d.phones.len() > 1, battery }
}

pub fn build(ctx: &Ctx) -> adw::ApplicationWindow {
    if design::mac::enabled() {
        return crate::ui::mac::shell::build(ctx);
    }
    let win = adw::ApplicationWindow::new(&ctx.app);
    win.set_title(Some("Conduit"));
    win.set_default_size(1280, 820);
    win.set_size_request(360, 480);
    design::style_window(&win);

    // ---- Minimal transparent drag bar: search and the window controls ----
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    header.add_css_class("cg-head");
    header.set_size_request(-1, HEADER_H);
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let search_btn = gtk::Button::new();
    search_btn.add_css_class("cg-cmd-trigger");
    search_btn.set_valign(gtk::Align::Center);
    search_btn.set_tooltip_text(Some("Search and commands (Ctrl+K)"));
    set_accessible_label(&search_btn, "Search and commands", false);
    let sbox = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    let slabel = gtk::Label::new(Some("Search"));
    let skey = gtk::Label::new(Some("Ctrl+K"));
    skey.add_css_class("cg-cmd-key");
    skey.add_css_class("cg-numeric");
    skey.set_valign(gtk::Align::Center);
    sbox.append(&design::icon(sym::SEARCH, 15, false));
    sbox.append(&slabel);
    sbox.append(&skey);
    search_btn.set_child(Some(&sbox));
    let controls = gtk::WindowControls::new(gtk::PackType::End);
    controls.set_valign(gtk::Align::Center);
    header.append(&spacer);
    // Hidden unless the phone controls this computer ("Controlled by …" with Stop).
    header.append(&crate::features::start(ctx).remote_pc.indicator());
    header.append(&search_btn);
    header.append(&controls);
    let handle = gtk::WindowHandle::new();
    handle.set_child(Some(&header));

    // ---- Sections ----
    let stack = gtk::Stack::new();
    // No cross-fade: it composites two whole pages of glass; the new page fades in alone.
    stack.set_transition_type(gtk::StackTransitionType::None);
    // Size to the visible page only, so one wide page doesn't set every page's minimum width.
    stack.set_hhomogeneous(false);
    stack.set_vhomogeneous(false);
    stack.set_vexpand(true);

    // The page area: a page's own extra pane (the phone while mirroring) goes beside the stack.
    let pages = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    pages.append(&stack);
    stack.set_hexpand(true);

    // ---- Floating dock: sections, connection, the page's quick actions ----
    let nav = NavPill::new();
    nav.root.set_margin_bottom(0);
    let pill = PhonePill::new();
    let page_actions = HeaderActions::new();
    let dock = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    dock.set_margin_bottom(design::tokens::NAV_MARGIN);
    dock.append(&nav.root);
    dock.append(&pill.root);
    dock.append(&page_actions.root);
    let current: Rc<Cell<Section>> = Rc::new(Cell::new(Section::Home));

    let frame = AppFrame::new(&pages, &handle, &dock);
    let toasts = adw::ToastOverlay::new();
    // The phone's pane beside the pages, while it is open.
    let host = crate::mirror::dock::MirrorHost::wrap(&frame.root, (360, 480));
    toasts.set_child(Some(&host));
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&toasts));
    win.set_content(Some(&AmbientLayer::wrap(&overlay)));
    ctx.set_frame(&frame, &pill);
    crate::ui::phones::install(ctx);
    {
        let ctx = ctx.clone();
        frame.attach(&win, move || ctx.set_immersion(ctx.section(), Immersion::Off));
    }
    {
        // One breakpoint is active at a time (the last that fits).
        let apply: Rc<dyn Fn(FrameLayout)> = {
            let (nav, pill, actions) = (Rc::downgrade(&nav), Rc::downgrade(&pill), Rc::downgrade(&page_actions));
            let (slabel, skey) = (slabel.downgrade(), skey.downgrade());
            Rc::new(move |layout| {
                let compact = layout == FrameLayout::Compact;
                if let Some(n) = nav.upgrade() {
                    n.set_icons_only(compact);
                }
                if let Some(p) = pill.upgrade() {
                    p.set_compact(layout != FrameLayout::Dock);
                }
                if let Some(a) = actions.upgrade() {
                    a.set_hidden(layout != FrameLayout::Dock);
                }
                for l in [&slabel, &skey].into_iter().filter_map(|l| l.upgrade()) {
                    l.set_visible(!compact);
                }
            })
        };
        for (max, layout) in [(NARROW_MAX_SP, FrameLayout::Narrow), (COMPACT_MAX_SP, FrameLayout::Compact)] {
            let bp = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
                adw::BreakpointConditionLengthType::MaxWidth,
                max,
                adw::LengthUnit::Sp,
            ));
            let f = Rc::clone(&apply);
            bp.connect_apply(move |_| f(layout));
            let f = Rc::clone(&apply);
            bp.connect_unapply(move |_| f(FrameLayout::Dock));
            host.add_breakpoint(bp);
        }
    }
    follow_contrast(&win);

    ctx.toasts.set_overlay(&toasts);
    ctx.set_window(&win);
    // Fail closed without a home folder: say so instead of writing settings or secrets elsewhere.
    if let Err(e) = conduit_platform::paths::config_dir() {
        log::error!("no private config folder: {e}");
        ctx.toasts.info("HOME is not set: settings, shortcuts and pairing can't be saved");
    }

    // ---- Navigation (lazy pages) ----
    let built: Rc<RefCell<HashSet<&'static str>>> = Rc::default();
    let show = {
        let ctx = ctx.clone();
        let stack = stack.clone();
        let nav = Rc::downgrade(&nav);
        let win = win.downgrade();
        let page_actions = Rc::downgrade(&page_actions);
        let current = Rc::clone(&current);
        move |s: Section| {
            let sub = s;
            let s = s.in_old_look();
            current.set(s);
            let is_new = built.borrow_mut().insert(s.id());
            if is_new {
                let page = build_section(&ctx, s);
                trim_page_bottom(&page);
                stack.add_named(&page, Some(s.id()));
            }
            let changed = stack.visible_child_name().as_deref() != Some(s.id());
            stack.set_visible_child_name(s.id());
            if let Some(child) = stack.visible_child().filter(|_| changed) {
                page_in(&child);
            }
            if let Some(w) = win.upgrade() {
                w.set_title(Some(&format!("{} · Conduit", s.title())));
            }
            if let Some(n) = nav.upgrade() {
                n.set_active(s);
            }
            ctx.section_shown(s);
            if let Some(a) = page_actions.upgrade() {
                a.set(ctx.page_actions(s).unwrap_or_default());
                a.root.set_tooltip_text(ctx.page_note(s).as_deref());
            }
            // PC Mode and Camera are parts of this look's Mirror page.
            let pick = MIRROR_PICK.with(|p| p.borrow().clone());
            if let Some(f) = pick.filter(|_| s == Section::Mirror && sub != s) {
                f(if sub == Section::PcMode { "pcmode" } else { "mirror" });
            }
        }
    };
    {
        let ctx2 = ctx.clone();
        let page_actions = Rc::downgrade(&page_actions);
        let current = Rc::clone(&current);
        ctx.connect_footer_changed(move |s| {
            if s != current.get() {
                return;
            }
            if let Some(a) = page_actions.upgrade() {
                a.set(ctx2.page_actions(s).unwrap_or_default());
                a.root.set_tooltip_text(ctx2.page_note(s).as_deref());
            }
        });
    }
    let show: Rc<dyn Fn(Section)> = Rc::new(show);
    {
        let show = show.clone();
        nav.connect_selected(move |s| show(s));
    }
    {
        let show = show.clone();
        ctx.set_navigator(move |s| show(s));
    }
    {
        let ctx = ctx.clone();
        pill.connect_clicked(move || ctx.navigate(Section::Home));
    }

    let section_action = gio::ActionEntry::builder("section")
        .parameter_type(Some(glib::VariantTy::INT32))
        .activate({
            let show = show.clone();
            move |_: &adw::ApplicationWindow, _, param| {
                if let Some(s) = param.and_then(|p| p.get::<i32>()).and_then(Section::from_index) {
                    show(s);
                }
            }
        })
        .build();
    win.add_action_entries([section_action]);
    for s in Section::ALL {
        let i = s.index();
        ctx.app.set_accels_for_action(&format!("win.section({i})"), &[&format!("<Control>{}", i + 1)]);
    }
    ctx.app.set_accels_for_action("window.close", &["<Control>w"]);

    // ---- Command bar (Ctrl+K, or the search button) ----
    let bar = CommandBar::new();
    add_commands(ctx, &bar);
    bar.attach(&overlay);
    bar.install_shortcut(&win);
    {
        let bar = Rc::clone(&bar);
        search_btn.connect_clicked(move |_| bar.open());
    }
    install_bar_actions(&win, &bar);

    show(Section::Home);

    // ---- Live header: connection pill and the Alerts badge ----
    if demo::enabled() {
        // Design runs: match Home's labelled sample (never the app state).
        pill.set(&PillState {
            name: demo::DEVICE_NAME.to_owned(),
            detail: format!("USB · {} ms", demo::LENS_LATENCY_MS),
            tone: PillTone::Live,
            several: false,
            battery: None,
        });
        nav.set_unread(home::demo_unread());
    } else {
        {
            let pill = Rc::clone(&pill);
            ctx.state.listen(move |d: &StateData, ch: Changes| {
                if ch.contains(Changes::SESSION | Changes::LATENCY | Changes::PAIRING | Changes::PHONES | Changes::TELEMETRY) {
                    pill.set(&pill_state(d));
                }
            });
        }
        ctx.state.with(|d| pill.set(&pill_state(d)));
        let store = crate::features::start(ctx).notifications.clone();
        let nav = Rc::downgrade(&nav);
        let weak_store = Rc::downgrade(&store);
        let update = move || {
            if let Some(s) = weak_store.upgrade() {
                let unread = u32::try_from(s.sections().0.len()).unwrap_or(u32::MAX);
                if let Some(n) = nav.upgrade() {
                    n.set_unread(unread);
                }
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
    // Keep the handles alive with the window (their closures hold them weakly).
    {
        let keep = (frame, nav, Rc::clone(&bar), pill, page_actions);
        win.connect_destroy(move |_| {
            let _ = &keep;
        });
    }

    win
}

/// Page switches: the new page brightens in briefly, one layer, no movement.
pub(crate) fn page_in(page: &gtk::Widget) {
    if !design::motion::enabled(page) {
        page.set_opacity(1.0);
        return;
    }
    let weak = page.downgrade();
    design::motion::timed(page, 0.35, 1.0, PAGE_IN_MS, move |v| {
        if let Some(p) = weak.upgrade() {
            p.set_opacity(v.clamp(0.0, 1.0));
        }
    });
}

const PAGE_IN_MS: u32 = 140;

/// High contrast: `cg-hc` on the window switches the stylesheet's outlines and full-strength ink
/// on (glass is already off then).
pub(crate) fn follow_contrast(win: &adw::ApplicationWindow) {
    let sm = adw::StyleManager::default();
    let weak = win.downgrade();
    let apply = move |sm: &adw::StyleManager| {
        let Some(w) = weak.upgrade() else { return };
        if sm.is_high_contrast() {
            w.add_css_class("cg-hc");
        } else {
            w.remove_css_class("cg-hc");
        }
    };
    apply(&sm);
    sm.connect_high_contrast_notify(apply);
}

/// The Ring command's registered title (its key for retitling).
const RING_KEY: &str = "Ring phone";

/// The Ctrl+K commands: every section and the app's existing actions.
pub(crate) fn add_commands(ctx: &Ctx, bar: &Rc<CommandBar>) {
    use crate::design::widgets::nav::section_symbol;
    let pages: &[Section] = if design::mac::enabled() { &Section::EVERY } else { &Section::ALL };
    for &s in pages {
        let ctx = ctx.clone();
        let sub = format!("{} · Ctrl+{}", if design::mac::enabled() { "Page" } else { "Section" }, s.digit());
        bar.add_command(section_symbol(s), s.title(), &sub, "go open section page", move || ctx.navigate(s));
    }
    let c = ctx.clone();
    bar.add_command(sym::LINK, "Connect or disconnect", "Start or stop the link to the paired phone", "connect disconnect link tunnel", move || {
        session::toggle_connection(&c)
    });
    crate::ui::phones::register_commands(ctx, bar);
    settings::register_commands(ctx, bar);
    let c = ctx.clone();
    bar.add_command(sym::ADD, "Add a phone", "Show a QR code for the phone to scan", "add pair qr wifi phone new another", move || {
        pairing::present_qr(&c)
    });
    let c = ctx.clone();
    bar.add_command(sym::KEYBOARD, "Pair via code", "Pair by typing a code on the phone", "pair code phone new", move || {
        pairing::present_code(&c)
    });
    let c = ctx.clone();
    bar.add_command(sym::SCREEN, "Mirror screen", "Start or stop the phone's screen in a window", "mirror scrcpy screen cast", move || {
        crate::scrcpy_ui::toggle_mirror(&c)
    });
    let c = ctx.clone();
    bar.add_command(sym::DESKTOP, "PC Mode", "Open PC Mode", "pc mode desktop dex", move || show_mirror_page(&c, "pcmode"));
    let c = ctx.clone();
    bar.add_command(sym::CAMERA, "Phone camera", "Use the phone as a webcam", "camera webcam video", move || {
        show_mirror_page(&c, "mirror")
    });
    let c = ctx.clone();
    bar.add_command(sym::RING, RING_KEY, "Make the phone ring to find it", "ring find lost sound stop silence", move || {
        session::toggle_ring(&c)
    });
    // While the phone rings the same command reads "Stop ringing".
    let weak = Rc::downgrade(bar);
    ctx.state.listen(move |d: &StateData, ch: Changes| {
        if !ch.contains(Changes::TELEMETRY | Changes::SESSION) {
            return;
        }
        if let Some(b) = weak.upgrade() {
            if d.is_ringing() {
                b.retitle(RING_KEY, "Stop ringing", "The phone is ringing: silence it");
            } else {
                b.retitle(RING_KEY, RING_KEY, "Make the phone ring to find it");
            }
        }
    });
    let c = ctx.clone();
    bar.add_command(sym::CLIPBOARD, "Clipboard sync on or off", "Send copies between this computer and the phone", "clipboard autosync copy paste", move || {
        let on = !c.settings.borrow().clipboard_autosync;
        session::set_clipboard_autosync(&c, on);
    });
    let c = ctx.clone();
    bar.add_command(sym::SETTINGS, "Connection settings", "Mode, Wireless scrcpy and the firewall for QR pairing", "connection firewall wireless scrcpy settings port", move || {
        settings::show_category(&c, "connection")
    });
    let c = ctx.clone();
    bar.add_command(sym::CLOSE, "Quit Conduit", "Disconnect and close the app", "quit exit close", move || {
        c.app.activate_action("quit", None)
    });
}

/// Lets the screenshot harness open and close the command bar (`win.open-commands`).
pub(crate) fn install_bar_actions(win: &adw::ApplicationWindow, bar: &Rc<CommandBar>) {
    let weak = Rc::downgrade(bar);
    let open = gio::SimpleAction::new("open-commands", None);
    open.connect_activate(move |_, _| {
        if let Some(b) = weak.upgrade() {
            b.open();
        }
    });
    win.add_action(&open);
    let weak = Rc::downgrade(bar);
    let close = gio::SimpleAction::new("close-commands", None);
    close.connect_activate(move |_, _| {
        if let Some(b) = weak.upgrade() {
            b.close();
        }
    });
    win.add_action(&close);
}

fn build_section(ctx: &Ctx, s: Section) -> gtk::Widget {
    match s.in_old_look() {
        Section::Files => files::build(ctx),
        Section::Apps => apps::build(ctx),
        Section::Alerts => alerts::build(ctx),
        Section::Mirror => mirror_and_pcmode(ctx),
        Section::Settings => settings::build(ctx),
        _ => home::build(ctx),
    }
}

/// Mirror & Camera and PC Mode share one section, switched by a glass segmented control.
fn mirror_and_pcmode(ctx: &Ctx) -> gtk::Widget {
    let stack = gtk::Stack::new();
    design::motion::configure_stack(&stack);
    stack.set_vexpand(true);
    stack.set_hhomogeneous(false);
    stack.add_titled(&mirror::build(ctx), Some("mirror"), "Mirror");
    stack.add_titled(&pcmode::build(ctx), Some("pcmode"), "PC Mode");
    // One label per level: the nav says "Mirror & Camera", the segments name the two pages.
    let seg = SegmentedControl::new(&["Mirror", "PC Mode"], 0);
    seg.root.set_halign(gtk::Align::Center);
    seg.root.set_margin_top(4);
    seg.root.set_margin_bottom(4);
    set_accessible_label(&seg.root, "Mirror or PC Mode", false);
    {
        let stack = stack.downgrade();
        seg.connect_changed(move |i| {
            if let Some(s) = stack.upgrade() {
                s.set_visible_child_name(if i == 1 { "pcmode" } else { "mirror" });
            }
        });
    }
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.append(&seg.root);
    b.append(&stack);
    {
        let seg = Rc::downgrade(&seg);
        let pick: SubPicker = Rc::new(move |sub: &str| {
            if let Some(s) = seg.upgrade() {
                s.set_selected(usize::from(sub == "pcmode"));
            }
        });
        MIRROR_PICK.with(|p| *p.borrow_mut() = Some(pick));
    }
    // Video on stage: the picker goes with the rest of the frame.
    {
        let seg = seg.root.downgrade();
        ctx.connect_immersion_changed(move |m| {
            if let Some(s) = seg.upgrade() {
                s.set_visible(!m.is_on());
            }
        });
    }
    // The control's callbacks hold it weakly: keep it alive with the page.
    {
        let seg = Rc::clone(&seg);
        b.connect_destroy(move |_| {
            let _ = &seg;
        });
    }
    b.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::PairedSummary;
    use conduit_ffi::{ActiveRoute, ConnState};

    #[test]
    fn pill_names_the_phone_and_tracks_the_session() {
        let line = |d: &StateData| {
            let p = pill_state(d);
            (p.name, p.detail, p.tone)
        };
        let mut d = StateData::default();
        assert_eq!(line(&d), ("Conduit".into(), "Starting…".into(), PillTone::Idle));
        d.paired = Some(None);
        assert_eq!(line(&d), ("No phone".into(), "Not paired".into(), PillTone::Idle));
        d.paired = Some(Some(PairedSummary { peer_id: "p".into(), name: "Phone".into(), last_lan_host: None }));
        assert_eq!(line(&d), ("Phone".into(), "Not connected".into(), PillTone::Idle));
        d.client_alive = true;
        d.session.state = ConnState::Connecting;
        assert_eq!(line(&d), ("Phone".into(), "Connecting…".into(), PillTone::Busy));
        d.session.state = ConnState::Active;
        d.session.route = ActiveRoute::Usb;
        d.latency_ms = Some(3);
        assert_eq!(line(&d), ("Phone".into(), "USB · 3 ms".into(), PillTone::Live));
    }
}
