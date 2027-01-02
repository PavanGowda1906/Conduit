// Port of AdbTarget.swift: the adb serials of the paired phone, shared by every place that runs
// scrcpy or adb so commands never hit another adb device on the bus. `usbSerial` comes from the
// Rust bridge's `phoneSerial()` (the serial pinned at pairing, or the only attached phone with
// Conduit); `bridgeSerial` from the Wireless scrcpy controller once verified.

import 'dart:async';

import 'package:flutter/foundation.dart';

import 'wireless_scrcpy_helpers.dart';

class AdbTarget extends ChangeNotifier {
  AdbTarget({required this.probeUsbSerial});

  /// Resolves the phone's USB serial; throws when it is not attached.
  final Future<String> Function() probeUsbSerial;

  String? _usb;
  String? _bridge;
  Timer? _timer;
  bool _probing = false;

  /// The phone over USB.
  String? get usbSerial => _usb;

  /// The phone through the encrypted Wi-Fi bridge (`127.0.0.1:<port>`), once verified.
  String? get bridgeSerial => _bridge;
  set bridgeSerial(String? s) {
    final v = s != null && WirelessScrcpy.isBridgeSerial(s) ? s : null;
    if (v == _bridge) return;
    _bridge = v;
    notifyListeners();
  }

  /// Where scrcpy goes: USB when plugged in, otherwise the verified bridge.
  String? get streamingSerial => _usb ?? _bridge;

  /// Re-reads the USB serial. Never throws.
  Future<String?> refresh() async {
    if (_probing) return _usb;
    _probing = true;
    String? next;
    try {
      final s = await probeUsbSerial();
      next = WirelessScrcpy.isUsbSerial(s) ? s : null;
    } catch (_) {
      next = null;
    } finally {
      _probing = false;
    }
    if (next != _usb) {
      _usb = next;
      notifyListeners();
    }
    return _usb;
  }

  /// Polls for the cable (plug / unplug) every [interval]. Idempotent.
  void startPolling([Duration interval = const Duration(seconds: 5)]) {
    if (_timer != null) return;
    unawaited(refresh());
    _timer = Timer.periodic(interval, (_) => refresh());
  }

  void stopPolling() {
    _timer?.cancel();
    _timer = null;
  }

  @override
  void dispose() {
    stopPolling();
    super.dispose();
  }
}
