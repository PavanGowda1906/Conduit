// ConduitApi on the Rust core (Track A). Wired: D1 lifecycle, D2 session, D3 phones and pairing, D14 settings.
// Everything else still answers notSupported (UnwiredConduitApi). The only file, with rust_bridge.dart, that may
// import generated code.
//
// Pairing links, QR payloads and security codes pass through here and are never logged or stored.

import 'dart:async';
import 'dart:convert';
import 'dart:io' show Platform;

import '../src/rust/api/client.dart' as client;
import '../src/rust/api/discovery.dart' as discovery;
import '../src/rust/api/notifications.dart' as notifications;
import '../src/rust/api/pairing.dart' as pair;
import '../src/rust/api/prefs.dart' as prefs;
import '../src/rust/api/system.dart' as sys;
import '../src/rust/api/types.dart' as rust;
import '../src/rust/api/usb_offers.dart' as usb;
import '../src/rust/frb_generated.dart';
import 'conduit_api.dart';
import 'settings_json.dart';
import 'unwired_conduit_api.dart';

/// Keep in step with `version:` in pubspec.yaml (test/bridge/rust_conduit_api_test.dart checks it).
const appVersionName = '2026.12.6';
const appBuildNumber = 1;

class RustConduitApi extends UnwiredConduitApi {
  /// The Rust library must be loaded already; the app uses [create].
  RustConduitApi.loaded({DateTime Function()? now}) : _now = now ?? (() => DateTime.now().toUtc());

  /// Loads the Rust library. Throws [ConduitFailure] when it is missing or does not fit this build. Can be
  /// called again after a failure ("Try again" on the start screen).
  static Future<RustConduitApi> create() async {
    try {
      if (!RustLib.instance.initialized) await RustLib.init();
    } catch (_) {
      // The error names files in the user's folder: it is not passed on.
      throw const ConduitFailure(FailureCode.hostUnavailable, 'Conduit could not load its core library.', detail: 'rust library');
    }
    return RustConduitApi.loaded();
  }

  final DateTime Function() _now;

  /// How long a link may wait to be pasted, a QR code to be scanned, and the codes to be compared (Rust enforces
  /// the last two).
  static const _window = Duration(seconds: 120);

  /// Our part of the preferences file; the older app's keys stay beside it.
  static const _settingsKey = 'app';

  final _sessionCtl = StreamController<SessionSnapshot>.broadcast();
  final _phonesCtl = StreamController<PhoneRoster>.broadcast();
  final _pairingCtl = StreamController<PairingSession>.broadcast();
  final _offersCtl = StreamController<UsbPairOffer>.broadcast();
  final _settingsCtl = StreamController<AppSettings>.broadcast();

  StreamSubscription<client.SessionInfo>? _sessionSub;
  StreamSubscription<rust.UsbOffer>? _offerSub;
  Future<HostCapabilities>? _initialized;
  bool _disposed = false;
  int _sequence = 0;
  int _pairingCount = 0;

  AppSettings _settings = const AppSettings();
  PhoneRoster _roster = const PhoneRoster(sequence: 0);
  final Map<String, PairingSession> _pairings = {};

  /// The attempt whose "Codes match" is on its way: from there on it can't be cancelled, only end.
  String? _confirming;
  late SessionSnapshot _session = SessionSnapshot(
    sequence: 0,
    epoch: 0,
    route: ConnectionRoute.disconnected,
    phase: SessionPhase.idle,
    since: _now(),
    usbPresent: false,
    wirelessMode: false,
  );

  // D1 --------------------------------------------------------------------------------------------------

  @override
  Future<HostCapabilities> initialize() => _initialized ??= _initialize();

  Future<HostCapabilities> _initialize() async {
    _settings = settingsFromJson(_stored()[_settingsKey]);
    try {
      await _readRoster();
      // In the background: finding adb and starting the client may take a moment, and the window must not wait.
      unawaited(_startSaved());
    } on ConduitFailure {
      // The credential store could not be read. phoneRoster() tries again and tells the user.
    }
    return _capabilities;
  }

