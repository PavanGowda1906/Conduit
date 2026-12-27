//! Game mode from the mouse to the phone's socket: GTK in a child process on a compositor of our own
//! (`compositor.rs`), the engine, and its fake phone. No window reaches the user's desktop.

use super::compositor::{Compositor, Do, Seen};
use super::testing::{desktop, host, quiet, until, TestHost};
use super::{FrontApp, Input, InputOptions, Placement, Session, SessionOptions, State};
use conduit_mirror::testing::FakeConfig;
use conduit_mirror::ControlMessage;
use gtk::prelude::*;
use gtk::glib;
use std::rc::Rc;
use std::time::{Duration, Instant};

const CHILD: &str = "CONDUIT_GAME_TEST_DIR";
const CTRL: u32 = 1 << 2;
const ALT: u32 = 1 << 3;
// evdev
const W: u32 = 17;
const A: u32 = 30;
const LEFT_SHIFT: u32 = 42;
const SPACE: u32 = 57;
const BTN_LEFT: u32 = 0x110;

/// Runs the test `path` again, in a process whose only display is the compositor it starts.
pub(crate) fn in_child(path: &str, env: &[(&str, &str)]) {
    let test = path.rsplit("::").next().unwrap_or(path);
    let dir = std::env::temp_dir().join(format!("conduit-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let out = std::process::Command::new(std::env::current_exe().expect("exe"))
        .args(["--exact", path, "--ignored", "--nocapture", "--test-threads=1"])
        .env(CHILD, &dir)
        .env("GDK_BACKEND", "wayland")
        .env("WAYLAND_DISPLAY", dir.join("wayland"))
        .env("XDG_RUNTIME_DIR", &dir)
        .env("HOME", &dir)
        .env("GSK_RENDERER", "cairo")
        .env("GSETTINGS_BACKEND", "memory")
        .env("GTK_A11Y", "none")
        .env("GDK_DEBUG", "no-portals")
        .env("GTK_IM_MODULE", "gtk-im-context-simple")
        .env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={}/none", dir.display()))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .envs(env.iter().copied())
        .output()
        .expect("child");
    let _ = std::fs::remove_dir_all(&dir);
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let (o, e) = (text(&out.stdout), text(&out.stderr));
    assert!(out.status.success() && o.contains("1 passed"), "{o}\n{e}");
    for l in o.lines().filter(|l| l.starts_with("latency")) {
        println!("{l}");
    }
}

#[test]
fn the_free_pointer_is_a_true_mouse() {
    in_child("embed::game_tests::child_true_mouse", &[("TEST_TRUE_MOUSE", "1")]);
}

#[test]
#[ignore = "run by the_free_pointer_is_a_true_mouse"]
fn child_true_mouse() {
    if !conduit_mirror::true_mouse::is_built_in() {
        return;
    }
    room(desktop(), 36, |r| async move {
        until("the helper", || r.s.control().is_some_and(|c| c.is_true_mouse())).await;
        // Later input options than the test room's: PC Mode's own.
        r.input.set_options(InputOptions::desktop(conduit_scrcpy::pcmode::PcModeRightClick::ContextMenu));
        let got = || -> Vec<(u8, u8, u32)> {
            let all = r.h.phones.borrow()[0].mouse_records();
            all.iter().map(|m| (m[0], m[1], u32::from_be_bytes([m[12], m[13], m[14], m[15]]))).collect()
        };
        let had = got().len();
        // Ctrl + drag with the left button, as when text or several files are selected.
        r.c.act(Do::Key(29, true, CTRL));
        r.c.act(Do::Button(BTN_LEFT, true));
        until("the press", || got().len() > had).await;
        r.c.act(Do::Point(200.0, 100.0));
        until("the drag", || got().last().is_some_and(|m| m.0 == 3)).await;
        r.c.act(Do::Button(BTN_LEFT, false));
        r.c.act(Do::Key(29, false, 0));
        until("the release", || got().last().is_some_and(|m| m.0 == 2)).await;
        let ctrl = 0x3000;
        let now: Vec<_> = got()[had..].iter().copied().filter(|m| m.0 != 5 && m.0 != 6).collect();
        assert_eq!(now, [(1, 1, ctrl), (3, 0, ctrl), (2, 1, ctrl)], "the left button, with Ctrl, no finger");
        assert_eq!(r.pointer_messages(), 0, "nothing twice");
        // The locked mouse takes over and gives back.
        r.input.game().set(true);
        r.locked().await;
        let n = got().iter().filter(|m| m.0 != 5 && m.0 != 6).count();
        r.c.act(Do::Move((3.0, 0.0), (3.0, 0.0)));
        until("game", || !r.reports(2).is_empty()).await;
        assert_eq!(got().iter().filter(|m| m.0 != 5 && m.0 != 6).count(), n);
    });
}

struct Room {
    c: Compositor,
    h: Rc<TestHost>,
    s: Rc<Session>,
    input: Rc<Input>,
    window: gtk::Window,
    other: gtk::Button,
}

impl Room {
    fn received(&self) -> Vec<ControlMessage> {
        self.h.phones.borrow()[0].received()
    }

    /// Reports of the virtual device `id`.
    fn reports(&self, id: u16) -> Vec<Vec<u8>> {
        let of = |m: ControlMessage| match m {
            ControlMessage::UhidInput { id: i, report } if i == id => Some(report.to_vec()),
            _ => None,
        };
        self.received().into_iter().filter_map(of).collect()
    }

    fn pointer_messages(&self) -> usize {
        let m = self.received();
        m.iter().filter(|m| matches!(m, ControlMessage::Touch { .. } | ControlMessage::Scroll { .. })).count()
    }

    fn seen(&self) -> Seen {
        self.c.seen()
    }

    async fn locked(&self) {
        until("locked", || self.seen().locked == 1).await;
        until("the hint", || self.input.game().shown_hint().is_some()).await;
    }

    /// Off, and the compositor knows.
    async fn free(&self, why: &str) {
        until(why, || !self.input.game().is_on()).await;
        until(why, || self.seen().locked == 0 && self.seen().alive == 0).await;
    }

    fn shortcut(&self) {
        for (k, down, m) in [(29, true, CTRL), (56, true, CTRL | ALT), (34, true, CTRL | ALT)] {
            self.c.act(Do::Key(k, down, m));
        }
        for (k, down, m) in [(34, false, CTRL | ALT), (56, false, CTRL), (29, false, 0)] {
            self.c.act(Do::Key(k, down, m));
        }
    }
}

/// The body of a test that runs in the child.
fn room<F: std::future::Future<Output = ()>>(o: SessionOptions, sdk: u32, f: impl FnOnce(Room) -> F) {
    let Some(dir) = std::env::var_os(CHILD) else { return };
    // Ends the line libtest began.
    println!();
    let c = Compositor::start(&std::path::PathBuf::from(dir).join("wayland"));
    gtk::init().expect("display");
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("runtime");
    let rt = runtime.handle().clone();
    glib::MainContext::default().block_on(async move {
        let h = host(&rt, vec![FakeConfig::default()]).await;
        h.game.sdk.set(Some(sdk));
        h.game.true_mouse.set(std::env::var_os("TEST_TRUE_MOUSE").is_some());
        let s = Session::with_host(h.clone());
        let view = gtk::DrawingArea::builder().focusable(true).hexpand(true).vexpand(true).build();
        let over = gtk::Overlay::builder().child(&view).build();
        let other = gtk::Button::with_label("Other");
        let all = gtk::Box::new(gtk::Orientation::Vertical, 0);
        all.append(&over);
        all.append(&other);
        // Like PC Mode: the view is in its window before input is attached.
        let window = gtk::Window::builder().child(&all).default_width(640).default_height(480).build();
        let place = {
            let v = view.downgrade();
            move || {
                let v = v.upgrade().expect("view");
                Placement { width: v.width().into(), height: v.height().into(), ..Placement::default() }
            }
        };
        let input = Input::attach(&view, &s, InputOptions::phone(), place);
        window.present();
        until("a window", || c.seen().windows == 1 && view.width() > 0).await;
        c.act(Do::Focus(true));
        view.grab_focus();
        until("active", || window.is_active()).await;
        s.start(o);
        until("live", || s.state() == State::Live).await;
        until("a size", || s.control().is_some_and(|c| c.video_size().is_some())).await;
        f(Room { c, h, s: s.clone(), input, window: window.clone(), other }).await;
        s.stop().await;
        window.destroy();
    });
}

async fn wait(ms: u64) {
    glib::timeout_future(Duration::from_millis(ms)).await;
}

#[test]
fn a_game_gets_a_real_mouse_and_keyboard() {
    in_child("embed::game_tests::child_plays", &[]);
}

#[test]
#[ignore = "run by a_game_gets_a_real_mouse_and_keyboard"]
fn child_plays() {
    room(quiet(), 36, |r| async move {
        assert_eq!(r.input.game().available(), Ok(()));
        r.shortcut();
        r.locked().await;
        assert_eq!(r.input.game().shown_hint().as_deref(), Some("Press Ctrl+Alt+G to release the mouse"));
        until("no cursor", || r.seen().hidden_cursor).await;
        until("the devices", || {
            let made = r.received().iter().filter(|m| matches!(m, ControlMessage::UhidCreate { .. })).count();
            made == 2
        })
        .await;
        let before = r.pointer_messages();
        // The shortcut that started it is over before anything else is pressed.
        wait(50).await;
        let first = r.reports(1).len();

        // Walk, sprint and jump at once, held for longer than the desktop's key repeat waits.
        for (k, m) in [(LEFT_SHIFT, 1), (W, 1), (A, 1), (SPACE, 1)] {
            r.c.act(Do::Key(k, true, m));
        }
        wait(600).await;
        let keys = r.reports(1);
        assert_eq!(keys.len(), first + 4, "one report per key, no repeats: {keys:?}");
        assert_eq!(keys[first + 3], [2, 0, 0x1a, 0x04, 0x2c, 0, 0, 0]);
        r.c.act(Do::Key(A, false, 1));
        until("let go", || r.reports(1).last().is_some_and(|k| k[..] == [2, 0, 0x1a, 0x2c, 0, 0, 0, 0])).await;

        // The camera, unaccelerated, every event of its own; then all buttons and the wheel.
        for _ in 0..100 {
            r.c.act(Do::Move((9.0, 9.0), (2.0, -1.0)));
        }
        let sum = |i: usize| r.reports(2).iter().map(|m| i32::from(m[i] as i8)).sum::<i32>();
        until("all motion", || (sum(1), sum(2)) == (200, -100)).await;
        let motions = r.reports(2).len();
        // Sent in one go: some join while the socket is written, none is lost.
        assert!((2..=100).contains(&motions), "{motions}");
        for code in [BTN_LEFT, 0x111, 0x112, 0x113, 0x114] {
            r.c.act(Do::Button(code, true));
            r.c.act(Do::Button(code, false));
        }
        until("buttons", || r.reports(2).len() == motions + 10).await;
        let held: Vec<u8> = r.reports(2)[motions..].iter().map(|m| m[0]).collect();
        assert_eq!(held, [1, 0, 2, 0, 4, 0, 8, 0, 16, 0]);
        for _ in 0..4 {
            r.c.act(Do::Wheel(30));
        }
        until("a notch", || r.reports(2).len() == motions + 11).await;
        assert_eq!(r.reports(2)[motions + 10][3] as i8, -1, "four quarters down");
        r.c.act(Do::Touch);
        wait(50).await;
        assert_eq!(r.pointer_messages(), before, "no touch, no injected pointer");

        // Out by the shortcut: the pointer is free and nothing is held on the phone.
        r.shortcut();
        r.free("the shortcut").await;
        until("the cursor", || !r.seen().hidden_cursor).await;
        until("no mouse", || r.received().iter().any(|m| matches!(m, ControlMessage::UhidDestroy { id: 2 }))).await;
        assert_eq!(r.reports(1).last().map(|k| k[..].to_vec()), Some(vec![0; 8]));
        r.c.act(Do::Button(BTN_LEFT, true));
        r.c.act(Do::Button(BTN_LEFT, false));
        until("an ordinary click", || r.pointer_messages() >= before + 2).await;
        assert!(!r.input.game().is_on(), "the shortcut ends it for good");
    });
}

#[test]
fn the_pointer_always_gets_free() {
    in_child("embed::game_tests::child_lets_go", &[]);
}

#[test]
#[ignore = "run by the_pointer_always_gets_free"]
fn child_lets_go() {
    room(desktop(), 36, |r| async move {
        let game = Rc::clone(r.input.game());
        let click = || {
            r.c.act(Do::Button(BTN_LEFT, true));
            r.c.act(Do::Button(BTN_LEFT, false));
        };
        game.set(true);
        r.locked().await;
        // Something else in the window takes the keyboard, such as a panel.
        r.other.grab_focus();
        r.free("a panel").await;
        // A click into the picture goes on.
        click();
        r.locked().await;
        // Another window.
        r.c.act(Do::Focus(false));
        r.free("another window").await;
        r.c.act(Do::Focus(true));
        until("back", || r.window.is_active()).await;
        click();
        r.locked().await;
        // The desktop takes it.
        r.c.act(Do::Unlock);
        r.free("the desktop").await;
        click();
        r.locked().await;
        // Super belongs to the desktop.
        r.c.act(Do::Key(125, true, 0));
        r.c.act(Do::Key(125, false, 0));
        r.free("Super").await;
        // Asked for twice in a row: one lock at a time, or the connection would break.
        for _ in 0..20 {
            game.set(true);
            game.set(false);
        }
        game.set(true);
        r.locked().await;
        // The app hangs. Only the compositor's own thread can see the pointer get free now.
        let t0 = Instant::now();
        while r.seen().alive > 0 {
            assert!(t0.elapsed() < Duration::from_secs(8), "locked by a frozen app");
            std::thread::sleep(Duration::from_millis(50));
        }
        println!("latency: a frozen app gives the pointer back after {:.1} s", t0.elapsed().as_secs_f64());
        r.free("frozen").await;

        // The desktop won't.
        r.c.act(Do::Refuse(true));
        game.set(true);
        assert!(game.is_on());
        r.free("refused").await;
        until("why", || game.shown_hint().is_some_and(|h| h.contains("could not be captured"))).await;
        r.c.act(Do::Refuse(false));

        // The cable is out.
        game.set(true);
        r.locked().await;
        r.h.phones.borrow()[0].unplug();
        r.free("unplugged").await;
        r.s.stop().await;
        game.set(true);
        assert!(!game.is_on() && game.available().is_err());
        assert!(game.shown_hint().is_some_and(|h| h.contains("once the phone's picture is here")));
    });
}

#[test]
fn apps_start_it_by_themselves() {
    in_child("embed::game_tests::child_follows_apps", &[]);
}

#[test]
#[ignore = "run by apps_start_it_by_themselves"]
fn child_follows_apps() {
    room(desktop(), 36, |r| async move {
        let game = Rc::clone(r.input.game());
        let app = |p: &str, is_game| Some(FrontApp { package: p.into(), label: "Blocks".into(), is_game });
        game.set_front_app(app("a.game", true));
        assert!(!game.is_on() && game.shown_hint().is_some_and(|h| h.contains("Blocks")), "only offered");
        game.set_front_app(app("a.notes", false));
        assert_eq!(game.shown_hint(), None);
        game.set_auto("a.game", Some(true));
        game.set_front_app(app("a.game", true));
        r.locked().await;
        game.set_front_app(app("a.notes", false));
        r.free("another app").await;
        game.set_front_app(app("a.game", true));
        r.locked().await;
        game.set_front_app(None);
        wait(200).await;
        assert!(game.is_on(), "a new window opens");
        r.free("closed").await;
        // The keyboard is elsewhere: the first click starts it.
        r.other.grab_focus();
        game.set_front_app(app("a.game", true));
        r.locked().await;
        game.set(false);
        r.free("off").await;

        // Android before 15 would move the mouse of the phone's own screen.
        r.h.game.sdk.set(Some(34));
        assert!(game.available().is_err_and(|e| e.contains("Android 15")));
    });
}

#[test]
fn the_switch_lasts_from_one_mirror_to_the_next() {
    in_child("embed::game_tests::child_switch", &[]);
}

#[test]
#[ignore = "run by the_switch_lasts_from_one_mirror_to_the_next"]
fn child_switch() {
    room(SessionOptions::default(), 36, |r| async move {
        let g = r.input.game();
        g.keep_for_next();
        // The keyboard is elsewhere, as after a click on the card's switch: the picture takes it.
        r.other.grab_focus();
        g.switch(true);
        r.locked().await;
        assert!(g.is_wished());
        // Super frees the pointer; it stays switched on.
        r.c.act(Do::Key(125, true, 0));
        r.c.act(Do::Key(125, false, 0));
        r.free("Super").await;
        assert!(g.is_wished());
        // The next mirror has it without another click on the switch.
        let o = r.s.options().expect("options");
        r.s.stop().await;
        until("over", || r.s.control().is_none()).await;
        assert!(!g.is_on() && g.is_wished());
        r.s.start(o.clone());
        until("on again", || g.is_on()).await;
        r.locked().await;
        // The shortcut ends it for good.
        r.shortcut();
        r.free("the shortcut").await;
        assert!(!g.is_wished());
        r.s.stop().await;
        r.s.start(o);
        until("live", || r.s.control().is_some_and(|c| c.video_size().is_some())).await;
        wait(200).await;
        assert!(!g.is_on() && !g.is_wished());
        // Switched on while nothing runs, and off again.
        r.s.stop().await;
        g.switch(true);
        assert!(g.is_wished() && !g.is_on());
        g.switch(false);
        assert!(!g.is_wished());
    });
}

#[test]
fn without_the_protocols_it_says_so() {
    in_child("embed::game_tests::child_without_locking", &[("TEST_NO_LOCKING", "1")]);
}

#[test]
#[ignore = "run by without_the_protocols_it_says_so"]
fn child_without_locking() {
    room(quiet(), 36, |r| async move {
        r.shortcut();
        assert!(r.input.game().available().is_err_and(|e| e.contains("can't lock the mouse")));
        until("said", || r.input.game().shown_hint().is_some_and(|h| h.contains("can't lock"))).await;
        assert!(!r.input.game().is_on());
        // The ordinary pointer still works.
        r.c.act(Do::Button(BTN_LEFT, true));
        r.c.act(Do::Button(BTN_LEFT, false));
        until("a click", || r.pointer_messages() >= 2).await;
    });
}

#[test]
fn latency_from_the_mouse_to_the_socket() {
    in_child("embed::game_tests::child_latency", &[]);
}

#[test]
#[ignore = "run by latency_from_the_mouse_to_the_socket"]
fn child_latency() {
    type Act = Box<dyn Fn(&Compositor, u32) -> Instant>;
    room(quiet(), 36, |r| async move {
        r.input.game().set(true);
        r.locked().await;
        wait(100).await;
        // When the phone got the newest message, for each action.
        let measure = |what: &'static str, busy: bool, act: Act| {
            let r = &r;
            async move {
                let load = busy.then(|| {
                    glib::timeout_add_local(Duration::from_millis(1), || {
                        std::thread::sleep(Duration::from_millis(16));
                        glib::ControlFlow::Continue
                    })
                });
                let mut all = Vec::new();
                for n in 0..200 {
                    let had = r.received().len();
                    let sent = act(&r.c, n);
                    let t0 = Instant::now();
                    while r.received().len() == had {
                        assert!(t0.elapsed() < Duration::from_secs(2), "{what}");
                        // The main loop runs in between, as in the app.
                        glib::timeout_future(Duration::from_micros(500)).await;
                    }
                    all.push(r.h.phones.borrow()[0].arrivals()[had].duration_since(sent).as_micros());
                    glib::timeout_future(Duration::from_millis(3)).await;
                }
                if let Some(l) = load {
                    l.remove();
                }
                all.sort_unstable();
                println!("latency: {what}: median {} us, 95% {} us, worst {} us", all[100], all[190], all[199]);
                all[100]
            }
        };
        let mouse = || Box::new(|c: &Compositor, _| c.act(Do::Move((1.0, 0.0), (1.0, 0.0))));
        let idle = measure("mouse", false, mouse()).await;
        let busy = measure("mouse, main loop busy with 16 ms jobs", true, mouse()).await;
        let key = |c: &Compositor, n: u32| c.act(Do::Key(W, n.is_multiple_of(2), 0));
        measure("key", false, Box::new(key)).await;
        assert!(idle < 5_000 && busy < 5_000, "the mouse never waits for the main loop");
    });
}
