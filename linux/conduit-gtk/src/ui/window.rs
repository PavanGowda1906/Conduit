//! The main window, in the Lens shell: an [`AmbientLayer`] at the root (the wallpaper or the
//! procedural scene every glass surface refracts), the [`AppFrame`] in it, and the Ctrl+K
//! [`CommandBar`] wired to the app's existing actions.
//!
//! The header holds search and the window controls (and, while the phone controls this computer,
//! the Remote PC indicator). The floating dock at the bottom holds the nav pill and the connection
//! pill ([`PhonePill`]: route and state; a click opens the phone's panel). It floats over the end of the
//! page, which leaves it room, and comes once a phone is paired. A page with video can take the whole
//! window (`Ctx::set_immersion`).
//!
//! Sections (Home, Files, Apps, Alerts, Mirror, Activity; Ctrl+1..6) are built on first
//! visit (Settings is a window of its own, Ctrl+comma) so a feature's setup work only runs when the
//! user opens it. Closing the window hides it when a tray icon exists, else quits.

use crate::design::icon::sym;
use crate::design::widgets::command::CommandBar;
use crate::design::widgets::header::{PhonePill, PillState, PillTone};
use crate::design::widgets::nav::NavPill;
use crate::design::widgets::set_accessible_label;
use crate::design::widgets::shell::{AppFrame, FrameLayout, COMPACT_MAX_SP, HEADER_H, NARROW_MAX_SP, TINY_MAX_SP};
use crate::design::{self, demo, AmbientLayer};
use crate::session;
use crate::shortcuts::ShortcutAction;
use crate::state::{battery_line, Changes, StateData};
use crate::ui::home::face;
use crate::ui::{activity, alerts, apps, files, home, mirror, pairing, settings, Ctx, Immersion, Section};
use adw::prelude::*;
use conduit_scrcpy::continue_here;
use conduit_scrcpy::dial::OwnCall;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

/// Opens the Mirror section at `sub`: `"mirror"`, `"pcmode"`, `"camera"` or `"wifi"`.
pub fn show_mirror_page(ctx: &Ctx, sub: &str) {
    if design::mac::enabled() {
        return ctx.navigate(if sub == "pcmode" { Section::PcMode } else { Section::Mirror });
    }
    ctx.navigate(Section::Mirror);
    crate::mirror::show_part(sub);
}

/// What the dock's connection pill says about `d`.
pub(crate) fn pill_state(d: &StateData) -> PillState {
    let live = d.is_active();
    let label = face::word(d);
    let name = match &d.paired {
        None => "Conduit".to_owned(),
        Some(None) => "No phone".to_owned(),
        Some(Some(_)) => d.phone_name(),
    };
    let detail = match d.latency_ms.filter(|_| live) {
        Some(ms) => format!("{label} · {ms} ms"),
        None => label.to_owned(),
    };
    let tone = match home::phase(d) {
        home::Phase::Live => PillTone::Live,
        home::Phase::Connecting => PillTone::Busy,
        _ => PillTone::Idle,
    };
    let symbol = if live { d.route_symbol() } else { sym::LINK_OFF };
    let battery = d.telemetry.as_ref().filter(|_| live).map(|t| (t.battery.level_pct.min(100), battery_line(&t.battery)));
    PillState { name, detail, label, symbol, tone, battery }
}

