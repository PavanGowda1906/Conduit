// FakeConduitApi: the whole Bridge Contract in memory, for demo mode (--dart-define=CONDUIT_FAKE=<scenario>)
// and tests. No Rust, no phone, no network, no disk. Never prints or logs anything.
//
// Time is the fake's own clock. Tests drive it with advance(); demo mode passes realTimers: true and a
// periodic timer advances it. Ordering: subscribe to a stream, then read its snapshot; streams never replay,
// and every emitted value has a larger `sequence` than the snapshot it follows.

import 'dart:async';
import 'dart:typed_data';

import 'conduit_api.dart';
import 'fake_scenarios.dart';

class FakeConduitApi implements ConduitApi {
  FakeConduitApi({String scenario = 'demo', DateTime? now, bool realTimers = false})
      : scenarioName = scenario,
        _now = (now ?? DateTime.utc(2026, 12, 31, 9)).toUtc() {
    _w = buildScenario(scenario, _now);
    _settings = _w.settings;
    for (final t in _w.timeline) {
      _schedule(t.after, () => _runTimeline(t.action));
    }
    if (_w.transfers.any((t) => t.state == TransferState.running)) _tickTransfers();
    if (realTimers) {
      _ticker = Timer.periodic(const Duration(milliseconds: 100), (_) => advance(const Duration(milliseconds: 100)));
    }
  }

  final String scenarioName;
  late final FakeWorld _w;
  late AppSettings _settings;
  DateTime _now;
  Timer? _ticker;
  bool _disposed = false;
  int _seq = 100;
  int _ids = 0;

  // ---- test controls -------------------------------------------------------------------------------

  /// The fake's current time.
  DateTime get now => _now;

  final List<_Task> _tasks = [];

  /// Moves the clock forward and runs every scheduled task that falls due, in time order.
  void advance(Duration d) {
    final until = _now.add(d);
    while (true) {
      _tasks.sort((a, b) {
        final c = a.due.compareTo(b.due);
        return c != 0 ? c : a.order.compareTo(b.order);
      });
      if (_tasks.isEmpty || _tasks.first.due.isAfter(until)) break;
      final t = _tasks.removeAt(0);
      _now = t.due;
      t.run();
    }
    _now = until;
  }

  final Map<String, ConduitFailure> _nextFailures = {};

  /// The next call to [method] throws a [ConduitFailure] with [code].
  void failNext(String method, FailureCode code, {String? message}) => _nextFailures[method] = ConduitFailure(code, message ?? _defaultMessage(code));

  /// Every call to [method] throws [code] from now on (B9 failure matrix; errorScan uses the same table).
  void failAlways(String method, FailureCode code) => _w.failures[method] = code;

  /// Overlays shown through D5, in order (the fake renders nothing).
  List<OverlaySpec> get presentedOverlays => List<OverlaySpec>.unmodifiable(_overlaysShown);
  final List<OverlaySpec> _overlaysShown = [];

  /// Overlays currently visible.
  Map<String, OverlaySpec> get visibleOverlays => Map.unmodifiable(_visibleOverlays);
  final Map<String, OverlaySpec> _visibleOverlays = {};

  /// Names of contract members called, in order. Names only, never arguments.
  List<String> get calls => List<String>.unmodifiable(_calls);
  final List<String> _calls = [];

  /// Last ShellConfig sent with configureShell.
  ShellConfig? lastShellConfig;

  /// Generic toasts requested (the kind only).
  final List<GenericToastKind> genericToasts = [];

  /// URIs opened with openExternalUri / sent with sendUriToPhone.
  final List<Uri> openedUris = [];
  final List<Uri> sentUris = [];

  /// What the next file dialog returns. null = the user cancelled.
  String? nextPickedFile = r'C:\Demo\Downloads\sample.apk';
  List<String> nextPickedFiles = const [r'C:\Demo\Documents\slides.pdf', r'C:\Demo\Pictures\photo.jpg'];
  String? nextPickedFolder = r'C:\Demo\Downloads';

  /// The link the fake phone gives for "Pair with a code" (not a real one: the core would refuse it).
  static const pairingLink = 'conduit://pair?demo=1';

  /// Simulates a click on an overlay action button.
  void simulateOverlayAction(String overlayId, String actionId) => _emit(_overlayActions, OverlayAction(overlayId: overlayId, actionId: actionId, timestamp: _now));

  /// Simulates tray, hotkey, jump list, second-instance and deep-link events.
  void simulateShellEvent(ShellEvent e) => _emit(_shellEvents, e);

  /// Pushes a new phone alert (fixture data only).
  void pushAlert(AlertItem item) {
    _w.alerts = [item, ..._w.alerts];
    _emitAlerts();
  }

  /// Starts a ringing call.
  void simulateIncomingCall() => _setCall(CallPhase.ringing);

  /// Changes the Windows focus state (Focus Assist, presentation, ...).
  void simulateFocus(FocusMode mode) {
    _w.focus = FocusState(mode: mode);
    _emit(_focus, _w.focus);
  }

  /// Simulates sleep / resume and battery changes.
  void simulatePower({bool? suspended, bool? onBattery, int? batteryPercent}) {
    _w.power = PowerState(
      suspended: suspended ?? _w.power.suspended,
      onBattery: onBattery ?? _w.power.onBattery,
      batteryPercent: batteryPercent ?? _w.power.batteryPercent,
      keepAwakeHeld: _w.power.keepAwakeHeld,
      changedAt: _now,
    );
    _emit(_power, _w.power);
  }

  /// Simulates Explorer "Send to phone" handing files over.
  void simulateIncomingShellFiles(List<String> paths) => _emit(_shellFiles, IncomingShellFiles(id: _id('shell'), paths: paths, receivedAt: _now));

  /// Simulates a handoff from the phone.
  void simulateHandoff(HandoffKind kind, {String? title, String? url}) =>
      _emit(_handoff, HandoffRequest(id: _id('handoff'), phoneId: _w.activePhoneId ?? demoPhoneId, kind: kind, title: title, url: url, receivedAt: _now));

  /// Simulates a share from the phone.
  void simulateShare(ShareKind kind, {String? preview}) => _emit(_shares, IncomingShare(id: _id('share'), kind: kind, preview: preview, receivedAt: _now));

  // ---- streams -----------------------------------------------------------------------------------------

  final _session = StreamController<SessionSnapshot>.broadcast();
  final _usbPresence = StreamController<UsbPresence>.broadcast();
  final _lanEndpoints = StreamController<List<LanEndpoint>>.broadcast();
  final _phones = StreamController<PhoneRoster>.broadcast();
  final _pairing = StreamController<PairingSession>.broadcast();
  final _usbOffers = StreamController<UsbPairOffer>.broadcast();
  final _ble = StreamController<BleStatus>.broadcast();
  final _alerts = StreamController<AlertSnapshot>.broadcast();
  final _call = StreamController<CallState>.broadcast();
  final _overlayActions = StreamController<OverlayAction>.broadcast();
  final _clipboard = StreamController<ClipboardStatus>.broadcast();
  final _telemetry = StreamController<Telemetry>.broadcast();
  final _nowPlaying = StreamController<NowPlaying>.broadcast();
  final _transfers = StreamController<List<TransferInfo>>.broadcast();
  final _apps = StreamController<List<AppEntry>>.broadcast();
  final _appOps = StreamController<AppOperation>.broadcast();
  final _handoff = StreamController<HandoffRequest>.broadcast();
  final _shares = StreamController<IncomingShare>.broadcast();
  final _mirror = StreamController<MirrorState>.broadcast();
  final _camera = StreamController<MirrorState>.broadcast();
  final _wireless = StreamController<WirelessScrcpyStatus>.broadcast();
  final _pcMode = StreamController<PcModeState>.broadcast();
  final _appWindows = StreamController<List<AppWindowInfo>>.broadcast();
  final _levels = StreamController<DeviceLevels>.broadcast();
  final _remotePc = StreamController<RemotePcState>.broadcast();
  final _surfaces = StreamController<List<SurfaceInfo>>.broadcast();
  final _frames = StreamController<SurfaceFrame>.broadcast();
  final _shellEvents = StreamController<ShellEvent>.broadcast();
  final _power = StreamController<PowerState>.broadcast();
  final _focus = StreamController<FocusState>.broadcast();
  final _settingsCtl = StreamController<AppSettings>.broadcast();
  final _problems = StreamController<Problem>.broadcast();
  final _shellFiles = StreamController<IncomingShellFiles>.broadcast();

  List<StreamController<Object?>> get _controllers => [
        _session, _usbPresence, _lanEndpoints, _phones, _pairing, _usbOffers, _ble, _alerts, _call, _overlayActions, //
        _clipboard, _telemetry, _nowPlaying, _transfers, _apps, _appOps, _handoff, _shares, _mirror, _camera, _wireless,
        _pcMode, _appWindows, _levels, _remotePc, _surfaces, _frames, _shellEvents, _power, _focus, _settingsCtl,
        _problems, _shellFiles,
      ];

  // ---- D1 ---------------------------------------------------------------------------------------------

  @override
  Future<HostCapabilities> initialize() async {
    _enter('initialize');
    for (final p in _w.problems) {
      _schedule(Duration.zero, () => _emit(_problems, p));
    }
    return _w.capabilities;
  }

  @override
  Future<void> dispose() async {
    if (_disposed) return;
    _disposed = true;
    _ticker?.cancel();
    _tasks.clear();
    for (final c in _controllers) {
      await c.close();
    }
  }

  @override
  Future<AppInfo> appInfo() async {
    _enter('appInfo');
    return AppInfo(appVersion: '2026.12.31-demo', buildNumber: 1, conduitApiVersion: conduitApiVersion, coreVersion: 'fake', scrcpyVersion: _w.scrcpy.version);
  }