  Future<void> _startSaved() async {
    try {
      if (await pair.startSavedClient()) {
        await _attach();
      } else {
        _watchOffers();
      }
    } on rust.BridgeError catch (e) {
      _setSession(phase: SessionPhase.idle, route: ConnectionRoute.error, error: _failure(e).code);
    }
  }

  @override
  Future<void> dispose() async {
    if (_disposed) return;
    _disposed = true;
    for (final s in [..._pairings.values]) {
      if (!s.isFinished) pair.cancelPairing(id: s.id);
    }
    await _sessionSub?.cancel();
    await _offerSub?.cancel();
    try {
      await usb.stopUsbOffers();
      await client.dropClient();
    } on rust.BridgeError {
      // Quitting: nothing left to do about it.
    }
    for (final c in [_sessionCtl, _phonesCtl, _pairingCtl, _offersCtl, _settingsCtl]) {
      unawaited(c.close());
    }
  }

  @override
  Future<AppInfo> appInfo() async => AppInfo(appVersion: appVersionName, buildNumber: appBuildNumber, conduitApiVersion: conduitApiVersion, coreVersion: client.bridgeVersion());

  @override
  Future<HostCapabilities> capabilities() async => _capabilities;

  /// Features show up here when their part of the host is wired, not when Windows could do them.
  static final HostCapabilities _capabilities = () {
    final build = Platform.isWindows ? windowsBuildOf(Platform.operatingSystemVersion) : 0;
    final is11 = build >= 22000;
    return HostCapabilities(windowsMajor: is11 ? 11 : 10, windowsBuild: build, isWindows11: is11, supportLevel: is11 ? SupportLevel.primary : SupportLevel.bestEffort);
  }();

  /// 26100 from `"Windows 11 Home" 10.0 (Build 26100)`, 0 when it is not there.
  static int windowsBuildOf(String version) => int.tryParse(RegExp(r'Build (\d+)').firstMatch(version)?.group(1) ?? '') ?? 0;

  // D2 --------------------------------------------------------------------------------------------------

  @override
  Stream<SessionSnapshot> get session => _sessionCtl.stream;

  @override
  Future<SessionSnapshot> sessionSnapshot() async => _session;

  void _setSession({required SessionPhase phase, required ConnectionRoute route, int? epoch, FailureCode? error, String? lan}) {
    if (_disposed) return;
    final was = _session;
    _session = SessionSnapshot(
      sequence: ++_sequence,
      epoch: epoch ?? was.epoch,
      phoneId: _roster.activePhoneId,
      route: route,
      phase: phase,
      since: phase == was.phase ? was.since : _now(),
      lastError: error,
      usbPresent: route == ConnectionRoute.usb,
      wirelessMode: route == ConnectionRoute.wifiLan,
      lanLocalAddress: lan,
    );
    _sessionCtl.add(_session);
  }

  /// Listens to the client Rust just created and gives it the saved settings.
  Future<void> _attach() async {
    if (_disposed) return;
    await _sessionSub?.cancel();
    _sessionSub = client.watchSession().listen((s) => unawaited(_onSession(s)), onError: (Object _) {});
    final c = _settings.connection;
    await _quietly(() => sys.setTransportMode(mode: _rustMode(c.transportMode)));
    await _quietly(() => notifications.setHideSensitiveApps(enabled: c.hideSensitiveApps));
    await _quietly(() => sys.setCableInterface(index: c.useNetworkCable ? c.cableInterfaceIndex : null));
    await _quietly(discovery.startDiscovery);
  }

