use super::super::pretend::{closes, did, line, within, Shared, Then, World};
use super::*;
use std::io::Read;
use std::sync::{Arc, Mutex};

async fn start(world: World) -> (Shared, Connection, ScreenCast) {
    let world = Arc::new(Mutex::new(world));
    let (server, client) = line(Some(&world)).await;
    let cast = ScreenCast(Talk::on(client, Some("io.conduit.Conduit")).await.unwrap());
    (world, server, cast)
}

#[tokio::test]
async fn a_yes_brings_the_pictures_and_the_next_token() {
    within(async {
        let (world, _server, mut cast) = start(World::new(Then::Yes)).await;
        let got = cast.ask(Some("old")).await.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(got.screen.node, 42);
        assert_eq!(got.screen.place, StreamPlace { position: Some((1000, 100)), size: Some((800, 400)), monitor: true });
        assert!(got.token.as_deref() == Some("next"), "each token is good for one use");
        let mut hello = [0u8; 2];
        std::fs::File::from(got.screen.open().await.unwrap()).read_exact(&mut hello).unwrap();
        assert_eq!(&hello, b"pw", "the descriptor arrived and works");
        {
            let w = world.lock().unwrap();
            let number = |k: &str| u32::try_from(&w.asked[k]).unwrap();
            assert_eq!((number("types"), number("persist_mode"), number("cursor_mode")), (1, 2, 2));
            assert_eq!(<&str>::try_from(&w.asked["restore_token"]).unwrap(), "old");
            assert!(!bool::try_from(&w.asked["multiple"]).unwrap());
        }
        cast.close().await;
        assert_eq!(did(&world), ["session", "sources", "question", "pipewire", "session closed"]);
    })
    .await;
}

#[tokio::test]
async fn a_no_is_a_no() {
    within(async {
        let (world, _server, mut cast) = start(World::new(Then::No)).await;
        assert!(matches!(cast.ask(None).await, Err(PortalError::Declined)));
        assert!(!world.lock().unwrap().asked.contains_key("restore_token"));
        cast.close().await;
        assert_eq!(did(&world), ["session", "sources", "question", "session closed"], "asked once, and nothing is open");
    })
    .await;
}

#[tokio::test]
async fn a_request_that_fails_says_so() {
    within(async {
        let (_world, _server, mut cast) = start(World::new(Then::Fails)).await;
        assert!(matches!(cast.ask(None).await, Err(PortalError::Refused(2))));
    })
    .await;
}

#[tokio::test]
async fn the_desktop_can_end_it_while_it_asks_and_later() {
    within(async {
        let (_world, _server, mut cast) = start(World::new(Then::Closes)).await;
        assert!(matches!(cast.ask(None).await, Err(PortalError::Closed)));

        let (_world, server, mut cast) = start(World::new(Then::Yes)).await;
        assert!(cast.ask(None).await.is_ok());
        let waits = tokio::time::timeout(Duration::from_millis(50), cast.ended()).await;
        assert!(waits.is_err(), "it goes on until somebody ends it");
        closes(&server).await;
        tokio::time::timeout(Duration::from_secs(2), cast.ended()).await.expect("the end is noticed");
    })
    .await;
}

#[tokio::test]
async fn giving_up_takes_the_question_back() {
    within(async {
        let (world, _server, mut cast) = start(World::new(Then::Silence)).await;
        // The phone stopped looking.
        assert!(tokio::time::timeout(Duration::from_millis(100), cast.ask(None)).await.is_err());
        cast.close().await;
        assert_eq!(did(&world), ["session", "sources", "question", "question closed", "session closed"]);
    })
    .await;
}

#[tokio::test]
async fn a_task_that_just_ends_leaves_no_connection() {
    within(async {
        let (_world, server, mut cast) = start(World::new(Then::Yes)).await;
        let got = cast.ask(None).await;
        drop((cast, got));
        tokio::time::timeout(Duration::from_secs(2), server.closed()).await.expect("the portal sees it go");
    })
    .await;
}

