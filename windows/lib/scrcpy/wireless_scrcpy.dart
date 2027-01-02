// Port of macos/Conduit/WirelessScrcpyController.swift: Wireless scrcpy over the encrypted ADB
// bridge.
//
// Arming (cable required): turns the phone's switch on, reads `ro.serialno`, moves adbd to a random
// port in 49152-65535 with `adb -s <usb serial> tcpip <port>` (skipped when it already listens on
// one; never 5555) and tells the phone that port. Off the cable, on Wi-Fi: starts the loopback
// proxy, runs `adb connect 127.0.0.1:<port>`, and only uses the device once `ro.serialno` matches
// the phone that was armed. Disarming runs `adb -s <serial> usb` over USB or through the bridge.
//
// Every `adb connect` this class makes is `adb disconnect`-ed on stop, mismatch, disarm, unpair and
// quit, and a serial left behind by a crash is removed on the next launch. The verified serial is
// published to the Rust transport (`setAdbBridgeSerial`) and to [AdbTarget].
//
// Persisted (non-secret) under the Mac's keys: `conduit.wirelessScrcpy.armedSerialNo`, `.armedPort`,
// `.lastBridgeSerial`, `.idleAutoDisarm`.

import 'dart:async';

import 'package:flutter/foundation.dart';

import '../src/rust/api/adb_bridge.dart' as rb;
import '../src/rust/api/types.dart';
import 'adb_runner.dart';
import 'adb_target.dart';
import 'wireless_scrcpy_helpers.dart';

/// The phone-side bridge calls (Rust by default; faked in tests).
abstract class AdbBridgeApi {
  rb.AdbBridgeState state();
  Stream<rb.AdbBridgeState> watch();
  Future<rb.AdbBridgeState> setEnabled(bool enabled);
  Future<rb.AdbBridgeState> arm(int port);
  Future<rb.AdbBridgeState> disarm();
  Future<int> start();
  Future<void> stop();
  Future<void> setSerial(String? serial);
}

/// Switched off: this class moved adbd away from port 5555, which Shizuku shares. The app on the contract does it right
/// (`rust/host/src/wireless.rs`).
class RustAdbBridgeApi implements AdbBridgeApi {
  const RustAdbBridgeApi();
  static const _off = rb.AdbBridgeState(supported: false, enabled: false, ready: false);
  @override
  rb.AdbBridgeState state() => _off;
  @override
  Stream<rb.AdbBridgeState> watch() => const Stream.empty();
  @override
  Future<rb.AdbBridgeState> setEnabled(bool enabled) async => _off;
  @override
  Future<rb.AdbBridgeState> arm(int port) => throw UnsupportedError('wireless scrcpy');
  @override
  Future<rb.AdbBridgeState> disarm() async => _off;
  @override
  Future<int> start() => throw UnsupportedError('wireless scrcpy');
  @override
  Future<void> stop() async {}
  @override
  Future<void> setSerial(String? serial) async {}
}

enum WirelessOperation {
  enabling('Turning on…'),
  arming('Arming…'),
  connecting('Connecting…'),
  disarming('Disarming…');

  const WirelessOperation(this.label);
  final String label;
}

class _Failure implements Exception {
  const _Failure(this.message);
  final String message;
  @override
  String toString() => message;
}

class WirelessScrcpyController extends ChangeNotifier {
  WirelessScrcpyController({
    required this.target,
    required this.adb,
    required this._read,
    required this._write,
    this.api = const RustAdbBridgeApi(),
    this.retryBackoff = const Duration(seconds: 30),
    this.pollInterval = const Duration(milliseconds: 400),
  }) {
    target.addListener(_targetChanged);
  }

  static const keyArmedSerialNo = 'conduit.wirelessScrcpy.armedSerialNo';
  static const keyArmedPort = 'conduit.wirelessScrcpy.armedPort';
  static const keyLastBridgeSerial = 'conduit.wirelessScrcpy.lastBridgeSerial';
  static const keyIdleAutoDisarm = 'conduit.wirelessScrcpy.idleAutoDisarm';