  @override
  Future<HostCapabilities> capabilities() async {
    _enter('capabilities');
    return _w.capabilities;
  }

  // ---- D2 ---------------------------------------------------------------------------------------------

  @override
  Future<SessionSnapshot> sessionSnapshot() async {
    _enter('sessionSnapshot');
    return _w.session;
  }

  @override
  Stream<SessionSnapshot> get session => _session.stream;

  @override
  Stream<UsbPresence> get usbPresence => _usbPresence.stream;

  @override
  Future<void> connect() async {
    _enter('connect');
    if (_w.phones.isEmpty) throw const ConduitFailure.notPaired();
    if (_w.connected) return;
    _setSession(phase: SessionPhase.connecting, route: ConnectionRoute.searching);
    _schedule(const Duration(seconds: 1), () {
      final usb = _w.usb.attached;
      _setSession(phase: SessionPhase.connected, route: usb ? ConnectionRoute.usb : ConnectionRoute.wifiLan, clearError: true);
      _w.telemetry ??= Telemetry(batteryPercent: 76, charging: usb, network: PhoneNetwork.wifi, signal: 3, updatedAt: _now, sequence: _next());
      _w.nowPlaying ??= NowPlaying(updatedAt: _now, sequence: _next());
      if (_w.apps.isEmpty) _w.apps = demoApps;
      _emit(_telemetry, _w.telemetry!);
    });
  }

  @override
  Future<void> disconnect() async {
    _enter('disconnect');
    _setSession(phase: SessionPhase.idle, route: ConnectionRoute.disconnected);
  }

  @override
  Future<void> probeNow() async {
    _enter('probeNow');
  }

  @override
  Future<void> setRouteHold(bool hold) async {
    _enter('setRouteHold');
    if (hold) {
      _setSession(phase: SessionPhase.hold);
    } else if (_w.session.phase == SessionPhase.hold) {
      _setSession(phase: SessionPhase.connected);
    }
  }

  @override
  Future<void> setTransportMode(TransportMode mode) async {
    _enter('setTransportMode');
    _patchSettings(SettingsPatch(connection: ConnectionSettingsPatch(transportMode: mode)));
  }

  @override
  Future<void> setLanEndpoints(List<LanEndpoint> endpoints) async {
    _enter('setLanEndpoints');
    _w.lanEndpoints = List<LanEndpoint>.unmodifiable(endpoints);
    _emit(_lanEndpoints, _w.lanEndpoints);
  }

  @override
  Future<void> setCableInterface(int? interfaceIndex) async {
    _enter('setCableInterface');
    if (interfaceIndex != null && !_w.adapters.any((a) => a.index == interfaceIndex && a.isWired)) {
      throw const ConduitFailure(FailureCode.invalidArgument, 'That network adapter is not a connected cable.');
    }
    _patchSettings(SettingsPatch(
      connection: ConnectionSettingsPatch(useNetworkCable: interfaceIndex != null, cableInterfaceIndex: interfaceIndex, clearCableInterface: interfaceIndex == null),
    ));
  }

  @override
  Future<void> redialWhenIdle() async {
    _enter('redialWhenIdle');
  }

  @override
  Future<String?> lanLocalAddress() async {
    _enter('lanLocalAddress');
    return _w.lanLocalAddress;
  }

  @override
  Future<Duration?> ping() async {
    _enter('ping');
    if (!_w.connected) return null;
    return _w.session.route == ConnectionRoute.usb ? const Duration(milliseconds: 3) : const Duration(milliseconds: 11);
  }

  @override
  Future<void> setHideSensitiveApps(bool hide) async {
    _enter('setHideSensitiveApps');
    _patchSettings(SettingsPatch(connection: ConnectionSettingsPatch(hideSensitiveApps: hide)));
  }

  @override
  Future<List<NetworkAdapter>> networkAdapters() async {
    _enter('networkAdapters');
    return _w.adapters;
  }

  @override
  Stream<List<LanEndpoint>> get lanEndpoints => _lanEndpoints.stream;

  // ---- D3 ---------------------------------------------------------------------------------------------

  @override
  Future<PhoneRoster> phoneRoster() async {
    _enter('phoneRoster');
    return _roster();
  }

  @override
  Stream<PhoneRoster> get phones => _phones.stream;

  @override
  Future<void> setActivePhone(String phoneId) async {
    _enter('setActivePhone');
    if (!_w.phones.any((p) => p.id == phoneId)) throw const ConduitFailure(FailureCode.notFound, 'That phone is not paired.');
    if (_w.activePhoneId == phoneId) return;
    _w.activePhoneId = phoneId;
    _w.phones = [for (final p in _w.phones) p.copyWith(isActive: p.id == phoneId)];
    _patchSettings(SettingsPatch(activePhoneId: phoneId));
    _emit(_phones, _roster());
    // Disconnect the old phone, then connect the new one.
    _setSession(phase: SessionPhase.connecting, route: ConnectionRoute.searching, phoneId: phoneId);
    _schedule(const Duration(seconds: 1), () => _setSession(phase: SessionPhase.connected, route: ConnectionRoute.wifiLan, phoneId: phoneId));
  }

  @override
  Future<void> renamePhone(String phoneId, String label) async {
    _enter('renamePhone');
    final clean = label.trim();
    if (clean.isEmpty || clean.length > 64) throw const ConduitFailure.invalidArgument();
    if (!_w.phones.any((p) => p.id == phoneId)) throw const ConduitFailure.notFound();
    _w.phones = [for (final p in _w.phones) p.id == phoneId ? p.copyWith(label: clean) : p];
    _emit(_phones, _roster());
  }

  @override
  Future<void> forgetPhone(String phoneId) async {
    _enter('forgetPhone');
    if (!_w.phones.any((p) => p.id == phoneId)) throw const ConduitFailure.notFound();
    _removePhone(phoneId);
  }

  final Map<String, PairingSession> _pairings = {};

  @override
  Stream<PairingSession> get pairing => _pairing.stream;

  @override
  Future<PairingSession> startCodePairing() async {
    _enter('startCodePairing');
    final s = PairingSession(id: _id('pair'), method: PairingMethod.code, stage: PairingStage.awaitingCode, expiresAt: _now.add(const Duration(seconds: 120)));
    _startPairing(s);
    return s;
  }

  @override
  Future<PairingSession> submitPairingCode(String sessionId, String code) async {
    _enter('submitPairingCode');
    final s = _pairings[sessionId];
    if (s == null) throw const ConduitFailure.notFound();
    if (s.isFinished) throw ConduitFailure(s.stage == PairingStage.expired ? FailureCode.pairingTimeout : FailureCode.conflict, 'This pairing has ended.');
    if (s.stage != PairingStage.awaitingCode) throw const ConduitFailure(FailureCode.conflict, 'This pairing already has a link.');
    final link = _readLink(code);
    // Any other link is one the phone no longer accepts.
    if (code.trim() != pairingLink) {
      return _updatePairing(s.copyWith(stage: PairingStage.failed, failure: FailureCode.pairingFailed));
    }
    if (link.overUsb && !_w.usb.attached) return _updatePairing(s.copyWith(stage: PairingStage.failed, failure: FailureCode.phoneOffline));
    return _hold(s.copyWith(phoneLabel: link.phoneLabel));
  }

  @override
  Future<PairingLinkInfo> readPairingLink(String link) async {
    _enter('readPairingLink');
    return _readLink(link);
  }

  PairingLinkInfo _readLink(String link) {
    if (!link.trim().startsWith('conduit://pair?')) throw const ConduitFailure(FailureCode.invalidArgument, 'That is not a Conduit pairing link.');
    return const PairingLinkInfo(phoneLabel: 'Demo Phone', overUsb: true);
  }

  /// The phone answered: both sides wait for the user, for two minutes from now.
  PairingSession _hold(PairingSession s) {
    final held = PairingSession(id: s.id, method: s.method, stage: PairingStage.confirmSas, sas: '135 790', phoneLabel: s.phoneLabel, expiresAt: _now.add(const Duration(seconds: 120)));
    _expireLater(held);
    return _updatePairing(held);
  }

  @override
  Future<PairingSession> confirmPairing(String sessionId) async {
    _enter('confirmPairing');
    final s = _pairings[sessionId];
    if (s == null) throw const ConduitFailure.notFound();
    if (s.isFinished) throw ConduitFailure(s.stage == PairingStage.expired ? FailureCode.pairingTimeout : FailureCode.conflict, 'This pairing has ended.');
    if (s.stage != PairingStage.confirmSas) throw const ConduitFailure(FailureCode.conflict, 'There is no security code to confirm yet.');
    final done = _updatePairing(s.copyWith(stage: PairingStage.paired));
    _addPhone(s.phoneLabel ?? 'Demo Phone');
    return done;
  }

  @override
  Future<PairingSession> startQrPairing() async {
    _enter('startQrPairing');
    final s = PairingSession(
      id: _id('pair'),
      method: PairingMethod.qr,
      stage: PairingStage.awaitingPhone,
      qrPayload: 'conduit-pair:v3:demo-only-not-a-real-key',
      expiresAt: _now.add(const Duration(seconds: 120)),
    );
    _startPairing(s);
    // The fake phone scans the code after 5 s.
    _schedule(const Duration(seconds: 5), () {
      final cur = _pairings[s.id];
      if (cur != null && !cur.isFinished) _hold(cur.copyWith(phoneLabel: 'Demo Phone'));
    });
    return s;
  }

  @override
  Future<void> cancelPairing(String sessionId) async {
    _enter('cancelPairing');
    final s = _pairings[sessionId];
    if (s == null || s.isFinished) return;
    _updatePairing(s.copyWith(stage: PairingStage.cancelled, failure: FailureCode.cancelled));
  }

  final Map<String, UsbPairOffer> _offers = {};

