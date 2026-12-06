// Port of PhoneQuickActions.swift: phone controls behind the Mirror Mode and Actions & Toggles
// shortcuts when PC Mode does not handle them: Back / Home / Recents and volume keys, a screenshot
// to this PC's clipboard, the phone's own screen off, and the Quick Settings toggles. Every command
// is a validated PhoneShellCommand / PhoneSystemCommand sent with `adb -s <serial>`, in key-press
// order. Results show in a non-activating toast. Screenshot bytes stay in memory and go only to the
// clipboard; nothing here is logged.
//
// Windows rule (stricter than the Mac): while this PC is on the phone's own Mobile Hotspot, Wi-Fi
// in either direction and Airplane on are refused, and when Conduit cannot tell whether it is on
// the hotspot it refuses them too.

import 'dart:async';
import 'dart:typed_data';

import 'freeform_settings_guard.dart';
import 'phone_shell.dart';
import 'phone_shell_command.dart';
import 'phone_system_controls.dart';
import 'phone_task_client.dart';

/// Shows a short result: Material Symbols icon, title, optional detail (never phone content).
typedef QuickToast = void Function(String icon, String title, [String detail]);

/// Whether this PC reaches the phone through the phone's own Mobile Hotspot: true, false, or null
/// when it cannot be told (no gateway information).
typedef HotspotProbe = bool? Function();

/// Message shown when a Wi-Fi / Airplane change is refused because of the hotspot.
({String icon, String title, String detail})? hotspotRefusal(PhoneSystemToggle toggle, {required bool turningOn, required bool? onHotspot}) {
  if (!toggle.refusedOnHotspot(turningOn: turningOn)) return null;
  if (onHotspot == false) return null;
  final icon = toggle == PhoneSystemToggle.wifi ? 'wifi' : 'airplanemode_active';
  final what = toggle == PhoneSystemToggle.wifi ? 'Wi-Fi' : 'Airplane mode';
  if (onHotspot == true) {
    return (
      icon: icon,
      title: toggle == PhoneSystemToggle.wifi ? (turningOn ? 'Wi-Fi stays off' : 'Wi-Fi stays on') : 'Airplane mode stays off',
      detail: 'This PC is on the phone\'s Mobile Hotspot; changing $what there can stop the hotspot and cut this PC off.',
    );
  }
  return (
    icon: icon,
    title: '$what not changed',
    detail: 'Conduit can\'t tell whether this PC is on the phone\'s Mobile Hotspot, so it leaves $what alone. Change it on the phone.',
  );
}

class PhoneQuickActions {
  PhoneQuickActions({
    required this.tasks,
    required this.serial,
    required this.toast,
    required this.copyImage,
    required this.overWifi,
    required this.hotspot,
    this.freeform,
  });

  final PhoneTaskClient tasks;

  /// The paired phone's adb serial (USB, else the verified Wi-Fi bridge), or null.
  final String? Function() serial;
  final QuickToast toast;

  /// Writes a PNG to this PC's clipboard (marked as Conduit's own, so Auto-Sync does not send it back).
  final Future<bool> Function(Uint8List png) copyImage;

  /// Conduit reaches the phone over Wi-Fi (tunnel route or bridge serial).
  final bool Function() overWifi;
  final HotspotProbe hotspot;

  /// Journals Screen Off so a crash still turns the display back on (optional).
  final FreeformSettingsGuard? freeform;

  Future<void> _chain = Future.value();
  bool _screenshotInFlight = false;

  /// The phone's own screen was powered off from a shortcut.
  bool isScreenOff = false;

  /// Turned off while mirroring: it comes back on when the mirror stops.
  bool _screenOffWithMirror = false;

  /// Largest screenshot taken (the clipboard's own cap).
  static const maxScreenshotBytes = 16 * 1024 * 1024;

  // MARK: Keys

  /// Back, Home or Recents on `display`, or a volume key. Only failures are shown.
  void sendKey(NavigationKey key, int display) => _run('${_keyTitle(key)} did not reach the phone', (s) async {
        await tasks.sendKey(s, key, display);
        return null;
      });

  static String _keyTitle(NavigationKey key) => switch (key) {
        NavigationKey.back => 'Back',
        NavigationKey.home => 'Home',
        NavigationKey.appSwitch => 'Recents',
        NavigationKey.volumeUp || NavigationKey.volumeDown => 'Volume',
      };

  // MARK: Screenshot

  /// Copies `display` (null: the phone's own screen) to this PC's clipboard as a PNG.
  Future<void> copyScreenshot(int? display) async {
    if (_screenshotInFlight) return;
    final s = serial();
    if (s == null) return showUnreachable();
    _screenshotInFlight = true;
    try {
      final png = await tasks.capturePng(s, display, maxBytes: maxScreenshotBytes);
      if (png != null && await copyImage(png)) {
        toast('screenshot', 'Screenshot copied', 'The phone screen is on this PC\'s clipboard.');
      } else {
        toast('error', 'Screenshot failed', 'The phone could not capture its screen.');
      }
    } finally {
      _screenshotInFlight = false;
    }
  }

  // MARK: Screen off

  /// Powers the phone's own screen off or back on. `mirroring`: the Mirror window is open, so the
  /// screen comes back on when it closes.
  void toggleScreenOff({required bool mirroring}) {
    if (serial() == null) return showUnreachable();
    final on = !isScreenOff;
    isScreenOff = on;
    _screenOffWithMirror = on && mirroring;
    _applyScreenPower(screenOn: !on, announce: true);
  }

