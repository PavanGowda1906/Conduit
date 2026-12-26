//! Design QA: renders the shell with labelled sample content to PNGs. Run it in the sandbox that
//! `design-shots.sh` sets up (throwaway HOME and Broadway display), with `CONDUIT_SNAPSHOT_DIR=/abs/dir`:
//! `cargo test -p conduit-gtk pc_shell_shots -- --ignored`. `CONDUIT_PC_SHOTS=launcher,quick` picks.
//! `pc_shell_behaviour` drives focus and keys on the same display.

use super::keys::Change;
use super::model::*;
use super::quick_more::{Extras, Mount, Track};
use super::osd::Kind;
use super::shell::{Panel, Shell};
use super::display::DisplayArea;
use adw::prelude::*;
use gtk::{cairo, gdk, glib, graphene, gsk};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

const APPS: [(&str, &str, u32); 34] = [
    ("sample.browser", "Browser", 0x3B82F6),
    ("sample.notes", "Notes", 0xF5B83D),
    ("sample.chat", "Chat", 0x22C55E),
    ("sample.mail", "Mail", 0xE5484D),
    ("sample.maps", "Maps", 0x10A37F),
    ("sample.photos", "Photos", 0xA855F7),
    ("sample.music", "Music Player", 0xEC4899),
    ("sample.calendar", "Calendar", 0x2563EB),
    ("sample.camera", "Camera", 0x64748B),
    ("sample.clock", "Clock", 0x334155),
    ("sample.calculator", "Calculator", 0xF97316),
    ("sample.contacts", "Contacts", 0x0EA5E9),
    ("sample.docs", "Documents", 0x3B6FE0),
    ("sample.files", "Files", 0x4F8BF9),
    ("sample.phone", "Phone", 0x16A34A),
    ("sample.messages", "Messages", 0x2DD4BF),
    ("sample.settings", "Settings", 0x6B7280),
    ("sample.sheets", "Sheets", 0x15803D),
    ("sample.slides", "Slides", 0xEAB308),
    ("sample.video", "Video", 0xDC2626),
    ("sample.wallet", "Wallet", 0x1E293B),
    ("sample.weather", "Weather", 0x38BDF8),
    ("sample.recorder", "Voice Recorder", 0xBE123C),
    ("sample.tasks", "Tasks", 0x6366F1),
    ("sample.shop", "Shop", 0xD97706),
    ("sample.transit", "Transit", 0x0F766E),
    ("sample.news", "News", 0xB91C1C),
    ("sample.podcast", "Podcasts", 0x7C3AED),
    ("sample.reader", "Reader with a long name", 0x78716C),
    ("sample.chess", "Chess Game", 0x57534E),
    ("sample.translate", "Translate", 0x3B82F6),
    ("sample.authenticator", "Authenticator", 0x475569),
    ("sample.compass", "Compass", 0x9F1239),
    ("sample.scanner", "Scanner", 0x0369A1),
];

fn rgb(v: u32) -> (f64, f64, f64) {
    (f64::from(v >> 16 & 255) / 255.0, f64::from(v >> 8 & 255) / 255.0, f64::from(v & 255) / 255.0)
}

fn rounded(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    cr.new_sub_path();
    for (cx, cy, a) in [(x + w - r, y + r, -90.0_f64), (x + w - r, y + h - r, 0.0), (x + r, y + h - r, 90.0), (x + r, y + r, 180.0)] {
        cr.arc(cx, cy, r, a.to_radians(), (a + 90.0).to_radians());
    }
    cr.close_path();
}

fn texture(w: i32, h: i32, draw: impl Fn(&cairo::Context)) -> gdk::Texture {
    let mut s = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).unwrap();
    {
        let cr = cairo::Context::new(&s).unwrap();
        draw(&cr);
    }
    let stride = s.stride() as usize;
    let bytes = glib::Bytes::from(&s.data().unwrap()[..]);
    gdk::MemoryTexture::new(w, h, gdk::MemoryFormat::B8g8r8a8Premultiplied, &bytes, stride).upcast()
}

fn text(cr: &cairo::Context, t: &str, x: f64, y: f64, size: f64, bold: bool) {
    cr.select_font_face("Inter Variable", cairo::FontSlant::Normal, if bold { cairo::FontWeight::Bold } else { cairo::FontWeight::Normal });
    cr.set_font_size(size);
    cr.move_to(x, y);
    let _ = cr.show_text(t);
}