  final AdbTarget target;
  final AdbRun adb;
  final AdbBridgeApi api;
  final Object? Function(String) _read;
  final void Function(String, Object?) _write;
  final Duration retryBackoff;
  final Duration pollInterval;

  rb.AdbBridgeState info = const rb.AdbBridgeState(supported: false, enabled: false, ready: false);

  /// `127.0.0.1:<port>` once connected and verified; scrcpy uses it while off the cable.
  String? bridgeSerial;
  WirelessOperation? busy;
  String? lastError;

  /// Something worth knowing that is not a failure.
  String? notice;

  /// True while something uses adb through the phone (any scrcpy window).
  bool Function()? activityProbe;

  bool _attached = false;
  StreamSubscription<rb.AdbBridgeState>? _sub;
  bool _tunnelActive = false;
  bool _peerKnown = false;
  String? _wifiHost;
  String? _connectedHost;
  DateTime _retryAfter = DateTime.fromMillisecondsSinceEpoch(0);
  DateTime _lastActivity = DateTime.now();
  Timer? _idleTimer;
  int _healthFailures = 0;
  bool _healthCheckRunning = false;
  bool _disposed = false;

  String? get _usbSerial => target.usbSerial;

  void _notify() {
    if (!_disposed) notifyListeners();
  }

  IdleAutoDisarm get idleAutoDisarm => IdleAutoDisarm.fromRaw(_string(keyIdleAutoDisarm));
  set idleAutoDisarm(IdleAutoDisarm v) {
    _write(keyIdleAutoDisarm, v.raw);
    _lastActivity = DateTime.now();
    _notify();
  }

  // State for the UI and routing

  /// Connected and verified: the stream route may pick the bridge.
  bool get isReady => bridgeSerial != null;
  bool get isArmed => info.armedPort != null;
  bool get isEnabled => info.enabled;
  bool get usbAttached => _usbSerial != null;

  /// This PC armed the phone before, the switch is still on, but the phone no longer has a port
  /// (it restarted, or adb was reset).
  bool get needsRearm => _tunnelActive && info.supported && info.enabled && !isArmed && _armedPort != null;

  /// The phone forwards nothing, but adbd may still listen on the port this PC armed.
  bool get portMayBeOpen => !isArmed && !info.enabled && _armedPort != null;

  bool get canToggle => _tunnelActive && info.supported && busy == null;
  bool get canArm => _tunnelActive && info.supported && _usbSerial != null && busy == null;
  bool get canDisarm => _tunnelActive && info.supported && busy == null && (isArmed || (portMayBeOpen && _usbSerial != null));

  /// Short chip text.
  String get statusLabel {
    if (busy != null) return busy!.label;
    if (!_tunnelActive) return 'Phone offline';
    if (!info.supported) return _peerKnown ? 'Update phone app' : 'Checking phone…';
    if (bridgeSerial != null) return 'Connected · encrypted';
    if (!info.enabled) return portMayBeOpen ? 'Off on phone' : 'Off';
    if (info.armedPort != null) return 'Armed · port ${info.armedPort}';
    if (needsRearm) return _usbSerial != null ? 'Ready to re-arm' : 'Re-arm needed';
    return _usbSerial != null ? 'Ready to arm' : 'Needs cable once';
  }

  bool get statusIsPositive => bridgeSerial != null || isArmed;

