//! Real key and mouse events for tests: a browser on the private Broadway display, over its socket
//! (`$XDG_RUNTIME_DIR/broadway-http`). They go through GDK and GTK like those of a keyboard, which signals emitted by
//! hand don't. Needs the sandbox of `design-shots.sh`; never the user's desktop.

use super::model::*;
use super::shell::{Panel, Shell};
use crate::embed::testing::until;
use crate::embed::{self, Input, InputOptions, Session, State};
use conduit_mirror::testing::{FakeConfig, FakePhone};
use conduit_mirror::ControlMessage;
use conduit_scrcpy::pcmode::PcModeRightClick;
use gtk::gdk::{Key as K, ModifierType as M};
use gtk::glib::translate::IntoGlib;
use gtk::prelude::*;
use gtk::glib;
use std::cell::RefCell;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::time::Duration;

struct Browser(UnixStream);

impl Browser {
    fn open() -> Browser {
        let dir = std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR");
        let path = std::path::Path::new(&dir).join("broadway-http");
        let mut s = UnixStream::connect(path).expect("broadway");
        s.write_all(
            b"GET /socket HTTP/1.1\r\nHost: x\r\nOrigin: http://x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
              Sec-WebSocket-Key: AAAAAAAAAAAAAAAAAAAAAA==\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: broadway\r\n\r\n",
        )
        .expect("hello");
        let mut out = s.try_clone().expect("socket");
        // The pictures are not needed, but must be taken.
        std::thread::spawn(move || {
            let mut buf = vec![0; 1 << 16];
            while out.read(&mut buf).is_ok_and(|n| n > 0) {}
        });
        Browser(s)
    }

    fn send(&mut self, event: i32, args: &[i32]) {
        let mut data: Vec<u8> = Vec::new();
        for v in [event, 0, 0].iter().chain(args) {
            data.extend(v.to_be_bytes());
        }
        let mut frame = vec![0x82, 0x80 | u8::try_from(data.len()).expect("short"), 0, 0, 0, 0];
        frame.extend(data);
        self.0.write_all(&frame).expect("event");
    }

    fn key(&mut self, down: bool, k: K, state: M) {
        self.send(if down { 7 } else { 8 }, &[k.into_glib() as i32, state.bits() as i32]);
    }
}

async fn soon() {
    glib::timeout_future(Duration::from_millis(120)).await;
}

/// What the phone's keyboard holds now: modifier byte and keys of the last report.
fn held(phone: &FakePhone) -> (u8, Vec<u8>) {
    let all = phone.received();
    let last = all.iter().rev().find_map(|m| match m {
        ControlMessage::UhidInput { id: 1, report } => Some(report.to_vec()),
        _ => None,
    });
    last.map_or((0, vec![]), |d| (d[0], d[2..].iter().copied().filter(|u| *u != 0).collect()))
}

fn taps(phone: &FakePhone, key: u32) -> usize {
    phone.received().iter().filter(|m| matches!(m, ControlMessage::Key { keycode, .. } if *keycode == key)).count()
}