fn icon(label: &str, color: u32) -> gdk::Texture {
    texture(144, 144, |cr| {
        let c = rgb(color);
        rounded(cr, 0.0, 0.0, 144.0, 144.0, 40.0);
        let g = cairo::LinearGradient::new(0.0, 0.0, 0.0, 144.0);
        g.add_color_stop_rgb(0.0, (c.0 * 1.12).min(1.0), (c.1 * 1.12).min(1.0), (c.2 * 1.12).min(1.0));
        g.add_color_stop_rgb(1.0, c.0 * 0.86, c.1 * 0.86, c.2 * 0.86);
        let _ = cr.set_source(&g);
        let _ = cr.fill();
        cr.set_source_rgb(1.0, 1.0, 1.0);
        let l = &label[..1];
        cr.select_font_face("Inter Variable", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        cr.set_font_size(76.0);
        let e = cr.text_extents(l).unwrap();
        cr.move_to(72.0 - e.width() / 2.0 - e.x_bearing(), 72.0 - e.height() / 2.0 - e.y_bearing());
        let _ = cr.show_text(l);
    })
}

/// The sample apps the way the phone lists them, with icons.
pub fn sample_apps() -> (Vec<conduit_ffi::AppInfo>, HashMap<String, gdk::Texture>) {
    let mut apps: Vec<conduit_ffi::AppInfo> = APPS
        .iter()
        .map(|(p, l, _)| conduit_ffi::AppInfo { package: (*p).into(), label: (*l).into(), is_system: false, version_name: String::new(), last_update_ms: 0, is_game: false })
        .collect();
    apps.sort_by_key(|a| a.label.to_lowercase());
    (apps, APPS.iter().map(|(p, l, c)| ((*p).to_owned(), icon(l, *c))).collect())
}

/// A stand-in for the phone's desktop with these windows.
fn desktop(w: i32, h: i32, m: &ShellModel) -> gdk::Texture {
    texture(w, h, |cr| {
        let g = cairo::LinearGradient::new(0.0, 0.0, f64::from(w) * 0.4, f64::from(h));
        g.add_color_stop_rgb(0.0, 0.16, 0.22, 0.34);
        g.add_color_stop_rgb(1.0, 0.36, 0.30, 0.42);
        let _ = cr.set_source(&g);
        let _ = cr.paint();
        for win in m.windows.iter().rev().filter(|w| !w.minimized) {
            let Some(b) = win.bounds else { continue };
            let (x, y, bw, bh) = (f64::from(b.x), f64::from(b.y), f64::from(b.width), f64::from(b.height));
            for i in 0..8 {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.035);
                let d = f64::from(i) * 2.5;
                rounded(cr, x - d, y - d + 5.0, bw + 2.0 * d, bh + 2.0 * d, 14.0 + d);
                let _ = cr.fill();
            }
            let _ = cr.save();
            rounded(cr, x, y, bw, bh, 12.0);
            cr.clip();
            cr.set_source_rgb(0.985, 0.985, 0.99);
            let _ = cr.paint();
            cr.rectangle(x, y, bw, 34.0);
            cr.set_source_rgb(0.92, 0.93, 0.95);
            let _ = cr.fill();
            cr.set_source_rgb(0.18, 0.20, 0.25);
            text(cr, &format!("Sample {}", m.label(&win.package)), x + 14.0, y + 22.0, 13.0, true);
            for i in 0..3 {
                cr.arc(x + bw - 18.0 - f64::from(i) * 24.0, y + 17.0, 5.0, 0.0, 6.3);
                cr.set_source_rgb(0.62, 0.65, 0.72);
                let _ = cr.fill();
            }
            let color = APPS.iter().find(|a| a.0 == win.package).map_or(0x888888, |a| a.2);
            let c = rgb(color);
            rounded(cr, x + 22.0, y + 56.0, bw - 44.0, (bh * 0.28).max(20.0), 10.0);
            cr.set_source_rgba(c.0, c.1, c.2, 0.85);
            let _ = cr.fill();
            let mut ly = y + 56.0 + bh * 0.28 + 30.0;
            let mut i = 0;
            while ly < y + bh - 20.0 {
                let part = [0.82, 0.90, 0.64, 0.86, 0.42][i % 5];
                rounded(cr, x + 22.0, ly, (bw - 44.0) * part, 9.0, 4.5);
                cr.set_source_rgb(0.84, 0.86, 0.89);
                let _ = cr.fill();
                ly += if i % 5 == 4 { 34.0 } else { 21.0 };
                i += 1;
            }
            let _ = cr.restore();
        }
    })
}

fn window(id: u32, package: &str, b: Option<(i32, i32, i32, i32)>) -> WindowInfo {
    let bounds = b.map(|(x, y, width, height)| Bounds { x, y, width, height });
    WindowInfo { id, package: package.into(), title: None, focused: false, minimized: false, maximized: false, bounds }
}

pub(super) fn sample() -> ShellModel {
    let now = glib::real_time() / 1000;
    let note = |key: &str, app: usize, title: &str, body: &str, min: i64| NotificationEntry {
        key: key.into(),
        package: APPS[app].0.into(),
        app: APPS[app].1.into(),
        title: title.into(),
        text: body.into(),
        posted_ms: now - min * 60_000,
        ongoing: false,
        hidden: false,
        buttons: vec![],
    };
    let button = |index, title: &str, reply| NotificationButton { index, title: title.into(), reply };
    let mut chat = note("a", 2, "Sample contact", "This is sample text. Shall we move the review to half past ten?", 2);
    chat.buttons = vec![button(0, "Reply", true), button(1, "Mark as read", false)];
    let mut music = note("d", 6, "Sample track", "Sample artist", 11);
    music.ongoing = true;
    music.buttons = vec![button(0, "Pause", false), button(1, "Next", false)];
    let mut hidden = note("e", 20, "", "", 190);
    hidden.hidden = true;
    let mut windows = vec![
        window(11, "sample.browser", Some((470, 60, 820, 640))),
        window(12, "sample.notes", Some((90, 130, 460, 560))),
        window(13, "sample.chat", None),
        window(14, "sample.music", None),
    ];
    windows[0].focused = true;
    windows[2].minimized = true;
    windows[3].minimized = true;
    ShellModel {
        phone: "Sample phone".into(),
        apps: {
            let mut v: Vec<AppEntry> = APPS.iter().map(|(p, l, _)| AppEntry::new(p, l, false)).collect();
            v.sort_by_key(|a| a.label.to_lowercase());
            v.into()
        },
        apps_state: AppsState::Ready,
        icons: Rc::new(APPS.iter().filter(|a| a.0 != "sample.compass").map(|(p, l, c)| ((*p).to_owned(), icon(l, *c))).collect::<HashMap<_, _>>()),
        pinned: ["sample.browser", "sample.mail", "sample.files", "sample.photos"].map(String::from).to_vec(),
        recents: ["sample.browser", "sample.notes", "sample.music", "sample.chat", "sample.docs", "sample.maps"].map(String::from).to_vec(),
        windows,
        desktop: ["sample.browser", "sample.chat", "sample.mail", "sample.photos", "sample.files", "sample.calendar", "sample.maps", "sample.reader", "sample.settings"]
            .map(DesktopIcon::new)
            .to_vec(),
        layout: None,
        link: Link { kind: LinkKind::Usb, detail: "USB, 4 ms".into(), latency_ms: Some(4) },
        battery: Some(BatteryLevel { percent: 78, charging: true }),
        clock: Clock::Fixed { time: "21:47".into(), date: "Fri 18 Dec".into() },
        notifications: vec![
            chat,
            note("b", 3, "Sample subject line", "First lines of a sample message, long enough to wrap onto a second line in the panel.", 14),
            note("c", 7, "Stand-up", "In 15 minutes", 26),
            music,
            hidden,
        ]
        .into(),
        quick: QuickState {
            system: SystemState {
                wifi: Some(true),
                mobile_data: Some(true),
                bluetooth: Some(false),
                airplane: Some(false),
                ringer: Some(RingerMode::Vibrate),
                do_not_disturb: Some(false),
                location: None,
            },
            volume: Some(Level { value: 9, min: 0, max: 15 }),
            brightness: Some(Level { value: 120, min: 1, max: 255 }),
            adaptive_brightness: true,
            screen_off: true,
            busy: vec![],
        },
        extras: Extras {
            track: Some(Track {
                title: "Sample track".into(),
                artist: "Sample artist".into(),
                playing: true,
                can_previous: false,
                can_next: true,
            }),
            clipboard_sync: true,
            mount: Mount::Unmounted,
            auto_tile: true,
            scanner: Some(AppEntry::new("com.google.ar.lens", "Lens", false)),
            alerts: true,
        },
        capture_keys: true,
        true_mouse: false,
        unread: 5,
        ..ShellModel::default()
    }
}

