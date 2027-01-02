use super::*;
use conduit_platform::remote_input::{Button, Press};
use conduit_protocol::remote_pc::MAX_DETAIL_LEN;

fn grim() -> Option<PathBuf> {
    Some(PathBuf::from("/usr/bin/grim"))
}

fn wayland(grim: Option<PathBuf>, grim_served: Option<bool>, portal: bool, lack: Option<Lack>) -> Result<Method, Missing> {
    choose(Facts { session: Session::Wayland, grim, grim_served, portal, lack })
}

const NO_PIPEWIRE: Option<Lack> = Some(Lack::Element("pipewiresrc"));

#[test]
fn what_works_today_stays_first() {
    let with_grim = Ok(Method::Grim(PathBuf::from("/usr/bin/grim")));
    assert_eq!(wayland(grim(), Some(true), true, None), with_grim);
    assert_eq!(wayland(grim(), None, false, None), with_grim, "not known: as before");
}

#[test]
fn gnome_and_kde_share_through_the_portal() {
    assert_eq!(wayland(None, Some(false), true, None), Ok(Method::Portal));
    assert_eq!(wayland(grim(), Some(false), true, None), Ok(Method::Portal), "grim is installed there, and can't work");
    assert_eq!(wayland(None, Some(false), true, NO_PIPEWIRE), Err(Missing::PipeWirePlugin));
    assert_eq!(wayland(None, Some(false), true, Some(Lack::Element("jpegenc"))), Err(Missing::GoodPlugins));
    assert_eq!(wayland(None, Some(false), true, Some(Lack::Build)), Err(Missing::Build));
    assert_eq!(wayland(grim(), Some(false), false, None), Err(Missing::Portal));
}

#[test]
fn without_grim_a_wlroots_desktop_uses_its_portal_or_hears_about_grim() {
    assert_eq!(wayland(None, Some(true), true, None), Ok(Method::Portal));
    assert_eq!(wayland(None, Some(true), true, NO_PIPEWIRE), Err(Missing::Grim), "the simpler thing to install");
    assert_eq!(wayland(None, Some(true), false, None), Err(Missing::Grim));
    assert_eq!(wayland(None, None, false, None), Err(Missing::Grim));
}

#[test]
fn x11_is_never_used_inside_a_wayland_session() {
    assert_eq!(session(true, true, Some("wayland")), Session::Wayland, "DISPLAY is Xwayland there");
    assert_eq!(session(false, true, Some("wayland")), Session::Wayland);
    assert_eq!(session(true, true, None), Session::Wayland);
    assert_eq!(session(false, true, Some("x11")), Session::X11);
    assert_eq!(session(false, true, Some("tty")), Session::X11, "startx");
    assert_eq!(session(false, false, None), Session::None);

    let x11 = |lack| choose(Facts { session: Session::X11, grim: None, grim_served: None, portal: false, lack });
    assert_eq!(x11(None), Ok(Method::X11));
    assert_eq!(x11(Some(Lack::Element("ximagesrc"))), Err(Missing::GoodPlugins));
    assert_eq!(choose(Facts { session: Session::None, grim: None, grim_served: None, portal: false, lack: None }), Err(Missing::Session));
}

#[test]
fn the_token_is_replaced_by_each_answer() {
    assert_eq!(token_after(Some("old"), Ok(Some("new"))).as_deref(), Some("new"));
    assert_eq!(token_after(Some("old"), Ok(None)), None, "used up");
    assert_eq!(token_after(Some("old"), Err(&PortalError::Declined)), None);
    assert_eq!(token_after(Some("old"), Err(&PortalError::Closed)), None);
    assert_eq!(token_after(Some("old"), Err(&PortalError::Missing)).as_deref(), Some("old"), "nobody saw it");

    let mut extra = Extra::new();
    assert_eq!(token(&extra, KEY_SCREEN_TOKEN), None);
    write_token(&mut extra, KEY_SCREEN_TOKEN, Some("t".into()));
    assert_eq!(token(&extra, KEY_SCREEN_TOKEN).as_deref(), Some("t"));
    write_token(&mut extra, KEY_SCREEN_TOKEN, None);
    assert!(extra.is_empty());
}

fn status() -> RemotePcStatus {
    let caps = caps::POINTER | caps::SCREEN_VIEW | caps::ABSOLUTE_POINTER;
    RemotePcStatus { enabled: true, controlling: true, caps, backend: "b".into(), detail: "Typing follows US key positions.".into() }
}