  Future<void> _onSession(client.SessionInfo s) async {
    final phase = switch (s.state) {
      rust.TunnelState.disconnected => SessionPhase.idle,
      rust.TunnelState.active => SessionPhase.connected,
      rust.TunnelState.reconnecting => SessionPhase.backoff,
      _ => SessionPhase.connecting,
    };
    final route = switch (s.route.kind) {
      rust.RouteKind.usb => ConnectionRoute.usb,
      rust.RouteKind.wifi => ConnectionRoute.wifiLan,
      rust.RouteKind.disconnected => phase == SessionPhase.idle ? ConnectionRoute.disconnected : ConnectionRoute.searching,
    };
    _setSession(phase: phase, route: route, epoch: s.epoch, error: phase == SessionPhase.connected ? null : _problem(s.problem?.problem));
  }

  static FailureCode? _problem(sys.Problem? p) => switch (p) {
        null => null,
        sys.Problem.authRejected => FailureCode.notPaired,
        sys.Problem.pausedOnPhone || sys.Problem.turnedOffOnPhone => FailureCode.permissionDenied,
        sys.Problem.other => FailureCode.internal,
        _ => FailureCode.phoneOffline,
      };

  @override
  Future<void> connect() => _call(() async {
        if (client.hasClient()) return client.connect();
        if (!await pair.startSavedClient()) throw const ConduitFailure.notPaired();
        await _attach();
      });

  @override
  Future<void> disconnect() => _call(client.disconnect);

  @override
  Future<void> probeNow() => _call(client.probeNow);

  @override
  Future<void> setRouteHold(bool hold) => _call(() => client.setRouteHold(hold: hold));

  @override
  Future<void> redialWhenIdle() => _call(client.redialWhenIdle);

  @override
  Future<String?> lanLocalAddress() => _call(client.lanLocalAddress);

  @override
  Future<Duration?> ping() => _call(() async => Duration(milliseconds: (await client.pingMs()).toInt()));

  @override
  Future<void> setTransportMode(TransportMode mode) => updateSettings(SettingsPatch(connection: ConnectionSettingsPatch(transportMode: mode)));

  @override
  Future<void> setHideSensitiveApps(bool hide) => updateSettings(SettingsPatch(connection: ConnectionSettingsPatch(hideSensitiveApps: hide)));

  @override
  Future<void> setCableInterface(int? interfaceIndex) => updateSettings(SettingsPatch(
        connection: ConnectionSettingsPatch(useNetworkCable: interfaceIndex != null, cableInterfaceIndex: interfaceIndex, clearCableInterface: interfaceIndex == null),
      ));

  @override
  Future<List<NetworkAdapter>> networkAdapters() => _call(() async => [
        for (final a in await sys.networkAdapters())
          NetworkAdapter(index: a.index, name: a.name, description: a.description, isWired: a.isWired, isUp: a.isUp, addresses: a.addresses, gateway: a.gateway),
      ]);

  static sys.TransportMode _rustMode(TransportMode m) => switch (m) {
        TransportMode.auto => sys.TransportMode.auto,
        TransportMode.usbOnly => sys.TransportMode.usbOnly,
        TransportMode.wifiOnly => sys.TransportMode.wifiOnly,
      };

  // D3: phones ------------------------------------------------------------------------------------------

  @override
  Stream<PhoneRoster> get phones => _phonesCtl.stream;

  @override
  Future<PhoneRoster> phoneRoster() => _readRoster();

  Future<PhoneRoster> _readRoster() => _call(() async {
        final saved = await pair.savedPhones();
        final active = saved.where((p) => p.inUse).firstOrNull?.id;
        final phones = [for (final p in saved) PairedPhone(id: p.id, label: p.name, isActive: p.id == active)];
        final next = PhoneRoster(phones: phones, activePhoneId: active, sequence: _roster.sequence);
        // The number moves only with the content, so a snapshot never looks newer than the stream.
        if (next != _roster) _roster = PhoneRoster(phones: phones, activePhoneId: active, sequence: ++_sequence);
        return _roster;
      });

  Future<void> _publishRoster() async {
    final roster = await _readRoster();
    if (!_disposed) _phonesCtl.add(roster);
  }

