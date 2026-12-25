//! Design gallery: the Lens system on one page for visual QA (`conduit --design-gallery`).
//! Everything sits on the real [`AmbientLayer`] so the glass refracts the actual backdrop.
//! All text is labelled sample content; nothing reads the phone or the network.
//!
//! Sections (each has a widget name the screenshot harness scrolls to):
//! `cg-gallery-home` (the connected Home dashboard), `cg-gallery-offline` (the same dashboard
//! with no phone: the default state on a fresh machine), `cg-gallery-material` (glass variants,
//! shapes, press physics), `cg-gallery-controls`, `cg-gallery-lists`, `cg-gallery-type`.

use super::ambient::AmbientLayer;
use super::demo;
use super::glass::GlassMode;
use super::icon::sym;
use super::material::{GlassSurface, GlassVariant};
use super::phone::{offline_screen, HeroPhone, LockScreen, PhonePower};
use super::tokens::{shape, space};
use super::widgets::callout::CalloutLayer;
use super::widgets::command::CommandBar;
use super::widgets::controls::{pixel_switch, QuickTile};
use super::widgets::dashboard::{DashboardGrid, StatTile, Tier, Track};
use super::widgets::lens::{
    action_pill, action_tile, chip, glass_list_lens, icon_btn, section_title, toggle_pill, toggle_tile, ListRow,
    PillKind, SegmentedControl,
};
use super::widgets::nav::TopNav;
use super::widgets::surface::EmptyState;
use super::widgets::{set_accessible_label, text};
use crate::theme::roles::MonetPreset;
use adw::prelude::*;
use std::rc::Rc;

/// Runs the gallery as its own non-unique application, without the client hub, adb, tray or
/// settings. Command-line arguments are not forwarded to GApplication.
pub fn run() -> gtk::glib::ExitCode {
    let app = adw::Application::builder()
        .application_id("io.conduit.Conduit.DesignGallery")
        .flags(gtk::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.connect_startup(|_| {
        if super::snapshot::dir().is_some() {
            super::snapshot::freeze_motion();
        }
        super::fonts::load();
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::PreferDark);
    });
    app.connect_activate(|app| {
        let win = window(app);
        win.present();
        super::snapshot::run_gallery(app, win);
    });
    app.run_with_args(&["conduit"])
}

/// Widget name of the gallery's content column.
pub const BODY_NAME: &str = "cg-gallery-body";
/// Section anchors, in page order (the harness scrolls to each).
pub const SECTIONS: [&str; 6] = [
    "cg-gallery-home",
    "cg-gallery-offline",
    "cg-gallery-material",
    "cg-gallery-controls",
    "cg-gallery-lists",
    "cg-gallery-type",
];