fn pump(ms: u64) {
    let ctx = glib::MainContext::default();
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        while ctx.iteration(false) {}
        std::thread::sleep(Duration::from_millis(3));
    }
}

/// The user's scale (125 %).
const SCALE: f32 = 1.25;

/// `false`: Broadway without a browser draws frames when it likes, and none is there yet.
pub(super) fn try_save(w: &gtk::Widget, path: &Path) -> bool {
    let (fw, fh, s) = (w.width() as f32, w.height() as f32, SCALE);
    let snap = gtk::Snapshot::new();
    snap.scale(s, s);
    // A widget paintable shows the last frame; without a browser that may be an old one.
    if let Some(child) = w.first_child().filter(|_| w.is::<gtk::Window>()) {
        w.snapshot_child(&child, &snap);
    } else {
        gtk::WidgetPaintable::new(Some(w)).snapshot(&snap, f64::from(fw), f64::from(fh));
    }
    let Some(node) = snap.to_node() else {
        w.queue_draw();
        return false;
    };
    let r = gsk::CairoRenderer::new();
    r.realize(None).unwrap();
    let t = r.render_texture(&node, Some(&graphene::Rect::new(0.0, 0.0, (fw * s).round(), (fh * s).round())));
    r.unrealize();
    t.save_to_png(path).unwrap();
    true
}

fn save(w: &gtk::Widget, path: &Path) {
    let done = (0..12).any(|_| {
        let ok = try_save(w, path);
        if !ok {
            pump(500);
        }
        ok
    });
    if !done {
        eprintln!("{}: empty", path.display());
    }
}

pub(super) fn setup() -> adw::Application {
    gtk::init().unwrap();
    adw::init().unwrap();
    crate::design::snapshot::freeze_motion();
    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
    crate::design::install_standalone(crate::theme::roles::MonetPreset::PixelBlue);
    let app = adw::Application::new(Some("io.conduit.PcShots"), gtk::gio::ApplicationFlags::NON_UNIQUE);
    app.register(None::<&gtk::gio::Cancellable>).unwrap();
    app
}

/// The shell with sample content, full screen, for `video/live.rs`.
pub fn bench_shell(app: &adw::Application) -> Shell {
    let shell = Shell::new(app, sample(), ShellActions::new(|_| {}));
    shell.present(true, None);
    shell
}

type Log = Rc<RefCell<Vec<ShellAction>>>;

/// The shell in a window of this size (Broadway has no full screen state to speak of).
fn open(app: &adw::Application, m: ShellModel, w: i32, h: i32, bar: bool) -> (Shell, Log) {
    let log: Log = Rc::default();
    let l2 = Rc::clone(&log);
    let shell = Shell::new(app, m, ShellActions::new(move |a| l2.borrow_mut().push(a)));
    shell.window().set_size_request(w, h);
    shell.window().set_default_size(w, h);
    shell.present(false, None);
    pump(300);
    if !bar {
        // The title bar is the first row of the column.
        let bar = shell.window().content().and_then(|o| o.first_child()).and_then(|c| c.first_child()).unwrap();
        bar.set_visible(false);
    }
    let d: &DisplayArea = shell.display();
    let want = h - super::style::BAR_HEIGHT - if bar { super::style::TITLE_HEIGHT } else { 0 };
    for _ in 0..30 {
        pump(200);
        if d.height() == want {
            break;
        }
    }
    pump(300);
    shell.set_picture(Some(desktop(d.width(), d.height() / 8 * 8, &shell.model()).upcast_ref()));
    pump(200);
    (shell, log)
}

