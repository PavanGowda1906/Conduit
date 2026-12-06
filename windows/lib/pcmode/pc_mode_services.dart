// Wires PC Mode, its taskbar and tiling, App Windows, the phone quick actions and the settings
// journal into AppEnv (the Mac's AppDelegate wiring for these features), so env.dart only holds
// one field and three calls.

import 'dart:async';
import 'dart:typed_data';
import 'dart:ui' show Offset;

import 'package:screen_retriever/screen_retriever.dart';
import 'package:window_manager/window_manager.dart';

import '../app/env.dart';
import '../app_windows/app_window_controller.dart';
import '../scrcpy/session_manager.dart';
import '../scrcpy/wireless_scrcpy_helpers.dart';
import '../shortcuts/keyboard_shortcuts.dart';
import '../src/rust/api/pairing.dart' as pairing;
import '../src/rust/api/prefs.dart' as prefs;
import '../src/rust/api/system.dart' as sys;
import '../src/rust/api/window.dart' as rw;
import 'desktop_display_planner.dart';
import 'freeform_settings_guard.dart';
import 'pc_mode_controller.dart';
import 'pc_mode_taskbar_controller.dart';
import 'pc_mode_taskbar_core.dart';
import 'pc_mode_tiling_controller.dart';
import 'phone_quick_actions.dart';
import 'phone_shell.dart';
import 'phone_system_controls.dart';
import 'phone_task_client.dart';

class PcModeServices {
  PcModeServices(this.env) {
    shell = PhoneShell(ProcessAdbExec(_locatedAdb).call);
    tasks = PhoneTaskClient(shell);
    freeform = FreeformSettingsGuard(shell, FileJournalStore(_appDataDir));
    pcMode = PcModeController(
      scrcpy: env.scrcpy,
      tasks: tasks,
      freeform: freeform,
      settings: env.settings,
      serial: () => env.adbTarget.streamingSerial,
      resolveScreen: resolveScreen,
      copyImage: _copyImage,
    );
    tiling = PcModeTilingController(pcMode, env.settings);
    taskbar = PcModeTaskbarController(env: env, pcMode: pcMode, tiling: tiling, hotspot: hotspotState);
    appWindows = AppWindowController(scrcpy: env.scrcpy, shell: shell, serial: () => env.adbTarget.streamingSerial);
    phone = PhoneQuickActions(
      tasks: tasks,
      serial: () => env.adbTarget.streamingSerial,
      toast: _toast,
      copyImage: _copyImage,
      overWifi: () {
        final s = env.adbTarget.streamingSerial;
        return env.tunnel.isWifiRoute || (s != null && WirelessScrcpy.isBridgeSerial(s));
      },
      hotspot: hotspotState,
      freeform: freeform,
    );
  }

  final AppEnv env;
  late final PhoneShell shell;
  late final PhoneTaskClient tasks;
  late final FreeformSettingsGuard freeform;
  late final PcModeController pcMode;
  late final PcModeTilingController tiling;
  late final PcModeTaskbarController taskbar;
  late final AppWindowController appWindows;
  late final PhoneQuickActions phone;

  /// Shows a quick-action result (set by main to the toast host's panel; no-op until then).
  void Function(String icon, String title, String detail)? showToast;

  /// This PC's Wi-Fi default gateways and the phone's own IPv4 addresses, re-read every 15 s
  /// (see [refreshHotspot]); null: unknown, so Wi-Fi and Airplane changes are refused (see
  /// `hotspotRefusal`). A reading older than [_hotspotMaxAge] counts as unknown.
  List<String>? _gateways;
  List<String>? _phoneAddresses;
  DateTime? _hotspotReadAt;
  Timer? _hotspotTimer;
  bool _hotspotReading = false;
  static const _hotspotMaxAge = Duration(seconds: 40);

  bool _mirrorRunning = false;
  bool _attached = false;