/// Builds (does not present) the gallery window.
pub fn window(app: &adw::Application) -> adw::ApplicationWindow {
    let store = super::store().unwrap_or_else(|| super::install_standalone(MonetPreset::PixelBlue));
    let win = adw::ApplicationWindow::new(app);
    win.set_title(Some("Conduit design gallery"));
    win.set_default_size(1280, 820);
    win.set_size_request(360, 480);
    super::style_window(&win);

    // ---- Navigation ----
    let nav = TopNav::new();
    nav.set_unread(demo::UNREAD);
    let mode_names: Vec<&str> = GlassMode::ALL.iter().map(|m| m.display_name()).collect();
    let mode = gtk::DropDown::from_strings(&mode_names);
    mode.set_tooltip_text(Some("Window transparency"));
    mode.set_valign(gtk::Align::Center);
    mode.set_selected(u32::try_from(GlassMode::ALL.iter().position(|m| *m == store.mode()).unwrap_or(0)).unwrap_or(0));
    {
        let store = Rc::clone(&store);
        mode.connect_selected_notify(move |d| {
            if let Some(m) = GlassMode::ALL.get(usize::try_from(d.selected()).unwrap_or(0)) {
                store.set_mode(*m);
            }
        });
    }
    let dark = gtk::ToggleButton::new();
    dark.add_css_class("cg-ibtn");
    dark.set_child(Some(&super::icon(sym::DARK_MODE, 19, false)));
    set_accessible_label(&dark, "Dark appearance", true);
    dark.set_active(adw::StyleManager::default().is_dark());
    dark.connect_toggled(|b| {
        adw::StyleManager::default().set_color_scheme(if b.is_active() {
            adw::ColorScheme::ForceDark
        } else {
            adw::ColorScheme::ForceLight
        });
    });
    nav.trailing.prepend(&dark);
    nav.trailing.prepend(&mode);

    // ---- Body ----
    let body = gtk::Box::new(gtk::Orientation::Vertical, 72);
    body.set_widget_name(BODY_NAME);
    body.set_margin_top(28);
    body.set_margin_bottom(96);
    body.append(&named(&home_dashboard(true), SECTIONS[0]));
    body.append(&named(&home_dashboard(false), SECTIONS[1]));
    body.append(&named(&material_section(), SECTIONS[2]));
    body.append(&named(&controls_section(), SECTIONS[3]));
    body.append(&named(&lists_section(), SECTIONS[4]));
    body.append(&named(&type_section(), SECTIONS[5]));

    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&body));
    {
        let body = body.downgrade();
        let scroll_w = scroll.downgrade();
        nav.connect_selected(move |s| {
            let (Some(body), Some(scroll)) = (body.upgrade(), scroll_w.upgrade()) else { return };
            let i = s.index().min(SECTIONS.len() - 1);
            scroll_to(&scroll, &body, SECTIONS[i]);
        });
    }

    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.append(&nav.root);
    column.append(&scroll);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&column));

    // Command bar (Ctrl+K, or the search button).
    let bar = CommandBar::new();
    for (i, name) in ["Home dashboard", "Offline state", "Glass material", "Controls", "Lists and stats", "Type and symbols"]
        .iter()
        .enumerate()
    {
        let body = body.downgrade();
        let scroll_w = scroll.downgrade();
        bar.add_command(sym::ARROW_FORWARD, name, "Jump to section", "gallery section", move || {
            if let (Some(b), Some(s)) = (body.upgrade(), scroll_w.upgrade()) {
                scroll_to(&s, &b, SECTIONS[i]);
            }
        });
    }
    bar.add_command(sym::PALETTE, "Toggle dark appearance", "Light or dark Lens", "theme scheme", {
        let dark = dark.downgrade();
        move || {
            if let Some(d) = dark.upgrade() {
                d.set_active(!d.is_active());
            }
        }
    });
    bar.attach(&overlay);
    bar.install_shortcut(&win);
    {
        let bar = Rc::clone(&bar);
        nav.search.connect_clicked(move |_| bar.open());
    }

    let ambient = AmbientLayer::wrap(&overlay);
    win.set_content(Some(&ambient));
    win.add_breakpoint(nav.breakpoint());
    // Keep the handles alive with the window (their closures hold them weakly).
    {
        let nav = Rc::clone(&nav);
        let bar = Rc::clone(&bar);
        win.connect_destroy(move |_| {
            let _ = (&nav, &bar);
        });
    }
    install_bar_action(&win, &bar);
    win
}

/// Remembers the command bar on the window so the screenshot harness can open it.
fn install_bar_action(win: &adw::ApplicationWindow, bar: &Rc<CommandBar>) {
    let weak = Rc::downgrade(bar);
    let action = gtk::gio::SimpleAction::new("open-commands", None);
    action.connect_activate(move |_, _| {
        if let Some(b) = weak.upgrade() {
            b.open();
        }
    });
    win.add_action(&action);
    let weak = Rc::downgrade(bar);
    let close = gtk::gio::SimpleAction::new("close-commands", None);
    close.connect_activate(move |_, _| {
        if let Some(b) = weak.upgrade() {
            b.close();
        }
    });
    win.add_action(&close);
}

fn named(w: &impl IsA<gtk::Widget>, name: &str) -> gtk::Widget {
    w.as_ref().set_widget_name(name);
    w.as_ref().clone()
}

/// Scrolls `scroll` so the descendant named `name` sits at the top.
pub fn scroll_to(scroll: &gtk::ScrolledWindow, body: &gtk::Box, name: &str) {
    let Some(target) = super::snapshot::find_named(body.upcast_ref(), name) else { return };
    let Some(p) = target.compute_point(body, &gtk::graphene::Point::new(0.0, 0.0)) else { return };
    let adj = scroll.vadjustment();
    adj.set_value((f64::from(p.y()) - 8.0).clamp(adj.lower(), (adj.upper() - adj.page_size()).max(0.0)));
}

/// A page gutter wrapper (56 px, 20 px when compact is handled by the grid's own width).
fn gutter(child: &impl IsA<gtk::Widget>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.set_margin_start(space::PAGE);
    b.set_margin_end(space::PAGE);
    b.append(child);
    b
}

fn label(s: &str, classes: &[&str]) -> gtk::Label {
    let l = text(s, classes);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l
}

// MARK: Home dashboard