pub fn build(ctx: &Ctx) -> adw::ApplicationWindow {
    if design::mac::enabled() {
        return crate::ui::mac::shell::build(ctx);
    }
    let win = adw::ApplicationWindow::new(&ctx.app);
    win.set_title(Some("Conduit"));
    win.set_default_size(1120, 780);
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
    set_accessible_label(&search_btn, "Search Everything", false);
    let sbox = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    let slabel = gtk::Label::new(Some("Search"));
    let skey = gtk::Label::new(None);
    skey.add_css_class("cg-cmd-key");
    skey.add_css_class("cg-numeric");
    skey.set_valign(gtk::Align::Center);
    sbox.append(&design::icon(sym::SEARCH, 15, false));
    sbox.append(&slabel);
    // Hidden on a narrow window; the text in it, while there are no keys.
    let skeys = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    skeys.append(&skey);
    sbox.append(&skeys);
    search_btn.set_child(Some(&sbox));
    crate::shortcuts::follow(&search_btn, ShortcutAction::OpenCommands, |b, keys| {
        b.set_tooltip_text(Some(&crate::shortcuts::with_keys("Search pages, actions and settings", keys)));
    });
    crate::shortcuts::follow(&skey, ShortcutAction::OpenCommands, |l, keys| {
        l.set_visible(keys.is_some());
        l.set_text(keys.unwrap_or_default());
    });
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
    let dock = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    dock.set_margin_bottom(design::tokens::NAV_MARGIN);
    dock.append(&nav.root);
    dock.append(&pill.root);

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
            let (nav, pill) = (Rc::downgrade(&nav), Rc::downgrade(&pill));
            let (slabel, skeys) = (slabel.upcast::<gtk::Widget>().downgrade(), skeys.upcast::<gtk::Widget>().downgrade());
            Rc::new(move |layout| {
                let compact = matches!(layout, FrameLayout::Compact | FrameLayout::Tiny);
                if let Some(n) = nav.upgrade() {
                    n.set_icons_only(compact);
                }
                if let Some(p) = pill.upgrade() {
                    p.set_layout(layout);
                }
                for l in [&slabel, &skeys].into_iter().filter_map(|l| l.upgrade()) {
                    l.set_visible(!compact);
                }
            })
        };
        for (max, layout) in
            [(NARROW_MAX_SP, FrameLayout::Narrow), (COMPACT_MAX_SP, FrameLayout::Compact), (TINY_MAX_SP, FrameLayout::Tiny)]
        {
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

    toasts.add_css_class(crate::toasts::OVER_DOCK_CLASS);
    ctx.toasts.set_overlay(&toasts);
    ctx.set_window(&win);
    // Fail closed without a home folder: say so instead of writing settings or secrets elsewhere.
    if let Err(e) = conduit_platform::paths::config_dir() {
        log::error!("no private config folder: {e}");
        ctx.toasts.info("HOME is not set: settings, shortcuts and pairing can't be saved");
    }

    // Places and connection come once a phone is paired; until then the guide leads. On another page the way back stays.
    let place_bar: Rc<dyn Fn() -> bool> = {
        let (ctx, nav, pill) = (ctx.clone(), Rc::downgrade(&nav), Rc::downgrade(&pill));
        Rc::new(move || {
            let new = !demo::enabled() && ctx.state.with(|d| face::is_new(d, !ctx.settings.borrow().phones.is_empty()));
            if let (Some(n), Some(p)) = (nav.upgrade(), pill.upgrade()) {
                n.root.set_visible(!new || ctx.section() != Section::Home);
                p.root.set_visible(!new);
            }
            new
        })
    };

    // ---- Navigation (lazy pages) ----
    let built: Rc<RefCell<HashSet<&'static str>>> = Rc::default();
    let show = {
        let ctx = ctx.clone();
        let stack = stack.clone();
        let nav = Rc::downgrade(&nav);
        let win = win.downgrade();
        let place_bar = Rc::clone(&place_bar);
        move |s: Section| {
            let sub = s;
            let s = s.in_old_look();
            if s == Section::Settings {
                return crate::ui::settings_window::present(&ctx);
            }
            let is_new = built.borrow_mut().insert(s.id());
            if is_new {
                let page = build_section(&ctx, s);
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
            place_bar();
            // PC Mode and Camera are cards of this look's Mirror page.
            if s == Section::Mirror && sub != s {
                crate::mirror::show_part(sub.id());
            }
        }
    };
    let show: Rc<dyn Fn(Section)> = Rc::new(show);
    {
        let show = show.clone();
        nav.connect_selected(move |s| show(s));
    }
    {
        let show = show.clone();
        ctx.set_navigator(move |s| show(s));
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
    ctx.app.set_accels_for_action("window.close", &["<Control>w"]);

    // ---- Search Everything (its shortcut, or the search button) ----
    let bar = CommandBar::new();
    crate::ui::commands::install(ctx, &bar);
    crate::ui::transfers::install(ctx, &overlay, &dock);
    crate::ui::screenshot_card::install(ctx, &overlay, &dock);
    bar.attach(&overlay);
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
            detail: format!("Cable · {} ms", demo::LENS_LATENCY_MS),
            label: "Cable",
            symbol: sym::USB,
            tone: PillTone::Live,
            battery: Some((82, "82%, charging".to_owned())),
        });
        nav.set_unread(home::demo_unread());
    } else {
        {
            let pill = Rc::clone(&pill);
            let new = Cell::new(place_bar());
            ctx.state.listen(move |d: &StateData, ch: Changes| {
                if ch.contains(Changes::SESSION | Changes::LATENCY | Changes::PAIRING | Changes::PHONES | Changes::TELEMETRY) {
                    pill.set(&pill_state(d));
                }
                if ch.contains(Changes::PAIRING | Changes::PHONES) {
                    let now = place_bar();
                    if !new.replace(now) && now {
                        // The last phone was unpaired: the guide is on Home.
                        let show = Rc::clone(&show);
                        glib::idle_add_local_once(move || show(Section::Home));
                    }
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
        let keep = (frame, nav, Rc::clone(&bar), pill);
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
pub(crate) fn follow_contrast(win: &impl IsA<gtk::Widget>) {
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

/// The commands of the second look; this one has [`crate::ui::commands`].
pub(crate) fn add_commands(ctx: &Ctx, bar: &Rc<CommandBar>) {
    use crate::design::widgets::nav::section_symbol;
    let mac = design::mac::enabled();
    let pages: Vec<Section> = if mac { Section::second_look().collect() } else { Section::ALL.to_vec() };
    for s in pages {
        let ctx = ctx.clone();
        let sub = format!("{} · Ctrl+{}", if mac { "Page" } else { "Section" }, s.digit());
        bar.add_command(section_symbol(s), s.title(), &sub, "go open section page", move || ctx.navigate(s));
    }
    let c = ctx.clone();
    bar.add_command(sym::LINK, "Connect or disconnect", "Start or stop the link to the paired phone", "connect disconnect link tunnel", move || {
        session::toggle_connection(&c)
    });
    crate::ui::phones::register_commands(ctx, bar);
    settings::register_commands(ctx, bar);
    let c = ctx.clone();
    bar.add_command(sym::ADD, "Pair a phone", "Show a QR code for the phone to scan", "add pair qr wifi phone new another", move || {
        pairing::present_qr(&c)
    });
    let c = ctx.clone();
    bar.add_command(sym::KEYBOARD, "Pair via code", "Pair by typing a code on the phone", "pair code phone new", move || {
        pairing::present_code(&c)
    });
    let c = ctx.clone();
    bar.add_command(sym::PHONE, "Phone screen", "Start or stop the phone's screen in a window", "mirror scrcpy screen cast", move || {
        crate::scrcpy_ui::toggle_mirror(&c)
    });
    let c = ctx.clone();
    bar.add_command("open_in_new", continue_here::TITLE, continue_here::DETAIL, "handoff hand off take over resume move open app window", move || {
        crate::features::start(&c).app_windows.continue_here()
    });
    let c = ctx.clone();
    bar.add_command("call", OwnCall::TITLE, OwnCall::DETAIL, "call dial ring phone number telephone", move || {
        crate::ui::call_sheet::present(&c, None)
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
    bar.add_command(sym::CLIPBOARD, "Shared clipboard on or off", "Send copies between this computer and the phone", "clipboard sync autosync copy paste", move || {
        let on = !c.settings.borrow().clipboard_autosync;
        session::set_clipboard_autosync(&c, on);
    });
    let c = ctx.clone();
    bar.add_command("history", "Recent clips", "What went over the clipboard in the last hour", "clipboard history copy paste clips", move || {
        crate::ui::recent_clips::present(&c, &crate::features::start(&c).clipboard)
    });
    let c = ctx.clone();
    bar.add_command(sym::SETTINGS, "Connection settings", "Cable or Wi-Fi, and the firewall", "connection firewall wireless scrcpy settings port mode qr pairing", move || {
        settings::show_category(&c, "connection")
    });
    let c = ctx.clone();
    bar.add_command(sym::CLOSE, "Quit Conduit", "Disconnect and close the app", "quit exit close", move || {
        c.app.activate_action("quit", None)
    });
}

/// Opens and closes the command bar: its shortcut (`win.toggle-commands`) and the screenshot harness.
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
    let toggle = gio::SimpleAction::new("toggle-commands", None);
    toggle.connect_activate(move |_, _| {
        if let Some(b) = weak.upgrade() {
            b.toggle();
        }
    });
    win.add_action(&toggle);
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
        Section::Mirror => mirror::build(ctx),
        Section::Activity => activity::build(ctx),
        _ => home::build(ctx),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::PairedSummary;
    use conduit_ffi::ConnState;

    #[test]
    fn the_pill_names_the_phone_and_says_how_it_is_connected() {
        let line = |d: &StateData| {
            let p = pill_state(d);
            (p.name, p.detail, p.tone)
        };
        let mut d = StateData::default();
        assert_eq!(line(&d), ("Conduit".into(), "Starting…".into(), PillTone::Idle));
        d.paired = Some(Some(PairedSummary { peer_id: "p".into(), name: "Phone".into(), last_lan_host: None }));
        assert_eq!(line(&d), ("Phone".into(), "Not connected".into(), PillTone::Idle));
        d.client_alive = true;
        for step in [ConnState::EnsuringForward, ConnState::Connecting, ConnState::Handshaking] {
            d.session.state = step;
            assert_eq!(line(&d), ("Phone".into(), "Looking…".into(), PillTone::Busy));
        }
        d.session.state = ConnState::Active;
        d.session.route = conduit_ffi::ActiveRoute::Usb;
        d.latency_ms = Some(3);
        assert_eq!(line(&d), ("Phone".into(), "Cable · 3 ms".into(), PillTone::Live));
        // The number is for whoever looks closer.
        let p = pill_state(&d);
        assert_eq!((p.label, p.symbol), ("Cable", sym::USB));
        d.session.route = conduit_ffi::ActiveRoute::Wifi { host: "h".into(), port: 1 };
        assert_eq!(pill_state(&d).label, "Wi-Fi");
    }
}