#[test]
#[ignore = "design QA: needs the Broadway display of design-shots.sh"]
fn pc_shell_shots() {
    let Some(dir) = crate::design::snapshot::dir() else { return };
    std::fs::create_dir_all(&dir).unwrap();
    let app = setup();
    let only = std::env::var("CONDUIT_PC_SHOTS").unwrap_or_default();
    let want = |n: &str| only.is_empty() || only.split(',').any(|o| n.starts_with(o));
    let shoot = |name: &str, (w, h, bar): (i32, i32, bool), m: ShellModel, act: &dyn Fn(&Shell)| {
        if !want(name) {
            return;
        }
        let (s, _) = open(&app, m, w, h, bar);
        act(&s);
        pump(900);
        save(&s.window().content().unwrap(), &dir.join(format!("{name}.png")));
        s.destroy();
        pump(100);
    };
    const FULL: (i32, i32, bool) = (1536, 864, false);
    let none = |_: &Shell| {};
    shoot("desktop", FULL, sample(), &none);
    shoot("launcher", FULL, sample(), &|s| s.show_panel(Panel::Launcher));
    shoot("search", FULL, sample(), &|s| {
        s.show_panel(Panel::Launcher);
        pump(100);
        s.launcher().type_query("ma");
    });
    shoot("quick", FULL, sample(), &|s| s.show_panel(Panel::Quick));
    let mut walls = sample();
    walls.wallpaper = Some(Wallpaper::Clock);
    shoot("quick-all", (1536, 1100, false), walls, &|s| s.show_panel(Panel::Quick));
    shoot("notifications", FULL, sample(), &|s| s.show_panel(Panel::Notifications));
    let mut trouble = sample();
    trouble.week_start = WeekStart(7);
    trouble.notes = Rc::new(NoteState {
        busy: vec!["b".into()],
        problems: [("c".to_owned(), "Couldn't dismiss: the phone is not connected".to_owned())].into(),
        clear_problem: Some("Some alerts weren't cleared: the phone is not connected".into()),
        note: Some("Phone notifications: not live (phone disconnected)".into()),
        ..NoteState::default()
    });
    shoot("notifications-trouble", FULL, trouble, &|s| s.show_panel(Panel::Notifications));
    let mut asked = sample();
    (asked.quick.system.bluetooth, asked.quick.busy) = (Some(true), vec![SystemToggle::Bluetooth]);
    shoot("quick-asked", FULL, asked, &|s| s.show_panel(Panel::Quick));
    shoot("tasks", FULL, sample(), &|s| s.show_panel(Panel::Tasks));
    let mut many = sample();
    many.windows = (0..9).map(|i| window(20 + i, APPS[i as usize * 2].0, (i % 3 != 0).then_some((0, 0, 500 + 90 * (i as i32 % 4), 620)))).collect();
    for w in many.windows.iter_mut().skip(1) {
        w.minimized = true;
    }
    shoot("tasks-many", FULL, many, &|s| s.show_panel(Panel::Tasks));
    let mut no = sample();
    no.windows.clear();
    shoot("tasks-empty", FULL, no.clone(), &|s| s.show_panel(Panel::Tasks));
    if want("desk-menu") {
        let mut m = no.clone();
        m.wallpaper = Some(Wallpaper::Clock);
        let (s, _) = open(&app, m, 1536, 864, false);
        s.desk().menu((700.0, 300.0));
        pump(500);
        if let Some(p) = s.display().first_child().and_downcast::<gtk::Popover>() {
            save(p.upcast_ref(), &dir.join("desk-menu.png"));
        }
        s.destroy();
    }
    for w in Wallpaper::ALL {
        let mut m = no.clone();
        m.wallpaper = Some(w);
        shoot(&format!("empty-{}", w.key()), FULL, m, &none);
    }
    shoot("keys", FULL, sample(), &|s| s.show_panel(Panel::Keys));
    shoot("keys-small", (900, 620, true), sample(), &|s| s.show_panel(Panel::Keys));
    shoot("level", FULL, sample(), &|s| s.run(Combo::Volume(Change::Up)));
    shoot("switcher", FULL, sample(), &|s| {
        s.run(Combo::Switch { forward: true });
    });
    for (n, stage, progress) in [
        ("start", Stage::CreatingDisplay, Some(0.55)),
        ("stop", Stage::Restoring, Some(0.8)),
        ("failed", Stage::Failed("The phone stopped answering. Check the cable, unlock the phone, then try again.".into()), None),
    ] {
        let mut m = sample();
        m.splash = Some(Splash { stage, progress });
        shoot(&format!("splash-{n}"), FULL, m, &none);
    }
    let mut m = sample();
    m.leave_hint = true;
    m.message = Some(Message { id: 1, text: "Screenshot copied".into(), kind: MessageKind::Done, button: Some("Open".into()) });
    shoot("message", FULL, m, &|s| s.pop_up("a"));
    let mut m = sample();
    m.question = Some(Question {
        title: "Turn Wi-Fi off?".into(),
        body: "PC Mode runs over Wi-Fi now. Without it the connection to the phone ends.".into(),
        accept: "Turn off".into(),
    });
    shoot("question", FULL, m, &none);
    shoot("window-1100", (1100, 700, true), sample(), &none);
    shoot("window-900-quick", (900, 600, true), sample(), &|s| s.show_panel(Panel::Quick));
    shoot("window-900-launcher", (900, 600, true), sample(), &|s| s.show_panel(Panel::Launcher));
    shoot("window-640", (640, 480, true), sample(), &none);
    shoot("window-640-launcher", (640, 480, true), sample(), &|s| s.show_panel(Panel::Launcher));
    if want("menu") {
        let (s, _) = open(&app, sample(), 1000, 700, true);
        let b = s.taskbar().layouts_button().clone();
        b.emit_clicked();
        pump(500);
        if let Some(p) = b.last_child().and_downcast::<gtk::Popover>() {
            save(p.upcast_ref(), &dir.join("menu-layout.png"));
            p.popdown();
        }
        let first = s.taskbar().dock_widget(0);
        super::taskbar::app_menu(&s.cx(), &first, None, "sample.browser");
        pump(500);
        if let Some(p) = first.last_child().and_downcast::<gtk::Popover>() {
            save(p.upcast_ref(), &dir.join("menu-app.png"));
        }
        s.destroy();
    }
}

fn has_focus(s: &Shell, w: &impl IsA<gtk::Widget>) -> bool {
    gtk::prelude::RootExt::focus(s.window()).is_some_and(|f| f == *w.upcast_ref::<gtk::Widget>() || f.is_ancestor(w))
}

/// Notifications come, change and go while a reply is typed.
fn typed_replies_stay(s: &Shell) {
    let note = |key: &str, text: &str| NotificationEntry {
        key: key.into(),
        package: "sample.chat".into(),
        app: "Chat".into(),
        title: "A name".into(),
        text: text.into(),
        posted_ms: glib::real_time() / 1000,
        ongoing: false,
        hidden: false,
        buttons: vec![NotificationButton { index: 4, title: "Reply".into(), reply: true }],
    };
    let set = |list: Vec<NotificationEntry>| s.edit(|m| m.notifications = list.into());
    let before = s.model().notifications;
    set(vec![note("a", "one"), note("b", "two")]);
    s.show_panel(Panel::Notifications);
    pump(60);
    let (at, field) = s.notes().card("b").expect("a card");
    assert_eq!(at, 1);
    field.set_visible(true);
    field.grab_focus();
    field.set_text("On my w");
    // Another one comes in, then its own changes, then the phone takes it away.
    set(vec![note("c", "three"), note("a", "one"), note("b", "two and more")]);
    let (at, same) = s.notes().card("b").expect("a card");
    assert!(at == 2 && same == field && field.text() == "On my w" && has_focus(s, &field));
    set(vec![note("c", "three")]);
    assert!(s.notes().card("b").is_some_and(|(_, f)| f == field) && has_focus(s, &field));
    field.set_text("");
    s.notes().focus();
    set(vec![note("c", "3")]);
    assert!(s.notes().card("b").is_none(), "nothing is typed any more");
    // No card, no calendar: the keyboard still stays off the phone.
    set(Vec::new());
    s.notes().set_space(0);
    s.close_panels();
    s.show_panel(Panel::Notifications);
    assert!(!has_focus(s, s.display()) && gtk::prelude::RootExt::focus(s.window()).is_some());
    s.close_panels();
    s.notes().set_space(s.display().height());

    // The pop-up: a new alert waits for the reply, Enter gives the keyboard back.
    set(vec![note("a", "one"), note("b", "two")]);
    s.pop_up("a");
    let field = s.popped().expect("popped up").1;
    field.set_visible(true);
    field.grab_focus();
    field.set_text("Yes");
    s.pop_up("b");
    set(vec![note("a", "changed"), note("b", "two")]);
    let now = s.popped().expect("popped up");
    assert!(now.0 == "a" && now.1 == field && field.text() == "Yes" && has_focus(s, &field));
    field.emit_activate();
    let notes = |busy: bool, why: Option<&str>| {
        s.edit(|m| {
            m.notes = Rc::new(NoteState {
                busy: busy.then(|| "a".to_owned()).into_iter().collect(),
                problems: why.map(|w| ("a".to_owned(), w.to_owned())).into_iter().collect(),
                ..NoteState::default()
            });
        });
    };
    // On its way, and it did not arrive: the text is still there, and what went wrong.
    notes(true, None);
    assert!(field.text() == "Yes" && !field.is_editable() && has_focus(s, &field));
    s.pop_up("b");
    notes(false, Some("Reply not sent: no connection"));
    assert!(s.popped().is_some_and(|p| p.0 == "a") && field.text() == "Yes" && field.is_editable() && has_focus(s, &field));
    assert!(s.shows_note("a") && !s.shows_note("b"));
    field.emit_activate();
    notes(true, None);
    notes(false, None);
    assert!(field.text() == "Yes", "only the phone's yes ends it");
    s.reply_sent("a");
    assert!(has_focus(s, s.display()), "back to the phone");
    pump(60);
    assert_eq!(s.popped().map(|p| p.0).as_deref(), Some("b"), "the next one's turn");
    let field = s.popped().expect("popped up").1;
    field.set_visible(true);
    field.grab_focus();
    s.press(gdk::Key::Escape, gdk::ModifierType::empty());
    assert!(s.popped().is_none() && has_focus(s, s.display()));

    // The same in the panel, where the notification may go before the answer comes.
    s.show_panel(Panel::Notifications);
    let field = s.notes().card("b").expect("a card").1;
    field.set_visible(true);
    field.grab_focus();
    field.set_text("Later");
    s.edit(|m| {
        m.notifications = Rc::from([]);
        m.notes = Rc::new(NoteState { busy: vec!["b".into()], ..NoteState::default() });
    });
    assert!(s.notes().card("b").is_some_and(|c| c.1.text() == "Later"));
    s.reply_sent("b");
    s.edit(|m| m.notes = Rc::default());
    assert!(s.notes().card("b").is_none() && !has_focus(s, s.display()));
    s.close_panels();
    s.edit(|m| m.notifications = before);
}