#[test]
fn the_phone_is_told_what_happens_on_the_computer() {
    let after = |state: State| {
        let mut s = status();
        state.adjust(&mut s);
        s
    };
    assert_eq!(after(State::Idle), status());
    let asking = after(State::Asking);
    assert!(asking.detail.starts_with("The computer asks") && asking.detail.ends_with("positions."));
    assert_ne!(asking.caps & caps::SCREEN_VIEW, 0, "the view stays open for the answer");
    for end in [End::Declined, End::Unanswered, End::Stopped, End::Locked, End::Failed] {
        let s = after(State::Ended(end));
        assert_eq!(s.caps, caps::POINTER, "{end:?}: the touchpad still works");
        assert!(s.detail.contains("reopen Remote PC on the phone"), "{end:?}");
        assert!(end.text().is_some_and(|t| t.len() <= MAX_DETAIL_LEN));
    }
    assert_eq!(after(State::Ended(End::PhoneGone)), status());
    let mut off = RemotePcStatus { enabled: false, ..status() };
    State::Asking.adjust(&mut off);
    assert_eq!(off.detail, status().detail);
}

#[test]
fn a_tap_that_could_hit_something_else_hits_nothing() {
    let area = |x| Area { x, y: 0, width: 1000, height: 500 };
    let two = vec![Monitor { area: area(0), scale: 1.0 }, Monitor { area: area(1000), scale: 1.0 }];
    let place = |position| Some(StreamPlace { position, size: Some((1000, 500)), monitor: true });
    let tap = || {
        vec![
            InputAction::Move { dx: 1.0, dy: 1.0 },
            InputAction::MoveTo { x: 0.5, y: 0.5 },
            InputAction::Button { button: Button::Left, press: Press::Tap },
        ]
    };
    let click = tap().remove(2);

    let mut a = tap();
    Taps::of(place(Some((1000, 0))), two.clone()).apply(&mut a);
    assert_eq!(a[1..], [InputAction::MoveTo { x: 0.75, y: 0.5 }, click.clone()]);

    let unsure = Taps::of(place(None), two.clone());
    assert_eq!(unsure, Taps::Nowhere);
    let mut a = tap();
    unsure.apply(&mut a);
    assert_eq!(a, [InputAction::Move { dx: 1.0, dy: 1.0 }], "the touchpad works, the click does not");
    let mut s = status();
    State::Shown(unsure).adjust(&mut s);
    assert_eq!(s.caps, caps::POINTER | caps::SCREEN_VIEW, "and the phone knows");

    let mut a = tap();
    Taps::of(None, two).apply(&mut a);
    assert_eq!(a, tap(), "X11 shows the whole desktop");
}

#[tokio::test]
async fn a_view_goes_on_until_its_owner_lets_go() {
    let asked = Request { max_edge: 640, fps: 5, quality: 60 };
    let (tx, mut seen) = watch::channel(asked);
    let view = Running(tx);
    assert!(view.update(Request { max_edge: 800, ..asked }), "the same view, another size");
    let still = tokio::time::timeout(Duration::from_millis(50), stopped(&mut seen)).await;
    assert!(still.is_err() && seen.borrow().max_edge == 800);
    drop(view);
    tokio::time::timeout(Duration::from_secs(1), stopped(&mut seen)).await.expect("stopped at once");

    let (tx, seen) = watch::channel(asked);
    drop(seen);
    assert!(!Running(tx).update(asked), "ended: a new one is needed");
}

#[tokio::test]
async fn stop_sharing_is_never_taken_for_a_failure() {
    // The pictures end first; the desktop says why a moment later.
    let late = tokio::time::sleep(Duration::from_millis(100));
    assert_eq!(settle(End::Failed, late).await, End::Stopped, "a failure would start it again without a question");
    assert_eq!(settle(End::Failed, std::future::pending()).await, End::Failed);
    assert_eq!(settle(End::PhoneGone, async {}).await, End::PhoneGone);
}

#[cfg(feature = "wireless-video")]
mod with_pictures {
    use super::*;
    use crate::video::desktop_feed::live_tests::screen;
    use std::sync::Mutex;

    const ASKED: Request = Request { max_edge: 640, fps: 15, quality: 60 };