  @override
  Stream<UsbPairOffer> get usbPairOffers => _usbOffers.stream;

  @override
  Future<void> acceptUsbPair(String offerId) async {
    _enter('acceptUsbPair');
    throw const ConduitFailure.notSupported();
  }

  @override
  Future<PairingSession> startUsbPairing(String offerId) async {
    _enter('startUsbPairing');
    final o = _offers.remove(offerId);
    if (o == null) throw const ConduitFailure(FailureCode.notFound, 'This offer has expired.');
    final s = PairingSession(id: _id('pair'), method: PairingMethod.usbZeroClick, stage: PairingStage.awaitingPhone, phoneLabel: o.deviceLabel, expiresAt: _now.add(const Duration(seconds: 120)));
    _startPairing(s);
    return _hold(s);
  }

  @override
  Future<void> declineUsbPair(String offerId) async {
    _enter('declineUsbPair');
    _offers.remove(offerId);
  }

  @override
  Future<BleStatus> bleStatus() async {
    _enter('bleStatus');
    return _w.ble;
  }

  @override
  Stream<BleStatus> get ble => _ble.stream;

  @override
  Future<void> startBleFind() async {
    _enter('startBleFind');
    if (!_w.ble.available || !_w.capabilities.bleAvailable) throw const ConduitFailure(FailureCode.notSupported, 'This PC has no Bluetooth LE adapter.');
    _setBle(finding: true);
    _schedule(const Duration(seconds: 4), () => _setBle(finding: false, lastResult: _w.phones.isEmpty ? 'noPhoneNearby' : 'found'));
  }

  @override
  Future<void> stopBleFind() async {
    _enter('stopBleFind');
    _setBle(finding: false);
  }

  // ---- D4 ---------------------------------------------------------------------------------------------

  @override
  Future<AlertSnapshot> alertSnapshot() async {
    _enter('alertSnapshot');
    return _alertSnapshot(_seq);
  }

  @override
  Stream<AlertSnapshot> get alerts => _alerts.stream;

  @override
  Future<void> dismissAlert(String id) async {
    _enter('dismissAlert');
    _w.alerts = _w.alerts.where((a) => a.id != id).toList();
    _emitAlerts();
  }

  @override
  Future<void> dismissAllAlerts() async {
    _enter('dismissAllAlerts');
    _w.alerts = _w.alerts.where((a) => a.isOngoing).toList();
    _w.quietCount = 0;
    _emitAlerts();
  }

  @override
  Future<void> sendTestAlert() async {
    _enter('sendTestAlert');
    _requireOnline();
    pushAlert(AlertItem(id: _id('alert'), phoneId: _w.activePhoneId ?? demoPhoneId, packageName: 'com.conduit.companion', appLabel: 'Conduit', title: 'Test alert', body: 'Alerts from your phone show up here.', when: _now, kind: AlertKind.system));
  }

  /// Alert ids whose code was copied (the fake has no clipboard).
  final List<String> copiedOtps = [];

  @override
  Future<void> copyAlertOtp(String alertId) async {
    _enter('copyAlertOtp');
    final a = _w.alerts.where((x) => x.id == alertId).firstOrNull;
    if (a == null || a.otp == null) throw const ConduitFailure.notFound();
    copiedOtps.add(alertId);
  }

  /// Simulates the phone's notification listener being unbound (or bound again).
  void simulateListenerHealthy(bool healthy) {
    _w.listenerHealthy = healthy;
    _emitAlerts();
  }

  @override
  Future<CallState> callSnapshot() async {
    _enter('callSnapshot');
    return _w.call;
  }

  @override
  Stream<CallState> get call => _call.stream;

  @override
  Future<void> answerCall() async {
    _enter('answerCall');
    if (_w.call.phase != CallPhase.ringing) throw const ConduitFailure(FailureCode.conflict, 'No call is ringing.');
    _setCall(CallPhase.active);
  }

  @override
  Future<void> declineCall() async {
    _enter('declineCall');
    if (_w.call.phase == CallPhase.idle) return;
    _setCall(CallPhase.idle);
  }

  // ---- D5 ---------------------------------------------------------------------------------------------

  @override
  Future<void> showOverlay(OverlaySpec spec) async {
    _enter('showOverlay');
    _overlaysShown.add(spec);
    _visibleOverlays[spec.overlayId] = spec;
    final after = spec.autoDismissAfter;
    if (after != null) _schedule(after, () => _visibleOverlays.remove(spec.overlayId));
  }

  @override
  Future<void> updateOverlay(OverlaySpec spec) async {
    _enter('updateOverlay');
    if (!_visibleOverlays.containsKey(spec.overlayId)) throw const ConduitFailure.notFound();
    _overlaysShown.add(spec);
    _visibleOverlays[spec.overlayId] = spec;
  }

  @override
  Future<void> dismissOverlay(String overlayId) async {
    _enter('dismissOverlay');
    _visibleOverlays.remove(overlayId);
  }

  @override
  Future<void> dismissAllOverlays() async {
    _enter('dismissAllOverlays');
    _visibleOverlays.clear();
  }

  @override
  Stream<OverlayAction> get overlayActions => _overlayActions.stream;

  // ---- D6 ---------------------------------------------------------------------------------------------

  @override
  Future<ClipboardStatus> clipboardStatus() async {
    _enter('clipboardStatus');
    return _w.clipboard;
  }

  @override
  Stream<ClipboardStatus> get clipboard => _clipboard.stream;

  @override
  Future<void> setClipboardSync(bool enabled) async {
    _enter('setClipboardSync');
    _patchSettings(SettingsPatch(clipboard: ClipboardSettingsPatch(syncEnabled: enabled)));
    _setClipboard(ClipboardStatus(enabled: enabled, lastDirection: _w.clipboard.lastDirection, lastKind: _w.clipboard.lastKind, lastAt: _w.clipboard.lastAt, pausedReason: enabled ? null : 'disabled'));
  }

  @override
  Future<void> copyClipboardToPhone() async {
    _enter('copyClipboardToPhone');
    _requireOnline();
    _clipboardEvent(ClipboardDirection.toPhone);
  }

  @override
  Future<void> sendTextToPhone(String text) async {
    _enter('sendTextToPhone');
    _requireOnline();
    if (text.isEmpty) throw const ConduitFailure.invalidArgument();
    if (text.length > 1 << 20) throw const ConduitFailure(FailureCode.invalidArgument, 'That text is too long to send.');
    _clipboardEvent(ClipboardDirection.toPhone);
  }

  // ---- D7 ---------------------------------------------------------------------------------------------

  @override
  Future<Telemetry> telemetrySnapshot() async {
    _enter('telemetrySnapshot');
    return _w.telemetry ?? Telemetry(updatedAt: _now, sequence: 0);
  }

  @override
  Stream<Telemetry> get telemetry => _telemetry.stream;

  @override
  Future<NowPlaying> nowPlayingSnapshot() async {
    _enter('nowPlayingSnapshot');
    return _w.nowPlaying ?? NowPlaying(updatedAt: _now, sequence: 0);
  }

  @override
  Stream<NowPlaying> get nowPlaying => _nowPlaying.stream;

  @override
  Future<void> playerAction(PlayerAction action, {Duration? position}) async {
    _enter('playerAction');
    _requireOnline();
    final m = _w.nowPlaying?.metadata;
    if (m == null) throw const ConduitFailure(FailureCode.conflict, 'Nothing is playing.');
    final MediaMetadata next;
    switch (action) {
      case PlayerAction.play || PlayerAction.pause:
        next = MediaMetadata(title: m.title, artist: m.artist, album: m.album, artwork: m.artwork, duration: m.duration, position: m.position, isPlaying: action == PlayerAction.play, canSeek: m.canSeek, canNext: m.canNext, canPrev: m.canPrev);
      case PlayerAction.seek:
        if (m.canSeek != true || position == null || position.isNegative) throw const ConduitFailure.invalidArgument();
        next = MediaMetadata(title: m.title, artist: m.artist, album: m.album, artwork: m.artwork, duration: m.duration, position: position, isPlaying: m.isPlaying, canSeek: m.canSeek, canNext: m.canNext, canPrev: m.canPrev);
      case PlayerAction.next || PlayerAction.previous:
        if ((action == PlayerAction.next ? m.canNext : m.canPrev) != true) throw const ConduitFailure.notSupported();
        next = MediaMetadata(title: action == PlayerAction.next ? 'Next Track' : 'Previous Track', artist: m.artist, album: m.album, duration: m.duration, position: Duration.zero, isPlaying: true, canSeek: m.canSeek, canNext: m.canNext, canPrev: m.canPrev);
    }
    _w.nowPlaying = NowPlaying(metadata: next, updatedAt: _now, sequence: _next());
    _emit(_nowPlaying, _w.nowPlaying!);
  }

  // ---- D8 ---------------------------------------------------------------------------------------------

  static const _protectedPaths = {'/', '/sdcard', '/storage', '/storage/emulated/0'};

  @override
  Future<List<VfsRoot>> vfsRoots() async {
    _enter('vfsRoots');
    _requireOnline();
    return const [
      VfsRoot(id: 'sdcard', label: 'Phone storage', path: '/sdcard', kind: VfsRootKind.sdcard),
      VfsRoot(id: 'dcim', label: 'Camera', path: '/sdcard/DCIM', kind: VfsRootKind.dcim),
      VfsRoot(id: 'downloads', label: 'Downloads', path: '/sdcard/Download', kind: VfsRootKind.downloads),
    ];
  }

  @override
  Future<List<VfsEntry>> listDirectory(String path) async {
    _enter('listDirectory');
    _requireOnline();
    final p = _jail(path);
    if (_w.filesPermissionDenied) throw const ConduitFailure(FailureCode.permissionDenied, 'Turn on All Files Access for Conduit on the phone.');
    final children = _w.files[p];
    if (children == null) throw const ConduitFailure.notFound();
    return List<VfsEntry>.unmodifiable(children);
  }