/// What arrives while a panel is open leaves the user's place in it alone.
fn panels_keep_their_place(s: &Shell) {
    // Icons come in while the list is scrolled and a result is selected.
    let icons = s.model().icons;
    s.edit(|m| m.icons = Rc::default());
    s.show_panel(Panel::Launcher);
    pump(100);
    assert!(s.launcher().drawn().iter().all(|(_, i)| i.is_none()) && s.launcher().drawn().len() > 12);
    s.launcher().type_query("a");
    pump(60);
    s.launcher().go(3, 0.0);
    s.edit(|m| m.icons = Rc::clone(&icons));
    assert_eq!(s.launcher().place().0, 3);
    s.launcher().type_query("");
    pump(100);
    s.edit(|m| m.icons = Rc::default());
    s.launcher().go(0, 60.0);
    let at = s.launcher().place().1;
    s.edit(|m| m.icons = Rc::clone(&icons));
    pump(100);
    assert_eq!(s.launcher().place().1, at);
    for (package, picture) in s.launcher().drawn() {
        let want = icons.get(&package).map(|t| t.clone().upcast::<gdk::Paintable>());
        assert!(picture == want, "{package}");
    }
    s.close_panels();

    // Quick Settings before the phone told anything: the keyboard is in the panel, then on a tile.
    let known = s.model().quick;
    s.edit(|m| m.quick = QuickState::default());
    s.show_panel(Panel::Quick);
    let focus = || gtk::prelude::RootExt::focus(s.window());
    assert!(focus().is_some() && !has_focus(s, s.display()));
    s.edit(|m| m.quick = known);
    assert!(focus().is_some_and(|f| f.is::<gtk::Button>()), "on the first tile");
    s.close_panels();
}

/// A browser on the private Broadway server, as far as keys go: they take the way of real ones.
struct Keyboard {
    server: std::os::unix::net::UnixStream,
    /// The first of what the server draws.
    drawn: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
}

impl Keyboard {
    fn connect() -> Keyboard {
        use std::io::{Read, Write};
        let path = Path::new(&std::env::var_os("XDG_RUNTIME_DIR").unwrap()).join("broadway-http");
        let mut s = std::os::unix::net::UnixStream::connect(path).unwrap();
        s.write_all(b"GET /socket HTTP/1.1\r\nHost: x\r\nOrigin: http://x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: AAAAAAAAAAAAAAAAAAAAAA==\r\nSec-WebSocket-Protocol: broadway\r\nSec-WebSocket-Version: 13\r\n\r\n").unwrap();
        // The server stops when nobody reads.
        let mut all = s.try_clone().unwrap();
        let drawn = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let first = std::sync::Arc::clone(&drawn);
        std::thread::spawn(move || {
            let mut buf = [0; 65536];
            while let Some(n) = all.read(&mut buf).ok().filter(|n| *n > 0) {
                let mut first = first.lock().unwrap();
                if first.len() < 16_000_000 {
                    first.extend(&buf[..n]);
                }
            }
        });
        Keyboard { server: s, drawn }
    }

    /// `sendInput` of broadway.js.
    fn send(&mut self, event: u32, rest: &[u32]) {
        use std::io::Write;
        let args: Vec<u32> = [event, 0, 0].iter().chain(rest).copied().collect();
        let mut frame = vec![0x82, 0x80 | (args.len() * 4) as u8, 0, 0, 0, 0];
        args.iter().for_each(|a| frame.extend(a.to_be_bytes()));
        self.server.write_all(&frame).unwrap();
        pump(20);
    }

    fn key(&mut self, down: bool, key: gdk::Key, mods: gdk::ModifierType) {
        use gtk::glib::translate::IntoGlib;
        self.send(if down { 7 } else { 8 }, &[key.into_glib(), mods.bits()]);
    }

