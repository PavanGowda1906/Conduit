//! Clipboard text get/set and the live telemetry feed (snapshot on connect, battery pushes).

use conduit_e2e::*;
use conduit_ffi::{ChargeSource, TelemetryUpdate};
use std::time::Duration;

const T: Duration = Duration::from_secs(10);

#[test]
fn clipboard_text_round_trips() {
    let phone = MockPhone::start().expect("mock phone");
    let client = client_for(&phone);
    connect_active(&client).expect("active");

    phone.with_state(|s| s.clipboard = "from the phone".into());
    let got = block_on_timeout(10, client.clip_get_text()).expect("in time").expect("get");
    assert!(got == "from the phone", "get mismatch");

    let sent = "from the desktop \u{1F4CB} with unicode";
    block_on_timeout(10, client.clip_set_text(sent.into())).expect("in time").expect("set");
    phone.with_state(|s| assert!(s.clipboard == sent, "set mismatch"));
    let back = block_on_timeout(10, client.clip_get_text()).expect("in time").expect("get back");
    assert!(back == sent, "round trip mismatch");
    assert_eq!(phone.calls("clip.set_text"), 1);
    assert_eq!(phone.calls("clip.get_text"), 2);

    client.shutdown();
}

#[test]
fn telemetry_snapshot_then_battery_push() {
    let phone = MockPhone::start().expect("mock phone");
    phone.with_state(|s| s.battery = Some(battery(80, false)));
    let client = client_for(&phone);
    let rec = Recorder::<TelemetryUpdate>::new();
    let sub = client.subscribe_telemetry(rec.clone());
    connect_active(&client).expect("active");

    let snap = rec
        .wait_for(T, |u| matches!(u, TelemetryUpdate::Snapshot { .. }))
        .expect("snapshot on connect");
    let TelemetryUpdate::Snapshot { snapshot } = snap else { unreachable!() };
    assert_eq!(snapshot.battery.level_pct, 80);
    assert!(!snapshot.battery.is_charging);

    let mark = rec.len();
    phone.push_battery(battery(42, true));
    let (_, b) = rec
        .wait_from(mark, T, |u| matches!(u, TelemetryUpdate::Battery { battery } if battery.level_pct == 42))
        .expect("battery push");
    let TelemetryUpdate::Battery { battery } = b else { unreachable!() };
    assert!(battery.is_charging);
    assert_eq!(battery.charge_source, ChargeSource::Usb);
    assert_eq!(battery.temp_tenths_c, 310);

    // The one-shot RPC reflects the pushed value too.
    let info = block_on_timeout(10, client.get_telemetry(false)).expect("in time").expect("telemetry.get");
    assert_eq!(info.battery.level_pct, 42);

    // Dropping the phone marks telemetry stale, and the reconnect re-syncs a snapshot.
    let mark = rec.len();
    phone.drop_sessions();
    let (off, _) = rec.wait_from(mark, T, |u| matches!(u, TelemetryUpdate::Offline)).expect("offline");
    rec.wait_from(off, Duration::from_secs(20), |u| matches!(u, TelemetryUpdate::Snapshot { .. }))
        .expect("re-sync after reconnect");

    sub.cancel();
    client.shutdown();
}

#[test]
fn a_running_call_is_worked_from_here() {
    use conduit_ffi::{CallCommand, CallPhase, CallRoute, ConduitError};
    use conduit_protocol::calls::{CallCommand as Sent, CallControls, CallRoute as Place};
    let phone = MockPhone::start().expect("mock phone");
    let client = client_for(&phone);
    let rec = Recorder::<TelemetryUpdate>::new();
    let _sub = client.subscribe_telemetry(rec.clone());
    connect_active(&client).expect("active");
    rec.wait_for(T, |u| matches!(u, TelemetryUpdate::Snapshot { .. })).expect("snapshot");
    let send = |c| block_on_timeout(10, client.call_command(c)).expect("in time");
    assert!(matches!(send(CallCommand::Mute { on: true }), Err(ConduitError::Remote { status: 409 })), "no call");

    phone.push_call(Some(CallControls { can_mute: true, can_route: true, routes: vec![Place::Earpiece, Place::Speaker], ..CallControls::default() }));
    rec.wait_for(T, |u| matches!(u, TelemetryUpdate::Call { call } if call.phase == CallPhase::OffHook)).expect("answered");
    rec.wait_for(T, |u| matches!(u, TelemetryUpdate::CallControls { controls } if controls.can_mute && !controls.is_muted)).expect("buttons");
    send(CallCommand::Mute { on: true }).expect("mute");
    send(CallCommand::Route { to: CallRoute::Speaker }).expect("speaker");
    let is_so = |u: &TelemetryUpdate| matches!(u, TelemetryUpdate::CallControls { controls } if controls.is_muted && controls.route == Some(CallRoute::Speaker));
    rec.wait_for(T, is_so).expect("the phone says so");
    assert!(send(CallCommand::Hold { on: true }).is_err(), "this phone can't");
    phone.with_state(|s| assert_eq!(s.call_commands, [Sent::Mute(true), Sent::Route(Place::Speaker)]));
    client.shutdown();
}