/// The Lens Home: intro column (meta, headline, lead, alerts, now playing), the hero phone,
/// and a column of glass orbs tied to the phone by callouts. `connected = false` is the honest
/// no-phone state.
fn home_dashboard(connected: bool) -> gtk::Widget {
    let grid = DashboardGrid::new();
    grid.set_gaps(40, 28);
    grid.set_layout(Tier::Compact, &[Track::Fr(1.0)], &["intro", "phone", "side"]);
    grid.set_layout(Tier::Medium, &[Track::Fr(1.0), Track::Px(280)], &["intro phone", "side phone", "side ."]);
    grid.set_layout(
        Tier::Large,
        &[Track::Fr(1.0), Track::Px(300), Track::Px(256)],
        &["intro phone side"],
    );
    grid.set_layout(
        Tier::Wide,
        &[Track::Fr(1.0), Track::Px(340), Track::Px(268), Track::Fr(0.35)],
        &["intro phone side ."],
    );

    // Intro column.
    let intro = gtk::Box::new(gtk::Orientation::Vertical, 0);
    intro.set_valign(gtk::Align::Start);
    intro.set_margin_top(8);
    let (meta, model, lead) = if connected {
        (demo::LENS_META.to_owned(), demo::LENS_MODEL.to_owned(), None)
    } else {
        ("No phone connected".to_owned(), "Conduit".to_owned(), Some(()))
    };
    intro.append(&label(&meta, &["cg-label", "cg-ink-muted"]));
    let h = label(&model, &["cg-hero-title", "cg-ink-strong"]);
    h.set_margin_top(10);
    h.set_accessible_role(gtk::AccessibleRole::Heading);
    intro.append(&h);
    let p = gtk::Label::new(None);
    p.set_xalign(0.0);
    p.set_wrap(true);
    p.set_max_width_chars(40);
    p.add_css_class("cg-body-large");
    p.add_css_class("cg-ink-body");
    p.set_margin_top(14);
    if lead.is_none() {
        // Pango markup cannot follow CSS, so the inline accent is rebuilt after every theme
        // change (the Lens tokens are refreshed first, hence the idle).
        let set = {
            let p = p.downgrade();
            move || {
                let Some(p) = p.upgrade() else { return };
                let (a, path, b) = demo::LENS_LEAD;
                let lens = super::material::lens();
                p.set_markup(&format!(
                    "{}<span font_family=\"Google Sans Code\" size=\"93%\" foreground=\"{}\">{}</span>{}",
                    gtk::glib::markup_escape_text(a),
                    lens.accent.hex(),
                    gtk::glib::markup_escape_text(path),
                    gtk::glib::markup_escape_text(b)
                ));
            }
        };
        set();
        let set = std::rc::Rc::new(set);
        adw::StyleManager::default().connect_dark_notify(move |_| {
            let set = std::rc::Rc::clone(&set);
            gtk::glib::idle_add_local_once(move || set());
        });
    } else {
        p.set_text("Plug your phone in over USB, or pair it once to link over Wi-Fi. Everything stays between this computer and your phone.");
    }
    intro.append(&p);

    if connected {
        let (title_row, _) = section_title("Recent alerts", Some("3 today"), Some("All alerts"));
        title_row.set_margin_top(36);
        intro.append(&title_row);
        let list = glass_list_lens();
        list.set_margin_top(4);
        for (symbol, meta, title, code, chip_label, accent) in demo::LENS_ALERTS {
            let r = ListRow::new(symbol, meta, title);
            r.set_accent(accent);
            r.set_code(code);
            let c = if accent {
                let t = gtk::ToggleButton::new();
                t.add_css_class("cg-chip");
                t.add_css_class("cg-chip-accent");
                let l = gtk::Label::new(Some(chip_label));
                t.set_child(Some(&l));
                t.set_valign(gtk::Align::Center);
                t.connect_toggled(move |b| l.set_text(if b.is_active() { "Copied" } else { "Copy code" }));
                t.upcast::<gtk::Widget>()
            } else {
                chip(chip_label, false).upcast()
            };
            r.set_trailing(Some(&c));
            list.append(&r.root);
        }
        intro.append(&list);
        intro.append(&now_playing());
    } else {
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        actions.set_margin_top(30);
        actions.append(&action_pill(Some(sym::LINK), "Pair a phone", PillKind::Primary));
        actions.append(&action_pill(Some(sym::USB), "USB setup", PillKind::Glass));
        intro.append(&actions);
        let (t, _) = section_title("What works without a phone", None, None);
        t.set_margin_top(40);
        intro.append(&t);
        let list = glass_list_lens();
        for (symbol, meta, title) in [
            (sym::SETTINGS, "Settings", "Theme, glass and start at login"),
            (sym::SHIELD, "Privacy", "Nothing leaves this computer"),
        ] {
            let r = ListRow::new(symbol, meta, title);
            r.set_trailing(Some(&super::icon(sym::ARROW_FORWARD, 18, false)));
            list.append(&r.root);
        }
        intro.append(&list);
    }
    grid.attach("intro", &intro);

    // Hero phone.
    let phone = HeroPhone::new();
    phone.set_valign(gtk::Align::Start);
    if connected {
        let ls = LockScreen::new();
        ls.set_time(demo::LENS_CLOCK.0, demo::LENS_CLOCK.1);
        ls.set_date(demo::LENS_CLOCK.2);
        ls.set_battery(Some(demo::LENS_BATTERY));
        ls.set_alert(Some(("Bank · now", "Sign-in code", "Sample code. Not a real message.")));
        ls.set_more(Some("2 more from Chat and Calendar"));
        phone.set_screen(Some(&ls.root));
        phone.set_power(PhonePower::On);
        phone.set_description("Sample phone lock screen, 21:47, latest alert from Bank");
    } else {
        phone.set_screen(Some(&offline_screen("Not connected", "Waiting for a phone over USB or Wi-Fi")));
        phone.set_power(PhonePower::Off);
        phone.set_description("No phone connected");
    }
    grid.attach("phone", &phone);

    // Side orbs.
    let side = gtk::Box::new(gtk::Orientation::Vertical, 24);
    side.set_valign(gtk::Align::Start);
    side.set_margin_top(16);
    let link = link_orb(connected);
    side.append(&link);
    let battery = battery_orb(connected);
    side.append(&battery);
    let clip = clipboard_orb(connected);
    side.append(&clip);
    let mirror = mirror_orb(connected, &phone);
    side.append(&mirror);
    grid.attach("side", &side);

    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&grid));
    let callouts = CalloutLayer::new(&phone);
    for t in [link.upcast_ref::<gtk::Widget>(), battery.upcast_ref(), clip.upcast_ref(), mirror.upcast_ref()] {
        callouts.add_target(t);
    }
    overlay.add_overlay(&callouts);
    overlay.set_clip_overlay(&callouts, false);
    gutter(&overlay).upcast()
}