    /// The server gives the keys to the surface that was clicked last: a click beside the content of the
    /// window that is this wide at least.
    fn focus_window(&mut self, width: u16) {
        // A new surface: 2, serial (4 bytes), number, x, y, width, height (2 bytes each).
        let drawn = self.drawn.lock().unwrap().clone();
        let two = |b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        // The rest is mostly pictures, where the same bytes can come by chance: small numbers only, as the
        // server stops when it is told of a surface that is not there.
        let own = |b: &&[u8]| b[0] == 2 && b[3..5] == [0, 0] && (1..64).contains(&two(b, 5)) && two(b, 7) < 2000 && two(b, 9) < 2000 && (width..width + 200).contains(&two(b, 11)) && (400..2000).contains(&two(b, 13));
        let id = u32::from(two(drawn.windows(15).find(own).expect("the window's surface"), 5));
        eprintln!("keys go to surface {id} of {}", drawn.windows(15).filter(own).map(|b| format!("{}:{}x{}", two(b, 5), two(b, 11), two(b, 13))).collect::<Vec<_>>().join(" "));
        let out = -20_i32 as u32;
        self.send(3, &[id, id, out, out, out, out, 0, 1]);
        self.send(4, &[id, id, out, out, out, out, 0, 1]);
    }
}

/// Swipes, the later shortcuts and the level bar.
#[test]
#[ignore = "needs a private Broadway display"]
fn pc_shell_shortcuts() {
    use gdk::{Key as K, ModifierType as M};
    let app = setup();
    let (s, log) = open(&app, sample(), 1100, 700, true);
    let on_display = || has_focus(&s, s.display());
    let none = M::empty();
    let took = |a: &ShellAction| log.borrow().iter().any(|l| l == a);

    // Swipes: up shows the windows, down closes that and then goes to the desktop, sideways is Alt+Tab.
    use crate::embed::touchpad::{Direction, Owner, Swiped};
    let go = |to| Swiped::Go { fingers: 3, to };
    let end = |done| Swiped::End { done };
    let count = |a: ShellAction| log.borrow().iter().filter(|l| **l == a).count();
    s.swipe(go(Direction::Up), Owner::Window);
    s.swipe(end(true), Owner::Window);
    assert_eq!(s.open_panel(), Some(Panel::Tasks));
    let desktops = count(ShellAction::ShowDesktop);
    s.swipe(go(Direction::Down), Owner::Window);
    assert!(s.open_panel().is_none() && count(ShellAction::ShowDesktop) == desktops);
    s.swipe(go(Direction::Down), Owner::Window);
    assert_eq!(count(ShellAction::ShowDesktop), desktops + 1);
    let focused = |id| count(ShellAction::Focus(id));
    let (one, two) = (focused(12), focused(13));
    s.swipe(go(Direction::Right), Owner::Window);
    s.swipe(go(Direction::Right), Owner::Window);
    s.swipe(go(Direction::Left), Owner::Window);
    s.swipe(end(true), Owner::Window);
    assert_eq!((focused(12), focused(13)), (one + 1, two), "there, on, and back again");
    s.swipe(go(Direction::Right), Owner::Window);
    s.swipe(end(false), Owner::Window);
    assert_eq!(focused(12), one + 1, "the desktop took it over");
    let before = log.borrow().len();
    for to in [Direction::Up, Direction::Down, Direction::Left, Direction::Right] {
        s.swipe(go(to), Owner::Desktop);
        s.swipe(end(true), Owner::Desktop);
    }
    assert!(log.borrow().len() == before && s.open_panel().is_none(), "never two things for one swipe");

    // The new shortcuts.
    s.press(K::Escape, M::ALT_MASK);
    s.release(K::Alt_L);
    assert_eq!(focused(12), one + 2, "the next window");
    s.press(K::Left, M::ALT_MASK);
    s.press(K::l, M::SUPER_MASK);
    s.press(K::space, M::SUPER_MASK);
    s.press(K::Print, none);
    s.press(K::i, M::SUPER_MASK);
    for (i, a) in [ShellAction::Back, ShellAction::Lock, ShellAction::Press(204), ShellAction::Screenshot, ShellAction::Launch("com.android.settings".into())].iter().enumerate() {
        assert!(took(a), "shortcut {i}");
    }
    s.press(K::e, M::SUPER_MASK);
    assert!(took(&ShellAction::Launch("sample.files".into())));
    s.press(K::slash, M::SUPER_MASK);
    pump(60);
    assert!(s.open_panel() == Some(Panel::Keys) && !on_display());
    s.press(K::BackSpace, M::SUPER_MASK);
    assert!(s.open_panel().is_none() && on_display(), "Back closes what is open");

    // Volume: from the phone's level, on from where the key left it; asked for when it is not known.
    s.press(K::AudioRaiseVolume, none);
    assert!(took(&ShellAction::ReadLevel(Kind::Volume)) && !log.borrow().iter().any(|a| matches!(a, ShellAction::SetVolume(_))));
    assert_eq!(s.level_answered(Kind::Volume, Level { value: 9, min: 0, max: 15 }, false).value, 10);
    s.press(K::AudioRaiseVolume, none);
    s.press(K::AudioMute, none);
    assert!(took(&ShellAction::SetVolume(10)) && took(&ShellAction::SetVolume(11)) && took(&ShellAction::SetVolume(0)));
    s.press(K::MonBrightnessUp, none);
    assert!(!log.borrow().iter().any(|a| matches!(a, ShellAction::SetBrightness(_))));
    s.level_answered(Kind::Brightness, Level { value: 1, min: 1, max: 255 }, false);
    assert!(took(&ShellAction::SetBrightness(18)), "goes on when the phone answered");
    s.forget_starting();
    s.destroy();
}