  @override
  Future<void> setActivePhone(String phoneId) => _call(() async {
        await pair.usePhone(id: phoneId);
        await _publishRoster();
        await _attach();
      });

  @override
  Future<void> renamePhone(String phoneId, String label) => _call(() async {
        await pair.renamePhone(id: phoneId, name: label);
        await _publishRoster();
      });

  @override
  Future<void> forgetPhone(String phoneId) => _call(() async {
        await pair.forgetPhone(id: phoneId);
        await _publishRoster();
        if (client.hasClient()) return;
        await _sessionSub?.cancel();
        _sessionSub = null;
        _setSession(phase: SessionPhase.idle, route: ConnectionRoute.disconnected);
        if (_roster.phones.isEmpty) _watchOffers();
      });

  // D3: pairing -----------------------------------------------------------------------------------------
  // Rust holds a finished pairing; only confirmPairing saves it (rust/src/api/pairing.rs).

  @override
  Stream<PairingSession> get pairing => _pairingCtl.stream;

  PairingSession _put(PairingSession s) {
    _pairings[s.id] = s;
    if (!_disposed) _pairingCtl.add(s);
    return s;
  }

  PairingSession _begin(PairingMethod method, PairingStage stage) {
    if (_confirming != null) throw const ConduitFailure(FailureCode.conflict, 'Another pairing is being saved.');
    for (final s in [..._pairings.values]) {
      // One attempt at a time, like in Rust.
      if (!s.isFinished) _end(s, PairingStage.cancelled, FailureCode.cancelled);
    }
    _pairings.clear();
    return _put(PairingSession(
      // The time keeps ids apart from those of an earlier run (hot restart keeps the Rust side).
      id: 'pair-${_now().microsecondsSinceEpoch}-${++_pairingCount}',
      method: method,
      stage: stage,
      expiresAt: _now().add(_window),
    ));
  }

  PairingSession _end(PairingSession s, PairingStage stage, FailureCode code) {
    pair.cancelPairing(id: s.id);
    return _put(s.copyWith(stage: stage, failure: code));
  }

  PairingSession _live(String id) {
    final s = _pairings[id];
    if (s == null) throw const ConduitFailure.notFound();
    if (s.isFinished) throw ConduitFailure(s.stage == PairingStage.expired ? FailureCode.pairingTimeout : FailureCode.conflict, 'This pairing has ended.');
    return s;
  }

  /// Runs the exchange with the phone; ends in confirmSas, or in how it failed. Never throws.
  Future<PairingSession> _exchange(PairingSession s, Future<rust.HeldPairing> Function() run) async {
    try {
      final held = await run();
      final now = _pairings[s.id] ?? s;
      if (now.isFinished) return now;
      return _put(PairingSession(id: s.id, method: s.method, stage: PairingStage.confirmSas, sas: held.sasCode, phoneLabel: held.deviceName, expiresAt: _now().add(_window)));
    } on rust.BridgeError catch (e) {
      return _failed(s, e);
    }
  }

  PairingSession _failed(PairingSession s, rust.BridgeError e) {
    final now = _pairings[s.id] ?? s;
    if (now.isFinished) return now;
    final code = _pairingFailure(e);
    return _end(now, switch (code) { FailureCode.pairingTimeout => PairingStage.expired, FailureCode.cancelled => PairingStage.cancelled, _ => PairingStage.failed }, code);
  }

  @override
  Future<PairingSession> startCodePairing() async => _begin(PairingMethod.code, PairingStage.awaitingCode);

  @override
  Future<PairingLinkInfo> readPairingLink(String link) async {
    try {
      final info = pair.parsePairingCode(code: link.trim());
      return PairingLinkInfo(phoneLabel: info.deviceName, overUsb: info.overUsb);
    } on rust.BridgeError {
      throw const ConduitFailure(FailureCode.invalidArgument, 'That is not a Conduit pairing link.');
    }
  }

