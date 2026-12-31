// Port of Helpers/PhoneSystemControls.swift: pure model of the phone system controls PC Mode's
// Quick Settings drives over `adb shell` (UID 2000). Every command is a constant; the read-back
// parser takes the phone's own output. No I/O. Hotspot is left out: `cmd tethering` has no shell
// implementation and `cmd wifi` has no soft AP start command on user builds.

import 'phone_tasks.dart';

/// The phone's ringer, `settings get global mode_ringer` (AudioManager.RINGER_MODE_*).
enum PhoneRingerMode {
  silent(0, 'SILENT', 'Mute'),
  vibrate(1, 'VIBRATE', 'Vibrate'),
  normal(2, 'NORMAL', 'Ring');

  const PhoneRingerMode(this.value, this.shellName, this.title);

  final int value;

  /// `cmd audio set-ringer-mode` argument.
  final String shellName;
  final String title;

  /// Quick Settings cycles Ring -> Vibrate -> Mute -> Ring.
  PhoneRingerMode get next => switch (this) {
        normal => vibrate,
        vibrate => silent,
        silent => normal,
      };

  static PhoneRingerMode? fromValue(int? v) {
    for (final m in values) {
      if (m.value == v) return m;
    }
    return null;
  }
}

/// On/off phone controls.
enum PhoneSystemToggle {
  wifi('Wi-Fi'),
  mobileData('Mobile Data'),
  bluetooth('Bluetooth'),
  airplane('Airplane'),
  doNotDisturb('Do Not Disturb'),
  location('Location');

  const PhoneSystemToggle(this.title);
  final String title;

  /// Whether turning this control `on` / off can cut a Conduit link that runs over Wi-Fi. Wi-Fi
  /// off and airplane mode on always can. On the phone's own Mobile Hotspot the phone's Wi-Fi
  /// client is already off, and turning it on can stop the hotspot on phones that can't run both
  /// at once, so Wi-Fi changes in either direction count there.
  bool cutsWirelessLink({required bool turningOn, required bool phoneHotspot}) => switch (this) {
        wifi => !turningOn || phoneHotspot,
        airplane => turningOn,
        mobileData || bluetooth || doNotDisturb || location => false,
      };

  /// Windows port rule (stricter than the Mac): while this PC is on the phone's own Mobile Hotspot,
  /// Wi-Fi in either direction and Airplane on are refused outright, whatever the route, because
  /// either can stop the hotspot and cut this PC's only link (and its internet).
  bool refusedOnHotspot({required bool turningOn}) => switch (this) {
        wifi => true,
        airplane => turningOn,
        mobileData || bluetooth || doNotDisturb || location => false,
      };
}

/// What the phone reported. Null fields were missing or unreadable.
class PhoneSystemState {
  const PhoneSystemState({this.wifi, this.mobileData, this.bluetooth, this.airplane, this.ringer, this.doNotDisturb, this.location});

  final bool? wifi;
  final bool? mobileData;
  final bool? bluetooth;
  final bool? airplane;
  final PhoneRingerMode? ringer;
  final bool? doNotDisturb;
  final bool? location;

  bool? operator [](PhoneSystemToggle t) => switch (t) {
        PhoneSystemToggle.wifi => wifi,
        PhoneSystemToggle.mobileData => mobileData,
        PhoneSystemToggle.bluetooth => bluetooth,
        PhoneSystemToggle.airplane => airplane,
        PhoneSystemToggle.doNotDisturb => doNotDisturb,
        PhoneSystemToggle.location => location,
      };

  /// Parses `PhoneSystemCommand.read`: `key=value` lines from `settings list global`, then
  /// `location=true|false`. Unknown keys and junk lines are ignored.
  static PhoneSystemState parse(String output) {
    bool? wifi, data, bt, air, dnd, loc;
    PhoneRingerMode? ringer;
    for (final raw in splitLines(output)) {
      final line = raw.trim();
      final eq = line.indexOf('=');
      if (eq < 0) continue;
      final key = line.substring(0, eq);
      final value = line.substring(eq + 1).trim();
      final n = strictInt(value);
      switch (key) {
        // WIFI_ON: 0 off, 1 on, 2 on (kept on in airplane mode), 3 off (airplane mode).
        case 'wifi_on':
          wifi = n == null ? null : (n == 1 || n == 2);
        case 'mobile_data':
          data = n == null ? null : n != 0;
        // BLUETOOTH_ON: 0 off, 1 on, 2 on (kept on in airplane mode).
        case 'bluetooth_on':
          bt = n == null ? null : (n == 1 || n == 2);
        case 'airplane_mode_on':
          air = n == null ? null : n != 0;
        case 'mode_ringer':
          ringer = PhoneRingerMode.fromValue(n);
        // ZEN_MODE: 0 off, 1 priority, 2 total silence, 3 alarms only.
        case 'zen_mode':
          dnd = n == null ? null : n != 0;
        case 'location':
          if (value == 'true') loc = true;
          if (value == 'false') loc = false;
      }
    }
    return PhoneSystemState(wifi: wifi, mobileData: data, bluetooth: bt, airplane: air, ringer: ringer, doNotDisturb: dnd, location: loc);
  }