/// Presses, repeats and releases through GTK's own event propagation.
fn real_keys(s: &Shell, log: &Log) {
    use gdk::{Key as K, ModifierType as M};
    s.close_panels();
    let front = WindowInfo { focused: true, ..window(11, "sample.browser", None) };
    s.edit(|m| m.windows = vec![front, window(12, "sample.notes", None)]);
    // What `embed::Input` has on the display.
    let got: Rc<RefCell<Vec<(bool, gdk::Key)>>> = Rc::default();
    let keys = gtk::EventControllerKey::new();
    let g = Rc::clone(&got);
    keys.connect_key_pressed(move |_, k, _, _| {
        g.borrow_mut().push((true, k));
        glib::Propagation::Stop
    });
    let g = Rc::clone(&got);
    keys.connect_key_released(move |_, k, _, _| g.borrow_mut().push((false, k)));
    s.display().add_controller(keys.clone());
    let mut kb = Keyboard::connect();
    pump(300);
    let none = M::empty();
    kb.focus_window(1100);
    assert!(has_focus(s, s.display()));

    // The phone's keys: every press, repeat and release arrives.
    kb.key(true, K::w, none);
    kb.key(true, K::w, none);
    kb.key(false, K::w, none);
    // A busy machine takes a while; what comes too much is there by the end.
    let settled = |done: &dyn Fn() -> bool| {
        (0..150).take_while(|_| !done()).for_each(|_| pump(20));
        pump(60);
    };
    settled(&|| got.borrow().len() >= 3);
    assert_eq!(got.take(), [(true, K::w), (true, K::w), (false, K::w)]);
    kb.key(true, K::Shift_L, none);
    kb.key(true, K::A, M::SHIFT_MASK);
    kb.key(false, K::A, M::SHIFT_MASK);
    kb.key(false, K::Shift_L, M::SHIFT_MASK);
    settled(&|| got.borrow().len() >= 4);
    assert_eq!(got.take(), [(true, K::Shift_L), (true, K::A), (false, K::A), (false, K::Shift_L)]);

    // A held shortcut runs once, until it is pressed again.
    let closes = || log.borrow().iter().filter(|a| matches!(a, ShellAction::Close(11))).count();
    let before = closes();
    kb.key(true, K::Alt_L, none);
    for _ in 0..5 {
        kb.key(true, K::F4, M::ALT_MASK);
    }
    settled(&|| closes() > before);
    assert_eq!(closes(), before + 1);
    kb.key(false, K::F4, M::ALT_MASK);
    kb.key(true, K::F4, M::ALT_MASK);
    kb.key(false, K::F4, M::ALT_MASK);
    settled(&|| closes() > before + 1);
    assert_eq!(closes(), before + 2);
    kb.key(false, K::Alt_L, M::ALT_MASK);
    settled(&|| got.borrow().last() == Some(&(false, K::Alt_L)));
    let sent = got.take();
    assert!(!sent.contains(&(true, K::F4)) && sent.first() == Some(&(true, K::Alt_L)) && sent.last() == Some(&(false, K::Alt_L)), "{sent:?}");

    // Held Alt+Tab goes on stepping.
    kb.key(true, K::Alt_L, none);
    kb.key(true, K::Tab, M::ALT_MASK);
    kb.key(true, K::Tab, M::ALT_MASK);
    kb.key(false, K::Tab, M::ALT_MASK);
    pump(200);
    log.borrow_mut().clear();
    kb.key(false, K::Alt_L, M::ALT_MASK);
    settled(&|| !log.borrow().is_empty());
    assert!(log.borrow().iter().any(|a| matches!(a, ShellAction::Focus(11))), "two steps lead back to the first");
    got.take();
    s.display().remove_controller(&keys);
}

/// Icons are seen wherever no window is, also while one is dragged or resized.
fn icons_stay_beside_windows(s: &Shell) {
    let d = s.desk().clone();
    let seen = |x: f64, y: f64| d.icon_at(x, y).is_some();
    // Free of the left column and of the row at the bottom.
    let at = |x, y| Some((x, y, 400, 300));
    s.edit(|m| m.windows = vec![window(11, "sample.browser", at(300, 60))]);
    pump(350);
    assert!(seen(60.0, 270.0) && seen(60.0, 470.0));
    // Dragged over the column by its title bar: only what it comes to hides, at once.
    d.grab((420.0, 80.0));
    d.drag_window((180.0, 80.0));
    assert!(!seen(60.0, 270.0) && seen(60.0, 470.0) && s.model().windows[0].bounds.is_some_and(|b| b.x == 300));
    // And back: they are there again when the picture is.
    d.drag_window((420.0, 80.0));
    assert!(!seen(60.0, 270.0));
    pump(350);
    assert!(seen(60.0, 270.0));
    // Dropped over them: the list still has the old place.
    d.drag_window((180.0, 80.0));
    d.let_go(Some((180.0, 80.0)));
    assert!(!seen(60.0, 270.0));
    s.edit(|m| m.windows = vec![window(11, "sample.browser", at(60, 60))]);
    pump(1100);
    assert!(!seen(60.0, 270.0) && seen(60.0, 470.0));
    // Its border makes it larger.
    d.grab((300.0, 360.0));
    d.drag_window((300.0, 480.0));
    assert!(!seen(60.0, 470.0) && !d.hint.is_visible());
    d.let_go(Some((300.0, 480.0)));
    // A video in a corner is over the desktop too, and a click on it is the phone's.
    s.edit(|m| {
        m.windows.clear();
        m.others = vec![Bounds { x: 0, y: 420, width: 200, height: 120 }];
    });
    pump(1100);
    assert!(seen(60.0, 270.0) && !seen(60.0, 470.0) && !d.is_free((60.0, 470.0)));
    s.edit(|m| m.others.clear());
    pump(350);
    assert!(seen(60.0, 470.0));
}

