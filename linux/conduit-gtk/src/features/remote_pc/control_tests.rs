use super::*;
use conduit_protocol::remote_pc::MAX_DETAIL_LEN;

const ALL: u16 = caps::POINTER | caps::KEYBOARD | caps::UNICODE_TEXT | caps::ABSOLUTE_POINTER | caps::SCREEN_VIEW | caps::MEDIA;
const FULL: InputCaps = InputCaps { pointer: true, keyboard: true, unicode_text: true, absolute: true };

fn status(state: State, screen: bool) -> RemotePcStatus {
    let mut s = RemotePcStatus { enabled: true, controlling: true, caps: ALL, backend: String::new(), detail: String::new() };
    state.adjust(&mut s, screen);
    assert!(s.detail.len() <= MAX_DETAIL_LEN, "{} bytes", s.detail.len());
    s
}

#[test]
fn what_was_allowed_is_offered_and_the_rest_is_named() {
    let s = status(State::Allowed { caps: FULL, screen: true }, true);
    assert_eq!((s.caps, s.detail.as_str()), (ALL, ""));

    let keys = InputCaps { pointer: false, absolute: false, ..FULL };
    let s = status(State::Allowed { caps: keys, screen: false }, true);
    assert_eq!(s.caps, caps::KEYBOARD | caps::UNICODE_TEXT | caps::MEDIA);
    assert!(s.detail.starts_with("The computer did not allow the pointer and the screen."), "{}", s.detail);

    let s = status(State::Allowed { caps: InputCaps::default(), screen: true }, true);
    assert_eq!(s.caps, caps::SCREEN_VIEW | caps::MEDIA);
    assert!(s.detail.contains("the pointer and the keyboard"));

    // On X11 the view needs no yes, and a tap on it has nowhere to go.
    let s = status(State::Allowed { caps: InputCaps { absolute: false, ..FULL }, screen: false }, false);
    assert_eq!((s.caps, s.detail.as_str()), (ALL & !caps::ABSOLUTE_POINTER, ""));
}

#[test]
fn what_the_computer_never_had_is_not_called_refused() {
    let mut s = RemotePcStatus { enabled: true, controlling: true, caps: caps::POINTER, backend: String::new(), detail: "No keys here.".into() };
    let pointer = InputCaps { pointer: true, ..InputCaps::default() };
    State::Allowed { caps: pointer, screen: false }.adjust(&mut s, false);
    assert_eq!((s.caps, s.detail.as_str()), (caps::POINTER, "No keys here."));
}

#[test]
fn after_a_no_or_a_stop_the_phone_can_do_nothing_and_knows_why() {
    for end in [End::Declined, End::Unanswered, End::Stopped, End::Locked, End::Failed] {
        let s = status(State::Ended(end), true);
        assert_eq!(s.caps, caps::MEDIA, "{end:?}");
        assert!(s.detail.contains("reopen Remote PC on the phone"));
        assert_eq!(status(State::Ended(end), false).caps, caps::MEDIA | caps::SCREEN_VIEW, "a screen of its own stays");
    }
    let s = status(State::Asking, true);
    assert_eq!(s.caps, ALL, "the phone keeps its pages open while somebody answers");
    assert!(s.detail.contains("Answer there"));
    assert_eq!(status(State::Idle, true).detail, "");
}

#[test]
fn off_is_off() {
    let mut s = RemotePcStatus { enabled: false, controlling: false, caps: 0, backend: String::new(), detail: "off".into() };
    State::Asking.adjust(&mut s, true);
    assert_eq!(s.detail, "off");
}

#[test]
fn settings_say_what_the_user_can_do() {
    assert!(State::Asking.settings_text().is_some_and(|t| t.contains("Answer")));
    assert!(State::Ended(End::Declined).settings_text().is_some_and(|t| t.contains("off and on")));
    assert_eq!(State::Idle.settings_text(), None);
    assert_eq!(State::Allowed { caps: FULL, screen: true }.settings_text(), None);
}

fn running() -> (Running, mpsc::UnboundedReceiver<Vec<InputAction>>, oneshot::Receiver<()>, std::sync::mpsc::Sender<()>) {
    let (input, phone) = mpsc::unbounded_channel();
    let (stop, stopped) = oneshot::channel();
    let (holds, released) = std::sync::mpsc::channel();
    (Running { input, stop, released }, phone, stopped, holds)
}

#[test]
fn quitting_waits_for_the_keys_but_not_for_ever() {
    let (session, _phone, stopped, holds) = running();
    let task = std::thread::spawn(move || {
        assert!(stopped.blocking_recv().is_err(), "told to stop");
        std::thread::sleep(Duration::from_millis(50));
        drop(holds);
    });
    let started = std::time::Instant::now();
    session.stop_and_wait();
    let took = started.elapsed();
    assert!((Duration::from_millis(50)..Duration::from_millis(450)).contains(&took), "{took:?}");
    task.join().unwrap();

    let (session, _phone, _stopped, _holds) = running();
    let started = std::time::Instant::now();
    session.stop_and_wait();
    assert!(started.elapsed() < Duration::from_secs(3), "a desktop that hangs does not keep the app open");
}

#[test]
fn a_dropped_session_stops_even_while_somebody_can_still_send() {
    let (session, _phone, mut stopped, _holds) = running();
    let late = session.input();
    assert!(stopped.try_recv().is_err_and(|e| e == oneshot::error::TryRecvError::Empty));
    drop(session);
    assert!(stopped.try_recv().is_err_and(|e| e == oneshot::error::TryRecvError::Closed));
    // A media key that comes back late goes nowhere.
    let _ = late.send(Vec::new());
}

#[test]
fn a_kept_yes_is_not_lost_when_the_phone_leaves_at_once() {
    let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
    rt.block_on(async {
        let ms = Duration::from_millis;
        let came = |patience: Option<Duration>, answer_after: Duration| async move {
            let (stop, mut stopped) = oneshot::channel::<()>();
            drop(stop);
            let came = std::cell::Cell::new(false);
            let ask = async {
                tokio::time::sleep(answer_after).await;
                came.set(true);
            };
            assert!(answered(ask, &mut stopped, patience).await.is_none(), "nobody wants the session any more");
            came.get()
        };
        assert!(came(Some(ms(5_000)), ms(20)).await, "the next token came");
        assert!(!came(Some(ms(20)), ms(5_000)).await, "a question does not stay on the screen");
        assert!(!came(None, ms(20)).await, "nothing to lose");

        let (_stop, mut stopped) = oneshot::channel::<()>();
        assert_eq!(answered(async { 7 }, &mut stopped, Some(ms(20))).await, Some(7));
    });
}