  /// Registers listeners and shortcuts. Call once from AppEnv's constructor (which forwards
  /// `pcMode`, `tiling` and `appWindows` changes itself).
  void attach() {
    if (_attached) return;
    _attached = true;
    // Re-read only while a phone is attached over adb (nothing to compare against otherwise).
    env.adbTarget.addListener(_phoneChanged);
    _phoneChanged();
    // Replays a settings journal an earlier session left behind once the phone is reachable.
    env.adbTarget.addListener(pcMode.recoverIfNeeded);
    env.scrcpy.addListener(() {
      final running = env.scrcpy.isRunning(ScrcpySessionKey.screen);
      if (running != _mirrorRunning) {
        _mirrorRunning = running;
        phone.mirrorSessionChanged(running: running);
      }
    });
    taskbar.onOpenSettings = () async {
      await windowManager.show();
      await windowManager.focus();
    };
    taskbar.registerShortcuts();
    final s = env.shortcuts;
    s.register(ShortcutAction.togglePcMode, togglePcMode);
    s.register(ShortcutAction.takeScreenshot, () => phone.copyScreenshot(null));
    s.register(ShortcutAction.togglePhoneScreenOff, toggleScreenOff);
    s.register(ShortcutAction.mirrorScreenOff, toggleScreenOff);
    s.register(ShortcutAction.mirrorScreenshot, () => phone.copyScreenshot(env.scrcpy.virtualDisplay(ScrcpySessionKey.screen)?.displayId));
    s.register(ShortcutAction.toggleWifi, () => phone.toggleSystem(PhoneSystemToggle.wifi));
    s.register(ShortcutAction.toggleMobileData, () => phone.toggleSystem(PhoneSystemToggle.mobileData));
    s.register(ShortcutAction.toggleBluetooth, () => phone.toggleSystem(PhoneSystemToggle.bluetooth));
    s.register(ShortcutAction.toggleDoNotDisturb, () => phone.toggleSystem(PhoneSystemToggle.doNotDisturb));
    s.register(ShortcutAction.toggleLocation, () => phone.toggleSystem(PhoneSystemToggle.location));
    s.register(ShortcutAction.cycleRinger, phone.cycleRinger);
  }

  /// Home tile, Mirror card, tray menu and the Toggle PC Mode shortcut.
  void togglePcMode() {
    if (pcMode.isActive || env.streamRoute.isScrcpy) pcMode.toggle();
  }

  /// PC Mode owns the phone screen's power while it runs (Quick Settings shows the same state).
  void toggleScreenOff() {
    if (pcMode.isActive) {
      final on = !pcMode.isScreenOff;
      pcMode.setScreenOff(on, completion: (e) {
        if (e != null) {
          _toast('error', 'Screen did not change', e);
        } else {
          _toast(on ? 'mobile_off' : 'smartphone', on ? 'Phone screen off' : 'Phone screen on');
        }
      });
    } else {
      phone.toggleScreenOff(mirroring: env.scrcpy.isRunning(ScrcpySessionKey.screen));
    }
  }

  /// Whether this PC is on the phone's own Mobile Hotspot (null: unknown).
  bool? hotspotState() {
    final at = _hotspotReadAt;
    final fresh = at != null && DateTime.now().difference(at) < _hotspotMaxAge;
    return phoneHotspotState(
      wifiRouteHost: env.tunnel.isWifiRoute ? env.tunnel.route.host : null,
      gateways: fresh ? _gateways : null,
      phoneAddresses: fresh ? _phoneAddresses : null,
    );
  }

  void _phoneChanged() {
    if (env.adbTarget.streamingSerial == null) {
      _hotspotTimer?.cancel();
      _hotspotTimer = null;
      _phoneAddresses = null;
      return;
    }
    _hotspotTimer ??= Timer.periodic(const Duration(seconds: 15), (_) => refreshHotspot());
    unawaited(refreshHotspot());
  }