  @override
  Future<PairingSession> submitPairingCode(String sessionId, String code) async {
    final s = _live(sessionId);
    if (s.stage != PairingStage.awaitingCode) throw const ConduitFailure(FailureCode.conflict, 'This pairing already has a link.');
    final info = await readPairingLink(code);
    final now = _put(_live(sessionId).copyWith(stage: PairingStage.awaitingPhone, phoneLabel: info.phoneLabel));
    return _exchange(now, () => pair.beginLinkPairing(id: s.id, code: code.trim()));
  }

  @override
  Future<PairingSession> startQrPairing() async {
    final networks = pair.pairingNetworks();
    if (networks.isEmpty) throw const ConduitFailure(FailureCode.phoneOffline, 'This PC is not on a local network.');
    final s = _begin(PairingMethod.qr, PairingStage.starting);
    final String uri;
    try {
      uri = await pair.startQrPairing(id: s.id, bindIp: networks.first.ip);
    } on rust.BridgeError catch (e) {
      _failed(s, e);
      throw _failure(e);
    }
    if (_pairings[s.id]?.isFinished ?? true) return _pairings[s.id] ?? s.copyWith(stage: PairingStage.cancelled);
    final shown = _put(PairingSession(id: s.id, method: s.method, stage: PairingStage.awaitingPhone, qrPayload: uri, expiresAt: _now().add(_window)));
    unawaited(_exchange(shown, () => pair.awaitQrPairing(id: s.id)));
    return shown;
  }

  @override
  Future<PairingSession> confirmPairing(String sessionId) async {
    final s = _live(sessionId);
    if (s.stage != PairingStage.confirmSas || _confirming != null) throw const ConduitFailure(FailureCode.conflict, 'There is no security code to confirm.');
    _confirming = sessionId;
    try {
      await pair.confirmPairing(id: sessionId);
    } on rust.BridgeError catch (e) {
      return _failed(s, e);
    } finally {
      _confirming = null;
    }
    final done = _put(s.copyWith(stage: PairingStage.paired));
    await _quietly(_offerSub?.cancel);
    _offerSub = null;
    await _quietly(usb.stopUsbOffers);
    try {
      await _publishRoster();
    } on ConduitFailure {
      // It is paired; the next look at the roster finds it.
    }
    await _attach();
    return done;
  }

  @override
  Future<void> cancelPairing(String sessionId) async {
    final s = _pairings[sessionId];
    if (s == null || s.isFinished || _confirming == sessionId) return;
    _end(s, PairingStage.cancelled, FailureCode.cancelled);
  }

  /// Phones plugged in while none is paired. Rust stays silent while USB pairing is switched off.
  void _watchOffers() {
    if (_disposed || !usb.usbPairingEnabled()) return;
    unawaited(_offerSub?.cancel());
    _offerSub = usb.watchUsbOffers().listen((o) {
      if (!_disposed) _offersCtl.add(UsbPairOffer(offerId: o.id, deviceLabel: o.model, sas: '', expiresAt: _now().add(_window)));
    }, onError: (Object _) {});
  }

  @override
  Stream<UsbPairOffer> get usbPairOffers => _offersCtl.stream;

  @override
  Future<PairingSession> startUsbPairing(String offerId) async {
    final s = _begin(PairingMethod.usbZeroClick, PairingStage.awaitingPhone);
    return _exchange(s, () => pair.beginUsbPairing(id: s.id, offerId: offerId));
  }

  /// Nothing was exchanged for an offer, so there is nothing to undo.
  @override
  Future<void> declineUsbPair(String offerId) async {}

  // D14: settings ---------------------------------------------------------------------------------------

  Map<String, Object?> _stored() {
    try {
      final v = jsonDecode(prefs.loadPrefs());
      if (v is Map<String, Object?>) return v;
    } on FormatException {
      // Starts over with the defaults.
    }
    return {};
  }

