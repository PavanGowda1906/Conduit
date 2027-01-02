// RustConduitApi against a stand-in for the generated bindings (no Rust library is loaded).

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/bridge/rust_conduit_api.dart';
import 'package:conduit_windows/conduit_app.dart';
import 'package:conduit_windows/core/conduit_env.dart';
import 'package:conduit_windows/shell/conduit_shell.dart';
import 'package:conduit_windows/src/rust/api/client.dart' as client;
import 'package:conduit_windows/src/rust/api/system.dart' as sys;
import 'package:conduit_windows/src/rust/api/types.dart' as rust;
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter_test/flutter_test.dart';

import '../support/harness.dart';
import '../support/rust_stand_in.dart';

const _link = pairLink;

Matcher _fails(FailureCode c) => throwsA(isA<ConduitFailure>().having((f) => f.code, 'code', c));

void main() {
  late RustStandIn lib;
  setUp(() => lib = RustStandIn.install());

  Future<RustConduitApi> start() async {
    final api = RustConduitApi.loaded();
    addTearDown(api.dispose);
    await api.initialize();
    await pumpEventQueue();
    return api;
  }

  /// A link pairing up to the codes.
  Future<(RustConduitApi, PairingSession)> codes() async {
    final api = await start();
    final s = await api.startCodePairing();
    lib.held.complete(const rust.HeldPairing(deviceName: 'Phone', sasCode: '123456'));
    return (api, await api.submitPairingCode(s.id, ' $_link\n'));
  }

  test('nothing is paired or connected before confirmPairing', () async {
    final (api, s) = await codes();
    expect((s.stage, s.sas, s.phoneLabel), (PairingStage.confirmSas, '123456', 'Phone'));
    await pumpEventQueue();
    expect((await api.phoneRoster()).phones, isEmpty);
    expect(lib.calls, isNot(anyOf(contains('confirm'), contains('watchSession'))));

    final done = await api.confirmPairing(s.id);
    expect(done.stage, PairingStage.paired);
    expect((await api.phoneRoster()).active?.label, 'Phone');
    expect(lib.calls, containsAllInOrder(['confirm', 'watchSession']));
    await expectLater(api.confirmPairing(s.id), _fails(FailureCode.conflict));
  });

  test('cancel reaches Rust; a cancelled attempt cannot be confirmed', () async {
    final (api, s) = await codes();
    await api.cancelPairing(s.id);
    expect(lib.calls.last, 'cancel');
    await expectLater(api.confirmPairing(s.id), _fails(FailureCode.conflict));
    expect(lib.calls, isNot(contains('confirm')));
  });

  test('cancel while the phone is still answering: its late answer changes nothing', () async {
    final api = await start();
    final s = await api.startCodePairing();
    final pending = api.submitPairingCode(s.id, _link);
    await pumpEventQueue();
    await api.cancelPairing(s.id);
    lib.held.complete(const rust.HeldPairing(deviceName: 'Phone', sasCode: '123456'));
    final r = await pending;
    expect((r.stage, r.sas), (PairingStage.cancelled, null));
  });

  test('while it is being saved it can neither be cancelled nor confirmed twice', () async {
    final (api, s) = await codes();
    lib.confirmGate = Completer();
    final first = api.confirmPairing(s.id);
    await api.cancelPairing(s.id);
    expect(lib.calls, isNot(contains('cancel')));
    await expectLater(api.confirmPairing(s.id), _fails(FailureCode.conflict));
    await expectLater(api.startCodePairing(), _fails(FailureCode.conflict));
    lib.confirmGate!.complete();
    expect((await first).stage, PairingStage.paired);
  });

  test('a new attempt ends the old one', () async {
    final (api, s) = await codes();
    final ended = <PairingSession>[];
    api.pairing.listen(ended.add);
    await api.startCodePairing();
    await pumpEventQueue();
    expect(ended.first, isA<PairingSession>().having((p) => (p.id, p.stage), 'old', (s.id, PairingStage.cancelled)));
    await expectLater(api.confirmPairing(s.id), _fails(FailureCode.notFound));
  });

  test('a wrong link leaves the paste box open; failures carry codes, never the Rust text', () async {
    final api = await start();
    final s = await api.startCodePairing();
    await expectLater(api.submitPairingCode(s.id, 'https://example.com'), _fails(FailureCode.invalidArgument));
    expect(lib.calls, isNot(contains('beginLink')));
    lib.held
      ..future.ignore()
      ..completeError(bridgeError(rust.ErrorKind.oldPhoneApp));
    final r = await api.submitPairingCode(s.id, _link);
    expect((r.stage, r.failure), (PairingStage.failed, FailureCode.unsupported));

    final (api2, s2) = await () async {
      lib.held = Completer();
      return codes();
    }();
    lib.confirmError = bridgeError(rust.ErrorKind.notSavedHere);
    final r2 = await api2.confirmPairing(s2.id);
    expect((r2.stage, r2.failure), (PairingStage.failed, FailureCode.hostUnavailable));
  });

  test('USB: silent while switched off, an offer without a code when on', () async {
    final off = await start();
    expect(lib.offers.hasListener, isFalse);
    await expectLater(off.acceptUsbPair('o'), _fails(FailureCode.notSupported));

    lib.usbEnabled = true;
    final api = await start();
    final offers = <UsbPairOffer>[];
    api.usbPairOffers.listen(offers.add);
    lib.offers.add(const rust.UsbOffer(id: 'usb-1', model: 'Model'));
    await pumpEventQueue();
    expect((offers.single.deviceLabel, offers.single.sas), ('Model', ''));
    expect(lib.calls, isNot(contains('beginUsb usb-1')));
    lib.held.complete(const rust.HeldPairing(deviceName: 'Phone', sasCode: '123456'));
    final s = await api.startUsbPairing('usb-1');
    expect(s.stage, PairingStage.confirmSas);
    expect((await api.phoneRoster()).phones, isEmpty);
  });

  test('USB: an offer found before its page is there waits for it, until it is answered', () async {
    lib.usbEnabled = true;
    final api = await start();
    lib.offers.add(const rust.UsbOffer(id: 'usb-1', model: 'Model'));
    await pumpEventQueue();
    Future<List<String>> seenNow() async {
      final seen = <String>[];
      final sub = api.usbPairOffers.listen((o) => seen.add(o.offerId));
      await pumpEventQueue();
      await sub.cancel();
      return seen;
    }

    expect(await seenNow(), ['usb-1']);
    expect(lib.calls, isNot(contains('beginUsb usb-1')), reason: 'only a question');
    await api.declineUsbPair('usb-1');
    expect(await seenNow(), isEmpty);
    lib.offers.add(const rust.UsbOffer(id: 'usb-2', model: 'Model'));
    await pumpEventQueue();
    lib.held.complete(const rust.HeldPairing(deviceName: 'Phone', sasCode: '123456'));
    await api.startUsbPairing('usb-2');
    expect(await seenNow(), isEmpty, reason: 'never asked twice');
  });

  test('USB: after "Codes match" the phone shows up at once, and forgetting it ends cleanly', () async {
    lib.usbEnabled = true;
    final api = await start();
    await pumpEventQueue();
    lib.offers.add(const rust.UsbOffer(id: 'usb-1', model: 'Model'));
    await pumpEventQueue();
    lib.held.complete(const rust.HeldPairing(deviceName: 'Phone', sasCode: '123456'));
    final s = await api.startUsbPairing('usb-1');
    const wait = Duration(seconds: 5);
    expect((await api.confirmPairing(s.id).timeout(wait)).stage, PairingStage.paired);
    final roster = await api.phoneRoster();
    expect(roster.phones, hasLength(1));
    await api.forgetPhone(roster.phones.single.id).timeout(wait);
    expect((await api.phoneRoster()).phones, isEmpty);
    await api.dispose().timeout(wait);
  });

  test('session states are mapped and numbered', () async {
    lib.phones = [const rust.SavedPhone(id: 'peer', name: 'Phone', inUse: true)];
    final api = await start();
    final seen = <SessionSnapshot>[];
    api.session.listen(seen.add);
    client.SessionInfo info(rust.TunnelState s, rust.RouteKind r, [sys.Problem? p]) =>
        client.SessionInfo(state: s, route: rust.Route(kind: r, port: 0), epoch: 3, problem: p == null ? null : sys.ConnectionProblem(problem: p, message: ''));
    lib.session
      ..add(info(rust.TunnelState.connecting, rust.RouteKind.disconnected))
      ..add(info(rust.TunnelState.active, rust.RouteKind.wifi))
      ..add(info(rust.TunnelState.reconnecting, rust.RouteKind.disconnected, sys.Problem.authRejected))
      // A phone that was unpaired there only hangs up.
      ..add(info(rust.TunnelState.reconnecting, rust.RouteKind.disconnected, sys.Problem.other));
    await pumpEventQueue();
    expect(seen.map((s) => (s.phase, s.route, s.lastError)), [
      (SessionPhase.connecting, ConnectionRoute.searching, null),
      (SessionPhase.connected, ConnectionRoute.wifiLan, null),
      (SessionPhase.backoff, ConnectionRoute.searching, FailureCode.notPaired),
      (SessionPhase.backoff, ConnectionRoute.searching, FailureCode.connectionFailed),
    ]);
    expect(seen.last.phoneId, 'peer');
    expect(seen[1].sequence, greaterThan(seen[0].sequence));
  });

  test('settings are stored beside the older keys and reach the client', () async {
    lib.phones = [const rust.SavedPhone(id: 'peer', name: 'Phone', inUse: true)];
    final api = await start();
    await api.setTransportMode(TransportMode.usbOnly);
    expect(lib.mode, sys.TransportMode.usbOnly);
    expect((jsonDecode(lib.stored) as Map)['oldKey'], 1);
    expect((await (await start()).getSettings()).connection.transportMode, TransportMode.usbOnly);
  });

  test('what is not wired says so; the version matches pubspec.yaml', () async {
    final api = await start();
    await expectLater(api.listSurfaces(), _fails(FailureCode.notSupported));
    await expectLater(api.sendTestAlert(), _fails(FailureCode.notPaired));
    final version = RegExp(r'^version: (\S+)', multiLine: true).firstMatch(File('pubspec.yaml').readAsStringSync())!.group(1);
    expect('$appVersionName+$appBuildNumber', version);
    expect(RustConduitApi.windowsBuildOf('"Windows 11 Home" 10.0 (Build 26100)'), 26100);
    expect(RustConduitApi.windowsBuildOf('other'), 0);
  });

  testWidgets('the whole app opens on it', (t) async {
    await loadAppFonts();
    t.view.physicalSize = const Size(1180, 780);
    t.view.devicePixelRatio = 1;
    addTearDown(t.view.reset);
    lib.phones = [const rust.SavedPhone(id: 'peer', name: 'Phone', inUse: true)];
    final env = ConduitEnv(RustConduitApi.loaded());
    await t.runAsync(env.start);
    await t.pumpWidget(ConduitApp(env: env));
    await settle(t);
    expect(find.byType(ConduitShell), findsOneWidget);
    await t.pumpWidget(const SizedBox());
    env.dispose();
  });
}