fn orb(child: &impl IsA<gtk::Widget>, radius: f32, pad: (i32, i32, i32, i32)) -> GlassSurface {
    let g = GlassSurface::with_child(child);
    g.set_radius(radius);
    g.set_padding(pad.0, pad.1, pad.2, pad.3);
    g.set_halign(gtk::Align::Start);
    g
}

fn link_orb(connected: bool) -> GlassSurface {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tile.add_css_class("cg-icon-tile");
    tile.add_css_class("cg-accent");
    tile.set_size_request(36, 36);
    tile.set_valign(gtk::Align::Center);
    let i = super::icon(if connected { sym::USB } else { sym::LINK_OFF }, 18, false);
    tile.append(&i);
    super::widgets::lens::centre_in_tile(&tile, &i);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    col.set_valign(gtk::Align::Center);
    let t = text(if connected { "USB, encrypted" } else { "Not linked" }, &["cg-row-title", "cg-ink-strong"]);
    let sub = gtk::Label::new(None);
    sub.set_xalign(0.0);
    sub.add_css_class("cg-caption");
    sub.add_css_class("cg-ink-muted");
    if connected {
        sub.set_markup(&format!(
            "<span font_family=\"Google Sans Code\">{} ms</span> · Wi-Fi standby",
            demo::LENS_LATENCY_MS
        ));
    } else {
        sub.set_text("USB and Wi-Fi idle");
    }
    col.append(&t);
    col.append(&sub);
    row.append(&tile);
    row.append(&col);
    let g = orb(&row, shape::FULL, (14, 18, 14, 14));
    g.set_size_request(216, 64);
    g
}

/// A ring gauge drawn from a 0..1 value (`None` = empty ring).
fn ring(value: Option<f64>, size: i32) -> gtk::DrawingArea {
    let a = gtk::DrawingArea::new();
    a.set_content_width(size);
    a.set_content_height(size);
    a.add_css_class("cg-battery-ring");
    a.set_accessible_role(gtk::AccessibleRole::Presentation);
    a.set_draw_func(move |a, cr, w, h| {
        let c = a.color();
        let (r, g, b) = (f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()));
        let stroke = 5.0;
        let (cx, cy) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
        let rad = cx.min(cy) - 12.0;
        cr.set_line_width(stroke);
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.10);
        cr.arc(cx, cy, rad, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();
        if let Some(v) = value {
            let start = -std::f64::consts::FRAC_PI_2;
            cr.set_source_rgba(r, g, b, 1.0);
            cr.arc(cx, cy, rad, start, start + v.clamp(0.0, 1.0) * std::f64::consts::TAU);
            let _ = cr.stroke();
        }
    });
    a
}