  @override
  bool operator ==(Object other) =>
      other is PhoneSystemState &&
      other.wifi == wifi &&
      other.mobileData == mobileData &&
      other.bluetooth == bluetooth &&
      other.airplane == airplane &&
      other.ringer == ringer &&
      other.doNotDisturb == doNotDisturb &&
      other.location == location;
  @override
  int get hashCode => Object.hash(wifi, mobileData, bluetooth, airplane, ringer, doNotDisturb, location);
}

abstract final class PhoneSystemCommand {
  /// One round trip: the six global settings, then location (`location_mode` is stale on Android
  /// 16; `cmd location` is the real state).
  static const read = [
    "settings list global | grep -E '^(wifi_on|mobile_data|bluetooth_on|airplane_mode_on|mode_ringer|zen_mode)=';"
        r' echo location=$(cmd location is-location-enabled)',
  ];

  static List<String> set(PhoneSystemToggle toggle, {required bool on}) => switch (toggle) {
        PhoneSystemToggle.wifi => ['cmd', 'wifi', 'set-wifi-enabled', on ? 'enabled' : 'disabled'],
        PhoneSystemToggle.mobileData => ['svc', 'data', on ? 'enable' : 'disable'],
        PhoneSystemToggle.bluetooth => ['cmd', 'bluetooth_manager', on ? 'enable' : 'disable'],
        PhoneSystemToggle.airplane => ['cmd', 'connectivity', 'airplane-mode', on ? 'enable' : 'disable'],
        // Priority only (zen 1), like the phone's own DND tile; `on` would be total silence.
        PhoneSystemToggle.doNotDisturb => ['cmd', 'notification', 'set_dnd', on ? 'priority' : 'off'],
        PhoneSystemToggle.location => ['cmd', 'location', 'set-location-enabled', on ? 'true' : 'false'],
      };

  static List<String> setRinger(PhoneRingerMode mode) => ['cmd', 'audio', 'set-ringer-mode', mode.shellName];

  /// Read-only: the phone's IPv4 addresses on every interface (SoftAP `ap0` included), for the
  /// Mobile Hotspot check.
  static const addresses = ['ip', '-4', '-o', 'addr', 'show'];
}

/// Phone apps the QR Scanner tile opens, best first: Google Lens, then common camera apps (most
/// have a scan mode). Only packages the phone actually lists are used.
abstract final class QrScannerApps {
  static const candidates = [
    'com.google.ar.lens',
    'com.google.android.GoogleCamera',
    'com.android.camera',
    'com.sec.android.app.camera',
    'com.oplus.camera',
    'com.motorola.camera3',
    'com.android.camera2',
  ];

  static String? pick(Set<String> installed) {
    for (final c in candidates) {
      if (installed.contains(c)) return c;
    }
    return null;
  }
}

/// Port of `LanEndpointHelpers.isPhoneHotspotLink`: the tunnel runs to this PC's own Wi-Fi default
/// gateway, which means this PC is on the phone's Mobile Hotspot (on a router network the gateway
/// is the router, not the phone).
bool isPhoneHotspotLink({required String? routeHost, required String? wifiGateway}) {
  final route = routeHost?.trim(), gateway = wifiGateway?.trim();
  if (route == null || gateway == null || route.isEmpty) return false;
  if (route == '127.0.0.1' || route == '::1' || route == 'localhost') return false;
  return route == gateway;
}

/// Whether this PC is on the phone's own Mobile Hotspot: true when one of this PC's Wi-Fi default
/// gateways is the phone (the Wi-Fi route host, or one of the phone's own addresses); false when
/// this PC has no Wi-Fi gateway, or when the phone's addresses are known and none is a gateway;
/// null otherwise (gateways or phone addresses unknown), and the callers then refuse Wi-Fi /
/// Airplane changes. Over USB with unknown phone addresses the answer is null, never false.
bool? phoneHotspotState({required String? wifiRouteHost, required List<String>? gateways, List<String>? phoneAddresses}) {
  if (gateways == null) return null;
  final gw = gateways.map((g) => g.trim()).where((g) => g.isNotEmpty).toSet();
  if (gw.isEmpty) return false;
  final route = wifiRouteHost?.trim();
  if (isPhoneHotspotLink(routeHost: route, wifiGateway: gw.contains(route) ? route : null)) return true;
  if (phoneAddresses == null) return null;
  final phone = phoneAddresses.map((a) => a.trim()).where((a) => a.isNotEmpty).toSet();
  if (gw.any(phone.contains)) return true;
  return phone.isEmpty ? null : false;
}

/// IPv4 addresses (not loopback) in `ip -4 -o addr show` output.
List<String> parseIpv4Addresses(String output) {
  final out = <String>[];
  for (final m in RegExp(r'\binet (\d{1,3}(?:\.\d{1,3}){3})/').allMatches(output)) {
    final ip = m.group(1)!;
    if (!ip.startsWith('127.') && !out.contains(ip)) out.add(ip);
  }
  return out;
}
