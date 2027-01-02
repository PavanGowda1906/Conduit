// The Mac app's AppEnvironment: every store, wired to the client, one change signal for the UI.

import 'package:flutter/foundation.dart' show listEquals;
import 'package:flutter/widgets.dart';

import '../pcmode/pc_mode_services.dart';
import '../scrcpy/adb_runner.dart';
import '../scrcpy/adb_target.dart';
import '../scrcpy/camera_controller.dart';
import '../scrcpy/camera_recording_controller.dart';
import '../scrcpy/mirror_shortcuts.dart';
import '../scrcpy/scrcpy_config.dart';
import '../scrcpy/session_manager.dart';
import '../scrcpy/stream_route.dart';
import '../scrcpy/wireless_scrcpy.dart';
import '../shortcuts/shortcut_dispatcher.dart';
import '../shortcuts/shortcut_store.dart';
import '../src/rust/api/pairing.dart' as pairing;
import '../src/rust/api/phone_apps.dart' as phone_apps;
import '../src/rust/api/types.dart' show TunnelState;
import '../src/rust/frb_generated.dart';
import 'app_catalog.dart';
import 'clipboard_controller.dart';
import 'controller.dart';
import 'files_store.dart';
import 'handoff_controller.dart';
import 'incoming_controller.dart';
import 'notification_store.dart';
import 'settings_store.dart';
import 'telemetry_store.dart';
import 'theme_store.dart';

class AppEnv extends ChangeNotifier {
  AppEnv() {
    tunnel = ConduitController(settings);
    notifications = NotificationStore(settings);
    clipboard = ClipboardController(settings);
    adbTarget = AdbTarget(probeUsbSerial: phone_apps.phoneSerial);
    scrcpy = ScrcpySessionManager(target: adbTarget, adbPath: _locatedAdb);
    camera = CameraController(manager: scrcpy);
    cameraRecording = CameraRecordingController(camera: camera, read: _readPref, write: settings.setValue)..canRecord = () => canRecordCamera;
    wirelessScrcpy = WirelessScrcpyController(target: adbTarget, adb: AdbRunner(_locatedAdb).run, read: _readPref, write: settings.setValue)
      ..activityProbe = (() => scrcpy.hasActiveSessions);
    scrcpy.addListener(() => wirelessScrcpy.scrcpyActivity(scrcpy.hasActiveSessions));
    for (final l in <Listenable>[
      settings, tunnel, notifications, telemetry, appCatalog, clipboard, files, handoff, //
      adbTarget, scrcpy, camera, cameraRecording, wirelessScrcpy,
    ]) {
      l.addListener(notifyListeners);
    }
    shortcuts = ShortcutDispatcher(ShortcutStore(SettingsStorePersistence(settings)));
    shortcuts.addListener(notifyListeners);
    // Mirror Mode hotkeys + Toggle Camera Recording; Mirror Mode follows the mirror's scrcpy pid.
    registerMirrorShortcuts(shortcuts: shortcuts, scrcpy: scrcpy, recorder: cameraRecording, adb: AdbRunner(_locatedAdb).run);
    // PC Mode (taskbar, tiling, Quick Settings), App Windows and the phone quick actions.
    pc.attach();
    for (final l in <Listenable>[pc.pcMode, pc.tiling, pc.appWindows]) {
      l.addListener(notifyListeners);
    }
    tunnel.onClientCreated = () {
      notifications.attach();
      telemetry.attach();
      clipboard.attach();
      incoming.attach();
      camera.attach();
      wirelessScrcpy.attach();
      wirelessScrcpy.cleanupStaleEntry();
      adbTarget.startPolling();
    };
    tunnel.onActive = () {
      notifications.refreshPermissions();
      appCatalog.refresh(device: tunnel.phone?.model);
    };
    telemetry.addListener(() {
      final th = telemetry.phoneTheme;
      if (th != null && th.available) {
        final tones = [...th.accent1, ...th.accent2, ...th.accent3, ...th.neutral1, ...th.neutral2].map((v) => v.toInt()).toList();
        if (tones.length == 65 && !listEquals(tones, settings.lastPhoneTones)) settings.lastPhoneTones = tones;
      }
    });
    tunnel.addListener(() {
      if (tunnel.isActive != _wasActive) {
        _wasActive = tunnel.isActive;
        clipboard.setConnected(_wasActive);
        files.onConnection(_wasActive);
        handoff.connected = _wasActive;
        incoming.connectionChanged(_wasActive);
        camera.connectionChanged(_wasActive);
      }
      wirelessScrcpy.update(
        tunnelActive: tunnel.isActive,
        wifiHost: tunnel.isActive && tunnel.isWifiRoute ? (tunnel.route.host ?? 'wifi') : null,
        peerKnown: tunnel.phone != null,
      );
      if (tunnel.state == TunnelState.disconnected && _lastState != TunnelState.disconnected) {
        // The tunnel went away (Disconnect, or it gave up; not while reconnecting): no scrcpy
        // window outlives it. Recordings are finalized first.
        scrcpy.stopAll();
      }
      _lastState = tunnel.state;
      if (tunnel.isPaired != _wasPaired) {
        _wasPaired = tunnel.isPaired;
        if (!_wasPaired) {
          // Unpaired: no session may outlive the pairing.
          scrcpy.stopAll();
          wirelessScrcpy.forgetPairing();
        }
      }
    });
  }