  /// Re-reads this PC's Wi-Fi gateways and, when there is one, the phone's addresses (read-only
  /// `ip -4 -o addr show` over adb).
  Future<void> refreshHotspot() async {
    if (_hotspotReading) return;
    _hotspotReading = true;
    try {
      List<String>? gateways;
      try {
        gateways = await sys.wifiGateways();
      } catch (_) {}
      List<String>? phone;
      final s = env.adbTarget.streamingSerial;
      if (gateways != null && gateways.isNotEmpty && s != null) {
        try {
          phone = await tasks.ipv4Addresses(s);
        } catch (_) {}
      }
      _gateways = gateways;
      _phoneAddresses = phone;
      _hotspotReadAt = DateTime.now();
    } finally {
      _hotspotReading = false;
    }
  }

  /// App quit, before scrcpy is stopped: close the taskbar host.
  void tearDown() {
    _hotspotTimer?.cancel();
    taskbar.tearDown();
  }

  /// App quit, after scrcpy stopped: phone settings and the phone screen back, bounded.
  Future<void> terminate() async {
    await Future.wait([pcMode.terminate(), phone.restoreScreenForExit()]).timeout(const Duration(seconds: 6), onTimeout: () => const []);
  }

  void _toast(String icon, String title, [String detail = '']) => showToast?.call(icon, title, detail);

  Future<bool> _copyImage(Uint8List png) => env.clipboard.copyImage(png);

  static String? _locatedAdb() {
    try {
      return pairing.locatedAdb();
    } catch (_) {
      return null;
    }
  }

  static String _appDataDir() {
    try {
      return prefs.appDataDir();
    } catch (_) {
      return '';
    }
  }

  // MARK: Monitors

  /// The monitor for the saved `screenID` (a screen_retriever display id), else the primary, as
  /// physical work area + scale from the Rust `listMonitors()`.
  static Future<DesktopScreenGeometry?> resolveScreen(String? screenId) async {
    List<rw.MonitorInfo> monitors = const [];
    try {
      monitors = rw.listMonitors();
    } catch (_) {}
    Display? chosen;
    try {
      if (screenId != null) {
        chosen = (await screenRetriever.getAllDisplays()).where((d) => d.id == screenId).firstOrNull;
      }
      chosen ??= monitors.isEmpty ? await screenRetriever.getPrimaryDisplay() : null;
    } catch (_) {}
    if (monitors.isNotEmpty) {
      rw.MonitorInfo? m;
      final c = chosen;
      if (c != null) {
        final scale = (c.scaleFactor ?? 1).toDouble();
        final pos = c.visiblePosition;
        final size = c.visibleSize ?? c.size;
        if (pos != null) {
          final cx = ((pos.dx + size.width / 2) * scale).round(), cy = ((pos.dy + size.height / 2) * scale).round();
          m = monitors.where((m) => ScreenRect(m.x, m.y, m.width, m.height).contains(cx, cy)).firstOrNull;
        }
        m ??= monitors.where((m) => m.width == (c.size.width * scale).round() && m.height == (c.size.height * scale).round()).firstOrNull;
      }
      m ??= monitors.where((m) => m.primary).firstOrNull ?? monitors.first;
      return DesktopScreenGeometry(
        frame: ScreenRect(m.x, m.y, m.width, m.height),
        workArea: ScreenRect(m.workX, m.workY, m.workWidth, m.workHeight),
        scale: m.scale <= 0 ? 1 : m.scale,
      );
    }
    // Non-Windows dev builds: screen_retriever's logical geometry times its scale.
    final c = chosen;
    if (c == null) return null;
    final scale = (c.scaleFactor ?? 1).toDouble();
    final pos = c.visiblePosition ?? Offset.zero;
    final vis = c.visibleSize ?? c.size;
    int px(double v) => (v * scale).round();
    return DesktopScreenGeometry(
      frame: ScreenRect(0, 0, px(c.size.width), px(c.size.height)),
      workArea: ScreenRect(px(pos.dx), px(pos.dy), px(vis.width), px(vis.height)),
      scale: scale,
    );
  }
}