    /// Runs the loop against a phone that answers with `ack`; what arrived is (number, width, height).
    async fn show(request: watch::Receiver<Request>, ack: impl Fn(u32) -> Option<FrameAck>) -> (End, Vec<(u32, u16, u16)>) {
        let (feed, _src) = screen(1280, 720, 0xFFFF_FFFF);
        let got = Mutex::new(Vec::new());
        let send = |f: ScreenFrame| {
            got.lock().unwrap().push((f.seq, f.width, f.height));
            let a = ack(f.seq);
            async move { a }
        };
        let (feed, mut seq) = (Arc::new(feed), 0);
        let run = pictures(&feed, &request, &mut seq, &send);
        let end = tokio::time::timeout(Duration::from_secs(20), run).await.expect("it ends");
        (end, got.into_inner().unwrap())
    }

    #[tokio::test]
    async fn pictures_go_out_until_the_phone_looks_away() {
        let (tx, rx) = watch::channel(ASKED);
        let (end, got) = show(rx, |n| {
            if n == 2 {
                // It turned.
                tx.send(Request { max_edge: 320, ..ASKED }).unwrap();
            }
            Some(if n < 4 { FrameAck::Shown } else { FrameAck::Gone })
        })
        .await;
        assert_eq!(end, End::PhoneGone);
        assert_eq!(got, [(1, 640, 360), (2, 640, 360), (3, 320, 180), (4, 320, 180)]);
    }

    #[tokio::test]
    async fn a_still_screen_reaches_the_phone_all_the_same() {
        use gstreamer::prelude::*;
        let (feed, src) = screen(1280, 720, 0xFFFF_FFFF);
        assert!(tokio::time::timeout(Duration::from_secs(10), feed.changed()).await.expect("a picture in time"));
        // From here on nothing changes, and a desktop sends pictures only of changes.
        let pad = src.static_pad("src").unwrap();
        pad.add_probe(gstreamer::PadProbeType::BUFFER, |_, _| gstreamer::PadProbeReturn::Drop);
        // One that is past this point already arrives before the lock is free.
        drop(pad.peer().unwrap().stream_lock());
        let (tx, rx) = watch::channel(ASKED);
        let got = Mutex::new(Vec::new());
        let send = |f: ScreenFrame| {
            got.lock().unwrap().push(f.seq);
            let answer = match f.seq {
                // It did not arrive.
                1 => None,
                2 => Some(FrameAck::Shown),
                _ => Some(FrameAck::Gone),
            };
            async move { answer }
        };
        let (feed, mut seq) = (Arc::new(feed), 0);
        let run = pictures(&feed, &rx, &mut seq, &send);
        let phone = async {
            tokio::time::sleep(Duration::from_millis(600)).await;
            assert_eq!(*got.lock().unwrap(), [1, 2], "sent again, then left alone");
            // The phone opens its view anew and has nothing to show.
            tx.send(ASKED).unwrap();
        };
        let (end, ()) = tokio::time::timeout(Duration::from_secs(10), async { tokio::join!(run, phone) }).await.expect("it ends");
        assert_eq!((end, got.into_inner().unwrap()), (End::PhoneGone, vec![1, 2, 3]));
    }

    #[tokio::test]
    async fn a_phone_that_never_answers_is_given_up() {
        let (_tx, rx) = watch::channel(ASKED);
        let (end, got) = show(rx, |_| None).await;
        assert_eq!((end, got.len()), (End::PhoneGone, 5));
    }

    #[tokio::test]
    async fn no_more_pictures_than_the_phone_asked_for() {
        let (_tx, rx) = watch::channel(Request { fps: 5, ..ASKED });
        let started = std::time::Instant::now();
        let (_, got) = show(rx, |n| Some(if n < 6 { FrameAck::Shown } else { FrameAck::Gone })).await;
        assert_eq!(got.len(), 6);
        assert!(started.elapsed() >= Duration::from_millis(990), "five waits of 200 ms: {:?}", started.elapsed());
    }
}

#[test]
fn a_kept_yes_is_not_lost_when_the_phone_stops_looking_at_once() {
    let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
    rt.block_on(async {
        let ms = Duration::from_millis;
        let came = |answer_after: Duration, patience: Duration| async move {
            let (restoring, mut restored) = watch::channel(true);
            let came = std::cell::Cell::new(false);
            let work = async {
                tokio::time::sleep(answer_after).await;
                came.set(true);
                restoring.send_replace(false);
                // The pictures, which nobody wants any more.
                std::future::pending::<()>().await;
            };
            let from = std::time::Instant::now();
            until_restored(work, &mut restored, patience).await;
            (came.get(), from.elapsed() < ms(2_000))
        };
        assert_eq!(came(ms(20), ms(5_000)).await, (true, true), "the next token came, and nothing after it");
        assert_eq!(came(ms(5_000), ms(20)).await, (false, true));
    });
}