#[test]
#[ignore = "needs a display; run it like the pictures"]
fn pc_shell_behaviour() {
    use gdk::{Key as K, ModifierType as M};
    let app = setup();
    let (s, log) = open(&app, sample(), 1100, 700, true);
    let focus = || gtk::prelude::RootExt::focus(s.window());
    let on_display = || focus().is_some_and(|f| f == *s.display().upcast_ref::<gtk::Widget>());
    let none = M::empty();
    let took = |a: &ShellAction| log.borrow().iter().any(|l| l == a);
    assert!(on_display(), "starts on the display");

    // The exact size was reported, in whole encoder steps.
    let size = log.borrow().iter().find_map(|a| if let ShellAction::Resized(s) = a { Some(*s) } else { None }).expect("size");
    assert_eq!((size.width % 8, size.height % 8), (0, 0));
    assert!(size.width <= 1100 && size.width > 1090 && size.height > 600, "{size:?}");
    assert_eq!(s.display().display_size(), Some(size));
    let (w, h) = (f64::from(s.display().width()), f64::from(size.height));
    let at = s.display().placement();
    let mid = at.fraction(w / 2.0, h / 2.0).expect("inside");
    assert!((mid.0 - 0.5).abs() < 0.01 && (mid.1 - 0.5).abs() < 0.01, "{mid:?}");
    assert_eq!(at.fraction(w / 2.0, -9.0), None);
    assert_eq!(at.clamped(w / 2.0, -9.0).map(|p| p.1), Some(0.0));

    // The shell sees keys before GTK's own handling of the app's shortcuts, so F11 acts once.
    let list = s.window().observe_controllers();
    let all: Vec<gtk::EventController> = (0..list.n_items()).filter_map(|i| list.item(i).and_downcast()).collect();
    let own = all.iter().position(|c| c.is::<gtk::EventControllerKey>() && c.propagation_phase() == gtk::PropagationPhase::Capture);
    let app = all.iter().position(|c| c.is::<gtk::ShortcutController>() && c.propagation_phase() == gtk::PropagationPhase::Capture);
    assert!(own.is_some() && app.is_none_or(|a| own < Some(a)), "{own:?} {app:?}");

    // A tap of Super opens the launcher; Escape clears the search, then closes.
    assert!(s.press(K::Super_L, none));
    s.release(K::Super_L);
    assert_eq!(s.open_panel(), Some(Panel::Launcher));
    pump(100);
    assert!(!on_display() && focus().is_some(), "focus is inside");
    s.launcher().type_query("ma");
    pump(100);
    assert!(s.press(K::Escape, none) && s.open_panel().is_some() && s.launcher().query().is_empty());
    assert!(s.press(K::Escape, none));
    assert!(s.open_panel().is_none() && on_display(), "back on the display");
    assert!(!s.press(K::Escape, none), "now it is the phone's");
    // Super with another key is not a tap.
    s.press(K::Super_L, none);
    assert!(s.press(K::d, M::SUPER_MASK));
    s.release(K::Super_L);
    assert!(s.open_panel().is_none() && took(&ShellAction::ShowDesktop));

    // Each panel takes the keyboard and gives it back; opening one closes the other.
    for p in [Panel::Quick, Panel::Notifications, Panel::Tasks, Panel::Launcher] {
        s.show_panel(p);
        pump(60);
        assert!(s.open_panel() == Some(p) && !on_display(), "{p:?}");
        s.edit(|m| m.battery = Some(BatteryLevel { percent: 40, charging: false }));
        assert!(!on_display(), "an update leaves the focus alone");
    }
    s.close_panels();
    assert!(on_display());
    assert!(took(&ShellAction::ReadQuick));

    // Quick Alt+Tab: straight to the window behind, nothing shown.
    assert!(s.press(K::Tab, M::ALT_MASK));
    assert!(!s.switcher_visible());
    s.release(K::Alt_L);
    assert!(took(&ShellAction::Focus(12)) && on_display());
    pump(200);
    assert!(!s.switcher_visible(), "the late preview was called off");
    // Held: previews, and the display keeps the keyboard.
    s.press(K::Tab, M::ALT_MASK);
    s.press(K::Tab, M::ALT_MASK);
    pump(200);
    assert!(s.switcher_visible() && on_display());
    s.release(K::Alt_L);
    assert!(took(&ShellAction::Focus(13)) && !s.switcher_visible());
    let before = log.borrow().len();
    s.press(K::Tab, M::ALT_MASK);
    assert!(s.press(K::Escape, M::ALT_MASK));
    s.release(K::Alt_L);
    assert_eq!(log.borrow().len(), before, "given up");

    // Keys on the focused window.
    s.press(K::Left, M::SUPER_MASK);
    s.press(K::F4, M::ALT_MASK);
    s.press(K::_2, M::SUPER_MASK);
    assert!(took(&ShellAction::Snap(11, TileSnap::Left)) && took(&ShellAction::Close(11)));
    assert!(took(&ShellAction::Launch("sample.mail".into())));

    // Icons: free ones show and open their app, those below a window hide.
    s.edit(|m| m.windows.clear());
    pump(350);
    let d = s.desk().clone();
    assert!(d.button(0).is_visible() && d.layer.is_mapped());
    d.button(1).emit_clicked();
    assert!(took(&ShellAction::Launch("sample.chat".into())));
    s.forget_starting();
    d.lift(0);
    d.drop_icon(350.0, 340.0);
    let moved = log.borrow().iter().rev().find_map(|a| if let ShellAction::SetDesktop(i) = a { Some(i.clone()) } else { None });
    let moved = moved.expect("dropped");
    assert_eq!(moved[0].cell, Some((3, 2)), "the others stay: {moved:?}");
    s.edit(|m| m.desktop = moved);
    // The free desktop belongs to its menu, a window does not.
    assert!(d.is_free((600.0, 400.0)));
    s.edit(|m| m.windows = vec![window(11, "sample.browser", Some((0, 40, 700, 400)))]);
    assert!(!d.button(0).is_visible() && !d.is_free((300.0, 200.0)) && d.is_free((900.0, 500.0)));
    icons_stay_beside_windows(&s);
    s.edit(|m| m.windows = vec![window(11, "sample.browser", Some((0, 40, 700, 400)))]);
    // A window dragged by its title bar to an edge is snapped there; by its content it is not.
    d.grab((300.0, 55.0));
    d.drag_window((100.0, 60.0));
    assert!(!d.hint.is_visible());
    d.drag_window((0.0, 60.0));
    assert!(d.hint.is_visible());
    d.let_go(Some((0.0, 60.0)));
    assert!(!d.hint.is_visible() && took(&ShellAction::Snap(11, TileSnap::Left)));
    let before = log.borrow().len();
    d.grab((300.0, 300.0));
    d.drag_window((1099.0, 300.0));
    d.let_go(Some((1099.0, 300.0)));
    assert_eq!(log.borrow().len(), before);
    d.menu((500.0, 300.0));
    pump(100);
    drop(d);

    // The start screen closes panels and holds keys back; when it goes, the display has them.
    s.show_panel(Panel::Quick);
    s.edit(|m| m.splash = Some(Splash { stage: Stage::Reconnecting, progress: None }));
    assert!(s.open_panel().is_none());
    s.press(K::Tab, M::SUPER_MASK);
    assert!(s.open_panel().is_none());
    s.edit(|m| m.splash = None);
    assert!(on_display());

    // A question takes the keyboard; Escape answers no.
    s.edit(|m| m.question = Some(Question { title: "t".into(), body: "b".into(), accept: "a".into() }));
    assert!(!on_display() && s.press(K::Escape, none) && took(&ShellAction::Answer(false)));
    s.edit(|m| m.question = None);
    assert!(on_display());

    typed_replies_stay(&s);
    panels_keep_their_place(&s);
    real_keys(&s, &log);

    // Two hundred updates with moving focus stay cheap.
    let start = Instant::now();
    for i in 0..200 {
        s.edit(|m| m.windows.iter_mut().for_each(|w| w.focused = w.id == 11 + i % 2));
    }
    let each = start.elapsed() / 200;
    assert!(each < Duration::from_millis(4), "{each:?} per update");

    // Nothing keeps the shell alive.
    let alive = s.alive();
    s.destroy();
    drop(s);
    pump(300);
    assert!(!alive(), "the shell is freed");
}
