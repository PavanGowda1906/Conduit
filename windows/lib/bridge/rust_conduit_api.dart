// ConduitApi on the Rust core (Track A). Here: D1 lifecycle, D2 session, D3 phones, pairing and Bluetooth, D14
// settings and checks. D4 to D12 and the rest of D14 are in the rust_api_*.dart parts. Everything else still answers notSupported
// (UnwiredConduitApi). This library is the only one, with rust_bridge.dart, that may import generated code.
//
// Pairing links, QR payloads and security codes pass through here and are never logged or stored.

import 'dart:async';
import 'dart:convert';
import 'dart:io' show File, FileSystemEntity, FileSystemException, Platform;
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:crypto/crypto.dart' show sha256;
import 'package:file_selector/file_selector.dart';
import 'package:flutter/foundation.dart' show listEquals, mustCallSuper;

import '../app/windows_safety.dart' show windowsSafeFileName;
import '../design/look.dart' show paletteFor;
import '../src/rust/api/adb_bridge.dart' as bridge;
import '../src/rust/api/apps.dart' as apps_api;
import '../src/rust/api/client.dart' as client;
import '../src/rust/api/device.dart' as device;
import '../src/rust/api/discovery.dart' as discovery;
import '../src/rust/api/files.dart' as files;
import '../src/rust/api/handoff.dart' as handoff;
import '../src/rust/api/incoming.dart' as incoming;
import '../src/rust/api/mirror.dart' as mirror_api;
import '../src/rust/api/notifications.dart' as notifications;
import '../src/rust/api/pairing.dart' as pair;
import '../src/rust/api/pc_clipboard.dart' as pc;
import '../src/rust/api/pc_mode.dart' as pc_api;
import '../src/rust/api/phone_apps.dart' as phone_apps;
import '../src/rust/api/platform.dart' as platform;
import '../src/rust/api/prefs.dart' as prefs;
import '../src/rust/api/remote_pc.dart' as remote;
import '../src/rust/api/shell.dart' as shell;
import '../src/rust/api/system.dart' as sys;
import '../src/rust/api/types.dart' as rust;
import '../src/rust/api/usb_offers.dart' as usb;
import '../src/rust/frb_generated.dart';
import 'conduit_api.dart';
import 'settings_json.dart';
import 'unwired_conduit_api.dart';

part 'rust_api_alerts.dart';
part 'rust_api_apps.dart';
part 'rust_api_clipboard.dart';
part 'rust_api_files.dart';
part 'rust_api_incoming.dart';
part 'rust_api_media.dart';
part 'rust_api_mirror.dart';
part 'rust_api_pc_mode.dart';
part 'rust_api_remote_pc.dart';
part 'rust_api_shared.dart';
part 'rust_api_shell.dart';
part 'rust_api_windows.dart';

const companionPackageName = 'com.conduit.companion';

/// Keep in step with `version:` in pubspec.yaml (test/bridge/rust_conduit_api_test.dart checks it).
/// scripts/build-windows.ps1 -Version stamps another one.
const appVersionName = String.fromEnvironment('CONDUIT_VERSION', defaultValue: '2026.12.6');
const appBuildNumber = 1;

class RustConduitApi extends _Shared with _Alerts, _Media, _Shell, _Mirror, _PcMode, _RemotePc, _Clipboard, _Files, _Windows, _Apps, _Sharing {
  /// The Rust library must be loaded already; the app uses [create].
  RustConduitApi.loaded({DateTime Function()? now, this.launchArguments = const []}) : _clock = now ?? (() => DateTime.now().toUtc());

  /// From the command line: a task of the jump list, files of "Send to".
  final List<String> launchArguments;