  @override
  Future<List<VfsEntry>> searchFiles(String query, {String? underPath, int? limit}) async {
    _enter('searchFiles');
    _requireOnline();
    final root = _jail(underPath ?? '/sdcard');
    final q = query.trim().toLowerCase();
    if (q.isEmpty) return const [];
    final hits = <VfsEntry>[];
    for (final e in _w.files.entries) {
      if (e.key != root && !e.key.startsWith('$root/')) continue;
      hits.addAll(e.value.where((v) => v.name.toLowerCase().contains(q)));
    }
    return hits.take(limit ?? 200).toList();
  }

  @override
  Future<VfsStat> statFile(String path) async {
    _enter('statFile');
    _requireOnline();
    final e = _entry(_jail(path));
    if (e == null) throw const ConduitFailure.notFound();
    return VfsStat(path: e.path, isDirectory: e.isDirectory, size: e.size, modified: e.modified, mime: e.mime);
  }

  @override
  Future<Uint8List?> thumbnail(String path, {int maxEdge = 256}) async {
    _enter('thumbnail');
    _requireOnline();
    final e = _entry(_jail(path));
    if (e == null || e.hasThumbnail != true) return null;
    return _tinyPng;
  }

  @override
  Future<String> enqueueDownload(String remotePath, String localPath) async {
    _enter('enqueueDownload');
    _requireOnline();
    final e = _entry(_jail(remotePath));
    if (e == null || e.isDirectory) throw const ConduitFailure.notFound();
    if (localPath.trim().isEmpty) throw const ConduitFailure.invalidArgument();
    return _startTransfer(TransferDirection.download, e.path, _basename(localPath), e.size ?? 0);
  }

  @override
  Future<String> enqueueUpload(String localPath, String remotePath) async {
    _enter('enqueueUpload');
    _requireOnline();
    final dest = _jail(remotePath);
    if (localPath.trim().isEmpty) throw const ConduitFailure.invalidArgument();
    final name = _basename(localPath);
    final id = _startTransfer(TransferDirection.upload, dest, name, 3500000);
    return id;
  }

  @override
  Future<List<TransferInfo>> transferHistory() async {
    _enter('transferHistory');
    return List<TransferInfo>.unmodifiable(_w.transfers);
  }

  @override
  Stream<List<TransferInfo>> get transfers => _transfers.stream;

  @override
  Future<void> cancelTransfer(String transferId) async {
    _enter('cancelTransfer');
    final t = _transfer(transferId);
    if (t == null) throw const ConduitFailure.notFound();
    if (!t.isActive) return;
    _replaceTransfer(t.copyWith(state: TransferState.cancelled, error: FailureCode.cancelled, finishedAt: _now, sequence: _next()));
  }

  @override
  Future<void> clearTransferHistory() async {
    _enter('clearTransferHistory');
    _w.transfers = _w.transfers.where((t) => t.isActive).toList();
    _emit(_transfers, List<TransferInfo>.unmodifiable(_w.transfers));
  }

  @override
  Future<void> createDirectory(String path) async {
    _enter('createDirectory');
    _requireOnline();
    final p = _jail(path);
    final parent = _parent(p);
    if (!_w.files.containsKey(parent)) throw const ConduitFailure.notFound();
    if (_entry(p) != null) throw const ConduitFailure(FailureCode.conflict, 'Something with that name already exists.');
    _w.files[parent] = [..._w.files[parent]!, VfsEntry(path: p, name: _basename(p), isDirectory: true, modified: _now, childCount: 0)];
    _w.files[p] = [];
  }

  @override
  Future<void> renamePath(String from, String to) async {
    _enter('renamePath');
    _requireOnline();
    final a = _jail(from);
    final b = _jail(to);
    if (_protectedPaths.contains(a)) throw const ConduitFailure(FailureCode.permissionDenied, 'This folder cannot be renamed.');
    final e = _entry(a);
    if (e == null) throw const ConduitFailure.notFound();
    if (_entry(b) != null) throw const ConduitFailure(FailureCode.conflict, 'Something with that name already exists.');
    final parent = _parent(a);
    _w.files[parent] = [
      for (final v in _w.files[parent]!) v.path == a ? VfsEntry(path: b, name: _basename(b), isDirectory: v.isDirectory, size: v.size, modified: _now, mime: v.mime, isMedia: v.isMedia, hasThumbnail: v.hasThumbnail, childCount: v.childCount) : v,
    ];
    if (e.isDirectory) _w.files[b] = _w.files.remove(a) ?? [];
  }

  @override
  Future<void> deletePath(String path, {bool recursive = false}) async {
    _enter('deletePath');
    _requireOnline();
    final p = _jail(path);
    if (_protectedPaths.contains(p)) throw const ConduitFailure(FailureCode.permissionDenied, 'This folder cannot be deleted.');
    final e = _entry(p);
    if (e == null) throw const ConduitFailure.notFound();
    if (e.isDirectory && (_w.files[p]?.isNotEmpty ?? false) && !recursive) throw const ConduitFailure(FailureCode.conflict, 'The folder is not empty.');
    final parent = _parent(p);
    _w.files[parent] = _w.files[parent]!.where((v) => v.path != p).toList();
    _w.files.removeWhere((k, _) => k == p || k.startsWith('$p/'));
  }

  // ---- D9 ---------------------------------------------------------------------------------------------

  @override
  Future<List<AppEntry>> listApps({bool refresh = false}) async {
    _enter('listApps');
    _requireOnline();
    return List<AppEntry>.unmodifiable(_w.apps);
  }

  @override
  Stream<List<AppEntry>> get apps => _apps.stream;

  @override
  Future<Uint8List?> appIcon(String packageName) async {
    _enter('appIcon');
    _requirePackage(packageName);
    return _app(packageName)?.hasIcon == true ? _tinyPng : null;
  }

  @override
  Future<AppDetails> appDetails(String packageName) async {
    _enter('appDetails');
    _requireOnline();
    _requirePackage(packageName);
    final a = _app(packageName);
    if (a == null) throw const ConduitFailure.notFound();
    return AppDetails(
      packageName: a.packageName,
      label: a.label,
      versionName: a.versionName,
      versionCode: 42,
      installer: a.isSystem == true ? null : 'com.example.store',
      firstInstall: _now.subtract(const Duration(days: 120)),
      lastUpdate: _now.subtract(const Duration(days: 6)),
      storageBytes: 84000000,
      permissionsSummary: 'Notifications, Storage',
    );
  }

  @override
  Future<void> launchApp(String packageName) => _appOp('launchApp', AppOperationKind.launch, packageName, (a) => _setApp(a, running: true));

  @override
  Future<void> stopApp(String packageName) => _appOp('stopApp', AppOperationKind.stop, packageName, (a) => _setApp(a, running: false));

  @override
  Future<void> uninstallApp(String packageName) => _appOp('uninstallApp', AppOperationKind.uninstall, packageName, (a) {
        if (a.isSystem == true) throw const ConduitFailure(FailureCode.permissionDenied, 'System apps cannot be uninstalled.');
        if (a.packageName == 'com.conduit.companion') throw const ConduitFailure(FailureCode.permissionDenied, 'Uninstall the Conduit companion on the phone itself.');
        _w.apps = _w.apps.where((x) => x.packageName != a.packageName).toList();
        _emit(_apps, List<AppEntry>.unmodifiable(_w.apps));
      });

  @override
  Future<void> installApk(String localPath) async {
    _enter('installApk');
    _requireOnline();
    if (!localPath.toLowerCase().endsWith('.apk')) throw const ConduitFailure(FailureCode.invalidArgument, 'Choose an .apk file.');
    final id = _id('op');
    _emit(_appOps, AppOperation(id: id, kind: AppOperationKind.install, state: AppOperationState.running));
    _schedule(const Duration(seconds: 3), () {
      const installed = AppEntry(packageName: 'com.example.sample', label: 'Sample', versionName: '1.0', isSystem: false, isRunning: false, hasIcon: false);
      if (_app(installed.packageName) == null) _w.apps = [..._w.apps, installed];
      _emit(_apps, List<AppEntry>.unmodifiable(_w.apps));
      _emit(_appOps, AppOperation(id: id, packageName: installed.packageName, kind: AppOperationKind.install, state: AppOperationState.done));
    });
  }

  @override
  Stream<AppOperation> get appOperations => _appOps.stream;

  // ---- D10 --------------------------------------------------------------------------------------------

  @override
  Stream<HandoffRequest> get incomingHandoff => _handoff.stream;

  @override
  Future<void> respondToHandoff(String id, HandoffDecision decision) async {
    _enter('respondToHandoff');
  }

  @override
  Stream<IncomingShare> get incomingShares => _shares.stream;

  @override
  Future<void> respondToShare(String id, ShareDecision decision) async {
    _enter('respondToShare');
  }

  @override
  Future<void> sendUriToPhone(Uri uri) async {
    _enter('sendUriToPhone');
    _requireOnline();
    if (!_isWebUri(uri)) throw const ConduitFailure(FailureCode.invalidArgument, 'Only http and https links can be sent to the phone.');
    sentUris.add(uri);
  }

  // ---- D11 --------------------------------------------------------------------------------------------

  @override
  Future<ScrcpyStatus> scrcpyStatus() async {
    _enter('scrcpyStatus');
    return _w.scrcpy;
  }

  @override
  Future<MirrorState> mirrorSnapshot() async {
    _enter('mirrorSnapshot');
    return _w.mirror;
  }

  @override
  Stream<MirrorState> get mirror => _mirror.stream;