  /// One sentence on what happens next.
  String get statusDetail {
    final usb = _usbSerial != null;
    if (!_tunnelActive) return 'Connect your phone to set up Wireless scrcpy.';
    if (!info.supported) {
      return _peerKnown ? 'Update Conduit on the phone to use stock scrcpy over Wi-Fi.' : 'Waiting for the phone to say hello…';
    }
    if (bridgeSerial != null) return 'Mirror, PC Mode, App Windows and Camera run through the encrypted bridge.';
    if (!info.enabled) {
      if (portMayBeOpen) {
        return usb
            ? "Turned off on the phone. Tap Disarm to close the phone's adb port now."
            : "Turned off on the phone. Its adb port stays open until you plug in and disarm, or the phone restarts.";
      }
      return 'Stock scrcpy over Wi-Fi, end-to-end encrypted. Needs the cable once to arm.';
    }
    if (needsRearm) {
      return usb
          ? "The phone restarted, so its adb port closed. Tap Arm via USB to re-arm."
          : "The phone restarted, so its adb port closed. Plug in once to re-arm.";
    }
    if (isArmed) return usb ? 'Armed. Unplug the cable and scrcpy continues over encrypted Wi-Fi.' : 'Armed. Waiting for the phone on Wi-Fi…';
    return usb ? 'Plugged in: tap Arm via USB.' : 'Plug the phone in once to arm. After a phone restart, arm again.';
  }

  // Inputs

  /// Subscribes to the phone's bridge state (call once a client exists) and starts the 15 s timer.
  void attach() {
    if (_attached && bridgeSerial != null) unawaited(_teardownBridge());
    _attached = true;
    _sub?.cancel();
    try {
      _sub = api.watch().listen(_received, onError: (_) {});
    } catch (_) {
      _sub = null;
    }
    _refreshInfo();
    _idleTimer ??= Timer.periodic(const Duration(seconds: 15), (_) {
      _reconcile();
      _checkIdle();
      _checkBridgeHealth();
    });
  }

  /// Tunnel state: `wifiHost` is null unless the route is Wi-Fi. `peerKnown` once the phone said hello.
  void update({required bool tunnelActive, String? wifiHost, bool peerKnown = true}) {
    final changed = tunnelActive != _tunnelActive || wifiHost != _wifiHost || peerKnown != _peerKnown;
    _tunnelActive = tunnelActive;
    _wifiHost = wifiHost;
    _peerKnown = peerKnown;
    if (changed) {
      _refreshInfo();
      _notify();
    }
    _reconcile();
  }

  void _targetChanged() {
    _notify();
    _reconcile();
  }

  /// From scrcpy's change hook: any open window counts as activity for idle auto-disarm.
  void scrcpyActivity(bool active) {
    if (active) _lastActivity = DateTime.now();
  }

  void _refreshInfo() {
    if (!_attached) return;
    try {
      info = api.state();
    } catch (_) {
      // No client yet.
    }
  }

  void _received(rb.AdbBridgeState s) {
    if (s == info) return;
    info = s;
    _reconcile();
    _notify();
  }

  // Actions

  /// The Settings switch. On: the phone switch, then arming when plugged in. Off: disarm.
  void setEnabled(bool on) {
    if (on) {
      _perform(WirelessOperation.enabling, () async {
        info = await api.setEnabled(true);
        _lastActivity = DateTime.now();
      }, then: () {
        if (_usbSerial != null) arm();
      });
    } else {
      disarm(turnOff: true);
    }
  }

  /// Arm Wireless scrcpy via USB.
  void arm() {
    final usb = _usbSerial;
    if (!canArm || usb == null) return;
    _perform(WirelessOperation.arming, () async {
      info = await api.setEnabled(true);
      final serialNo = WirelessScrcpy.parseSerialNo(await _out(WirelessScrcpy.getSerialNo(usb)));
      if (serialNo == null) throw const _Failure("Couldn't read the phone's serial number over USB.");
      final current = WirelessScrcpy.parseTcpPort(await _out(WirelessScrcpy.getTcpPort(usb)));
      final plan = WirelessScrcpy.armPlan(currentTcpPort: current, freshPort: WirelessScrcpy.randomArmedPort());
      // Tell the phone first: restarting adbd below can drop a USB control tunnel.
      info = await api.arm(plan.port);
      if (!plan.reuse) {
        final r = await adb(WirelessScrcpy.tcpip(usb, plan.port), timeout: const Duration(seconds: 15));
        if (r?.succeeded != true) {
          await _try(api.disarm);
          throw _Failure("adb couldn't move the phone to port ${plan.port}.");
        }
        await _waitForUsbDevice(usb);
        final now = WirelessScrcpy.parseTcpPort(await _out(WirelessScrcpy.getTcpPort(usb)));
        if (now != plan.port) {
          await _try(api.disarm);
          throw _Failure("The phone's adb didn't switch to port ${plan.port}.");
        }
      }
      _armedSerialNo = serialNo;
      _armedPort = plan.port;
      _lastActivity = DateTime.now();
      notice = 'Armed on port ${plan.port}. Unplug the cable to keep using scrcpy over encrypted Wi-Fi.';
    });
  }

