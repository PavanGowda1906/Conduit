// Port of TunnelModel.swift: the saved pairing, tunnel state, route, latency and problem text.
// Rust owns the client; this mirrors it for the UI.

import 'dart:async';

import 'package:flutter/foundation.dart';

import '../src/rust/api/client.dart' as client;
import '../src/rust/api/discovery.dart' as discovery;
import '../src/rust/api/pairing.dart' as pairing;
import '../src/rust/api/system.dart' as sys;
import '../src/rust/api/types.dart';
import 'settings_store.dart';

class ConduitController extends ChangeNotifier {
  ConduitController(this.settings);

  final SettingsStore settings;
  PairedInfo? paired;
  TunnelState state = TunnelState.disconnected;
  Route route = const Route(kind: RouteKind.disconnected, port: 0);
  int? pingMs;
  sys.PhoneInfo? phone;
  String? problemText;
  String? error;

  /// Called when a client is created (attach stores) and when the tunnel turns active.
  void Function()? onClientCreated;
  void Function()? onActive;

  StreamSubscription<TunnelState>? _stateSub;
  StreamSubscription<Route>? _routeSub;
  Timer? _pingTimer;

  bool get isActive => state == TunnelState.active;
  bool get isPaired => paired != null;
  bool get isWifiRoute => route.kind == RouteKind.wifi;

  sys.TransportMode get transportMode => switch (settings.transportMode) {
        'usbOnly' => sys.TransportMode.usbOnly,
        'wifiOnly' => sys.TransportMode.wifiOnly,
        _ => sys.TransportMode.auto,
      };

  Future<void> start() async {
    try {
      paired = await pairing.pairedInfo();
      if (paired != null && await pairing.startSavedClient()) _clientCreated();
    } on BridgeError catch (e) {
      error = e.message;
    }
    notifyListeners();
  }

  /// After pairing (the bridge already started the client).
  Future<void> onPaired() async {
    paired = await pairing.pairedInfo();
    _clientCreated();
    notifyListeners();
  }

  void _clientCreated() {
    _applyTransportMode();
    try {
      discovery.startDiscovery();
    } on BridgeError {
      // Wi-Fi discovery is best effort; USB still works.
    }
    _watch();
    onClientCreated?.call();
  }

  void setTransportMode(sys.TransportMode m) {
    settings.transportMode = switch (m) {
      sys.TransportMode.auto => 'auto',
      sys.TransportMode.usbOnly => 'usbOnly',
      sys.TransportMode.wifiOnly => 'wifiOnly',
    };
    _applyTransportMode();
    notifyListeners();
  }

  void _applyTransportMode() {
    try {
      sys.setTransportMode(mode: transportMode);
    } on BridgeError {
      // Applied when the client exists.
    }
  }

  void _watch() {
    _stateSub?.cancel();
    _routeSub?.cancel();
    _stateSub = client.watchState().listen((s) {
      final wasActive = isActive;
      state = s;
      if (s == TunnelState.active) {
        phone = sys.phoneInfo();
        problemText = null;
        if (!wasActive) onActive?.call();
      } else {
        route = const Route(kind: RouteKind.disconnected, port: 0);
        final p = sys.connectionProblem();
        problemText = p == null ? null : describe(p, transportMode);
      }
      _updatePing();
      notifyListeners();
    });
    _routeSub = client.watchRoute().listen((r) {
      route = r;
      _updatePing();
      notifyListeners();
    });
  }

  void _updatePing() {
    final up = isActive && route.kind != RouteKind.disconnected;
    if (!up) {
      _pingTimer?.cancel();
      _pingTimer = null;
      pingMs = null;
      return;
    }
    if (_pingTimer != null) return;
    _ping();
    _pingTimer = Timer.periodic(const Duration(seconds: 15), (_) => _ping());
  }

  Future<void> _ping() async {
    try {
      pingMs = (await client.pingMs()).toInt();
      notifyListeners();
    } on BridgeError {
      // Latency is best effort.
    }
  }

  Future<void> connect() async {
    if (!isPaired) return;
    if (!client.hasClient()) {
      await pairing.startSavedClient();
      _clientCreated();
    } else {
      await client.connect();
    }
  }

  Future<void> disconnect() async => client.disconnect();

  Future<void> toggleConnection() => state == TunnelState.disconnected ? connect() : disconnect();

  Future<void> unpair() async {
    await _stateSub?.cancel();
    await _routeSub?.cancel();
    _pingTimer?.cancel();
    _pingTimer = null;
    await pairing.unpair();
    paired = null;
    phone = null;
    state = TunnelState.disconnected;
    route = const Route(kind: RouteKind.disconnected, port: 0);
    pingMs = null;
    notifyListeners();
  }

  String get stateLabel => switch (state) {
        TunnelState.disconnected => 'Disconnected',
        TunnelState.ensuringForward => 'Setting up ADB forward…',
        TunnelState.startingService => 'Starting phone service…',
        TunnelState.connecting => 'Connecting…',
        TunnelState.handshaking => 'Authenticating…',
        TunnelState.active => 'Connected',
        TunnelState.reconnecting => 'Reconnecting…',
      };

  /// "USB" / "Wi-Fi" route medium name.
  String get routeMedium => switch (route.kind) {
        RouteKind.usb => 'USB',
        RouteKind.wifi => 'Wi-Fi',
        RouteKind.disconnected => '',
      };

  /// "USB · 2 ms" badge text, or the state label when there is no route.
  String get routeLabel {
    if (route.kind == RouteKind.disconnected) return stateLabel;
    return pingMs == null ? routeMedium : '$routeMedium · $pingMs ms';
  }

  /// "V2503 (Android API 37)".
  String? get peerDescription => phone == null ? null : '${phone!.model} (Android API ${phone!.sdkInt})';

  static String describe(sys.ConnectionProblem p, sys.TransportMode mode) => switch (p.problem) {
        sys.Problem.localNetworkBlocked =>
          'Windows is blocking Conduit from your local network. Allow Conduit in Windows Defender Firewall for private networks.',
        sys.Problem.noLanAddress => 'No Wi-Fi address for your phone yet. Pair via QR on the same Wi-Fi or hotspot.',
        sys.Problem.phoneUnreachable =>
          "Your phone isn't answering on Wi-Fi. Check both are on the same network and Conduit is running on the phone.",
        sys.Problem.connectionRefused =>
          'Your phone refused the connection. Open Conduit on the phone and turn on Encrypted Wi-Fi.',
        sys.Problem.authRejected => "Your phone rejected this PC's key. Pair again via QR.",
        sys.Problem.pausedOnPhone =>
          'You disconnected this PC on the phone. Tap Reconnect in Conduit on the phone and it reconnects by itself.',
        sys.Problem.turnedOffOnPhone =>
          'Conduit is turned off on the phone. Turn it on in the Conduit app on the phone and it reconnects by itself.',
        sys.Problem.usbUnavailable => mode == sys.TransportMode.usbOnly
            ? 'No phone on USB. Plug it in, or switch Connection Mode to Auto.'
            : "Phone isn't on USB and no Wi-Fi address is known yet. Plug in USB or pair via QR.",
        sys.Problem.other => p.message,
      };

  @override
  void dispose() {
    _stateSub?.cancel();
    _routeSub?.cancel();
    _pingTimer?.cancel();
    super.dispose();
  }
}
