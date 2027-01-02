// Port of WirelessScrcpyHelpers.swift: pure helpers for Wireless scrcpy over the encrypted ADB
// bridge. No I/O: the controller runs adb and feeds its output here. The adb argument arrays are
// built here too, so they are unit-tested without ever running `adb tcpip`.

import 'dart:math' as math;

abstract final class WirelessScrcpy {
  /// `adb tcpip` is armed only in the IANA dynamic range, never on 5555.
  static const armedPortMin = 49152;
  static const armedPortMax = 65535;

  static bool isValidArmedPort(int port) => port >= armedPortMin && port <= armedPortMax;

  static int randomArmedPort([math.Random? rng]) =>
      armedPortMin + (rng ?? math.Random.secure()).nextInt(armedPortMax - armedPortMin + 1);

  /// The adb serial of the bridge proxy: always loopback, never the phone's LAN address.
  static String bridgeSerial(int localPort) => '127.0.0.1:$localPort';

  /// True for serials this app creates for the bridge, so tuning and cleanup never touch an
  /// unrelated adb device such as an emulator or another TCP device.
  static bool isBridgeSerial(String serial) {
    const prefix = '127.0.0.1:';
    if (!serial.startsWith(prefix)) return false;
    final rest = serial.substring(prefix.length);
    if (!RegExp(r'^\d{1,5}$').hasMatch(rest)) return false;
    final port = int.parse(rest);
    if (port > 65535) return false;
    // adb owns 5037 and probes 5554-5585 for emulators (5555 included); the bridge never binds those.
    return port != 0 && port != 5037 && !(port >= 5554 && port <= 5585);
  }

  /// A USB serial as `phoneSerial()` reports it: no `host:port`, no mDNS service name.
  static bool isUsbSerial(String s) =>
      s.isNotEmpty && s.length <= 64 && RegExp(r'^[A-Za-z0-9._-]+$').hasMatch(s) && !s.contains('._adb-tls') && !s.endsWith('._tcp');

  /// Parses `adb connect <serial>` output. adb exits 0 even on failure, so the text decides.
  static ConnectResult parseConnect(String output) {
    final text = output.trim();
    final lower = text.toLowerCase();
    if (lower.startsWith('already connected to')) return const ConnectResult.alreadyConnected();
    if (lower.startsWith('connected to')) return const ConnectResult.connected();
    final first = text.split(RegExp(r'[\r\n]+')).first;
    return ConnectResult.failed(first.length > 160 ? first.substring(0, 160) : first);
  }

  /// `getprop service.adb.tcp.port`: the armed port, or null for unset, `0`, or junk.
  static int? parseTcpPort(String output) {
    final text = output.trim();
    if (!RegExp(r'^\d{1,5}$').hasMatch(text)) return null;
    final port = int.parse(text);
    return port == 0 || port > 65535 ? null : port;
  }

  /// `getprop ro.serialno`, validated to the characters a hardware serial uses.
  static String? parseSerialNo(String output) {
    final text = output.trim();
    if (text.isEmpty || text.length > 64) return null;
    return RegExp(r'^[A-Za-z0-9._-]+$').hasMatch(text) ? text : null;
  }

  /// `adb get-state` output: `device`, `offline`, `unauthorized`, ...
  static String? parseState(String output) {
    final text = output.trim();
    if (text.isEmpty || text.toLowerCase().startsWith('error')) return null;
    return text.split(RegExp(r'[\r\n]+')).first;
  }

  /// `adb usb` succeeded when adbd said it is restarting in USB mode.
  static bool didRestartInUsbMode(String output) => output.toLowerCase().contains('restarting in usb mode');

  static ArmPlan armPlan({int? currentTcpPort, required int freshPort}) {
    if (currentTcpPort != null && isValidArmedPort(currentTcpPort)) return ArmPlan(currentTcpPort, reuse: true);
    return ArmPlan(freshPort, reuse: false);
  }

  // adb argument arrays (validated; every device command carries `-s`).

  static List<String> _device(String serial, List<String> rest) {
    if (!isUsbSerial(serial) && !isBridgeSerial(serial)) throw ArgumentError('invalid adb serial');
    return ['-s', serial, ...rest];
  }

  static List<String> getSerialNo(String serial) => _device(serial, ['shell', 'getprop', 'ro.serialno']);
  static List<String> getTcpPort(String serial) => _device(serial, ['shell', 'getprop', 'service.adb.tcp.port']);
  static List<String> getState(String serial) => _device(serial, ['get-state']);

  /// `adb -s <usb serial> tcpip <port>`: USB serials only, dynamic-range ports only (never 5555).
  static List<String> tcpip(String usbSerial, int port) {
    if (!isUsbSerial(usbSerial)) throw ArgumentError('tcpip needs the USB serial');
    if (!isValidArmedPort(port)) throw ArgumentError('port outside 49152-65535');
    return ['-s', usbSerial, 'tcpip', '$port'];
  }

  /// `adb -s <serial> usb`: back to USB mode (closes the TCP port).
  static List<String> usb(String serial) => _device(serial, ['usb']);

  /// `adb connect` / `adb disconnect` are host commands; only bridge serials are ever passed.
  static List<String> connect(String bridge) {
    if (!isBridgeSerial(bridge)) throw ArgumentError('not a bridge serial');
    return ['connect', bridge];
  }

  static List<String> disconnect(String bridge) {
    if (!isBridgeSerial(bridge)) throw ArgumentError('not a bridge serial');
    return ['disconnect', bridge];
  }
}

class ConnectResult {
  const ConnectResult.connected() : kind = 'connected', message = null;
  const ConnectResult.alreadyConnected() : kind = 'alreadyConnected', message = null;
  const ConnectResult.failed(String this.message) : kind = 'failed';

  final String kind;
  final String? message;
  bool get failed => kind == 'failed';

  @override
  bool operator ==(Object other) => other is ConnectResult && other.kind == kind && other.message == message;
  @override
  int get hashCode => Object.hash(kind, message);
}

/// What to do about the adbd TCP port when arming: reuse a dynamic-range port adbd already listens
/// on (no adbd restart), or re-arm on a fresh random port (nothing armed, or a port such as 5555).
class ArmPlan {
  const ArmPlan(this.port, {required this.reuse});
  final int port;
  final bool reuse;

  @override
  bool operator ==(Object other) => other is ArmPlan && other.port == port && other.reuse == reuse;
  @override
  int get hashCode => Object.hash(port, reuse);
}

/// Opt-in automatic disarm after a quiet period. Off by default: re-arming needs the cable.
/// Stored under `conduit.wirelessScrcpy.idleAutoDisarm` with the Mac's raw values.
enum IdleAutoDisarm {
  off('off', 'Off', null),
  thirtyMinutes('thirtyMinutes', '30 min', Duration(minutes: 30)),
  twoHours('twoHours', '2 h', Duration(hours: 2));

  const IdleAutoDisarm(this.raw, this.label, this.interval);

  final String raw;
  final String label;
  final Duration? interval;

  static IdleAutoDisarm fromRaw(String? raw) => values.firstWhere((v) => v.raw == raw, orElse: () => off);

  bool isDue({required DateTime lastActivity, required DateTime now}) {
    final i = interval;
    return i != null && now.difference(lastActivity) >= i;
  }
}
