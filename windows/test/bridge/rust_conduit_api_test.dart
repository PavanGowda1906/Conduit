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
import 'package:conduit_windows/src/rust/frb_generated.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter_test/flutter_test.dart';

import '../support/harness.dart';

const _link = 'conduit://pair?v=1&tok=abc';

rust.BridgeError _error(rust.ErrorKind k) => rust.BridgeError(kind: k, message: r'C:\Users\someone', status: 0);

class _Rust implements RustLibApi {
  final calls = <String>[];
  List<rust.SavedPhone> phones = [];
  bool hasClient = false;
  bool usbEnabled = false;
  String stored = '{"oldKey":1}';
  Completer<rust.HeldPairing> held = Completer();
  Object? confirmError;
  Completer<void>? confirmGate;
  StreamController<client.SessionInfo> session = StreamController();
  final offers = StreamController<rust.UsbOffer>.broadcast();
  sys.TransportMode? mode;

  @override
  Future<List<rust.SavedPhone>> crateApiPairingSavedPhones() async => phones;
  @override
  Future<bool> crateApiPairingStartSavedClient() async => hasClient = phones.isNotEmpty;
  @override
  bool crateApiClientHasClient() => hasClient;
  @override
  Stream<client.SessionInfo> crateApiClientWatchSession() {
    calls.add('watchSession');
    return (session = StreamController()).stream;
  }

  @override
  String crateApiClientBridgeVersion() => 'test';
  @override
  String crateApiPrefsLoadPrefs() => stored;
  @override
  Future<void> crateApiPrefsSavePrefs({required String json}) async => stored = json;
  @override
  Future<void> crateApiSystemSetTransportMode({required sys.TransportMode mode}) async => this.mode = mode;
  @override
  Future<void> crateApiSystemSetCableInterface({int? index}) async {}
  @override
  Future<void> crateApiNotificationsSetHideSensitiveApps({required bool enabled}) async {}
  @override
  Future<void> crateApiDiscoveryStartDiscovery() async {}
  @override
  Future<void> crateApiClientDropClient() async => hasClient = false;
  @override
  Future<void> crateApiUsbOffersStopUsbOffers() async => calls.add('stopUsbOffers');
  @override
  bool crateApiUsbOffersUsbPairingEnabled() => usbEnabled;
  @override
  Stream<rust.UsbOffer> crateApiUsbOffersWatchUsbOffers() => offers.stream;

  @override
  rust.PairingCodeInfo crateApiPairingParsePairingCode({required String code}) =>
      code == _link ? const rust.PairingCodeInfo(deviceName: 'Phone', host: '127.0.0.1', port: 1, overUsb: true) : throw _error(rust.ErrorKind.invalidArgument);
  @override
  Future<rust.HeldPairing> crateApiPairingBeginLinkPairing({required String id, required String code, String? usbSerial}) {
    calls.add('beginLink');
    return held.future;
  }

  @override
  Future<rust.HeldPairing> crateApiPairingBeginUsbPairing({required String id, required String offerId}) {
    calls.add('beginUsb $offerId');
    return held.future;
  }

  @override
  List<rust.PairingNetwork> crateApiPairingPairingNetworks() => const [];
  @override
  void crateApiPairingCancelPairing({required String id}) => calls.add('cancel');
  @override
  Future<rust.SavedPhone> crateApiPairingConfirmPairing({required String id}) async {
    calls.add('confirm');
    await confirmGate?.future;
    if (confirmError case final e?) throw e;
    hasClient = true;
    const p = rust.SavedPhone(id: 'peer', name: 'Phone', inUse: true);
    phones = [p];
    return p;
  }

  @override
  Future<void> crateApiPairingForgetPhone({required String id}) async {
    phones = [];
    hasClient = false;
  }

  @override
  dynamic noSuchMethod(Invocation i) => throw UnimplementedError('${i.memberName}');
}

Matcher _fails(FailureCode c) => throwsA(isA<ConduitFailure>().having((f) => f.code, 'code', c));

void main() {
  late _Rust lib;
  final proxy = _Proxy();
  setUpAll(() => RustLib.initMock(api: proxy));
  setUp(() => proxy.to = lib = _Rust());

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
      ..completeError(_error(rust.ErrorKind.oldPhoneApp));
    final r = await api.submitPairingCode(s.id, _link);
    expect((r.stage, r.failure), (PairingStage.failed, FailureCode.unsupported));

    final (api2, s2) = await () async {
      lib.held = Completer();
      return codes();
    }();
    lib.confirmError = _error(rust.ErrorKind.notSavedHere);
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
      ..add(info(rust.TunnelState.reconnecting, rust.RouteKind.disconnected, sys.Problem.authRejected));
    await pumpEventQueue();
    expect(seen.map((s) => (s.phase, s.route, s.lastError)), [
      (SessionPhase.connecting, ConnectionRoute.searching, null),
      (SessionPhase.connected, ConnectionRoute.wifiLan, null),
      (SessionPhase.backoff, ConnectionRoute.searching, FailureCode.notPaired),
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
    await expectLater(api.startPcMode(const PcModeRequest(phoneId: 'x')), _fails(FailureCode.notSupported));
    await api.sendTestAlert().catchError((Object _) {}); // A typed future: the handler may return nothing.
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

/// RustLib takes its API once per process; each test swaps what is behind it.
class _Proxy extends _Rust {
  late _Rust to;

  @override
  Future<List<rust.SavedPhone>> crateApiPairingSavedPhones() => to.crateApiPairingSavedPhones();
  @override
  Future<bool> crateApiPairingStartSavedClient() => to.crateApiPairingStartSavedClient();
  @override
  bool crateApiClientHasClient() => to.crateApiClientHasClient();
  @override
  Stream<client.SessionInfo> crateApiClientWatchSession() => to.crateApiClientWatchSession();
  @override
  String crateApiPrefsLoadPrefs() => to.crateApiPrefsLoadPrefs();
  @override
  Future<void> crateApiPrefsSavePrefs({required String json}) => to.crateApiPrefsSavePrefs(json: json);
  @override
  Future<void> crateApiSystemSetTransportMode({required sys.TransportMode mode}) => to.crateApiSystemSetTransportMode(mode: mode);
  @override
  Future<void> crateApiClientDropClient() => to.crateApiClientDropClient();
  @override
  Future<void> crateApiUsbOffersStopUsbOffers() => to.crateApiUsbOffersStopUsbOffers();
  @override
  bool crateApiUsbOffersUsbPairingEnabled() => to.crateApiUsbOffersUsbPairingEnabled();
  @override
  Stream<rust.UsbOffer> crateApiUsbOffersWatchUsbOffers() => to.crateApiUsbOffersWatchUsbOffers();
  @override
  Future<rust.HeldPairing> crateApiPairingBeginLinkPairing({required String id, required String code, String? usbSerial}) => to.crateApiPairingBeginLinkPairing(id: id, code: code);
  @override
  Future<rust.HeldPairing> crateApiPairingBeginUsbPairing({required String id, required String offerId}) => to.crateApiPairingBeginUsbPairing(id: id, offerId: offerId);
  @override
  void crateApiPairingCancelPairing({required String id}) => to.crateApiPairingCancelPairing(id: id);
  @override
  Future<rust.SavedPhone> crateApiPairingConfirmPairing({required String id}) => to.crateApiPairingConfirmPairing(id: id);
  @override
  Future<void> crateApiPairingForgetPhone({required String id}) => to.crateApiPairingForgetPhone(id: id);
}