fn battery_orb(connected: bool) -> GlassSurface {
    let o = gtk::Overlay::new();
    let level = connected.then_some(demo::LENS_BATTERY);
    o.set_child(Some(&ring(level.map(|l| f64::from(l) / 100.0), 132)));
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    col.set_halign(gtk::Align::Center);
    col.set_valign(gtk::Align::Center);
    let num = gtk::Box::new(gtk::Orientation::Horizontal, 1);
    num.set_halign(gtk::Align::Center);
    num.append(&text(&level.map(|l| l.to_string()).unwrap_or_else(|| "–".into()), &["cg-stat", "cg-ink-strong"]));
    if level.is_some() {
        let pct = text("%", &["cg-stat-unit"]);
        pct.set_valign(gtk::Align::End);
        pct.set_margin_bottom(5);
        num.append(&pct);
    }
    col.append(&num);
    let state = gtk::Box::new(gtk::Orientation::Horizontal, 3);
    state.set_halign(gtk::Align::Center);
    if connected {
        let b = super::icon(sym::BOLT, 12, true);
        b.add_css_class("cg-accent-ink");
        state.append(&b);
    }
    state.append(&text(if connected { "Charging" } else { "Battery" }, &["cg-caption", "cg-ink-muted"]));
    col.append(&state);
    o.add_overlay(&col);
    let g = orb(&o, shape::FULL, (0, 0, 0, 0));
    g.set_size_request(132, 132);
    g.set_margin_start(36);
    set_accessible_label(&g, if connected { "Battery 78 percent, charging (sample)" } else { "Battery unknown, no phone" }, false);
    g
}

fn clipboard_orb(connected: bool) -> GlassSurface {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 9);
    head.set_size_request(-1, 44);
    let ic = super::icon(sym::CLIPBOARD, 18, false);
    ic.add_css_class("cg-accent-soft-ink");
    let t = text("Clipboard sync", &["cg-row-title", "cg-ink-strong"]);
    t.set_hexpand(true);
    let sw = pixel_switch();
    sw.set_active(connected);
    sw.set_sensitive(connected);
    set_accessible_label(&sw, "Clipboard sync", false);
    head.append(&ic);
    head.append(&t);
    head.append(&sw);
    let line = label(
        if connected { "Both ways. Last: a link from the phone, 2 min ago." } else { "Starts when a phone is linked." },
        &["cg-caption", "cg-ink-muted"],
    );
    line.set_margin_end(8);
    sw.connect_active_notify({
        let line = line.downgrade();
        move |s| {
            if let Some(l) = line.upgrade() {
                l.set_text(if s.is_active() {
                    "Both ways. Last: a link from the phone, 2 min ago."
                } else {
                    "Paused. Copies stay on each device."
                });
            }
        }
    });
    col.append(&head);
    col.append(&line);
    let g = orb(&col, shape::XL, (12, 10, 14, 16));
    g.set_size_request(216, 116);
    g
}

fn mirror_orb(connected: bool, phone: &HeroPhone) -> GlassSurface {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let meta = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("cg-live-dot");
    dot.set_size_request(7, 7);
    dot.set_valign(gtk::Align::Center);
    dot.set_visible(false);
    let meta_l = text(if connected { "scrcpy · 1080p · 60 fps" } else { "Needs a linked phone" }, &["cg-caption", "cg-ink-muted"]);
    meta.append(&dot);
    meta.append(&meta_l);
    col.append(&meta);
    let main = toggle_pill(Some(sym::SCREEN), "Mirror screen", "Stop mirroring");
    main.set_margin_top(12);
    main.set_sensitive(connected);
    main.connect_toggled({
        let dot = dot.downgrade();
        let meta_l = meta_l.downgrade();
        move |b| {
            if let (Some(d), Some(m)) = (dot.upgrade(), meta_l.upgrade()) {
                d.set_visible(b.is_active());
                m.set_text(if b.is_active() { "Live · 1080p · 60 fps" } else { "scrcpy · 1080p · 60 fps" });
            }
        }
    });
    col.append(&main);
    let tiles = gtk::Grid::new();
    tiles.set_column_spacing(8);
    tiles.set_column_homogeneous(true);
    tiles.set_margin_top(10);
    let pc = action_tile(sym::DESKTOP, "PC Mode");
    let cam = action_tile(sym::CAMERA, "Camera");
    let ring_t = toggle_tile(sym::RING, "Ring", "Stop");
    for b in [pc.upcast_ref::<gtk::Widget>(), cam.upcast_ref(), ring_t.upcast_ref()] {
        b.set_sensitive(connected);
    }
    let weak = phone.downgrade();
    ring_t.connect_toggled(move |b| {
        if let Some(p) = weak.upgrade() {
            p.set_ringing(b.is_active());
        }
    });
    tiles.attach(&pc, 0, 0, 1, 1);
    tiles.attach(&cam, 1, 0, 1, 1);
    tiles.attach(&ring_t, 2, 0, 1, 1);
    col.append(&tiles);
    let g = orb(&col, shape::XL_INCREASED - 2.0, (16, 16, 16, 16));
    g.set_size_request(252, -1);
    g
}