  @override
  Future<MirrorState> startMirror(MirrorRequest request) async {
    _enter('startMirror');
    _requireOnline();
    if (!_w.scrcpy.available || !_w.scrcpy.bundledHashOk) throw const ConduitFailure(FailureCode.hostUnavailable, 'scrcpy is missing or damaged. Reinstall Conduit.');
    if (request.options.engine == MirrorEngine.native && !_w.capabilities.nativeMirrorAvailable) throw const ConduitFailure.notSupported();
    if (_w.mirror.phase == MirrorPhase.running || _w.mirror.phase == MirrorPhase.starting) return _w.mirror;
    final id = _id('mirror');
    _w.mirror = MirrorState(sessionId: id, kind: MirrorKind.mirror, phase: MirrorPhase.starting, since: _now, recording: request.record, recordElapsed: request.record ? Duration.zero : null, windowTitle: _activeLabel(), options: request.options);
    _emit(_mirror, _w.mirror);
    _schedule(const Duration(milliseconds: 800), () {
      if (_w.mirror.sessionId != id) return;
      _w.mirror = _w.mirror.copyWith(phase: MirrorPhase.running, since: _now);
      _emit(_mirror, _w.mirror);
      _w.surfaces = [SurfaceInfo(surfaceId: id, kind: SurfaceKind.screen, phoneId: request.phoneId, width: 1080, height: 2400, active: true)];
      _emit(_surfaces, List<SurfaceInfo>.unmodifiable(_w.surfaces));
    });
    return _w.mirror;
  }

  @override
  Future<void> stopMirror() async {
    _enter('stopMirror');
    if (_w.mirror.phase == MirrorPhase.idle) return;
    _w.mirror = MirrorState(kind: MirrorKind.mirror, phase: MirrorPhase.idle, since: _now);
    _emit(_mirror, _w.mirror);
    _w.surfaces = _w.surfaces.where((s) => s.kind != SurfaceKind.screen).toList();
    _emit(_surfaces, List<SurfaceInfo>.unmodifiable(_w.surfaces));
  }

  @override
  Future<MirrorState> cameraSnapshot() async {
    _enter('cameraSnapshot');
    return _w.camera;
  }

  @override
  Stream<MirrorState> get camera => _camera.stream;

  @override
  Future<MirrorState> startCamera(MirrorRequest request) async {
    _enter('startCamera');
    _requireOnline();
    if (request.cameraId != null && !_cameras.any((c) => c.id == request.cameraId)) throw const ConduitFailure(FailureCode.invalidArgument, 'That camera is not on this phone.');
    final id = _id('camera');
    _w.camera = MirrorState(sessionId: id, kind: MirrorKind.camera, phase: MirrorPhase.starting, since: _now, recording: request.record, recordElapsed: request.record ? Duration.zero : null, windowTitle: '${_activeLabel()} camera', options: request.options);
    _emit(_camera, _w.camera);
    _schedule(const Duration(milliseconds: 800), () {
      if (_w.camera.sessionId != id) return;
      _w.camera = _w.camera.copyWith(phase: MirrorPhase.running, since: _now);
      _emit(_camera, _w.camera);
    });
    return _w.camera;
  }

  @override
  Future<void> stopCamera() async {
    _enter('stopCamera');
    if (_w.camera.phase == MirrorPhase.idle) return;
    _w.camera = MirrorState(kind: MirrorKind.camera, phase: MirrorPhase.idle, since: _now);
    _emit(_camera, _w.camera);
  }

  static const _cameras = [
    CameraOption(id: '0', facing: CameraFacing.back, label: 'Back camera'),
    CameraOption(id: '1', facing: CameraFacing.front, label: 'Front camera'),
  ];

  @override
  Future<List<CameraOption>> cameraOptions(String phoneId) async {
    _enter('cameraOptions');
    _requireOnline();
    return _cameras;
  }

  @override
  Future<String?> stopRecording(String sessionId) async {
    _enter('stopRecording');
    for (final s in [_w.mirror, _w.camera]) {
      if (s.sessionId == sessionId && s.recording) {
        final path = '${r'C:\Demo\Videos\Conduit\'}Recording $sessionId.mp4';
        if (s.kind == MirrorKind.camera) {
          _w.camera = MirrorState(kind: MirrorKind.camera, phase: MirrorPhase.idle, since: _now);
          _emit(_camera, _w.camera);
        } else {
          _w.mirror = s.copyWith(recording: false);
          _emit(_mirror, _w.mirror);
        }
        return path;
      }
    }
    return null;
  }

  @override
  Future<AdbBridgeInfo> adbBridgeInfo() async {
    _enter('adbBridgeInfo');
    return _w.adbBridge;
  }

  @override
  Future<void> setAdbBridgeEnabled(bool enabled) async {
    _enter('setAdbBridgeEnabled');
    if (enabled) _requireOnline();
    _w.adbBridge = AdbBridgeInfo(supported: true, running: enabled, localPort: enabled ? 45037 : null);
  }

  @override
  Stream<WirelessScrcpyStatus> get wirelessScrcpy => _wireless.stream;

  @override
  Future<WirelessScrcpyStatus> wirelessScrcpyStatus() async {
    _enter('wirelessScrcpyStatus');
    return _w.wireless;
  }

  @override
  Future<void> armWirelessAdb() async {
    _enter('armWirelessAdb');
    _requireOnline();
    if (_w.wireless.state == WirelessScrcpyState.needsCable && !_w.usb.attached) {
      throw const ConduitFailure(FailureCode.unsupported, 'Plug the phone in once with a USB cable to turn on wireless mirroring.');
    }
    _setWireless(const WirelessScrcpyStatus(state: WirelessScrcpyState.probing));
    _schedule(const Duration(seconds: 2), () => _setWireless(const WirelessScrcpyStatus(state: WirelessScrcpyState.ready, ssid: true)));
  }

  // ---- D12 --------------------------------------------------------------------------------------------

  @override
  Future<PcModeState> pcModeSnapshot() async {
    _enter('pcModeSnapshot');
    return _w.pcMode;
  }

  @override
  Stream<PcModeState> get pcMode => _pcMode.stream;

  @override
  Future<PcModeState> startPcMode(PcModeRequest request) async {
    _enter('startPcMode');
    _requireOnline();
    if (_w.pcMode.active) return _w.pcMode;
    final id = _id('pc');
    _w.pcMode = PcModeState(active: true, sessionId: id, monitorIndex: request.monitorIndex ?? 0, phase: MirrorPhase.starting);
    _emit(_pcMode, _w.pcMode);
    _schedule(const Duration(seconds: 2), () {
      if (_w.pcMode.sessionId != id) return;
      _w.pcMode = PcModeState(active: true, sessionId: id, virtualDisplayId: 7, monitorIndex: request.monitorIndex ?? 0, phase: MirrorPhase.running);
      _emit(_pcMode, _w.pcMode);
      _holdKeepAwake(request.keepAwake);
    });
    return _w.pcMode;
  }

  @override
  Future<void> stopPcMode() async {
    _enter('stopPcMode');
    if (!_w.pcMode.active) return;
    _w.pcMode = const PcModeState(active: false, phase: MirrorPhase.idle);
    _w.appWindows = [];
    _emit(_pcMode, _w.pcMode);
    _emit(_appWindows, const <AppWindowInfo>[]);
    _holdKeepAwake(false);
  }

  @override
  Stream<List<AppWindowInfo>> get appWindows => _appWindows.stream;

  @override
  Future<List<AppWindowInfo>> appWindowsSnapshot() async {
    _enter('appWindowsSnapshot');
    return List<AppWindowInfo>.unmodifiable(_w.appWindows);
  }

  @override
  Future<void> openAppWindow(String packageName) async {
    _enter('openAppWindow');
    _requireOnline();
    _requirePackage(packageName);
    final a = _app(packageName);
    if (a == null) throw const ConduitFailure.notFound();
    final w = AppWindowInfo(windowId: _id('win'), packageName: packageName, title: a.label, isFocused: true);
    _w.appWindows = [for (final x in _w.appWindows) _focusWin(x, false), w];
    _emit(_appWindows, List<AppWindowInfo>.unmodifiable(_w.appWindows));
  }

  @override
  Future<void> closeAppWindow(String windowId) async {
    _enter('closeAppWindow');
    _w.appWindows = _w.appWindows.where((w) => w.windowId != windowId).toList();
    _emit(_appWindows, List<AppWindowInfo>.unmodifiable(_w.appWindows));
  }

  @override
  Future<void> focusAppWindow(String windowId) async {
    _enter('focusAppWindow');
    if (!_w.appWindows.any((w) => w.windowId == windowId)) throw const ConduitFailure.notFound();
    _w.appWindows = [for (final x in _w.appWindows) _focusWin(x, x.windowId == windowId)];
    _emit(_appWindows, List<AppWindowInfo>.unmodifiable(_w.appWindows));
  }

  @override
  Future<DeviceLevels> deviceLevelsSnapshot() async {
    _enter('deviceLevelsSnapshot');
    return _w.levels;
  }

  @override
  Stream<DeviceLevels> get deviceLevels => _levels.stream;

  @override
  Future<void> setMediaVolume(int level) async {
    _enter('setMediaVolume');
    _requireOnline();
    if (!_w.levels.volumeAvailable) throw const ConduitFailure.notSupported();
    if (level < 0 || level > 100) throw const ConduitFailure.invalidArgument();
    final l = _w.levels;
    _w.levels = DeviceLevels(mediaVolume: level, mediaVolumeMax: l.mediaVolumeMax, brightness: l.brightness, levelsAvailable: l.levelsAvailable, volumeAvailable: l.volumeAvailable, brightnessAvailable: l.brightnessAvailable);
    _emit(_levels, _w.levels);
  }

