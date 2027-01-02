//! Notifications through `ConduitClient`: subscribe (silent sync, then live toasts), reply,
//! action and dismiss. Content is only compared, never printed.

use conduit_e2e::*;
use conduit_ffi::{NotificationEvent, NotificationItem};
use std::time::Duration;

const T: Duration = Duration::from_secs(10);

fn is_toast_for(e: &NotificationEvent, key: &str) -> Option<NotificationItem> {
    match e {
        NotificationEvent::Toast { item } if item.key == key => Some(item.clone()),
        _ => None,
    }
}

#[test]
fn subscribe_sync_toast_reply_action_dismiss() {
    let phone = MockPhone::start().expect("mock phone");
    // Already on the phone before the Mac connects: synced silently, never toasted.
    let old = chat_notification(1, "Ana", "earlier message");
    phone.with_state(|s| s.notifications.push(old.clone()));

    let client = client_for(&phone);
    client.set_hide_sensitive_apps(true);
    let rec = Recorder::<NotificationEvent>::new();
    let sub = client.subscribe_notifications(rec.clone());
    connect_active(&client).expect("active");

    let synced = rec
        .wait_for(T, |e| matches!(e, NotificationEvent::Synced { .. }))
        .expect("initial sync");
    let NotificationEvent::Synced { list } = synced else { unreachable!() };
    assert!(list.listener_bound);
    assert_eq!(list.items.len(), 1);
    assert_eq!(list.items[0].key, old.key);
    assert_eq!(list.items[0].actions.len(), 2);
    assert!(rec.snapshot().iter().all(|e| is_toast_for(e, &old.key).is_none()), "pre-existing must not toast");

    // A new post after the sync toasts, with its content and OTP extracted.
    let mark = rec.len();
    let fresh = chat_notification(2, "Bank", "Your code is 482913");
    phone.post_notification(fresh.clone());
    let (_, ev) = rec.wait_from(mark, T, |e| is_toast_for(e, &fresh.key).is_some()).expect("toast");
    let item = is_toast_for(&ev, &fresh.key).expect("item");
    assert!(!item.redacted);
    assert!(item.title == fresh.title && item.text == fresh.text, "content mismatch");
    assert!(item.otp.as_deref() == Some("482913"), "otp not extracted");
    assert!(item.actions.iter().any(|a| a.has_reply));

    // The list RPC agrees.
    let list = block_on_timeout(10, client.list_notifications()).expect("in time").expect("list");
    assert_eq!(list.items.len(), 2);

    // Reply, action, dismiss reach the phone with the right key / index / text.
    block_on_timeout(10, client.reply_notification(fresh.key.clone(), "on my way".into()))
        .expect("in time")
        .expect("reply");
    block_on_timeout(10, client.invoke_notification_action(fresh.key.clone(), 1))
        .expect("in time")
        .expect("action");
    phone.with_state(|s| {
        assert_eq!(s.replies.len(), 1);
        assert_eq!(s.replies[0].0, fresh.key);
        assert!(s.replies[0].1 == "on my way", "reply text mismatch");
        assert_eq!(s.actions, vec![(fresh.key.clone(), 1u8)]);
    });

    // A click opens it there. Its picture comes as it is, and "none" is an answer of its own.
    block_on_timeout(10, client.open_notification(fresh.key.clone())).expect("in time").expect("open");
    phone.with_state(|s| assert_eq!(s.opened, vec![fresh.key.clone()]));
    let none = block_on_timeout(10, client.notification_picture(fresh.key.clone())).expect("in time");
    assert!(matches!(none, Err(conduit_ffi::ConduitError::Remote { status: 404 })));
    let png = b"\x89PNG\r\n\x1a\npixels".to_vec();
    phone.with_state(|s| s.alert_picture = Some(png.clone()));
    let got = block_on_timeout(10, client.notification_picture(fresh.key.clone())).expect("in time").expect("picture");
    assert!(got == png);

    // Unknown keys come back as the phone's error, not success.
    let missing = block_on_timeout(10, client.dismiss_notification("0|nope|9|null|1".into())).expect("in time");
    assert!(matches!(missing, Err(conduit_ffi::ConduitError::Remote { status: 404 })));

    let mark = rec.len();
    block_on_timeout(10, client.dismiss_notification(fresh.key.clone())).expect("in time").expect("dismiss");
    rec.wait_from(mark, T, |e| matches!(e, NotificationEvent::Removed { key } if *key == fresh.key))
        .expect("removed event");
    phone.with_state(|s| {
        assert_eq!(s.dismissed, vec![fresh.key.clone()]);
        assert_eq!(s.notifications.len(), 1);
    });

    sub.cancel();
    client.shutdown();
}

#[test]
fn sensitive_apps_are_redacted_before_reaching_the_host() {
    let phone = MockPhone::start().expect("mock phone");
    let client = client_for(&phone);
    client.set_hide_sensitive_apps(true);
    let rec = Recorder::<NotificationEvent>::new();
    let sub = client.subscribe_notifications(rec.clone());
    connect_active(&client).expect("active");
    rec.wait_for(T, |e| matches!(e, NotificationEvent::Synced { .. })).expect("sync");

    let mut bank = chat_notification(7, "Chase", "Your OTP is 7731");
    bank.package = "com.chase.bank".into();
    bank.key = "0|com.chase.bank|7|null|10001".into();
    let mark = rec.len();
    phone.post_notification(bank.clone());
    let (_, ev) = rec
        .wait_from(mark, T, |e| matches!(e, NotificationEvent::Toast { item } | NotificationEvent::Changed { item } if item.key == bank.key))
        .expect("event for sensitive app");
    let (NotificationEvent::Toast { item } | NotificationEvent::Changed { item }) = ev else { unreachable!() };
    assert!(item.redacted && item.title.is_empty() && item.text.is_empty() && item.otp.is_none());

    sub.cancel();
    client.shutdown();
}
