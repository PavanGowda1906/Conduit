//! Two paired phones, one active: switching back and forth over the real protocol. Each phone has
//! its own secret and its own data; a client only ever sees its own phone. Prints how long a
//! switch takes (`--nocapture`): the client is built, dials, runs the P-256 handshake and has the
//! first `sys.hello` answer. Loopback, so it is the software's share of a switch, without the
//! radio.

use conduit_e2e::*;
use conduit_ffi::{ConduitClient, ConnState, ConnectionProblem, NotificationEvent, SessionSnapshot, UsbPolicy};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SECRET_A: &[u8] = b"secret-of-phone-a-0123456789abcdef";
const SECRET_B: &[u8] = b"secret-of-phone-b-0123456789abcdef";

fn two() -> (MockPhone, MockPhone) {
    let a = MockPhone::start_as("PhoneA", SECRET_A).expect("phone a");
    let b = MockPhone::start_as("PhoneB", SECRET_B).expect("phone b");
    a.with_state(|s| s.clipboard = "a".into());
    b.with_state(|s| s.clipboard = "b".into());
    (a, b)
}

/// As the app builds one, the key in a wiping buffer. Without adb there is no cable to be strict
/// about: the mock's loopback port stands in for the forward.
fn client(secret: &[u8], phone: &MockPhone) -> Arc<ConduitClient> {
    match ConduitClient::for_phone(secret.to_vec().into(), phone.port(), None, UsbPolicy::default()) {
        Ok(c) => c,
        Err(e) => panic!("client: {e:?}"),
    }
}

#[test]
fn switching_back_and_forth_never_mixes_the_phones() {
    let (a, b) = two();
    let mut times = Vec::new();
    let mut current: Option<Arc<ConduitClient>> = None;
    const ROUNDS: usize = 20;
    for i in 0..ROUNDS {
        let (name, phone, secret) = if i % 2 == 0 { ("a", &a, SECRET_A) } else { ("b", &b, SECRET_B) };
        let start = Instant::now();
        if let Some(old) = current.take() {
            old.shutdown();
        }
        let c = client(secret, phone);
        let peer = connect_active(&c).expect("active").peer.expect("peer");
        times.push(start.elapsed());
        assert_eq!(peer.device_model, format!("Phone{}", name.to_uppercase()));
        let clip = block_on_timeout(10, c.clip_get_text()).expect("in time").expect("clip");
        assert!(clip == name, "the answer came from the other phone");
        current = Some(c);
    }
    if let Some(c) = current {
        c.shutdown();
    }
    assert_eq!(a.authenticated_sessions() + b.authenticated_sessions(), ROUNDS as u32, "one session per switch");
    assert_eq!(a.auth_failures() + b.auth_failures(), 0, "no phone was offered the other one's key");
    times.sort();
    println!(
        "switch time over {ROUNDS} switches (loopback): median {:.1} ms, p90 {:.1} ms, max {:.1} ms",
        times[ROUNDS / 2].as_secs_f64() * 1e3,
        times[ROUNDS * 9 / 10].as_secs_f64() * 1e3,
        times[ROUNDS - 1].as_secs_f64() * 1e3,
    );
    // Generous: this only catches a switch that waits for a retry interval.
    assert!(times[ROUNDS / 2] < Duration::from_secs(1));
}

/// What the phone that was left still sends reaches only its own, shut down client.
#[test]
fn alerts_of_the_phone_that_was_left_stay_there() {
    let (a, b) = two();
    let ca = client(SECRET_A, &a);
    let notes_a = Recorder::<NotificationEvent>::new();
    let sub_a = ca.subscribe_notifications(notes_a.clone());
    connect_active(&ca).expect("a active");
    notes_a.wait_for(Duration::from_secs(10), |e| matches!(e, NotificationEvent::Synced { .. })).expect("a synced");

    // The switch: a's feeds are cut first, then b's client starts while a's is still closing.
    // `cancel` ends a feed at its next pause, so for a moment it can still pick something up: the
    // app relies on its generation check (client.rs), not on this. The wait is past that moment.
    sub_a.cancel();
    std::thread::sleep(Duration::from_millis(50));
    let cb = client(SECRET_B, &b);
    let notes_b = Recorder::<NotificationEvent>::new();
    let sub_b = cb.subscribe_notifications(notes_b.clone());
    a.post_notification(chat_notification(1, "late", "late"));
    connect_active(&cb).expect("b active");
    ca.shutdown();
    // Posted before the first list, it would be in that list and not a toast.
    notes_b.wait_for(Duration::from_secs(10), |e| matches!(e, NotificationEvent::Synced { .. })).expect("b synced");
    b.post_notification(chat_notification(2, "b", "b"));
    notes_b
        .wait_for(Duration::from_secs(10), |e| matches!(e, NotificationEvent::Toast { item } if item.key.contains("|2|")))
        .expect("b's alert");
    let late = |notes: &Recorder<NotificationEvent>| {
        notes.snapshot().iter().any(|e| match e {
            NotificationEvent::Toast { item } | NotificationEvent::Changed { item } => item.key.contains("|1|"),
            NotificationEvent::Synced { list } => list.items.iter().any(|i| i.key.contains("|1|")),
            _ => false,
        })
    };
    assert!(!late(&notes_b), "an alert of the other phone");
    assert!(!late(&notes_a), "a cancelled feed delivered a later alert");
    sub_b.cancel();
    cb.shutdown();
}

/// The wrong phone at the address (or on the cable) refuses the key; it never becomes a session.
#[test]
fn the_other_phone_at_the_address_is_refused() {
    let (a, b) = two();
    let c = client(SECRET_B, &a);
    let rec = Recorder::<SessionSnapshot>::new();
    let sub = c.subscribe_session(rec.clone());
    c.connect();
    rec.wait_for(Duration::from_secs(10), |s| s.problem == Some(ConnectionProblem::AuthRejected)).expect("refused");
    assert!(rec.snapshot().iter().all(|s| s.state != ConnState::Active));
    assert_eq!((a.authenticated_sessions(), b.authenticated_sessions()), (0, 0));
    sub.cancel();
    c.shutdown();
}
