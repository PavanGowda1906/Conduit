//! Connect / v3 auth, session snapshot transitions and reconnect after the phone drops.

use conduit_e2e::*;
use conduit_ffi::{ActiveRoute, ConnState, ConnectionProblem, NotificationEvent, NotificationStaleReason, SessionSnapshot};
use std::time::Duration;

const T: Duration = Duration::from_secs(10);

#[test]
fn connects_authenticates_and_reports_the_peer() {
    let phone = MockPhone::start().expect("mock phone");
    let client = client_for(&phone);
    let rec = Recorder::<SessionSnapshot>::new();
    let sub = client.subscribe_session(rec.clone());

    // The current snapshot arrives first, before anything is dialled.
    let first = rec.wait_for(T, |_| true).expect("first snapshot");
    assert_eq!(first.state, ConnState::Disconnected);
    assert_eq!(first.epoch, 0);

    client.connect();
    let active = rec
        .wait_for(T, |s| s.state == ConnState::Active && s.peer.is_some())
        .expect("active with peer");
    assert_eq!(active.route, ActiveRoute::Usb, "loopback dial is the USB route");
    assert!(active.problem.is_none());
    let peer = active.peer.expect("peer");
    assert_eq!(peer.device_model, MOCK_MODEL);
    assert_eq!(peer.sdk_int, MOCK_SDK);
    assert_eq!(peer.protocol_version, u32::from(conduit_protocol::PROTOCOL_VERSION));
    assert_eq!(phone.authenticated_sessions(), 1);
    assert_eq!(phone.auth_failures(), 0);

    // Observers get the newest state, so a busy computer may skip Connecting or Handshaking. What is seen
    // is in order, and Active always comes.
    let states: Vec<ConnState> = rec.snapshot().iter().map(|s| s.state).collect();
    let pos = |st: ConnState| states.iter().position(|s| *s == st);
    let seen: Vec<usize> =
        [ConnState::Connecting, ConnState::Handshaking, ConnState::Active].into_iter().filter_map(pos).collect();
    assert!(pos(ConnState::Active).is_some(), "saw {states:?}");
    assert!(seen.is_sorted(), "out of order: {states:?}");
    // The route is only reported while Active.
    assert!(rec.snapshot().iter().all(|s| s.state == ConnState::Active || s.route == ActiveRoute::Disconnected));

    let rtt = block_on_timeout(10, client.send_ping()).expect("ping in time").expect("ping");
    assert!(rtt < 5_000);

    client.disconnect();
    let n = rec.len();
    rec.wait_from(n.saturating_sub(1), T, |s| s.state == ConnState::Disconnected).expect("disconnected");
    sub.cancel();
    client.shutdown();
    assert!(client.is_shut_down());
}

#[test]
fn wrong_secret_is_rejected_and_never_goes_active() {
    let phone = MockPhone::start().expect("mock phone");
    let client = client_with_secret(&phone, b"not-the-paired-secret-000000000000".to_vec());
    let rec = Recorder::<SessionSnapshot>::new();
    let sub = client.subscribe_session(rec.clone());
    client.connect();
    rec.wait_for(T, |s| s.problem == Some(ConnectionProblem::AuthRejected)).expect("auth rejected");
    assert!(phone.auth_failures() >= 1);
    assert_eq!(phone.authenticated_sessions(), 0);
    assert!(rec.snapshot().iter().all(|s| s.state != ConnState::Active));
    assert!(matches!(
        block_on_timeout(10, client.clip_get_text()).expect("in time"),
        Err(conduit_ffi::ConduitError::NotConnected)
    ));
    sub.cancel();
    client.shutdown();
}

#[test]
fn reconnects_after_the_phone_drops_the_session() {
    let phone = MockPhone::start().expect("mock phone");
    let client = client_for(&phone);
    let rec = Recorder::<SessionSnapshot>::new();
    let sub = client.subscribe_session(rec.clone());
    let notes = Recorder::<NotificationEvent>::new();
    let nsub = client.subscribe_notifications(notes.clone());
    client.connect();

    let first = rec.wait_for(T, |s| s.state == ConnState::Active && s.peer.is_some()).expect("active");
    notes.wait_for(T, |e| matches!(e, NotificationEvent::Synced { .. })).expect("first sync");
    let mark = rec.len();
    let note_mark = notes.len();

    phone.drop_sessions();

    // The tunnel notices, leaves Active, and comes back as a new session (epoch up).
    let (down, _) = rec.wait_from(mark, T, |s| s.state != ConnState::Active).expect("left active");
    let again = rec
        .wait_from(down, Duration::from_secs(20), |s| s.state == ConnState::Active && s.epoch > first.epoch && s.peer.is_some())
        .map(|(_, s)| s)
        .expect("active again");
    assert_eq!(again.route, ActiveRoute::Usb);
    assert!(phone.authenticated_sessions() >= 2);

    // Per-session feeds follow: the notification copy went stale, then re-synced silently.
    let (stale, _) = notes
        .wait_from(note_mark, T, |e| matches!(e, NotificationEvent::Stale { reason: NotificationStaleReason::Disconnected }))
        .expect("stale on drop");
    notes.wait_from(stale, T, |e| matches!(e, NotificationEvent::Synced { .. })).expect("re-sync");

    // And RPCs work on the new session.
    phone.with_state(|s| s.clipboard = "after-reconnect".into());
    let got = block_on_timeout(10, client.clip_get_text()).expect("in time").expect("clip get");
    assert!(got == "after-reconnect", "clipboard text mismatch after reconnect");

    nsub.cancel();
    sub.cancel();
    client.shutdown();
}