fn now_playing() -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    row.set_margin_top(30);
    row.set_size_request(-1, 64);
    let art = gtk::Picture::for_paintable(&super::backdrop::scene_texture(56, 56, super::material::lens().hue, true, 3));
    art.set_size_request(56, 56);
    art.set_valign(gtk::Align::Center);
    art.set_content_fit(gtk::ContentFit::Cover);
    art.add_css_class("cg-artwork");
    art.set_overflow(gtk::Overflow::Hidden);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.set_hexpand(true);
    col.set_valign(gtk::Align::Center);
    let t = text(demo::LENS_TRACK.0, &["cg-row-title", "cg-ink-strong"]);
    t.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let a = text(demo::LENS_TRACK.1, &["cg-caption", "cg-ink-muted"]);
    a.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let bar = gtk::ProgressBar::new();
    bar.add_css_class("cg-progress");
    bar.set_fraction(0.42);
    bar.set_margin_top(7);
    col.append(&t);
    col.append(&a);
    col.append(&bar);
    row.append(&art);
    row.append(&col);
    row.append(&icon_btn(sym::PREVIOUS, "Previous track", false));
    let play = gtk::ToggleButton::new();
    play.add_css_class("cg-ibtn");
    play.add_css_class("cg-accent-fill");
    play.set_valign(gtk::Align::Center);
    let glyph = super::icon(sym::PAUSE, 18, true);
    play.set_child(Some(&glyph));
    set_accessible_label(&play, "Pause", true);
    play.connect_toggled(move |b| {
        super::icon::set_symbol(&glyph, if b.is_active() { sym::PLAY } else { sym::PAUSE });
        set_accessible_label(b, if b.is_active() { "Play" } else { "Pause" }, true);
    });
    row.append(&play);
    row.append(&icon_btn(sym::NEXT, "Next track", false));
    row.set_accessible_role(gtk::AccessibleRole::Group);
    set_accessible_label(&row, "Now playing on phone (sample)", false);
    row
}

// MARK: Material

fn section_head(title: &str, caption: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let t = label(title, &["cg-headline", "cg-ink-strong"]);
    t.set_accessible_role(gtk::AccessibleRole::Heading);
    b.append(&t);
    b.append(&label(caption, &["cg-body", "cg-ink-muted"]));
    b.set_margin_bottom(24);
    b
}

fn material_section() -> gtk::Widget {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&section_head(
        "Glass material",
        "Clear glass bends the backdrop at the rim and stays clear in the centre. The rim light follows the pointer; press a slab to feel it give.",
    ));
    let grid = DashboardGrid::new();
    grid.set_gaps(24, 24);
    grid.set_layout(Tier::Compact, &[Track::Fr(1.0)], &["clear", "tinted", "accent", "morph"]);
    grid.set_layout(Tier::Medium, &[Track::Fr(1.0), Track::Fr(1.0)], &["clear tinted", "accent morph"]);
    grid.set_layout(
        Tier::Large,
        &[Track::Fr(1.3), Track::Fr(1.0), Track::Fr(1.0)],
        &["clear tinted accent", "clear morph morph"],
    );
    for (name, variant, title, body) in [
        ("clear", GlassVariant::Clear, "Clear", "Low tint, ~3 px blur, a 14 px refraction band. Controls, orbs, the nav indicator."),
        ("tinted", GlassVariant::Tinted, "Tinted", "Denser tint for paragraphs and long lists; same lensing and light."),
        ("accent", GlassVariant::Accent, "Accent", "The accent at 15 percent for selected states on glass."),
    ] {
        let c = gtk::Box::new(gtk::Orientation::Vertical, 6);
        c.append(&text(title, &["cg-title", "cg-ink-strong"]));
        c.append(&label(body, &["cg-body", "cg-ink-body"]));
        let g = GlassSurface::with_child(&c);
        g.set_variant(variant);
        g.set_interactive(true);
        g.set_padding_all(22);
        g.set_radius(shape::XL);
        if name == "clear" {
            g.set_size_request(-1, 236);
            c.set_valign(gtk::Align::End);
        }
        grid.attach(name, &g);
    }
    // Shape morph: stadium <-> squircle on the LIQUID spring.
    let morph_box = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    let blob = GlassSurface::with_child(&{
        let l = text("Shape", &["cg-row-title", "cg-ink-strong"]);
        l.set_halign(gtk::Align::Center);
        l
    });
    blob.set_size_request(120, 64);
    blob.set_radius(shape::FULL);
    blob.set_interactive(true);
    blob.set_valign(gtk::Align::Center);
    let seg = SegmentedControl::new(&["Stadium", "Squircle", "Square"], 0);
    seg.root.set_valign(gtk::Align::Center);
    {
        let blob = blob.downgrade();
        seg.connect_changed(move |i| {
            if let Some(b) = blob.upgrade() {
                b.set_radius([shape::FULL, shape::L_INCREASED, shape::S][i.min(2)]);
            }
        });
    }
    let mc = gtk::Box::new(gtk::Orientation::Vertical, 14);
    mc.append(&text("Morphing shapes", &["cg-title", "cg-ink-strong"]));
    mc.append(&label("Corners spring between the Expressive shape states (response 0.35 s, damping 0.8).", &["cg-body", "cg-ink-body"]));
    morph_box.append(&blob);
    morph_box.append(&seg.root);
    mc.append(&morph_box);
    let mg = GlassSurface::with_child(&mc);
    mg.set_variant(GlassVariant::Tinted);
    mg.set_padding_all(22);
    grid.attach("morph", &mg);
    // Keep the segmented control alive.
    {
        let seg = Rc::clone(&seg);
        mg.connect_destroy(move |_| {
            let _ = &seg;
        });
    }
    col.append(&grid);
    gutter(&col).upcast()
}