  final SettingsStore settings = SettingsStore();
  late final ConduitController tunnel;
  late final NotificationStore notifications;
  final TelemetryStore telemetry = TelemetryStore();
  final AppCatalog appCatalog = AppCatalog();
  late final ClipboardController clipboard;
  final FilesStore files = FilesStore();
  final HandoffController handoff = HandoffController();

  /// Phone -> PC: screenshot previews and shares (toast-host panels; `incoming.toasts` set in main).
  late final IncomingController incoming = IncomingController(settings);

  /// Dynamic colour sources, palette resolution and "Match PC" (PixelThemeStore).
  late final ThemeStore theme = ThemeStore(settings, telemetry);
  bool _wasActive = false;
  bool _wasPaired = false;
  TunnelState _lastState = TunnelState.disconnected;

  /// scrcpy sessions (Mirror, Camera, and the keyed API PC Mode / App Windows use).
  late final AdbTarget adbTarget;
  late final ScrcpySessionManager scrcpy;
  late final CameraController camera;

  /// Its 1 s tick is `cameraRecording.tick` (not forwarded here); phase changes are.
  late final CameraRecordingController cameraRecording;
  late final WirelessScrcpyController wirelessScrcpy;

  /// PC Mode, App Windows, the phone quick actions and the PC Mode settings journal (lib/pcmode).
  late final PcModeServices pc = PcModeServices(this);

  /// Keyboard shortcuts: `shortcuts.store` (bindings), `register(action, ...)` for features, and
  /// `setScopeForegroundPids` for the Mirror / PC Mode windows. Started by `startShortcuts` (main).
  late final ShortcutDispatcher shortcuts;

  /// Loads the Rust library; before any AppEnv.
  static Future<void> loadRust() => RustLib.init();

  static String? _locatedAdb() {
    try {
      return pairing.locatedAdb();
    } catch (_) {
      return null;
    }
  }

  Object? _readPref(String key) => settings.value<Object?>(key, null);

  /// USB scrcpy, then stock scrcpy through the encrypted Wi-Fi bridge.
  PhoneStreamRoute get streamRoute => scrcpy.route(tunnelActive: tunnel.isActive, wifiRoute: tunnel.isWifiRoute, bridgeReady: wirelessScrcpy.isReady);

  bool get isMirroring => scrcpy.isRunning(ScrcpySessionKey.screen);
  bool get isCameraRunning => camera.isRunning;

  /// Camera recording runs scrcpy `--record` (USB or Wireless scrcpy).
  bool get canRecordCamera => streamRoute.isScrcpy;

  /// Mirror Screen: stops it when it runs, otherwise starts on the current route.
  void toggleMirror() {
    if (scrcpy.isRunning(ScrcpySessionKey.screen)) return scrcpy.stop(ScrcpySessionKey.screen);
    if (!streamRoute.isScrcpy) return;
    scrcpy.start(ScrcpySessionKey.screen, ScrcpyConfig(mode: ScreenMode(scrcpy.screenOptions), windowTitle: ConduitWindowTitle.mirror)).catchError((_) {});
  }

  /// Phone Camera: same routing as Mirror Screen.
  void toggleCamera() {
    if (camera.isRunning) return camera.stop();
    if (streamRoute.isScrcpy) camera.start();
  }

  /// App quit: finalize a recording, stop every scrcpy window, drop the bridge's adb entry.
  Future<void> shutdownScrcpy() async {
    pc.tearDown();
    await cameraRecording.finishForTermination();
    await scrcpy.stopAllAndWait();
    // PC Mode's phone settings and a phone screen turned off from Conduit are put back.
    await pc.terminate();
    await wirelessScrcpy.shutdown();
  }

  Future<void> start() async {
    await tunnel.start();
    _wasPaired = tunnel.isPaired;
    if (tunnel.isPaired) adbTarget.startPolling();
  }

  static AppEnv of(BuildContext context) => context.dependOnInheritedWidgetOfExactType<AppEnvScope>()!.notifier!;
  static AppEnv read(BuildContext context) => context.getInheritedWidgetOfExactType<AppEnvScope>()!.notifier!;
}

class AppEnvScope extends InheritedNotifier<AppEnv> {
  const AppEnvScope({super.key, required AppEnv env, required super.child}) : super(notifier: env);
}