  @override
  Future<void> setBrightness(int level) async {
    _enter('setBrightness');
    _requireOnline();
    if (!_w.levels.brightnessAvailable) throw const ConduitFailure.notSupported();
    if (level < 0 || level > 100) throw const ConduitFailure.invalidArgument();
    final l = _w.levels;
    _w.levels = DeviceLevels(mediaVolume: l.mediaVolume, mediaVolumeMax: l.mediaVolumeMax, brightness: level, levelsAvailable: l.levelsAvailable, volumeAvailable: l.volumeAvailable, brightnessAvailable: l.brightnessAvailable);
    _emit(_levels, _w.levels);
  }

  @override
  Future<RemotePcState> remotePcSnapshot() async {
    _enter('remotePcSnapshot');
    return _w.remotePc;
  }

  @override
  Stream<RemotePcState> get remotePc => _remotePc.stream;

  @override
  Future<void> startRemotePc(RemotePcRequest request) async {
    _enter('startRemotePc');
    _requireOnline();
    if (!request.requireConsent) throw const ConduitFailure(FailureCode.invalidArgument, 'Remote PC always asks for consent.');
    final monitors = _w.remotePc.monitorCount;
    final sel = request.monitorIndex ?? 0;
    if (sel < 0 || sel >= monitors) throw const ConduitFailure.invalidArgument();
    // Calling start is the user's consent on the PC; the session goes live after the phone side connects.
    _w.remotePc = RemotePcState(active: false, phase: MirrorPhase.starting, monitorCount: monitors, selectedMonitor: sel);
    _emit(_remotePc, _w.remotePc);
    _schedule(const Duration(seconds: 1), () {
      if (_w.remotePc.phase != MirrorPhase.starting) return;
      _w.remotePc = RemotePcState(active: true, phase: MirrorPhase.running, consentedAt: _now, monitorCount: monitors, selectedMonitor: sel, capturingInput: true);
      _emit(_remotePc, _w.remotePc);
    });
  }

  @override
  Future<void> stopRemotePc() async {
    _enter('stopRemotePc');
    _w.remotePc = RemotePcState(active: false, phase: MirrorPhase.idle, monitorCount: _w.remotePc.monitorCount);
    _emit(_remotePc, _w.remotePc);
  }

  // ---- D13 --------------------------------------------------------------------------------------------

  /// Inputs accepted by the fake, for assertions. Never forwarded anywhere.
  final List<Object> sentInputs = [];

  @override
  Future<List<SurfaceInfo>> listSurfaces() async {
    _enter('listSurfaces');
    return List<SurfaceInfo>.unmodifiable(_w.surfaces);
  }

  @override
  Stream<List<SurfaceInfo>> get surfaces => _surfaces.stream;

  @override
  Stream<SurfaceFrame> get surfaceFrames => _frames.stream;

  @override
  Future<void> sendTouch(TouchInput input) async {
    _enter('sendTouch');
    _requireSurface(input.surfaceId);
    if (input.x < 0 || input.x > 1 || input.y < 0 || input.y > 1) throw const ConduitFailure.invalidArgument();
    sentInputs.add(input);
  }

  @override
  Future<void> sendScroll(ScrollInput input) async {
    _enter('sendScroll');
    _requireSurface(input.surfaceId);
    sentInputs.add(input);
  }

  @override
  Future<void> sendKey(KeyInput input) async {
    _enter('sendKey');
    _requireSurface(input.surfaceId);
    sentInputs.add(input);
  }

  @override
  Future<void> sendText(String surfaceId, String text) async {
    _enter('sendText');
    _requireSurface(surfaceId);
    sentInputs.add(surfaceId);
  }

  @override
  Future<void> sendEdit(EditInput input) async {
    _enter('sendEdit');
    _requireSurface(input.surfaceId);
    sentInputs.add(input);
  }

  // ---- D14 --------------------------------------------------------------------------------------------

  @override
  Stream<ShellEvent> get shellEvents => _shellEvents.stream;

  @override
  Future<void> configureShell(ShellConfig config) async {
    _enter('configureShell');
    lastShellConfig = config;
  }

  @override
  Future<ShellInfo> shellInfo() async {
    _enter('shellInfo');
    final cfg = lastShellConfig;
    final chords = [for (final h in cfg?.hotkeys ?? const <HotkeyBinding>[]) if (h.enabled) h.chord];
    // Ctrl+Alt+Delete-style chords Windows keeps for itself cannot be registered.
    final failed = [for (final h in cfg?.hotkeys ?? const <HotkeyBinding>[]) if (h.enabled && _reservedChords.contains(h.chord)) h.actionId];
    return ShellInfo(
      trayAvailable: true,
      registeredChords: chords.where((c) => !_reservedChords.contains(c)).toList(),
      failedHotkeys: failed,
      startupEnabled: cfg?.startOnLogin ?? false,
      singleInstance: true,
      overlayHostAvailable: true,
    );
  }

  static const _reservedChords = {'Ctrl+Alt+Delete', 'Win+L', 'Ctrl+Shift+Esc', 'Alt+Tab', 'Win+D'};

  @override
  Future<String?> pickFile(FileDialogRequest request) async {
    _enter('pickFile');
    return nextPickedFile;
  }

  @override
  Future<List<String>> pickFiles(FileDialogRequest request) async {
    _enter('pickFiles');
    return List<String>.unmodifiable(nextPickedFiles);
  }

  @override
  Future<String?> pickFolder(FileDialogRequest request) async {
    _enter('pickFolder');
    return nextPickedFolder;
  }

  @override
  Future<String?> pickSaveFile(FileDialogRequest request) async {
    _enter('pickSaveFile');
    final folder = nextPickedFolder;
    if (folder == null) return null;
    return '$folder\\${request.suggestedName ?? 'Download'}';
  }

  @override
  Future<PowerState> powerSnapshot() async {
    _enter('powerSnapshot');
    return _w.power;
  }

  @override
  Stream<PowerState> get power => _power.stream;

  @override
  Future<FocusState> focusSnapshot() async {
    _enter('focusSnapshot');
    return _w.focus;
  }

  @override
  Stream<FocusState> get focus => _focus.stream;

  @override
  Future<AppSettings> getSettings() async {
    _enter('getSettings');
    return _settings;
  }

  @override
  Stream<AppSettings> get settingsStream => _settingsCtl.stream;

  @override
  Future<AppSettings> updateSettings(SettingsPatch patch) async {
    _enter('updateSettings');
    final folder = patch.files?.incomingFolder;
    if (folder != null) _jail(folder);
    final secs = patch.advanced?.proximityGraceSeconds;
    if (secs != null && (secs < 5 || secs > 3600)) throw const ConduitFailure.invalidArgument();
    _patchSettings(patch);
    return _settings;
  }

  @override
  Future<void> resetSettings() async {
    _enter('resetSettings');
    _settings = AppSettings(activePhoneId: _w.activePhoneId, onboardingDone: _settings.onboardingDone);
    _emit(_settingsCtl, _settings);
  }

  @override
  Stream<Problem> get problems => _problems.stream;

  @override
  Future<DiagnosticsReport> runDiagnostics() async {
    _enter('runDiagnostics');
    final caps = _w.capabilities;
    return DiagnosticsReport(
      generatedAt: _now,
      appInfo: await appInfo(),
      capabilities: caps,
      checks: [
        const DiagnosticCheck(id: 'adb', label: 'adb', status: CheckStatus.ok, safeDetail: 'bundled, 36.0.0'),
        DiagnosticCheck(id: 'scrcpy', label: 'scrcpy', status: _w.scrcpy.bundledHashOk ? CheckStatus.ok : CheckStatus.fail, safeDetail: _w.scrcpy.bundledHashOk ? 'v5.0.1, hash verified' : 'hash mismatch', fixHint: _w.scrcpy.bundledHashOk ? null : 'Reinstall Conduit.'),
        DiagnosticCheck(id: 'phone', label: 'Phone connection', status: _w.connected ? CheckStatus.ok : CheckStatus.warn, safeDetail: _w.session.route.name, fixHint: _w.connected ? null : 'Plug the phone in or turn on Wi-Fi on both.'),
        DiagnosticCheck(id: 'allFilesAccess', label: 'All Files Access', status: _w.filesPermissionDenied ? CheckStatus.fail : CheckStatus.ok, fixHint: _w.filesPermissionDenied ? 'Phone > Settings > Apps > Conduit > All files access.' : null),
        DiagnosticCheck(id: 'notificationAccess', label: 'Notification access', status: _w.listenerHealthy ? CheckStatus.ok : CheckStatus.fail),
        DiagnosticCheck(id: 'windows', label: 'Windows', status: caps.supportLevel == SupportLevel.primary ? CheckStatus.ok : CheckStatus.warn, safeDetail: '${caps.isWindows11 ? 'Windows 11' : 'Windows 10'} build ${caps.windowsBuild}'),
        DiagnosticCheck(id: 'ble', label: 'Bluetooth LE', status: caps.bleAvailable ? CheckStatus.ok : CheckStatus.skipped),
      ],
    );
  }

  @override
  Future<String> diagnosticsText() async {
    _enter('diagnosticsText');
    final r = await runDiagnostics();
    final b = StringBuffer('Conduit diagnostics (${r.appInfo.appVersion}, contract v${r.appInfo.conduitApiVersion})\n');
    for (final c in r.checks) {
      b.writeln('${c.status.name.padRight(7)} ${c.label}${c.safeDetail == null ? '' : ': ${c.safeDetail}'}');
    }
    return b.toString();
  }

  @override
  Future<void> openExternalUri(Uri uri) async {
    _enter('openExternalUri');
    if (!_isWebUri(uri)) throw const ConduitFailure(FailureCode.invalidArgument, 'Only web links can be opened.');
    openedUris.add(uri);
  }

  // ---- D15 (reserved; notSupported until an X1 entry activates each) ---------------------------------------