// MARK: Controls

fn controls_section() -> gtk::Widget {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&section_head("Controls", "Pills tighten under the finger and open to a stadium when on. Focus rings are 2 px in the accent."));
    let grid = DashboardGrid::new();
    grid.set_gaps(24, 24);
    grid.set_layout(Tier::Compact, &[Track::Fr(1.0)], &["pills", "tiles", "toggles", "quick"]);
    grid.set_layout(Tier::Large, &[Track::Fr(1.2), Track::Fr(1.0)], &["pills tiles", "toggles quick"]);

    let pills = gtk::FlowBox::new();
    pills.set_selection_mode(gtk::SelectionMode::None);
    pills.set_column_spacing(10);
    pills.set_row_spacing(10);
    pills.set_max_children_per_line(4);
    pills.append(&action_pill(Some(sym::SCREEN), "Mirror screen", PillKind::Primary));
    pills.append(&action_pill(Some(sym::SEND), "Send files", PillKind::Tonal));
    pills.append(&action_pill(None, "Details", PillKind::Glass));
    pills.append(&toggle_pill(Some(sym::VIDEOCAM), "Start camera", "Stop camera"));
    pills.append(&chip("Copy code", true));
    pills.append(&chip("Reply", false));
    grid.attach("pills", &panel("Actions", &pills));

    let tiles = gtk::Grid::new();
    tiles.set_column_spacing(8);
    tiles.set_column_homogeneous(true);
    let ring_t = toggle_tile(sym::RING, "Ring", "Stop");
    ring_t.set_active(true);
    tiles.attach(&action_tile(sym::DESKTOP, "PC Mode"), 0, 0, 1, 1);
    tiles.attach(&action_tile(sym::CAMERA, "Camera"), 1, 0, 1, 1);
    tiles.attach(&ring_t, 2, 0, 1, 1);
    tiles.attach(&action_tile(sym::FILES, "Files"), 3, 0, 1, 1);
    grid.attach("tiles", &panel("Action tiles", &tiles));

    let toggles = gtk::Box::new(gtk::Orientation::Vertical, 14);
    let seg = SegmentedControl::new(&["USB", "Wi-Fi", "Automatic"], 2);
    toggles.append(&seg.root);
    let sws = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    for (on, sens, name) in [(true, true, "On"), (false, true, "Off"), (true, false, "Disabled")] {
        let b = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let s = pixel_switch();
        s.set_active(on);
        s.set_sensitive(sens);
        set_accessible_label(&s, &format!("Sample switch, {name}"), false);
        b.append(&s);
        b.append(&text(name, &["cg-label", "cg-ink-muted"]));
        sws.append(&b);
    }
    toggles.append(&sws);
    let tp = panel("Segmented control and switches", &toggles);
    tp.set_valign(gtk::Align::Start);
    {
        let seg = Rc::clone(&seg);
        tp.connect_destroy(move |_| {
            let _ = &seg;
        });
    }
    grid.attach("toggles", &tp);

    let quick = gtk::FlowBox::new();
    quick.set_selection_mode(gtk::SelectionMode::None);
    quick.set_column_spacing(10);
    quick.set_row_spacing(10);
    quick.set_max_children_per_line(2);
    quick.set_homogeneous(true);
    for (symbol, title, sub, on) in demo::TILES.iter().take(4) {
        let t = QuickTile::new(symbol, title, sub);
        t.set_active(*on);
        quick.append(&t.button);
    }
    grid.attach("quick", &panel("Quick tiles", &quick));
    col.append(&grid);
    gutter(&col).upcast()
}

fn panel(title: &str, child: &impl IsA<gtk::Widget>) -> GlassSurface {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 16);
    b.append(&text(title, &["cg-section-title", "cg-ink-strong"]));
    b.append(child);
    let g = GlassSurface::with_child(&b);
    g.set_variant(GlassVariant::Tinted);
    g.set_padding(20, 22, 22, 22);
    g.set_radius(shape::XL);
    g
}

// MARK: Lists, stats, empty state

