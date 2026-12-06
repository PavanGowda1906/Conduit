// The Mac app's menu-bar status menu (AppDelegate.swift), as a system tray icon + menu.
// Closing the workspace window hides it to the tray; Quit Conduit really quits.

import 'dart:async';
import 'dart:io' show Platform;

import 'package:flutter/widgets.dart';
import 'package:tray_manager/tray_manager.dart';
import 'package:window_manager/window_manager.dart';

import '../scrcpy/camera_recording.dart';
import '../scrcpy/camera_recording_controller.dart';
import '../src/rust/api/system.dart' as sys;
import '../src/rust/api/types.dart';
import '../ui/dialogs/pair_dialog.dart';
import 'env.dart';

final GlobalKey<NavigatorState> rootNavigatorKey = GlobalKey<NavigatorState>();

class TrayController with TrayListener, WindowListener {
  TrayController(this.env);

  final AppEnv env;
  Timer? _rebuild;
  String? _lastSignature;
  bool? _lastConnected;
  bool _quitting = false;

  Future<void> start() async {
    trayManager.addListener(this);
    windowManager.addListener(this);
    await windowManager.setPreventClose(true);
    env.addListener(_scheduleRebuild);
    // The recording readout ticks every second without a workspace-wide change.
    env.cameraRecording.tick.addListener(_scheduleRebuild);
    await _apply();
  }

  void _scheduleRebuild() {
    _rebuild?.cancel();
    _rebuild = Timer(const Duration(milliseconds: 150), _apply);
  }

  String get _header {
    final t = env.tunnel;
    if (!t.isActive) return t.stateLabel;
    final parts = <String>[
      if (t.phone != null) t.phone!.model,
      t.routeLabel,
      if (env.telemetry.battery != null) '${env.telemetry.battery!.levelPct}%',
    ];
    return parts.join(' · ');
  }

  Future<void> _apply() async {
    final t = env.tunnel;
    final s = env.settings;
    final connected = t.isActive;
    if (connected != _lastConnected) {
      _lastConnected = connected;
      final name = connected ? 'tray_connected' : 'tray_disconnected';
      await trayManager.setIcon(Platform.isWindows ? 'assets/tray/$name.ico' : 'assets/tray/$name.png');
    }
    // Linux (AppIndicator / StatusNotifierItem) has no tooltip: the header item carries the status.
    if (!Platform.isLinux) {
      await trayManager.setToolTip(connected ? 'Conduit ● $_header' : 'Conduit · $_header');
    }
    final hints = <String>[
      if (t.problemText != null && !connected && t.problemText!.contains('Windows is blocking')) 'Local network access blocked (check Windows Firewall)',
    ];
    final mode = t.transportMode;
    final ringing = env.telemetry.isRingingPhone;
    final items = <MenuItem>[
      MenuItem(key: 'header', label: _header, disabled: true),
      for (final h in hints) MenuItem(key: 'hint', label: h, disabled: true),
      MenuItem.separator(),
      MenuItem(key: 'open', label: 'Open Conduit Workspace'),
      MenuItem(key: 'toggle', label: t.state == TunnelState.disconnected ? 'Connect' : 'Disconnect', disabled: !t.isPaired),
      MenuItem.submenu(
        key: 'mode',
        label: 'Connection Mode',
        submenu: Menu(items: [
          MenuItem.checkbox(key: 'mode.auto', label: 'Auto (USB Preferred)', checked: mode == sys.TransportMode.auto),
          MenuItem.checkbox(key: 'mode.usb', label: 'USB Only', checked: mode == sys.TransportMode.usbOnly),
          MenuItem.checkbox(key: 'mode.wifi', label: 'Wi-Fi Only', checked: mode == sys.TransportMode.wifiOnly),
        ]),
      ),
      MenuItem(key: 'pair.qr', label: 'Pair Phone via QR…'),
      MenuItem(key: 'pair.code', label: t.isPaired ? 'Rotate Pairing Key…' : 'Pair via Code…'),
      MenuItem(key: 'unpair', label: 'Unpair Device', disabled: !t.isPaired),
      MenuItem.separator(),
      MenuItem(key: 'mirror', label: env.isMirroring ? 'Stop Mirror' : 'Mirror Screen', disabled: !env.isMirroring && !env.streamRoute.isScrcpy),
      MenuItem(key: 'camera', label: env.isCameraRunning ? 'Stop Phone Camera' : 'Phone Camera', disabled: !env.isCameraRunning && !env.streamRoute.isScrcpy),
      MenuItem(key: 'camera.record', label: _cameraRecordLabel, disabled: !env.cameraRecording.canToggle),
      MenuItem(key: 'pcmode', label: env.pc.pcMode.isActive ? 'Stop PC Mode' : 'PC Mode', disabled: !env.pc.pcMode.isActive && !env.streamRoute.isScrcpy),
      MenuItem(key: 'ring', label: ringing ? 'Stop Ringing Phone' : 'Ring Phone', disabled: !connected),
      MenuItem.separator(),
      MenuItem.checkbox(key: 'pref.clip', label: 'Auto-Sync Clipboard', checked: s.clipboardAutoSync),
      MenuItem.checkbox(key: 'pref.shots', label: 'Photo & Screenshot Popups', checked: s.screenshotHandoffEnabled),
      MenuItem.checkbox(key: 'pref.autocopy', label: 'Auto-Copy Photos & Screenshots', checked: s.screenshotAutoCopyEnabled),
      MenuItem.checkbox(key: 'pref.alerts', label: 'Floating Alerts', checked: s.floatingAlertsEnabled),
      MenuItem.checkbox(key: 'pref.sensitive', label: 'Hide Sensitive Apps', checked: s.hideSensitiveApps),
      MenuItem.separator(),
      MenuItem(key: 'quit', label: 'Quit Conduit'),
    ];
    final signature = items.map((i) => '${i.key}|${i.label}|${i.disabled}|${i.checked}').join(';');
    if (signature == _lastSignature) return;
    _lastSignature = signature;
    await trayManager.setContextMenu(Menu(items: items));
  }