  /// The Mirror session ended: a screen turned off during it comes back on.
  void mirrorSessionChanged({required bool running}) {
    if (running || !isScreenOff || !_screenOffWithMirror) return;
    isScreenOff = false;
    _screenOffWithMirror = false;
    _applyScreenPower(screenOn: true, announce: false);
  }

  void _applyScreenPower({required bool screenOn, required bool announce}) {
    final failure = screenOn ? 'Could not turn the phone screen on' : 'Could not turn the phone screen off';
    _run(failure, onFailure: () => isScreenOff = screenOn, (s) async {
      if (screenOn) {
        await tasks.setMainDisplayPower(s, on: true);
        await freeform?.clearDisplayPoweredOff(s).catchError((_) {});
      } else {
        await freeform?.markDisplayPoweredOff(s).catchError((_) {});
        await tasks.setMainDisplayPower(s, on: false);
      }
      if (!announce) return null;
      return screenOn
          ? (icon: 'smartphone', title: 'Phone screen on', detail: '')
          : (icon: 'mobile_off', title: 'Phone screen off', detail: 'Mirroring keeps streaming. Press the shortcut again to turn it back on.');
    });
  }

  /// App quit: turns a screen this class switched off back on, best effort within two seconds.
  Future<void> restoreScreenForExit() async {
    final s = serial();
    if (!isScreenOff || s == null) return;
    isScreenOff = false;
    await tasks.setMainDisplayPower(s, on: true).timeout(const Duration(seconds: 2)).catchError((_) {});
  }

  // MARK: Quick Settings toggles

  /// Flips Wi-Fi, mobile data, Bluetooth, Do Not Disturb or location after reading its state.
  /// Turning Wi-Fi off while Conduit reaches the phone over Wi-Fi would cut the connection, so that
  /// is refused; on (or possibly on) the phone's hotspot Wi-Fi and Airplane on are refused too.
  void toggleSystem(PhoneSystemToggle toggle) {
    final wifiLink = overWifi();
    final onHotspot = hotspot();
    _run('${toggle.title} did not change', (s) async {
      final state = await tasks.systemState(s);
      final current = state[toggle];
      if (current == null) throw PhoneShellError.failed('The phone did not report ${toggle.title}');
      final on = !current;
      final refusal = hotspotRefusal(toggle, turningOn: on, onHotspot: onHotspot);
      if (refusal != null) return refusal;
      if (toggle == PhoneSystemToggle.wifi && wifiLink && toggle.cutsWirelessLink(turningOn: on, phoneHotspot: onHotspot ?? true)) {
        return on
            ? (icon: 'wifi', title: 'Wi-Fi stays off', detail: 'Conduit reaches the phone through its Mobile Hotspot; turning Wi-Fi on can stop the hotspot.')
            : (icon: 'wifi', title: 'Wi-Fi stays on', detail: 'Conduit reaches the phone over Wi-Fi; turning it off would disconnect it.');
      }
      if (toggle == PhoneSystemToggle.airplane && wifiLink && on) {
        return (icon: 'airplanemode_active', title: 'Airplane mode stays off', detail: 'Conduit reaches the phone over Wi-Fi; airplane mode would disconnect it.');
      }
      await tasks.setSystemToggle(s, toggle, on: on);
      return (icon: _icon(toggle, on), title: '${toggle.title} ${on ? 'on' : 'off'}', detail: '');
    });
  }

  /// Ring, Vibrate, Mute, Ring.
  void cycleRinger() => _run('The ringer did not change', (s) async {
        final state = await tasks.systemState(s);
        final current = state.ringer;
        if (current == null) throw const PhoneShellError.failed('The phone did not report its ringer');
        final next = current.next;
        await tasks.setRinger(s, next);
        return (
          icon: next == PhoneRingerMode.normal ? 'ring_volume' : (next == PhoneRingerMode.vibrate ? 'vibration' : 'volume_off'),
          title: 'Ringer: ${next.title}',
          detail: '',
        );
      });

  static String _icon(PhoneSystemToggle t, bool on) => switch (t) {
        PhoneSystemToggle.wifi => on ? 'wifi' : 'wifi_off',
        PhoneSystemToggle.mobileData => on ? 'signal_cellular_alt' : 'mobiledata_off',
        PhoneSystemToggle.bluetooth => on ? 'bluetooth' : 'bluetooth_disabled',
        PhoneSystemToggle.airplane => on ? 'airplanemode_active' : 'airplanemode_inactive',
        PhoneSystemToggle.doNotDisturb => 'do_not_disturb_on',
        PhoneSystemToggle.location => on ? 'location_on' : 'location_off',
      };

  void showUnreachable() => toast('link_off', 'Phone not reachable', 'Connect it over USB or arm Wireless scrcpy first.');

  /// Runs `op` after every earlier command; its message (if any) or the failure shows in the toast.
  void _run(String failure, Future<({String icon, String title, String detail})?> Function(String serial) op, {void Function()? onFailure}) {
    final s = serial();
    if (s == null) {
      onFailure?.call();
      return showUnreachable();
    }
    final previous = _chain;
    _chain = () async {
      await previous;
      try {
        final m = await op(s);
        if (m != null) toast(m.icon, m.title, m.detail);
      } catch (e) {
        onFailure?.call();
        toast('error', failure, describeError(e));
      }
    }();
  }

  /// Completes once every queued command finished (tests).
  Future<void> get idle => _chain;
}