fn lists_section() -> gtk::Widget {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&section_head("Lists, stats and empty states", "Numbers set in Google Sans Code. Empty states say what is missing and how to fix it."));
    let grid = DashboardGrid::new();
    grid.set_gaps(24, 24);
    grid.set_layout(Tier::Compact, &[Track::Fr(1.0)], &["lat", "thr", "bat", "list", "empty"]);
    grid.set_layout(Tier::Medium, &[Track::Fr(1.0), Track::Fr(1.0)], &["lat thr", "bat bat", "list list", "empty empty"]);
    grid.set_layout(
        Tier::Large,
        &[Track::Fr(1.0), Track::Fr(1.0), Track::Fr(1.0)],
        &["lat thr bat", "list list empty"],
    );
    let lat = StatTile::new("Round trip");
    lat.set_value(Some(demo::LENS_LATENCY_MS), Some("ms"));
    lat.set_caption(Some("USB, last minute (sample)"));
    lat.set_series(&demo::LENS_LATENCY_SERIES);
    grid.attach("lat", &lat.root);
    let thr = StatTile::new("Transfer");
    thr.set_value(Some("38.2"), Some("MB/s"));
    thr.set_caption(Some("Copying to ~/Phone (sample)"));
    thr.set_series(&demo::LENS_THROUGHPUT_SERIES);
    grid.attach("thr", &thr.root);
    let bat = StatTile::new("Phone storage");
    bat.set_value(None, Some("GB"));
    bat.set_caption(Some("No reading yet: shown when a phone is linked"));
    grid.attach("bat", &bat.root);

    let list = glass_list_lens();
    for (i, (symbol, meta, title, code, chip_label, accent)) in demo::LENS_ALERTS.iter().enumerate() {
        let r = ListRow::new(symbol, meta, title);
        r.set_accent(*accent);
        r.set_code(*code);
        if i == 1 {
            let s = pixel_switch();
            s.set_active(true);
            set_accessible_label(&s, "Mirror alerts from Chat", false);
            r.set_trailing(Some(&s));
        } else {
            r.set_trailing(Some(&chip(chip_label, *accent)));
        }
        list.append(&r.root);
    }
    let lp = panel("List rows on glass", &list);
    lp.set_valign(gtk::Align::Start);
    grid.attach("list", &lp);

    let empty = EmptyState::new(
        sym::ALERTS_OFF,
        "Notification access is off",
        "Android 15 and 16 restrict this for sideloaded apps. On the phone: Settings, Apps, Conduit, the three-dot menu, Allow restricted settings, then turn on Notification access.",
        Some("Show me how"),
    );
    let eg = GlassSurface::with_child(&empty.root);
    eg.set_variant(GlassVariant::Tinted);
    eg.set_padding_all(8);
    grid.attach("empty", &eg);
    col.append(&grid);
    gutter(&col).upcast()
}

// MARK: Type

fn type_section() -> gtk::Widget {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let fonts = super::fonts::status();
    col.append(&section_head(
        "Type and symbols",
        &format!(
            "Google Sans Flex {}, Google Sans Code {}, Material Symbols Rounded {}.",
            if fonts.ui { "loaded" } else { "missing (fallback: Plus Jakarta Sans)" },
            if fonts.code { "loaded" } else { "missing" },
            if fonts.symbols { "loaded" } else { "missing (Adwaita fallback)" }
        ),
    ));
    let spec = gtk::Box::new(gtk::Orientation::Vertical, 10);
    for (class, sample) in [
        ("cg-hero-title", "Hero 72"),
        ("cg-display", "Display 44, the phone at a glance"),
        ("cg-headline", "Headline 28, every page a dashboard"),
        ("cg-title", "Title 20, section panels"),
        ("cg-section-title", "Section 17, Recent alerts"),
        ("cg-body-large", "Body large 16/25: linked over USB and end-to-end encrypted."),
        ("cg-body", "Body 15/22: the quick brown fox jumps over the lazy dog."),
        ("cg-row-title", "Row title 14.5/600"),
        ("cg-caption", "Caption 12.5, Bank · now"),
        ("cg-stat", "0123456789 · 38.2 MB/s"),
        ("cg-mono", "Code 14: ~/Phone/DCIM 482 913"),
    ] {
        let l = label(sample, &[class, "cg-ink-strong"]);
        spec.append(&l);
    }
    let symbols = gtk::FlowBox::new();
    symbols.set_selection_mode(gtk::SelectionMode::None);
    symbols.set_max_children_per_line(30);
    symbols.set_column_spacing(10);
    symbols.set_row_spacing(10);
    symbols.set_margin_top(16);
    for name in sym::ALL {
        let i = super::icon(name, 24, false);
        i.set_tooltip_text(Some(name));
        i.add_css_class("cg-ink-body");
        symbols.append(&i);
    }
    spec.append(&symbols);
    let g = GlassSurface::with_child(&spec);
    g.set_variant(GlassVariant::Tinted);
    g.set_padding(28, 28, 28, 28);
    col.append(&g);
    gutter(&col).upcast()
}