  /// Loads the Rust library. Throws [ConduitFailure] when it is missing or does not fit this build. Can be
  /// called again after a failure ("Try again" on the start screen).
  static Future<RustConduitApi> create({List<String> launchArguments = const []}) async {
    try {
      if (!RustLib.instance.initialized) await RustLib.init();
    } catch (_) {
      // The error names files in the user's folder: it is not passed on.
      throw const ConduitFailure(FailureCode.hostUnavailable, 'Conduit could not load its core library.', detail: 'rust library');
    }
    return RustConduitApi.loaded(launchArguments: launchArguments);
  }

  final DateTime Function() _clock;

  @override
  DateTime _now() => _clock();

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
  final _problemsOut = _Out<Problem>();
  final _bleOut = _Out<BleStatus>();

  // Without a snapshot in the contract.
  final _usbOut = _Latest<UsbPresence>();
  final _addressesOut = _Latest<List<LanEndpoint>>();
  final _usbFeed = _Feed<bool>();
  final _foundFeed = _Feed<discovery.DiscoveryInfo>();
  discovery.DiscoveryInfo? _found;
  final Map<String, Problem> _problemsSeen = {};
  sys.Problem? _lastProblem;

  StreamSubscription<client.SessionInfo>? _sessionSub;
  StreamSubscription<rust.UsbOffer>? _offerSub;
  Future<HostCapabilities>? _initialized;
  @override
  bool _disposed = false;

  /// Whose content is in memory.
  PhoneId? _contentOf;
  int _sequence = 0;
  int _pairingCount = 0;

  @override
  PhoneId? get _phoneId => _roster.activePhoneId;
  @override
  bool get _online => _session.isOnline;
  @override
  bool get _onCable => _session.route == ConnectionRoute.usb;
  @override
  String _appName(String package) => _appList.where((a) => a.package == package && a.label.isNotEmpty).firstOrNull?.label ?? package;
  @override
  String get _phoneLabel => _roster.phones.where((p) => p.isActive).firstOrNull?.label ?? 'Phone';
  @override
  int _nextSequence() => ++_sequence;

  @override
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
    await _startShell();
    _launchedWith(launchArguments);
    _capabilities = _hostCapabilities(const discovery.BleRadio(present: true, on_: true), _shellRuns);
    try {
      // Windows mostly answers at once; bleStatus() says it later if not.
      _capabilities = _hostCapabilities(await discovery.bleRadio().timeout(const Duration(milliseconds: 200)), _shellRuns);
    } on TimeoutException {
      // As above.
    } on rust.BridgeError {
      // As above.
    }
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
    await _endMirrors();
    _closed();
    await _stopShell();
    _usbFeed.stop();
    _foundFeed.stop();
    _problemsOut.close();
    _bleOut.close();
    _usbOut.close();
    _addressesOut.close();
    unawaited(_sessionSub?.cancel());
    unawaited(_offerSub?.cancel());
    // What the phone put on the clipboard does not outlive the app.
    await _quietly(pc.pcClipClearIfOurs);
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
  HostCapabilities _capabilities = _hostCapabilities(const discovery.BleRadio(present: true, on_: true), false);