  @override
  Future<VaultStatus> vaultStatus() async {
    _enter('vaultStatus');
    return VaultStatus(helloAvailable: _w.capabilities.windowsHelloAvailable, lockEnabled: false, locked: false);
  }

  @override
  Future<bool> verifyHello(String reason) async {
    _enter('verifyHello');
    throw const ConduitFailure.notSupported();
  }

  @override
  Future<void> setVaultLockEnabled(bool enabled) async {
    _enter('setVaultLockEnabled');
    throw const ConduitFailure.notSupported();
  }

  @override
  Future<ProximityLockState> proximityLockState() async {
    _enter('proximityLockState');
    return const ProximityLockState(enabled: false, available: false, engaged: false, pausedReason: 'notYetAvailable');
  }

  @override
  Future<void> setProximityLockEnabled(bool enabled) async {
    _enter('setProximityLockEnabled');
    throw const ConduitFailure.notSupported();
  }

  @override
  Future<ShellIntegrationStatus> shellIntegrationStatus() async {
    _enter('shellIntegrationStatus');
    return const ShellIntegrationStatus(kind: ShellIntegrationKind.sendToPhone, enabled: false, available: false, detail: 'notYetAvailable');
  }

  /// Nothing by default, like a build without them; a test puts its own here.
  List<ShellIntegrationStatus> integrations = const [];

  @override
  Future<List<ShellIntegrationStatus>> shellIntegrations() async {
    _enter('shellIntegrations');
    return integrations;
  }

  @override
  Future<void> setShellIntegrationEnabled(ShellIntegrationKind kind, bool enabled) async {
    _enter('setShellIntegrationEnabled');
    throw const ConduitFailure.notSupported();
  }

  @override
  Stream<IncomingShellFiles> get incomingShellFiles => _shellFiles.stream;

  @override
  Future<void> respondToIncomingShellFiles(String id, bool accept) async {
    _enter('respondToIncomingShellFiles');
    throw const ConduitFailure.notSupported();
  }

  @override
  Future<CloudFilesStatus> cloudFilesStatus() async {
    _enter('cloudFilesStatus');
    return CloudFilesStatus(available: _w.capabilities.cloudFilesAvailable, mounted: false, detail: 'notYetAvailable');
  }

  @override
  Future<void> setCloudFilesMountEnabled(bool enabled) async {
    _enter('setCloudFilesMountEnabled');
    throw const ConduitFailure.notSupported();
  }

  @override
  Future<void> setVirtualCameraActive(bool active) async {
    _enter('setVirtualCameraActive');
    throw const ConduitFailure.notSupported();
  }

  @override
  Future<void> requestGenericSystemToast(GenericToastKind kind) async {
    _enter('requestGenericSystemToast');
    if (!_w.capabilities.systemToastAvailable || !_settings.alerts.genericSystemToast) throw const ConduitFailure.notSupported();
    genericToasts.add(kind);
  }

  // ---- internals ----------------------------------------------------------------------------------------

  void _enter(String method) {
    if (_disposed) throw const ConduitFailure(FailureCode.hostUnavailable, 'Conduit has shut down.');
    _calls.add(method);
    final once = _nextFailures.remove(method);
    if (once != null) throw once;
    final always = _w.failures[method];
    if (always != null) throw ConduitFailure(always, _defaultMessage(always), detail: 'errorScan');
  }

  static String _defaultMessage(FailureCode c) => switch (c) {
        FailureCode.notPaired => 'No phone is paired.',
        FailureCode.phoneOffline => 'The phone is not connected.',
        FailureCode.phoneBusy => 'The phone is busy. Try again.',
        FailureCode.pairingFailed => 'Pairing failed. Check the code and try again.',
        FailureCode.pairingTimeout => 'Pairing took too long. Start again.',
        FailureCode.adbNotFound => 'adb was not found. Reinstall Conduit.',
        FailureCode.adbUnauthorized => 'Allow USB debugging on the phone.',
        FailureCode.permissionDenied => 'The phone did not allow that.',
        FailureCode.notFound => 'Not found.',
        FailureCode.invalidArgument => 'That value is not valid.',
        FailureCode.conflict => 'That conflicts with something that already exists.',
        FailureCode.timeout => 'The phone did not answer in time.',
        FailureCode.cancelled => 'Cancelled.',
        FailureCode.unsupported => 'The phone does not support that.',
        FailureCode.hostUnavailable => 'A part of Conduit on this PC is not running.',
        FailureCode.notSupported => 'Not available on this PC or build.',
        FailureCode.internal => 'Something went wrong.',
        FailureCode.usbRequired => 'This works over the USB cable only.',
        FailureCode.storageFull => 'There is not enough free space.',
        FailureCode.connectionFailed => 'The connection to the phone failed.',
      };

  int _taskOrder = 0;

  void _schedule(Duration after, void Function() run) => _tasks.add(_Task(_now.add(after), _taskOrder++, run));

  int _next() => ++_seq;

  String _id(String prefix) => '$prefix-${++_ids}';

  void _emit<T>(StreamController<T> c, T value) {
    if (!_disposed && !c.isClosed) c.add(value);
  }

  void _requireOnline() {
    if (_w.phones.isEmpty) throw const ConduitFailure.notPaired();
    if (!_w.connected) throw const ConduitFailure.phoneOffline();
  }

  void _requirePackage(String name) {
    if (!isValidPackageName(name)) throw const ConduitFailure(FailureCode.invalidArgument, 'That is not a valid app package name.');
  }

  void _requireSurface(String surfaceId) {
    _requireOnline();
    if (!_w.surfaces.any((s) => s.surfaceId == surfaceId && s.active)) {
      throw const ConduitFailure(FailureCode.conflict, 'Input needs an open, visible mirror session.');
    }
  }

  /// Canonical remote path, jailed under /sdcard (the same rule the core enforces).
  String _jail(String path) {
    if (!path.startsWith('/')) throw const ConduitFailure(FailureCode.invalidArgument, 'Phone paths start with /sdcard.');
    final parts = <String>[];
    for (final seg in path.split('/')) {
      if (seg.isEmpty || seg == '.') continue;
      if (seg == '..') {
        if (parts.isEmpty) throw const ConduitFailure(FailureCode.permissionDenied, 'Outside phone storage.');
        parts.removeLast();
      } else {
        parts.add(seg);
      }
    }
    final p = '/${parts.join('/')}';
    if (p != '/sdcard' && !p.startsWith('/sdcard/')) throw const ConduitFailure(FailureCode.permissionDenied, 'Outside phone storage.');
    return p;
  }

  static String _parent(String p) {
    final i = p.lastIndexOf('/');
    return i <= 0 ? '/' : p.substring(0, i);
  }

  static String _basename(String p) => p.split(RegExp(r'[\\/]')).where((s) => s.isNotEmpty).lastOrNull ?? '';

  VfsEntry? _entry(String path) {
    if (path == '/sdcard') return const VfsEntry(path: '/sdcard', name: 'sdcard', isDirectory: true);
    final siblings = _w.files[_parent(path)];
    if (siblings == null) return null;
    for (final e in siblings) {
      if (e.path == path) return e;
    }
    return null;
  }

  static bool _isWebUri(Uri u) => (u.scheme == 'http' || u.scheme == 'https') && u.host.isNotEmpty;

  String _activeLabel() => _roster().active?.label ?? 'Phone';

  PhoneRoster _roster() => PhoneRoster(phones: List<PairedPhone>.unmodifiable(_w.phones), activePhoneId: _w.activePhoneId, sequence: _next());

  void _setSession({SessionPhase? phase, ConnectionRoute? route, String? phoneId, bool clearError = false}) {
    _w.session = _w.session.copyWith(sequence: _next(), epoch: _w.session.epoch + 1, phase: phase, route: route, phoneId: phoneId, since: _now, clearLastError: clearError);
    _emit(_session, _w.session);
    final online = _w.connected;
    if (!online && _w.wireless.state == WirelessScrcpyState.ready) {
      _setWireless(const WirelessScrcpyStatus(state: WirelessScrcpyState.unavailable, detailCode: 'phoneOffline'));
    } else if (online && _w.wireless.state == WirelessScrcpyState.unavailable) {
      _setWireless(const WirelessScrcpyStatus(state: WirelessScrcpyState.ready, ssid: true));
    }
  }

  void _setWireless(WirelessScrcpyStatus s) {
    _w.wireless = s;
    _emit(_wireless, s);
  }

  void _setBle({required bool finding, String? lastResult}) {
    _w.ble = BleStatus(available: _w.ble.available, finding: finding, adapterName: _w.ble.adapterName, lastResult: lastResult ?? _w.ble.lastResult);
    _emit(_ble, _w.ble);
  }

  void _setCall(CallPhase phase) {
    _w.call = CallState(phase: phase, since: _now, sequence: _next());
    _emit(_call, _w.call);
  }

  void _setClipboard(ClipboardStatus s) {
    _w.clipboard = s;
    _emit(_clipboard, s);
  }

  void _clipboardEvent(ClipboardDirection d, {ClipboardKind kind = ClipboardKind.text}) {
    if (!_settings.clipboard.syncEnabled) return;
    _setClipboard(ClipboardStatus(enabled: true, lastDirection: d, lastKind: kind, lastAt: _now));
  }

  AlertSnapshot _alertSnapshot(int sequence) {
    final hide = _settings.connection.hideSensitiveApps;
    final rules = _settings.connection.notificationRules;
    final items = [
      for (final a in _w.alerts)
        if (rules[a.packageName] != AlertRule.hide)
          hide && a.isSensitive
              ? AlertItem(id: a.id, phoneId: a.phoneId, packageName: a.packageName, appLabel: a.appLabel, when: a.when, isOngoing: a.isOngoing, isSilent: a.isSilent, isSensitive: true, isStale: a.isStale, category: a.category, kind: a.kind)
              : a,
    ];
    return AlertSnapshot(items: List<AlertItem>.unmodifiable(items), quietCount: _w.quietCount, sequence: sequence, listenerHealthy: _w.listenerHealthy);
  }