#[tokio::test]
async fn an_older_portal_gets_no_token() {
    within(async {
        let (world, _server, mut cast) = start(World { version: 3, ..World::new(Then::Yes) }).await;
        assert!(cast.ask(Some("old")).await.is_ok());
        let w = world.lock().unwrap();
        assert!(!w.asked.contains_key("persist_mode") && !w.asked.contains_key("restore_token"));
    })
    .await;
}

#[tokio::test]
async fn without_a_portal_nothing_is_offered() {
    within(async {
        let (_server, client) = line(None).await;
        assert!(!offers(&client).await.unwrap_or(false));
        let mut cast = ScreenCast(Talk::on(client, None).await.unwrap());
        assert!(matches!(cast.ask(None).await, Err(PortalError::Missing)));

        let windows_only = Arc::new(Mutex::new(World { types: 2, ..World::new(Then::Yes) }));
        let (_server, client) = line(Some(&windows_only)).await;
        assert!(!offers(&client).await.unwrap());
        windows_only.lock().unwrap().types = 3;
        let (_server, client) = line(Some(&windows_only)).await;
        assert!(offers(&client).await.unwrap());
    })
    .await;
}

// The two screens of the Mac's tests.
const MAIN: Monitor = Monitor { area: Area { x: 0, y: 0, width: 1000, height: 600 }, scale: 1.0 };
const SECOND: Monitor = Monitor { area: Area { x: 1000, y: 100, width: 800, height: 400 }, scale: 2.0 };

fn place(position: Option<(i32, i32)>, size: Option<(i32, i32)>) -> StreamPlace {
    StreamPlace { position, size, monitor: true }
}

#[test]
fn the_shared_monitor_is_found_or_nobody_guesses() {
    let two = [MAIN, SECOND];
    assert_eq!(shown_monitor(&place(Some((1000, 100)), Some((800, 400))), &two), Some(SECOND.area));
    assert_eq!(shown_monitor(&place(Some((0, 0)), Some((1600, 800))), &two), Some(SECOND.area), "size in pixels, no position");
    assert_eq!(shown_monitor(&place(None, Some((1000, 600))), &two), Some(MAIN.area));
    assert_eq!(shown_monitor(&place(Some((0, 0)), Some((640, 480))), &two), None, "a part of the screen");
    assert_eq!(shown_monitor(&place(None, None), &two), None);
    assert_eq!(shown_monitor(&place(None, None), &[MAIN]), Some(MAIN.area), "there is no other");
    let window = StreamPlace { monitor: false, ..place(Some((0, 0)), Some((1000, 600))) };
    assert_eq!(shown_monitor(&window, &[MAIN]), None);

    let twin = Monitor { area: Area { x: 1000, ..MAIN.area }, scale: 1.0 };
    let twins = [MAIN, twin];
    assert_eq!(shown_monitor(&place(Some((1000, 0)), Some((1000, 600))), &twins), Some(twin.area));
    assert_eq!(shown_monitor(&place(Some((0, 0)), Some((1000, 600))), &twins), None, "some portals say that for each");
}

#[test]
fn a_tap_lands_on_the_monitor_in_the_picture() {
    let two = [MAIN, SECOND];
    let at = |x, y, shown: &Monitor| {
        let (fx, fy) = on_desktop(x, y, &shown.area, &two);
        ((fx * 1800.0).round(), (fy * 600.0).round())
    };
    assert_eq!(at(0.0, 0.0, &SECOND), (1000.0, 100.0));
    assert_eq!(at(0.5, 0.5, &SECOND), (1400.0, 300.0));
    assert_eq!(at(1.0, 0.0, &MAIN), (999.0, 0.0), "the edge, not the next monitor");
    assert_eq!(on_desktop(0.25, 0.75, &MAIN.area, &[MAIN]), (0.25, 0.75), "one monitor is the whole desktop");
    // A monitor left of the first one.
    let left = Monitor { area: Area { x: -500, y: 0, width: 500, height: 600 }, scale: 1.0 };
    assert_eq!(on_desktop(0.0, 0.0, &MAIN.area, &[left, MAIN]).0, 500.0 / 1500.0);
}