  static HostCapabilities _hostCapabilities(discovery.BleRadio ble, bool shell) {
    final build = Platform.isWindows ? windowsBuildOf(Platform.operatingSystemVersion) : 0;
    final is11 = build >= 22000;
    return HostCapabilities(
      windowsMajor: is11 ? 11 : 10,
      windowsBuild: build,
      isWindows11: is11,
      supportLevel: is11 ? SupportLevel.primary : SupportLevel.bestEffort,
      bleAvailable: ble.present,
      bleAdapterName: ble.name,
      systemToastAvailable: shell,
      smtcAvailable: shell,
    );
  }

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
    if (_session.isOnline == was.isOnline) return;
    _session.isOnline ? _wentOnline() : _wentOffline();
  }

  /// Nothing of a phone that is no longer in use stays in memory.
  void _forgetContent() {
    _contentOf = null;
    _cleared();
    _usbFeed.stop();
    _foundFeed.stop();
    _found = null;
    _addressesOut.add(const []);
    _usbOut.add(UsbPresence(attached: false, companionPresent: false, changedAt: _now()));
  }

  /// Listens to the client Rust just created and gives it the saved settings.
  Future<void> _attach() async {
    if (_disposed) return;
    if (_contentOf != null && _contentOf != _phoneId) {
      _setSession(phase: SessionPhase.idle, route: ConnectionRoute.disconnected);
      _forgetContent();
    }
    _contentOf = _phoneId;
    unawaited(_sessionSub?.cancel());
    _sessionSub = client.watchSession().listen((s) => unawaited(_onSession(s)), onError: (Object _) {});
    final c = _settings.connection;
    await _quietly(() => sys.setTransportMode(mode: _rustMode(c.transportMode)));
    await _quietly(() => notifications.setHideSensitiveApps(enabled: c.hideSensitiveApps));
    await _quietly(() => sys.setCableInterface(index: c.useNetworkCable ? c.cableInterfaceIndex : null));
    if (_disposed) return;
    _attached();
    _usbFeed.listen(client.watchUsbPresence, (there) => _usbOut.add(UsbPresence(attached: there, companionPresent: there, changedAt: _now())));
    await _quietly(discovery.startDiscovery);
    if (!_disposed) _foundFeed.listen(discovery.watchDiscovery, _onFound);
  }

  @override
  Stream<UsbPresence> get usbPresence => _usbOut.stream;

  @override
  Stream<List<LanEndpoint>> get lanEndpoints => _addressesOut.stream;

  /// Tried before the found ones until the app closes. All on one port.
  @override
  Future<void> setLanEndpoints(List<LanEndpoint> endpoints) => _call(() async {
        final ports = {for (final e in endpoints) e.port};
        if (ports.length > 1) throw const ConduitFailure.invalidArgument();
        await discovery.setManualAddresses(addresses: [for (final e in endpoints) e.host], port: ports.firstOrNull ?? 27777);
      });

  void _onFound(discovery.DiscoveryInfo d) {
    if (_disposed) return;
    final was = _found;
    _found = d;
    final list = [
      for (final a in d.addresses)
        LanEndpoint(
          host: a.host,
          port: a.port,
          source: switch (a.by) {
            discovery.FoundBy.mdns => LanSource.mdns,
            // The last known address came from the phone too.
            discovery.FoundBy.reported || discovery.FoundBy.lastKnown => LanSource.sysLan,
            discovery.FoundBy.gateway || discovery.FoundBy.behindRouter => LanSource.gateway,
            discovery.FoundBy.bluetooth => LanSource.ble,
            discovery.FoundBy.manual => LanSource.manual,
          },
        ),
    ];
    _addressesOut.add(list);
    if (was?.bleFinding != d.bleFinding || was?.bleResult != d.bleResult) {
      unawaited(() async {
        final s = await bleStatus();
        _bleOut.add(s);
      }());
    }
  }

  // D3: Bluetooth. Only when the user asks: a radio that always searches makes headphones stutter.

  @override
  Stream<BleStatus> get ble => _bleOut.stream;

  @override
  Future<BleStatus> bleStatus() async {
    var radio = const discovery.BleRadio(present: false, on_: false);
    await _quietly(() async => radio = await discovery.bleRadio());
    return BleStatus(
      available: radio.present,
      finding: _found?.bleFinding ?? false,
      adapterName: radio.name,
      lastResult: switch (_found?.bleResult) {
        null => null,
        discovery.BleResult.found => 'found',
        discovery.BleResult.silent => 'noPhoneNearby',
        // The text for it asks to switch Bluetooth on.
        discovery.BleResult.noRadio => radio.present ? 'noPhoneNearby' : 'noAdapter',
      },
    );
  }

  @override
  Future<void> startBleFind() => _call(() => discovery.setBleFind(on_: true));

  @override
  Future<void> stopBleFind() => _call(() => discovery.setBleFind(on_: false));

  Future<void> _onSession(client.SessionInfo s) async {
    _noteProblem(s.problem?.problem);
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

  @override
  Stream<Problem> get problems => _problemsOut.stream;

  void _noteProblem(sys.Problem? p) {
    final was = _lastProblem;
    _lastProblem = p;
    if (p == null || p == was) return;
    final (severity, message) = switch (p) {
      sys.Problem.localNetworkBlocked => (ProblemSeverity.warn, 'Windows or a firewall blocks the local network.'),
      sys.Problem.noLanAddress => (ProblemSeverity.info, 'The phone was not found on this network.'),
      sys.Problem.phoneUnreachable => (ProblemSeverity.info, 'The phone did not answer on the network.'),
      sys.Problem.connectionRefused => (ProblemSeverity.warn, 'The phone is there, but Conduit on it does not listen. Turn on Wireless Mode there.'),
      sys.Problem.authRejected => (ProblemSeverity.error, 'The phone no longer knows this PC. Pair it again.'),
      sys.Problem.usbUnavailable => (ProblemSeverity.info, 'The phone is not reachable over USB.'),
      sys.Problem.pausedOnPhone => (ProblemSeverity.info, 'This PC was disconnected on the phone.'),
      sys.Problem.turnedOffOnPhone => (ProblemSeverity.info, 'Conduit is turned off on the phone.'),
      sys.Problem.other => (ProblemSeverity.warn, 'The phone does not accept the connection. If you unpaired this PC there, forget the phone here and pair again.'),
    };
    final id = 'connection.${p.name}';
    final next = Problem(id: id, severity: severity, message: message, since: _now(), count: (_problemsSeen[id]?.count ?? 0) + 1);
    _problemsSeen[id] = next;
    _problemsOut.add(next);
  }

  @override
  Future<DiagnosticsReport> runDiagnostics() async {
    sys.Permissions? p;
    if (_online) await _quietly(() async => p = await sys.getPermissions());
    final here = await _call(platform.pcChecks);
    CheckStatus status(bool? ok) => ok == null ? CheckStatus.skipped : (ok ? CheckStatus.ok : CheckStatus.fail);
    return DiagnosticsReport(generatedAt: _now(), appInfo: await appInfo(), capabilities: _capabilities, checks: [
      DiagnosticCheck(id: 'connection', label: 'Connection to the phone', status: _online ? CheckStatus.ok : CheckStatus.warn),
      DiagnosticCheck(id: 'notificationAccess', label: 'Notification access', status: status(p?.notificationListenerGranted), fixHint: p?.notificationListenerGranted == false ? 'Phone > Settings > Notification access > Conduit.' : null),
      DiagnosticCheck(id: 'allFilesAccess', label: 'All Files Access', status: status(p?.allFilesAccess), fixHint: p?.allFilesAccess == false ? 'Phone > Settings > Apps > Conduit > All files access.' : null),
      for (final c in here)
        DiagnosticCheck(
          id: c.id,
          label: c.label,
          status: switch (c.state) { platform.PcCheckState.ok => CheckStatus.ok, platform.PcCheckState.warn => CheckStatus.warn, platform.PcCheckState.fail => CheckStatus.fail },
          safeDetail: c.detail,
          fixHint: c.state == platform.PcCheckState.fail && (c.id == 'adb' || c.id == 'scrcpy') ? 'Reinstall Conduit; it brings its own ${c.label}.' : null,
        ),
    ]);
  }

  /// Made from words and numbers of our own: no name of a phone or network, no address, serial or path.
  @override
  Future<String> diagnosticsText() async {
    final r = await runDiagnostics();
    final a = r.appInfo;
    final c = r.capabilities;
    final s = await sessionSnapshot();
    return [
      'Conduit for Windows ${a.appVersion} (${a.buildNumber}), core ${a.coreVersion}',
      'Windows ${c.windowsMajor}, build ${c.windowsBuild}',
      'Connection: ${s.phase.name}, ${s.route.name}${s.lastError == null ? '' : ', last problem ${s.lastError!.name}'}',
      for (final k in r.checks) '${k.label}: ${k.status.name}${k.safeDetail == null ? '' : ' (${k.safeDetail})'}',
    ].join('\n');
  }

  static FailureCode? _problem(sys.Problem? p) => switch (p) {
        null => null,
        sys.Problem.authRejected => FailureCode.notPaired,
        sys.Problem.pausedOnPhone || sys.Problem.turnedOffOnPhone => FailureCode.permissionDenied,
        sys.Problem.other => FailureCode.connectionFailed,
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
        await _helloGuard('Forget a phone');
        await pair.forgetPhone(id: phoneId);
        await _publishRoster();
        if (client.hasClient()) return;
        unawaited(_sessionSub?.cancel());
        _sessionSub = null;
        _setSession(phase: SessionPhase.idle, route: ConnectionRoute.disconnected);
        _forgetContent();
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
    // Never awaited: cancelling a stream from Rust completes only with its next event, or when Rust ends it.
    unawaited(_offerSub?.cancel());
    _offerSub = null;
    _offer = null;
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
    _offer = null;
    _offerSub = usb.watchUsbOffers().listen((o) {
      if (_disposed) return;
      _offer = o;
      _offersCtl.add(_shownOffer(o));
    }, onError: (Object _) {});
  }

  /// The phone on offer that nobody answered yet. It is mostly found before the page that asks is there (the phone was
  /// plugged in already, or the first-run setup is open).
  rust.UsbOffer? _offer;

  /// The time to answer starts when it is shown.
  UsbPairOffer _shownOffer(rust.UsbOffer o) => UsbPairOffer(offerId: o.id, deviceLabel: o.model, sas: '', expiresAt: _now().add(_window));

  void _answered(String offerId) {
    if (_offer?.id == offerId) _offer = null;
  }

  @override
  late final Stream<UsbPairOffer> usbPairOffers = Stream.multi((c) {
    if (_offer case final o?) c.add(_shownOffer(o));
    final sub = _offersCtl.stream.listen(c.add, onDone: c.close);
    c.onCancel = sub.cancel;
  }, isBroadcast: true);

  @override
  Future<PairingSession> startUsbPairing(String offerId) async {
    _answered(offerId);
    final s = _begin(PairingMethod.usbZeroClick, PairingStage.awaitingPhone);
    return _exchange(s, () => pair.beginUsbPairing(id: s.id, offerId: offerId));
  }

  /// Nothing was exchanged for an offer, so there is nothing to undo.
  @override
  Future<void> declineUsbPair(String offerId) async => _answered(offerId);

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
  Future<AppSettings> updateSettings(SettingsPatch patch) async {
    final next = _settings.apply(patch);
    // Only setVaultLockEnabled changes this one: it asks Windows Hello first.
    if (next.advanced.vaultLockEnabled != _settings.advanced.vaultLockEnabled) throw const ConduitFailure(FailureCode.permissionDenied, 'Windows Hello has to confirm this.');
    return _saveSettings(next);
  }

  @override
  Future<void> resetSettings() => _saveSettings(AppSettings(activePhoneId: _settings.activePhoneId, onboardingDone: _settings.onboardingDone, advanced: AdvancedSettings(vaultLockEnabled: _settings.advanced.vaultLockEnabled)));

  @override
  Future<AppSettings> _saveSettings(AppSettings next) => _call(() async {
        final before = _settings;
        final was = before.connection;
        _settings = next;
        if (!_disposed) _settingsCtl.add(next);
        _settingsChanged(before);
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

  static FailureCode _pairingFailure(rust.BridgeError e) => switch (e.kind) {
        rust.ErrorKind.timeout => FailureCode.pairingTimeout,
        rust.ErrorKind.transport || rust.ErrorKind.remote || rust.ErrorKind.notConnected => FailureCode.pairingFailed,
        // No phone on the cable, or none with Conduit.
        rust.ErrorKind.notFound => FailureCode.phoneOffline,
        _ => _failure(e).code,
      };
}