  /// Disarm: `adb usb` over USB, or cable-free through the bridge, then the phone forgets the port.
  void disarm({bool turnOff = false}) {
    _perform(WirelessOperation.disarming, () async {
      var closed = false;
      final t = _usbSerial ?? bridgeSerial;
      if (t != null) {
        final viaUsb = t == _usbSerial;
        final r = await adb(WirelessScrcpy.usb(t), timeout: const Duration(seconds: 10));
        closed = r != null && WirelessScrcpy.didRestartInUsbMode(r.output);
        if (closed && viaUsb) {
          try {
            await _waitForUsbDevice(t);
          } catch (_) {
            // Reported by the next state refresh.
          }
        }
      }
      await _teardownBridge();
      info = await _retrying(api.disarm);
      if (turnOff) info = await _retrying(() => api.setEnabled(false));
      _armedPort = null;
      if (!closed) {
        notice = "The phone stopped forwarding, but its adb port stays open until the phone restarts or you disarm with the cable plugged in.";
      }
    });
  }

  /// Unpair on the PC: drop the bridge and forget what was armed.
  void forgetPairing() {
    unawaited(_teardownBridge());
    _armedSerialNo = null;
    _armedPort = null;
    info = const rb.AdbBridgeState(supported: false, enabled: false, ready: false);
    _notify();
  }

  /// Removes a bridge serial a previous run left in `adb devices` (crash, force quit).
  void cleanupStaleEntry() {
    final stale = _lastBridgeSerial;
    if (stale == null || bridgeSerial != null || !WirelessScrcpy.isBridgeSerial(stale)) return;
    _lastBridgeSerial = null;
    unawaited(adb(WirelessScrcpy.disconnect(stale), timeout: const Duration(seconds: 5)));
  }

  /// App quit: short and best effort.
  Future<void> shutdown() async {
    _idleTimer?.cancel();
    await _sub?.cancel();
    await _try(() => api.setSerial(null));
    final s = bridgeSerial;
    if (s != null) await adb(WirelessScrcpy.disconnect(s), timeout: const Duration(milliseconds: 1500));
    await _try(api.stop);
    bridgeSerial = null;
    target.bridgeSerial = null;
    _lastBridgeSerial = null;
  }

  // Bridge lifecycle

  void _reconcile() {
    if (busy != null) return;
    final wanted = _tunnelActive && _wifiHost != null && _usbSerial == null && info.supported && info.enabled && info.armedPort != null && _armedSerialNo != null;
    if (bridgeSerial != null) {
      if (!wanted || _wifiHost != _connectedHost) unawaited(_teardownBridge().then((_) => _reconcile()));
      return;
    }
    final host = _wifiHost;
    if (!wanted || host == null || DateTime.now().isBefore(_retryAfter)) return;
    _perform(WirelessOperation.connecting, () => _connectBridge(host), quiet: true);
  }

