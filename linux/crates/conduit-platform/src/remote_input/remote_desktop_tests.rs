use super::super::pretend::{closes, did, line, within, Shared, Then, World};
use super::*;
use crate::remote_input::{keys, mods, Button};
use std::future::Future;
use std::sync::{Arc, Mutex};
use zvariant::OwnedValue;

async fn start(world: World) -> (Shared, Connection, RemoteDesktop) {
    let world = Arc::new(Mutex::new(world));
    let (server, client) = line(Some(&world)).await;
    let desk = RemoteDesktop::over(Talk::on(client, Some("io.conduit.Conduit")).await.unwrap());
    (world, server, desk)
}

fn input(w: &Shared) -> Vec<String> {
    std::mem::take(&mut w.lock().unwrap().input)
}

fn number(options: &HashMap<String, OwnedValue>, key: &str) -> u32 {
    u32::try_from(&options[key]).unwrap()
}

fn key(code: u16, press: Press) -> InputAction {
    InputAction::Key { code, press, mods: 0 }
}

/// Waits until the desktop got `n` inputs.
async fn arrived(w: &Shared, n: usize) {
    while w.lock().unwrap().input.len() < n {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

#[tokio::test]
async fn one_question_for_the_screen_and_the_input() {
    within(async {
        let (world, _server, mut desk) = start(World::new(Then::Yes)).await;
        let got = desk.ask(true, Some("old")).await.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(got.caps, InputCaps { pointer: true, keyboard: true, unicode_text: true, absolute: true });
        assert!(got.token.as_deref() == Some("next"), "each token is good for one use");
        assert_eq!(did(&world), ["control session", "devices", "sources", "control question"], "all of it in one session");
        {
            let w = world.lock().unwrap();
            assert_eq!((number(&w.asked_devices, "types"), number(&w.asked_devices, "persist_mode")), (3, 2), "no touch screen");
            assert_eq!(<&str>::try_from(&w.asked_devices["restore_token"]).unwrap(), "old");
            assert_eq!(number(&w.asked, "types"), 1, "a monitor");
            assert!(!w.asked.contains_key("persist_mode") && !w.asked.contains_key("restore_token"), "the portal refuses that here");
        }
        // Each view gets its own line to the pictures, and none of them asks.
        let screen = got.screen.unwrap();
        assert_eq!(screen.node, 42);
        assert!(screen.open().await.is_ok() && screen.open().await.is_ok());
        desk.close().await;
        assert_eq!(did(&world)[4..], ["pipewire", "pipewire", "session closed"]);
    })
    .await;
}

#[tokio::test]
async fn a_place_on_the_picture_is_a_place_in_the_stream() {
    within(async {
        let (world, _server, mut desk) = start(World::new(Then::Yes)).await;
        assert!(desk.ask(true, None).await.is_ok());
        for (x, y) in [(0.0, 0.0), (0.5, 0.25), (1.0, 1.0), (-3.0, 7.0)] {
            desk.hands.apply(&InputAction::MoveTo { x, y }).await.unwrap();
        }
        // The stream is 800 x 400 and stands at (1000, 100): where it stands is the desktop's matter.
        assert_eq!(input(&world), ["to 42 0 0", "to 42 400 100", "to 42 799 399", "to 42 0 399"]);
    })
    .await;
}

#[tokio::test]
async fn the_pointer_and_the_keys_say_what_the_phone_said() {
    within(async {
        let (world, _server, mut desk) = start(World::new(Then::Yes)).await;
        assert!(desk.ask(false, None).await.is_ok());
        let left = |press| InputAction::Button { button: Button::Left, press };
        for a in [InputAction::Move { dx: 3.0, dy: -4.5 }, left(Press::Tap), InputAction::Scroll { dx: 0.0, dy: 2.0 }] {
            desk.hands.apply(&a).await.unwrap();
        }
        assert_eq!(input(&world), ["move 3 -4.5", "button 0x110 1", "button 0x110 0", "axis 0 30"]);

        let copy = InputAction::Key { code: 46, press: Press::Tap, mods: mods::CTRL | mods::SHIFT };
        desk.hands.apply(&copy).await.unwrap();
        assert_eq!(input(&world), ["key 29 1", "key 42 1", "key 46 1", "key 46 0", "key 42 0", "key 29 0"]);
        // Ctrl is held on the phone: it is neither pressed again nor let go by the shortcut.
        for a in [key(keys::LEFTCTRL, Press::Down), copy, key(keys::LEFTCTRL, Press::Up)] {
            desk.hands.apply(&a).await.unwrap();
        }
        assert_eq!(input(&world), ["key 29 1", "key 42 1", "key 46 1", "key 46 0", "key 42 0", "key 29 0"]);

        // Text goes as characters, so the keyboard layout here does not matter.
        desk.hands.apply(&InputAction::Text("Aé€\n".into())).await.unwrap();
        let typed = ["sym 0x41 1", "sym 0x41 0", "sym 0xe9 1", "sym 0xe9 0", "sym 0x10020ac 1", "sym 0x10020ac 0", "sym 0xff0d 1", "sym 0xff0d 0"];
        assert_eq!(input(&world), typed);
    })
    .await;
}

#[test]
fn characters_have_the_numbers_x11_gave_them() {
    assert_eq!([' ', '~', 'ÿ', '\t'].map(keysym), [Some(0x20), Some(0x7e), Some(0xff), Some(0xff09)]);
    assert_eq!(keysym('😀'), Some(0x0101_f600));
    assert_eq!(['\r', '\u{7}', '\u{85}'].map(keysym), [None; 3]);
}

#[tokio::test]
async fn what_was_allowed_works_and_the_rest_does_not() {
    within(async {
        let (world, _server, mut desk) = start(World { devices: 1, shows: false, ..World::new(Then::Yes) }).await;
        let got = desk.ask(true, None).await.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(got.caps, InputCaps { keyboard: true, unicode_text: true, ..InputCaps::default() });
        assert!(got.screen.is_none());
        let refused = desk.hands.apply(&InputAction::Move { dx: 1.0, dy: 1.0 }).await;
        assert!(matches!(refused, Err(InjectError::Unsupported(_))));
        desk.hands.apply(&key(30, Press::Tap)).await.unwrap();
        assert_eq!(input(&world), ["key 30 1", "key 30 0"]);

        let (_world, _server, mut desk) = start(World { devices: 0, ..World::new(Then::Yes) }).await;
        let got = desk.ask(true, None).await.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(got.caps, InputCaps::default());
        assert!(got.screen.is_some_and(|s| s.node == 42), "only the screen");
        assert!(desk.hands.apply(&key(30, Press::Tap)).await.is_err());

        // The pointer without the screen: it moves, but there is no picture to tap on.
        let (_world, _server, mut desk) = start(World { shows: false, ..World::new(Then::Yes) }).await;
        let got = desk.ask(true, None).await.unwrap_or_else(|e| panic!("{e}"));
        assert!(got.caps.pointer && !got.caps.absolute);
        let tap = desk.hands.apply(&InputAction::MoveTo { x: 0.5, y: 0.5 }).await;
        assert!(matches!(tap, Err(InjectError::Unsupported(_))));

        let (_world, _server, mut desk) = start(World { devices: 0, shows: false, ..World::new(Then::Yes) }).await;
        assert!(matches!(desk.ask(true, None).await, Err(PortalError::Nothing)));
    })
    .await;
}

#[tokio::test]
async fn without_the_screen_only_the_devices_are_asked_for() {
    within(async {
        let (world, _server, mut desk) = start(World { shows: false, ..World::new(Then::Yes) }).await;
        assert!(desk.ask(false, None).await.is_ok_and(|g| g.caps.pointer && g.screen.is_none()));
        assert_eq!(did(&world), ["control session", "devices", "control question"]);
    })
    .await;
}

#[tokio::test]
async fn a_no_is_a_no() {
    within(async {
        for (then, all) in [(Then::No, "a no"), (Then::Fails, "a failure"), (Then::Closes, "the end")] {
            let (world, _server, mut desk) = start(World::new(then)).await;
            let e = desk.ask(true, Some("old")).await.err();
            let right = match then {
                Then::No => matches!(e, Some(PortalError::Declined)),
                Then::Fails => matches!(e, Some(PortalError::Refused(2))),
                _ => matches!(e, Some(PortalError::Closed)),
            };
            assert!(right, "{all}");
            desk.close().await;
            assert_eq!(did(&world).iter().filter(|d| **d == "control question").count(), 1, "asked once");
            assert_eq!(did(&world).last(), Some(&"session closed"));
        }
        // The phone went away while the question was open.
        let (world, _server, mut desk) = start(World::new(Then::Silence)).await;
        assert!(tokio::time::timeout(Duration::from_millis(100), desk.ask(true, None)).await.is_err());
        desk.close().await;
        assert_eq!(did(&world)[4..], ["question closed", "session closed"]);
    })
    .await;
}

#[tokio::test]
async fn an_older_portal_keeps_no_yes() {
    within(async {
        let (world, server, mut desk) = start(World { version: 4, ..World::new(Then::Yes) }).await;
        assert!(desk.ask(true, Some("old")).await.is_ok());
        {
            let w = world.lock().unwrap();
            assert!(!w.asked_devices.contains_key("persist_mode") && !w.asked_devices.contains_key("restore_token"));
            assert!(!w.asked.contains_key("persist_mode"));
        }
        drop(server);
        let (_server, client) = line(Some(&world)).await;
        assert_eq!(offers(&client).await.unwrap(), Some(Offer { pointer: true, keyboard: true, remembers: false }));
        world.lock().unwrap().version = 5;
        let (_server, client) = line(Some(&world)).await;
        assert!(offers(&client).await.unwrap().is_some_and(|o| o.remembers));
    })
    .await;
}

#[tokio::test]
async fn without_a_portal_nothing_is_offered() {
    within(async {
        let (_server, client) = line(None).await;
        assert!(offers(&client).await.is_err());
        let mut desk = RemoteDesktop::over(Talk::on(client, None).await.unwrap());
        assert!(matches!(desk.ask(true, None).await, Err(PortalError::Missing)));
        // One that has only a touch screen to offer.
        let world = Arc::new(Mutex::new(World { types: 4, ..World::new(Then::Yes) }));
        let (_server, client) = line(Some(&world)).await;
        assert_eq!(offers(&client).await.unwrap(), None);
        assert!(did(&world).is_empty(), "looking asks nobody");
    })
    .await;
}

/// What [`RemoteDesktop::serve`] is given.
struct Ends {
    phone: mpsc::UnboundedSender<Vec<InputAction>>,
    stop: Option<oneshot::Sender<()>>,
    lock: mpsc::UnboundedSender<()>,
}

/// Runs `test` beside a session that serves the phone; says how the serving ended.
async fn serving<F: Future<Output = Ends>>(desk: &mut RemoteDesktop, test: impl FnOnce(Ends) -> F) -> Served {
    let (phone, mut from_phone) = mpsc::unbounded_channel();
    let (stop, mut stopped) = oneshot::channel();
    let (lock, mut locks) = mpsc::unbounded_channel();
    // What came before the yes is not done late.
    phone.send(vec![key(30, Press::Tap)]).unwrap();
    let ends = Ends { phone, stop: Some(stop), lock };
    let test = async {
        // Serving begins first.
        tokio::time::sleep(Duration::from_millis(20)).await;
        test(ends).await
    };
    let (served, _ends) = tokio::join!(desk.serve(&mut from_phone, &mut stopped, &mut locks), test);
    served
}

#[tokio::test]
async fn everything_held_is_let_go() {
    within(async {
        let (world, _server, mut desk) = start(World::new(Then::Yes)).await;
        assert!(desk.ask(true, None).await.is_ok());
        let w = Arc::clone(&world);
        let served = serving(&mut desk, |mut ends| async move {
            let drag = InputAction::Button { button: Button::Left, press: Press::Down };
            ends.phone.send(vec![key(keys::LEFTSHIFT, Press::Down), drag, key(30, Press::Down), key(30, Press::Up)]).unwrap();
            arrived(&w, 4).await;
            assert_eq!(input(&w), ["key 42 1", "button 0x110 1", "key 30 1", "key 30 0"]);
            // The screen locks: that lets go, and the phone may go on.
            ends.lock.send(()).unwrap();
            arrived(&w, 2).await;
            assert_eq!(input(&w), ["button 0x110 0", "key 42 0"], "the last one first");
            // Some of what the phone said got lost: a key may be one of them.
            ends.phone.send(vec![key(32, Press::Down), InputAction::LetGo]).unwrap();
            arrived(&w, 2).await;
            assert_eq!(input(&w), ["key 32 1", "key 32 0"]);
            ends.phone.send(vec![key(31, Press::Down)]).unwrap();
            arrived(&w, 1).await;
            // Stop, a lost phone, or the app ends.
            ends.stop.take();
            ends
        })
        .await;
        assert_eq!(served, Served::Stopped);
        assert_eq!(input(&world), ["key 31 1", "key 31 0"]);
        desk.close().await;
        assert_eq!(did(&world).last(), Some(&"session closed"));
    })
    .await;
}

#[tokio::test]
async fn the_desktop_ends_it_while_a_key_is_held() {
    within(async {
        let (world, server, mut desk) = start(World::new(Then::Yes)).await;
        assert!(desk.ask(true, None).await.is_ok());
        let w = Arc::clone(&world);
        let served = serving(&mut desk, |ends| async move {
            ends.phone.send(vec![key(30, Press::Down)]).unwrap();
            arrived(&w, 1).await;
            closes(&server).await;
            let _server = server;
            ends
        })
        .await;
        assert_eq!(served, Served::Closed);
        assert!(desk.hands.held.is_empty(), "a later session does not start with it");
        assert_eq!(input(&world), ["key 30 1"], "nothing goes to a session that is over");
    })
    .await;
}

#[tokio::test]
async fn a_desktop_that_takes_no_input_is_given_up() {
    within(async {
        let (world, _server, mut desk) = start(World::new(Then::Yes)).await;
        assert!(desk.ask(true, None).await.is_ok());
        world.lock().unwrap().refuses = true;
        let e = desk.hands.apply(&key(30, Press::Down)).await.unwrap_err();
        assert!(!e.to_string().contains("30"), "the desktop's words can name the key: {e}");
        let served = serving(&mut desk, |ends| async move {
            for _ in 0..3 {
                ends.phone.send(vec![key(31, Press::Tap), key(32, Press::Tap)]).unwrap();
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            ends
        })
        .await;
        assert_eq!(served, Served::Failed);
    })
    .await;
}

#[tokio::test]
async fn motion_does_not_pile_up_behind_a_slow_desktop() {
    within(async {
        let (world, _server, mut desk) = start(World { slow: Duration::from_millis(40), ..World::new(Then::Yes) }).await;
        assert!(desk.ask(true, None).await.is_ok());
        let w = Arc::clone(&world);
        serving(&mut desk, |mut ends| async move {
            for _ in 0..50 {
                ends.phone.send(vec![InputAction::Move { dx: 1.0, dy: 2.0 }]).unwrap();
            }
            ends.phone.send(vec![key(30, Press::Tap)]).unwrap();
            ends.phone.send(vec![InputAction::Move { dx: 5.0, dy: 5.0 }]).unwrap();
            arrived(&w, 4).await;
            ends.stop.take();
            ends
        })
        .await;
        let got = input(&world);
        assert!(got.len() <= 5, "{} inputs for 52", got.len());
        assert_eq!(got[got.len() - 3..], ["key 30 1", "key 30 0", "move 5 5"], "a key stays between its motions");
        let moved = |s: &String| s.strip_prefix("move ").and_then(|m| m.split(' ').next()?.parse::<f64>().ok());
        assert_eq!(got.iter().filter_map(moved).sum::<f64>(), 55.0, "none is lost");
    })
    .await;
}

/// How many characters of the text were typed.
fn typed(w: &Shared) -> usize {
    input(w).iter().filter(|i| i.starts_with("sym") && i.ends_with(" 1")).count()
}

#[tokio::test]
async fn a_stop_or_a_lock_does_not_wait_for_a_long_text() {
    within(async {
        for lock in [false, true] {
            let (world, _server, mut desk) = start(World { slow: Duration::from_millis(20), ..World::new(Then::Yes) }).await;
            assert!(desk.ask(true, None).await.is_ok());
            let w = Arc::clone(&world);
            let served = serving(&mut desk, |mut ends| async move {
                ends.phone.send(vec![key(keys::LEFTSHIFT, Press::Down), InputAction::Text("a".repeat(400))]).unwrap();
                arrived(&w, 4).await;
                // More that was sent before the lock.
                ends.phone.send(vec![InputAction::Text("b".repeat(400))]).unwrap();
                if lock {
                    ends.lock.send(()).unwrap();
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    assert!(w.lock().unwrap().input.contains(&"key 42 0".to_owned()), "Shift is let go");
                    assert!(typed(&w) < 10);
                    ends.phone.send(vec![key(30, Press::Tap)]).unwrap();
                    arrived(&w, 2).await;
                    assert_eq!(input(&w), ["key 30 1", "key 30 0"], "what the phone sends later counts again");
                }
                ends.stop.take();
                ends
            })
            .await;
            assert_eq!(served, Served::Stopped);
            assert!(typed(&world) < 10, "the rest is not typed");
            assert!(desk.hands.held.is_empty());
        }
    })
    .await;
}

#[tokio::test]
async fn what_the_desktop_did_not_let_go_is_tried_again() {
    within(async {
        let (world, _server, mut desk) = start(World::new(Then::Yes)).await;
        assert!(desk.ask(true, None).await.is_ok());
        for a in [key(keys::LEFTCTRL, Press::Down), key(30, Press::Down)] {
            desk.hands.apply(&a).await.unwrap();
        }
        world.lock().unwrap().refuses = true;
        desk.hands.let_go().await;
        world.lock().unwrap().refuses = false;
        input(&world);
        desk.hands.let_go().await;
        assert_eq!(input(&world), ["key 30 0", "key 29 0"], "both, the last one first");
        assert!(desk.hands.held.is_empty());
    })
    .await;
}

#[tokio::test]
async fn a_tap_that_has_no_place_is_left_out_but_not_the_releases() {
    within(async {
        let (world, _server, mut desk) = start(World { shows: false, ..World::new(Then::Yes) }).await;
        assert!(desk.ask(true, None).await.is_ok());
        let left = |press| InputAction::Button { button: Button::Left, press };
        desk.hands.apply(&key(30, Press::Down)).await.unwrap();
        input(&world);
        let tap = vec![InputAction::MoveTo { x: 0.5, y: 0.5 }, left(Press::Tap), left(Press::Down), left(Press::Up), key(30, Press::Up)];
        desk.hands.apply_all(tap).await.unwrap();
        assert_eq!(input(&world), ["key 30 0"]);
    })
    .await;
}

/// Where the portal is installed it describes itself: the calls here must look the same.
#[test]
fn the_calls_are_the_ones_the_portal_describes() {
    let calls = [
        ("RemoteDesktop", "CreateSession", "a{sv}"),
        ("RemoteDesktop", "SelectDevices", "oa{sv}"),
        ("RemoteDesktop", "Start", "osa{sv}"),
        ("RemoteDesktop", "NotifyPointerMotion", "oa{sv}dd"),
        ("RemoteDesktop", "NotifyPointerMotionAbsolute", "oa{sv}udd"),
        ("RemoteDesktop", "NotifyPointerButton", "oa{sv}iu"),
        ("RemoteDesktop", "NotifyPointerAxis", "oa{sv}dd"),
        ("RemoteDesktop", "NotifyKeyboardKeycode", "oa{sv}iu"),
        ("RemoteDesktop", "NotifyKeyboardKeysym", "oa{sv}iu"),
        ("ScreenCast", "CreateSession", "a{sv}"),
        ("ScreenCast", "SelectSources", "oa{sv}"),
        ("ScreenCast", "Start", "osa{sv}"),
        ("ScreenCast", "OpenPipeWireRemote", "oa{sv}"),
    ];
    for (interface, method, ours) in calls {
        let file = format!("/usr/share/dbus-1/interfaces/org.freedesktop.portal.{interface}.xml");
        let Ok(xml) = std::fs::read_to_string(&file) else {
            println!("skipped: no {file}");
            continue;
        };
        let from = xml.find(&format!("<method name=\"{method}\"")).unwrap_or_else(|| panic!("no {method}"));
        let of = &xml[from..from + xml[from..].find("</method>").unwrap()];
        let args = of.split("<arg ").skip(1).filter(|a| !a.contains("direction=\"out\""));
        let theirs: String = args.filter_map(|a| a.split("type=\"").nth(1)?.split('"').next()).collect();
        assert_eq!(theirs, ours, "{interface}.{method}");
    }
}