/// Every way a key could get stuck, with the real window, the real input and the engine's fake phone.
#[test]
#[ignore = "needs a private Broadway display"]
fn pc_keys() {
    assert_eq!(std::env::var("GDK_BACKEND").as_deref(), Ok("broadway"), "never on the user's desktop");
    let app = super::shots::setup();
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("runtime");
    let rt = runtime.handle().clone();
    glib::MainContext::default().block_on(async move {
        let h = embed::testing::host(&rt, vec![FakeConfig::default()]).await;
        let session = Session::with_host(h.clone());
        let log: Rc<RefCell<Vec<ShellAction>>> = Rc::default();
        let l = Rc::clone(&log);
        let model = ShellModel { capture_keys: false, ..super::shots::sample() };
        let shell = Shell::new(&app, model, ShellActions::new(move |a| l.borrow_mut().push(a)));
        let _input = Input::attach(shell.display(), &session, InputOptions::desktop(PcModeRightClick::ContextMenu), || {
            embed::Placement { width: 400.0, height: 300.0, ..embed::Placement::default() }
        });
        shell.present(false, None);
        let mut b = Browser::open();
        session.start(embed::SessionOptions { audio: conduit_mirror::AudioChoice::Off, ..embed::SessionOptions::default() });
        until("live", || session.state() == State::Live).await;
        until("the display has the keyboard", || shell.display().has_focus() && shell.window().is_active()).await;
        let phone = || std::cell::Ref::map(h.phones.borrow(), |p| &p[0]);
        let none = (0, Vec::<u8>::new());
        let ctrl = M::CONTROL_MASK;

        // A key goes down and up; also with a shortcut that belongs to the app.
        b.key(true, K::Return, M::empty());
        until("Return is down", || held(&phone()) == (0, vec![0x28])).await;
        b.key(false, K::Return, M::empty());
        until("and up", || held(&phone()) == none).await;
        b.key(true, K::Control_L, M::empty());
        b.key(true, K::Tab, ctrl);
        until("Ctrl+Tab", || held(&phone()) == (1, vec![0x2b])).await;
        // Ctrl first: Tab must still go up.
        b.key(false, K::Control_L, ctrl);
        b.key(false, K::Tab, M::empty());
        until("Ctrl+Tab is up", || held(&phone()) == none).await;

        // The shell takes a key; the modifier that went to the phone comes back up.
        b.key(true, K::Alt_L, M::empty());
        until("Alt", || held(&phone()) == (4, vec![])).await;
        b.key(true, K::Tab, M::ALT_MASK);
        soon().await;
        assert_eq!(held(&phone()), (4, vec![]), "Tab is the shell's");
        b.key(false, K::Tab, M::ALT_MASK);
        b.key(false, K::Alt_L, M::ALT_MASK);
        until("Alt is up", || held(&phone()) == none).await;
        until("the window switched", || log.borrow().iter().any(|a| matches!(a, ShellAction::Focus(_)))).await;

        // A panel opens while a key is down: it goes up, and nothing typed there reaches the phone.
        b.key(true, K::Return, M::empty());
        until("down", || held(&phone()) == (0, vec![0x28])).await;
        shell.show_panel(Panel::Launcher);
        until("up with the panel", || held(&phone()) == none).await;
        b.key(false, K::Return, M::empty());
        b.key(true, K::BackSpace, M::empty());
        b.key(false, K::BackSpace, M::empty());
        soon().await;
        assert_eq!(held(&phone()), none);
        b.key(true, K::Escape, M::empty());
        b.key(false, K::Escape, M::empty());
        until("back on the display", || shell.open_panel().is_none() && shell.display().has_focus()).await;

        // Ctrl went down elsewhere; here Ctrl+Tab is whole, and ends.
        b.key(true, K::Tab, ctrl);
        until("whole", || held(&phone()) == (1, vec![0x2b])).await;
        b.key(false, K::Tab, ctrl);
        b.key(false, K::Control_L, ctrl);
        until("ended", || held(&phone()) == none).await;
        // Its release got lost: the next key repairs it.
        b.key(true, K::Shift_L, M::empty());
        until("Shift", || held(&phone()).0 == 2).await;
        b.key(true, K::Return, M::empty());
        until("no Shift", || held(&phone()) == (0, vec![0x28])).await;
        b.key(false, K::Return, M::empty());

        // Another window.
        b.key(true, K::Return, M::empty());
        until("down", || held(&phone()) == (0, vec![0x28])).await;
        let other = gtk::Window::builder().application(&app).default_width(100).default_height(100).build();
        other.present();
        until("up with the other window", || held(&phone()) == none).await;
        b.key(false, K::Return, M::empty());
        other.destroy();
        shell.window().present();
        until("active again", || shell.window().is_active() && shell.display().has_focus()).await;

        // Shortcuts taken and given back with a key down.
        b.key(true, K::Return, M::empty());
        until("down", || held(&phone()) == (0, vec![0x28])).await;
        shell.edit(|m| m.capture_keys = true);
        shell.edit(|m| m.capture_keys = false);
        b.key(false, K::Return, M::empty());
        until("up", || held(&phone()) == none).await;

        // A new connection knows no key, and the old one's release does nothing.
        b.key(true, K::Return, M::empty());
        until("down", || held(&phone()) == (0, vec![0x28])).await;
        let before = phone().received().len();
        session.restart();
        until("live again", || session.state() == State::Live && phone().received().len() > before).await;
        b.key(false, K::Return, M::empty());
        soon().await;
        let fresh = |p: &FakePhone| p.received().iter().rposition(|m| matches!(m, ControlMessage::UhidCreate { id: 1, .. }));
        until("a keyboard again", || fresh(&phone()).is_some_and(|i| i >= before)).await;
        b.key(true, K::Tab, M::empty());
        until("types again", || held(&phone()) == (0, vec![0x2b])).await;
        b.key(false, K::Tab, M::empty());
        until("up", || held(&phone()) == none).await;

        // Caps Lock is on there and off here: one tap of the key, which leaves nothing down.
        let caps = |p: &FakePhone| p.received().iter().filter(|m| matches!(m, ControlMessage::UhidInput { id: 1, report } if report[2..].contains(&0x39))).count();
        assert_eq!(caps(&phone()), 0);
        phone().keyboard_lights(0b10);
        until("Caps Lock is tapped", || caps(&phone()) == 1).await;
        phone().keyboard_lights(0);
        glib::timeout_future(Duration::from_millis(600)).await;
        assert_eq!((caps(&phone()), held(&phone())), (1, none.clone()));

        // Media keys act on the phone; volume keys and Super combinations are the shell's.
        b.key(true, K::AudioPlay, M::empty());
        b.key(false, K::AudioPlay, M::empty());
        until("play", || taps(&phone(), 85) == 2).await;
        log.borrow_mut().clear();
        shell.level_answered(super::osd::Kind::Volume, super::model::Level { value: 5, min: 0, max: 15 }, false);
        b.key(true, K::AudioRaiseVolume, M::empty());
        b.key(true, K::AudioRaiseVolume, M::empty());
        b.key(false, K::AudioRaiseVolume, M::empty());
        until("louder twice", || log.borrow().iter().filter(|a| matches!(a, ShellAction::SetVolume(_))).count() == 2).await;
        b.key(true, K::Super_L, M::empty());
        b.key(true, K::slash, M::SUPER_MASK);
        b.key(false, K::slash, M::SUPER_MASK);
        b.key(false, K::Super_L, M::SUPER_MASK);
        until("the list", || shell.open_panel() == Some(Panel::Keys)).await;
        b.key(true, K::Escape, M::empty());
        b.key(false, K::Escape, M::empty());
        until("closed", || shell.open_panel().is_none()).await;
        assert_eq!(held(&phone()), none, "nothing of this reached the phone");
        assert!(!phone().received().iter().any(|m| matches!(m, ControlMessage::UhidInput { id: 1, report } if report[0] & 0x88 != 0)), "never Super");

        session.stop().await;
        shell.destroy();
    });
}