  void _emitAlerts() => _emit(_alerts, _alertSnapshot(_next()));

  int _burst = 0;

  void _runTimeline(String action) {
    switch (action) {
      case timelineUsbOffer:
        final o = UsbPairOffer(offerId: _id('offer'), deviceLabel: 'Demo Phone', sas: '', expiresAt: _now.add(const Duration(seconds: 120)));
        _offers[o.offerId] = o;
        _emit(_usbOffers, o);
        _schedule(const Duration(seconds: 120), () => _offers.remove(o.offerId));
      case timelineAlert:
        _burst++;
        final quiet = _w.focus.mode != FocusMode.normal && _settings.alerts.focusModeBehavior == FocusBehavior.queue;
        if (quiet) _w.quietCount++;
        pushAlert(AlertItem(id: _id('alert'), phoneId: _w.activePhoneId ?? demoPhoneId, packageName: 'com.example.messages', appLabel: 'Messages', title: 'Group chat', body: 'New message $_burst', when: _now));
      case timelineClipboardToPhone:
        _clipboardEvent(ClipboardDirection.toPhone);
      case timelineClipboardFromPhone:
        _clipboardEvent(ClipboardDirection.fromPhone, kind: ClipboardKind.image);
      case timelineRemoveActivePhone:
        final id = _w.activePhoneId;
        if (id != null) _removePhone(id);
    }
  }

  void _removePhone(String phoneId) {
    final wasActive = _w.activePhoneId == phoneId;
    _w.phones = _w.phones.where((p) => p.id != phoneId).toList();
    if (wasActive) {
      // Fall back to the most recently seen remaining phone, or to none.
      final rest = [..._w.phones]..sort((a, b) => (b.lastSeen ?? DateTime(0)).compareTo(a.lastSeen ?? DateTime(0)));
      _w.activePhoneId = rest.isEmpty ? null : rest.first.id;
      _w.phones = [for (final p in _w.phones) p.copyWith(isActive: p.id == _w.activePhoneId)];
      _settings = AppSettings(
        activePhoneId: _w.activePhoneId,
        connection: _settings.connection,
        alerts: _settings.alerts,
        clipboard: _settings.clipboard,
        files: _settings.files,
        mirror: _settings.mirror,
        shell: _settings.shell,
        appearance: _settings.appearance,
        advanced: _settings.advanced,
        onboardingDone: _settings.onboardingDone,
      );
      _emit(_settingsCtl, _settings);
      _setSession(phase: SessionPhase.idle, route: ConnectionRoute.disconnected, phoneId: _w.activePhoneId);
    }
    _emit(_phones, _roster());
  }

  void _addPhone(String label) {
    final id = _id('phone');
    _w.phones = [for (final p in _w.phones) p.copyWith(isActive: false), PairedPhone(id: id, label: label, model: 'Android phone', androidVersion: '16', lastSeen: _now, isActive: true, wirelessEnabled: true)];
    _w.activePhoneId = id;
    _patchSettings(SettingsPatch(activePhoneId: id));
    _emit(_phones, _roster());
    _setSession(phase: SessionPhase.connecting, route: ConnectionRoute.searching, phoneId: id);
    _schedule(const Duration(seconds: 1), () {
      _setSession(phase: SessionPhase.connected, route: _w.usb.attached ? ConnectionRoute.usb : ConnectionRoute.wifiLan, phoneId: id, clearError: true);
      if (_w.apps.isEmpty) _w.apps = demoApps;
    });
  }

  void _startPairing(PairingSession s) {
    _pairings[s.id] = s;
    _emit(_pairing, s);
    _expireLater(s);
  }

  void _expireLater(PairingSession s) => _schedule(const Duration(seconds: 120), () {
        final cur = _pairings[s.id];
        if (cur != null && !cur.isFinished && cur.expiresAt == s.expiresAt) _updatePairing(cur.copyWith(stage: PairingStage.expired, failure: FailureCode.pairingTimeout));
      });

  PairingSession _updatePairing(PairingSession s) {
    _pairings[s.id] = s;
    _emit(_pairing, s);
    return s;
  }

  void _patchSettings(SettingsPatch p) {
    _settings = _settings.apply(p);
    _emit(_settingsCtl, _settings);
    // What the alert list shows depends on these, so it changes with them (like the real bridge).
    if (p.connection?.hideSensitiveApps != null || p.connection?.notificationRules != null) _emitAlerts();
  }

  void _holdKeepAwake(bool held) {
    _w.power = PowerState(suspended: _w.power.suspended, onBattery: _w.power.onBattery, batteryPercent: _w.power.batteryPercent, keepAwakeHeld: held, changedAt: _now);
    _emit(_power, _w.power);
  }

  TransferInfo? _transfer(String id) {
    for (final t in _w.transfers) {
      if (t.id == id) return t;
    }
    return null;
  }

  void _replaceTransfer(TransferInfo t) {
    _w.transfers = [for (final x in _w.transfers) x.id == t.id ? t : x];
    _emit(_transfers, List<TransferInfo>.unmodifiable(_w.transfers));
  }

  bool _transferTicking = false;

  String _startTransfer(TransferDirection dir, String remotePath, String localName, int bytes) {
    final t = TransferInfo(id: _id('t'), direction: dir, remotePath: remotePath, localName: localName, bytesTotal: bytes, state: TransferState.running, startedAt: _now, sequence: _next());
    _w.transfers = [..._w.transfers, t];
    _emit(_transfers, List<TransferInfo>.unmodifiable(_w.transfers));
    _tickTransfers();
    return t.id;
  }

  /// Progress every 100 ms (10 Hz, the bridge's coalescing rate); one queued transfer starts when one ends.
  void _tickTransfers() {
    if (_transferTicking) return;
    _transferTicking = true;
    _schedule(const Duration(milliseconds: 100), _transferTick);
  }

  void _transferTick() {
    _transferTicking = false;
    var changed = false;
    final next = <TransferInfo>[];
    for (final t in _w.transfers) {
      if (t.state != TransferState.running) {
        next.add(t);
        continue;
      }
      final total = t.bytesTotal ?? 0;
      final step = total <= 0 ? 0 : (total / 20).ceil();
      final done = (t.bytesDone + step).clamp(0, total);
      final failAt = _w.failTransfersAt[t.id];
      changed = true;
      if (failAt != null && total > 0 && done / total >= failAt) {
        next.add(t.copyWith(bytesDone: done, state: TransferState.failed, error: FailureCode.phoneOffline, finishedAt: _now, sequence: _next()));
      } else if (done >= total) {
        next.add(t.copyWith(bytesDone: total, state: TransferState.done, finishedAt: _now, sequence: _next()));
        if (t.direction == TransferDirection.upload) _addUploadedFile(t);
      } else {
        next.add(t.copyWith(bytesDone: done, sequence: _next()));
      }
    }
    if (!next.any((t) => t.state == TransferState.running)) {
      final i = next.indexWhere((t) => t.state == TransferState.queued);
      if (i >= 0) {
        next[i] = next[i].copyWith(state: TransferState.running, sequence: _next());
        changed = true;
      }
    }
    _w.transfers = next;
    if (changed) _emit(_transfers, List<TransferInfo>.unmodifiable(next));
    if (next.any((t) => t.state == TransferState.running)) _tickTransfers();
  }

  void _addUploadedFile(TransferInfo t) {
    final dir = t.remotePath;
    final name = t.localName;
    if (dir == null || name == null || !_w.files.containsKey(dir)) return;
    final path = '$dir/$name';
    if (_entry(path) != null) return;
    _w.files[dir] = [..._w.files[dir]!, VfsEntry(path: path, name: name, isDirectory: false, size: t.bytesTotal, modified: _now)];
  }

  AppEntry? _app(String packageName) {
    for (final a in _w.apps) {
      if (a.packageName == packageName) return a;
    }
    return null;
  }

  void _setApp(AppEntry a, {required bool running}) {
    _w.apps = [for (final x in _w.apps) x.packageName == a.packageName ? AppEntry(packageName: x.packageName, label: x.label, versionName: x.versionName, isSystem: x.isSystem, isRunning: running, hasIcon: x.hasIcon) : x];
    _emit(_apps, List<AppEntry>.unmodifiable(_w.apps));
  }

  Future<void> _appOp(String method, AppOperationKind kind, String packageName, void Function(AppEntry) apply) async {
    _enter(method);
    _requireOnline();
    _requirePackage(packageName);
    final a = _app(packageName);
    if (a == null) throw const ConduitFailure.notFound();
    final id = _id('op');
    _emit(_appOps, AppOperation(id: id, packageName: packageName, kind: kind, state: AppOperationState.running));
    try {
      apply(a);
    } on ConduitFailure catch (f) {
      _emit(_appOps, AppOperation(id: id, packageName: packageName, kind: kind, state: AppOperationState.failed, failure: f.code));
      rethrow;
    }
    _emit(_appOps, AppOperation(id: id, packageName: packageName, kind: kind, state: AppOperationState.done));
  }

  static AppWindowInfo _focusWin(AppWindowInfo w, bool focused) =>
      AppWindowInfo(windowId: w.windowId, packageName: w.packageName, title: w.title, displayId: w.displayId, bounds: w.bounds, isFocused: focused);

  /// 1x1 transparent PNG: a stand-in thumbnail and app icon.
  static final Uint8List _tinyPng = Uint8List.fromList(const [
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, //
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
  ]);
}

class _Task {
  _Task(this.due, this.order, this.run);

  final DateTime due;

  /// Tasks due at the same time run in the order they were scheduled.
  final int order;
  final void Function() run;
}