  @override
  Stream<AppSettings> get settingsStream => _settingsCtl.stream;

  @override
  Future<AppSettings> getSettings() async => _settings;

  @override
  Future<AppSettings> updateSettings(SettingsPatch patch) => _saveSettings(_settings.apply(patch));

  @override
  Future<void> resetSettings() => _saveSettings(AppSettings(activePhoneId: _settings.activePhoneId, onboardingDone: _settings.onboardingDone));

  Future<AppSettings> _saveSettings(AppSettings next) => _call(() async {
        final was = _settings.connection;
        _settings = next;
        if (!_disposed) _settingsCtl.add(next);
        final c = next.connection;
        if (client.hasClient()) {
          if (c.transportMode != was.transportMode) await _quietly(() => sys.setTransportMode(mode: _rustMode(c.transportMode)));
          if (c.hideSensitiveApps != was.hideSensitiveApps) await _quietly(() => notifications.setHideSensitiveApps(enabled: c.hideSensitiveApps));
          if (c.useNetworkCable != was.useNetworkCable || c.cableInterfaceIndex != was.cableInterfaceIndex) {
            await _quietly(() => sys.setCableInterface(index: c.useNetworkCable ? c.cableInterfaceIndex : null));
          }
        }
        await prefs.savePrefs(json: jsonEncode({..._stored(), _settingsKey: settingsToJson(_settings)}));
        return next;
      });

  // Errors ----------------------------------------------------------------------------------------------

  static Future<T> _call<T>(Future<T> Function() run) async {
    try {
      return await run();
    } on rust.BridgeError catch (e) {
      throw _failure(e);
    }
  }

  /// For what is best effort: the client may just have gone away.
  static Future<void> _quietly(Future<void>? Function()? run) async {
    try {
      await run?.call();
    } on rust.BridgeError {
      // Applied again with the next client.
    }
  }

  static FailureCode _pairingFailure(rust.BridgeError e) => switch (e.kind) {
        rust.ErrorKind.timeout => FailureCode.pairingTimeout,
        rust.ErrorKind.transport || rust.ErrorKind.remote || rust.ErrorKind.notConnected => FailureCode.pairingFailed,
        // No phone on the cable, or none with Conduit.
        rust.ErrorKind.notFound => FailureCode.phoneOffline,
        _ => _failure(e).code,
      };

  /// The Rust text stays behind (it may name files); the code and our own words go on.
  static ConduitFailure _failure(rust.BridgeError e) => switch (e.kind) {
        rust.ErrorKind.noClient => const ConduitFailure.notPaired(),
        rust.ErrorKind.notConnected || rust.ErrorKind.transport => const ConduitFailure.phoneOffline(),
        rust.ErrorKind.invalidArgument => const ConduitFailure.invalidArgument(),
        rust.ErrorKind.notFound => const ConduitFailure.notFound(),
        rust.ErrorKind.cancelled => const ConduitFailure.cancelled(),
        rust.ErrorKind.timeout => const ConduitFailure(FailureCode.timeout, 'The phone did not answer in time.'),
        rust.ErrorKind.permissionDenied || rust.ErrorKind.phoneRefused => const ConduitFailure(FailureCode.permissionDenied, 'The phone did not allow it.'),
        rust.ErrorKind.phoneBusy => const ConduitFailure(FailureCode.phoneBusy, 'The phone is busy.'),
        rust.ErrorKind.conflict => const ConduitFailure(FailureCode.conflict, 'That conflicts with something.'),
        rust.ErrorKind.adbMissing => const ConduitFailure(FailureCode.adbNotFound, 'adb was not found.'),
        rust.ErrorKind.oldPhoneApp => const ConduitFailure(FailureCode.unsupported, 'The Conduit app on the phone is too old.'),
        rust.ErrorKind.notSavedHere => const ConduitFailure(FailureCode.hostUnavailable, 'This PC could not save the pairing.'),
        _ => const ConduitFailure.internal(),
      };
}