  Future<void> _connectBridge(String host) async {
    final port = await api.start();
    final serial = WirelessScrcpy.bridgeSerial(port);
    _lastBridgeSerial = serial;
    try {
      final r = await adb(WirelessScrcpy.connect(serial), timeout: const Duration(seconds: 10));
      final c = WirelessScrcpy.parseConnect(r?.output ?? '');
      if (c.failed) throw _Failure("adb couldn't connect through the bridge: ${c.message}");
      String? state;
      for (var i = 0; i < 20; i++) {
        state = WirelessScrcpy.parseState(await _out(WirelessScrcpy.getState(serial), timeout: const Duration(seconds: 3)));
        if (state == 'device' || state == 'unauthorized') break;
        await Future<void>.delayed(pollInterval);
      }
      if (state == 'unauthorized') throw const _Failure('The phone asked to allow USB debugging for this PC. Allow it, then try again.');
      if (state != 'device') throw const _Failure("The phone's adb didn't answer through the bridge.");
      final serialNo = WirelessScrcpy.parseSerialNo(await _out(WirelessScrcpy.getSerialNo(serial)));
      final expected = _armedSerialNo;
      if (expected == null || serialNo != expected) {
        throw const _Failure('A different device answered through the bridge, so Conduit disconnected it.');
      }
    } catch (_) {
      await adb(WirelessScrcpy.disconnect(serial), timeout: const Duration(seconds: 5));
      await _try(api.stop);
      _lastBridgeSerial = null;
      _retryAfter = DateTime.now().add(retryBackoff);
      rethrow;
    }
    bridgeSerial = serial;
    _connectedHost = host;
    target.bridgeSerial = serial;
    // Cable-free phone -> PC clipboard sync runs through the verified bridge.
    await _try(() => api.setSerial(serial));
    _healthFailures = 0;
    _lastActivity = DateTime.now();
    _retryAfter = DateTime.fromMillisecondsSinceEpoch(0);
  }

  /// `adb disconnect` first so adb never keeps an offline localhost entry, then stop the proxy.
  Future<void> _teardownBridge() async {
    final serial = bridgeSerial;
    if (serial == null) {
      if (_attached) await _try(api.stop);
      return;
    }
    bridgeSerial = null;
    _connectedHost = null;
    target.bridgeSerial = null;
    // Stop the clipboard agent first, so it never outlives the adb device it runs on.
    await _try(() => api.setSerial(null));
    _notify();
    await adb(WirelessScrcpy.disconnect(serial), timeout: const Duration(seconds: 5));
    await _try(api.stop);
    _lastBridgeSerial = null;
  }

  // Bridge health: re-attach an offline bridge device; after three failed checks, rebuild.

  void _checkBridgeHealth() {
    final serial = bridgeSerial;
    if (serial == null || busy != null || _healthCheckRunning) return;
    _healthCheckRunning = true;
    unawaited(() async {
      try {
        if (await _deviceReady(serial)) {
          _healthFailures = 0;
          return;
        }
        await adb(WirelessScrcpy.connect(serial), timeout: const Duration(seconds: 8));
        if (await _deviceReady(serial) && await _verified(serial)) {
          _healthFailures = 0;
          return;
        }
        _healthFailures++;
        if (_healthFailures < 3 || bridgeSerial != serial) return;
        _healthFailures = 0;
        await _teardownBridge();
        _reconcile();
      } finally {
        _healthCheckRunning = false;
      }
    }());
  }

  Future<bool> _deviceReady(String serial) async =>
      WirelessScrcpy.parseState(await _out(WirelessScrcpy.getState(serial), timeout: const Duration(seconds: 3))) == 'device';

  Future<bool> _verified(String serial) async {
    final expected = _armedSerialNo;
    return expected != null && WirelessScrcpy.parseSerialNo(await _out(WirelessScrcpy.getSerialNo(serial))) == expected;
  }

  // Idle auto-disarm