  /// Live recording state: `● Stop Camera Recording · 01:23 · 12.4 MB`.
  String get _cameraRecordLabel {
    final r = env.cameraRecording;
    return switch (r.phase) {
      RecordingPhase.idle => 'Record Phone Camera',
      RecordingPhase.starting => 'Starting Camera Recording…',
      RecordingPhase.recording =>
        '● Stop Camera Recording · ${CameraRecordingPlanner.formatElapsed(r.elapsed)} · ${CameraRecordingPlanner.formatLiveSize(r.liveBytes)}',
      RecordingPhase.finalizing => 'Saving Camera Recording…',
    };
  }

  Future<void> showWorkspace() async {
    await windowManager.show();
    await windowManager.focus();
  }

  // Windows: left click opens the workspace, right click shows the menu. macOS: click = menu.
  // Linux: the panel opens the AppIndicator menu itself and reports no clicks.
  @override
  void onTrayIconMouseDown() {
    if (Platform.isWindows) {
      showWorkspace();
    } else if (!Platform.isLinux) {
      trayManager.popUpContextMenu();
    }
  }

  @override
  void onTrayIconRightMouseDown() {
    if (!Platform.isLinux) trayManager.popUpContextMenu();
  }

  @override
  Future<void> onTrayMenuItemClick(MenuItem menuItem) async {
    final item = menuItem;
    final t = env.tunnel;
    final s = env.settings;
    switch (item.key) {
      case 'open':
        await showWorkspace();
      case 'toggle':
        await t.toggleConnection();
      case 'mode.auto':
        t.setTransportMode(sys.TransportMode.auto);
      case 'mode.usb':
        t.setTransportMode(sys.TransportMode.usbOnly);
      case 'mode.wifi':
        t.setTransportMode(sys.TransportMode.wifiOnly);
      case 'pair.qr':
      case 'pair.code':
        await showWorkspace();
        final ctx = rootNavigatorKey.currentContext;
        if (ctx != null && ctx.mounted) await showPairDialog(ctx, code: item.key == 'pair.code');
      case 'unpair':
        await t.unpair();
      case 'mirror':
        env.toggleMirror();
      case 'camera':
        env.toggleCamera();
      case 'camera.record':
        env.cameraRecording.toggle();
      case 'pcmode':
        env.pc.togglePcMode();
      case 'ring':
        await env.telemetry.toggleRing();
      case 'pref.clip':
        env.clipboard.setAutoSync(!s.clipboardAutoSync);
      case 'pref.shots':
        s.screenshotHandoffEnabled = !s.screenshotHandoffEnabled;
      case 'pref.autocopy':
        s.screenshotAutoCopyEnabled = !s.screenshotAutoCopyEnabled;
      case 'pref.alerts':
        env.notifications.setFloatingAlerts(!s.floatingAlertsEnabled);
      case 'pref.sensitive':
        env.notifications.setHideSensitive(!s.hideSensitiveApps);
      case 'quit':
        await quit();
    }
  }

  /// Closing the workspace hides it (Conduit keeps running in the tray).
  @override
  Future<void> onWindowClose() async {
    if (_quitting) return;
    await windowManager.hide();
  }

  Future<void> quit() async {
    _quitting = true;
    env.removeListener(_scheduleRebuild);
    env.cameraRecording.tick.removeListener(_scheduleRebuild);
    // Finalize a camera recording and close every scrcpy window before the tunnel goes.
    await env.shutdownScrcpy();
    try {
      await env.tunnel.disconnect();
    } on BridgeError {
      // Not connected.
    }
    await trayManager.destroy();
    await windowManager.setPreventClose(false);
    await windowManager.destroy();
  }
}