  void _checkIdle() {
    if (idleAutoDisarm == IdleAutoDisarm.off || !isArmed || busy != null) return;
    if (activityProbe?.call() == true) {
      _lastActivity = DateTime.now();
      return;
    }
    // Only when the port can actually be closed: over USB or through the bridge.
    if (_usbSerial == null && bridgeSerial == null) return;
    if (idleAutoDisarm.isDue(lastActivity: _lastActivity, now: DateTime.now())) disarm();
  }

  // Plumbing

  /// Runs one operation at a time, then re-evaluates the bridge. `quiet` keeps the messages.
  void _perform(WirelessOperation op, Future<void> Function() body, {bool quiet = false, void Function()? then}) {
    if (busy != null || !_attached) return;
    busy = op;
    if (!quiet) {
      lastError = null;
      notice = null;
    }
    _notify();
    unawaited(() async {
      try {
        await body();
        busy = null;
        then?.call();
      } catch (e) {
        busy = null;
        lastError = _message(e);
      }
      _refreshInfo();
      _notify();
      _reconcile();
    }());
  }

  Future<String> _out(List<String> args, {Duration timeout = const Duration(seconds: 8)}) async =>
      (await adb(args, timeout: timeout))?.output ?? '';

  /// `adb tcpip` / `adb usb` restart adbd: wait for the USB device to come back.
  Future<void> _waitForUsbDevice(String serial) async {
    for (var i = 0; i < 30; i++) {
      await Future<void>.delayed(const Duration(milliseconds: 500));
      if (WirelessScrcpy.parseState(await _out(WirelessScrcpy.getState(serial), timeout: const Duration(seconds: 3))) == 'device') return;
    }
    throw const _Failure("The phone didn't come back on USB after adb restarted.");
  }

  /// Control calls right after an adbd restart can race a USB tunnel reconnect.
  Future<T> _retrying<T>(Future<T> Function() call) async {
    Object? last;
    for (var attempt = 0; attempt < 4; attempt++) {
      try {
        return await call();
      } on BridgeError catch (e) {
        if (e.kind != ErrorKind.notConnected && e.kind != ErrorKind.timeout) rethrow;
        last = e;
        await Future<void>.delayed(Duration(milliseconds: 750 * (attempt + 1)));
      }
    }
    throw last ?? const _Failure("The phone isn't connected.");
  }

  static Future<void> _try(Future<Object?> Function() f) async {
    try {
      await f();
    } catch (_) {
      // Best effort.
    }
  }

  static String _message(Object e) {
    if (e is BridgeError) {
      switch (e.kind) {
        case ErrorKind.notConnected:
          return "The phone isn't connected.";
        case ErrorKind.timeout:
          return "The phone didn't answer in time.";
        case ErrorKind.remote:
          return switch (e.status) {
            409 => 'Turn Wireless scrcpy on first.',
            404 => 'Update Conduit on the phone to use Wireless scrcpy.',
            503 => "Wireless scrcpy isn't available on the phone.",
            _ => 'The phone answered with status ${e.status}.',
          };
        case ErrorKind.invalidArgument:
          return 'Invalid setting: ${e.message}.';
        default:
          return 'Wireless scrcpy failed: ${e.message}';
      }
    }
    return e.toString();
  }

  // Persistence (non-secret: a port number and a hardware serial)

  String? get _armedSerialNo => _string(keyArmedSerialNo);
  set _armedSerialNo(String? v) => _write(keyArmedSerialNo, v);

  int? get _armedPort {
    final v = _read(keyArmedPort);
    return v is int && WirelessScrcpy.isValidArmedPort(v) ? v : null;
  }

  set _armedPort(int? v) => _write(keyArmedPort, v);

  String? get _lastBridgeSerial => _string(keyLastBridgeSerial);

  String? _string(String key) {
    final v = _read(key);
    return v is String ? v : null;
  }
  set _lastBridgeSerial(String? v) => _write(keyLastBridgeSerial, v);

  @override
  void dispose() {
    _disposed = true;
    _idleTimer?.cancel();
    _sub?.cancel();
    target.removeListener(_targetChanged);
    super.dispose();
  }
}
