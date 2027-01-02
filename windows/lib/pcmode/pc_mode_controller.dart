// Port of PcModeController.swift: owns the PC Mode session. Phone setup and teardown, the scrcpy
// virtual display sized for the chosen monitor, and the live list of windows on it. Every PC Mode
// button (Home tile, Mirror card, tray menu, shortcut) goes through `toggle()`.
//
// The display runs without system decorations (and with forced desktop decorations turned off for
// the session), so vivo's launcher never starts on it: at sizes above 1080p it crash-loops there.
// Conduit's desktop is started as the display's home instead, and apps open from it as freeform
// windows. All phone work runs as async adb calls; nothing blocks the UI isolate.

import 'dart:async';

import 'package:flutter/foundation.dart';

import '../app/settings_store.dart';
import '../scrcpy/pc_mode_settings.dart';
import '../scrcpy/scrcpy_config.dart';
import '../scrcpy/scrcpy_output.dart';
import '../scrcpy/session_manager.dart';
import '../scrcpy/wireless_scrcpy_helpers.dart';
import 'desktop_display_planner.dart';
import 'freeform_settings_guard.dart';
import 'pc_mode_core.dart';
import 'phone_shell.dart';
import 'phone_shell_command.dart';
import 'phone_system_controls.dart';
import 'phone_task_client.dart';
import 'pc_mode_tiling_controller.dart';
import 'phone_tasks.dart';

/// The monitor PC Mode should use (`screenId` from the saved options; null: the primary).
typedef ScreenResolver = Future<DesktopScreenGeometry?> Function(String? screenId);

class PcModeController extends ChangeNotifier implements TilingSession {
  PcModeController({
    required this.scrcpy,
    required this.tasks,
    required this.freeform,
    required this.settings,
    required this.serial,
    required this.resolveScreen,
    required this.copyImage,
  }) {
    scrcpy.addExitListener(_onScrcpyExit);
  }

  static const windowTitle = ConduitWindowTitle.pcMode;

  /// H.264: scrcpy decodes in software, and H.264 costs far less CPU than H.265 at desktop sizes.
  /// The Wi-Fi bridge caps this at 8 Mbit/s.
  static const codec = ScrcpyVideoCodec.h264;
  static const bitRate = 16000000;
  static const maxFps = 60;

  /// Largest screenshot Conduit takes from the phone (the clipboard's own cap).
  static const maxScreenshotBytes = 16 * 1024 * 1024;

  final ScrcpySessionManager scrcpy;
  final PhoneTaskClient tasks;
  final FreeformSettingsGuard freeform;
  final SettingsStore settings;

  /// The paired phone's adb serial for scrcpy (USB, else the verified bridge).
  final String? Function() serial;
  final ScreenResolver resolveScreen;
  final Future<bool> Function(Uint8List png) copyImage;

  PcModePhase _phase = PcModePhase.idle;
  PcModePhase get phase => _phase;

  /// App windows on the PC Mode display, top first.
  List<PhoneTask> windows = const [];
  String? lastError;

  /// Placement of the running session's window and taskbar strip.
  DesktopDisplayPlan? plan;

  /// A taskbar, tiling or Quick Settings action failed: the taskbar shows it as a toast.
  void Function(String message)? onActionError;

  /// Every successful window poll (changed or not), with the time the poll started.
  void Function(List<PhoneTask> windows, DateTime startedAt)? onWindowsChanged;

  String? _serial;
  int? _lastDisplayId;
  bool _starting = false;
  int _pollGeneration = 0;
  int _burstPolls = 0;
  bool _pollErrorShown = false;
  bool _actionErrorShown = false;
  Future<void>? _recovery;
  DateTime? _lastRecoveryAttempt;
  Future<void> _screenOffChain = Future.value();
  int _screenOffRequest = 0;
  Future<void> _actionChain = Future.value();
  bool _desktopReady = false;
  int _desktopUnhealthyPolls = 0;
  Future<void>? _desktopRepair;
  DateTime? _lastDesktopRepair;
  bool _disposed = false;

  /// Quick Settings' Screen Off: the phone's own display is powered off while PC Mode runs.
  bool isScreenOff = false;

  bool get isActive => _phase.isActive;

  @override
  ({int width, int height, int dpi})? get displayGeometry {
    final d = _phase.display;
    return d == null ? null : (width: d.width, height: d.height, dpi: d.dpi);
  }
  VirtualDisplayInfo? get display => _phase.display;

  /// adb serial of the session, only while it is running.
  String? get sessionSerial => _phase.display == null ? null : _serial;
  int? get displayId => _phase.display?.displayId;

  /// The session reaches the phone over the encrypted Wi-Fi bridge.
  bool get isWirelessSession => sessionSerial != null && WirelessScrcpy.isBridgeSerial(sessionSerial!);

  PcModeSettings get options => PcModeSettings.fromJson(settings.value<Object?>(PcModeSettings.settingsKey, null));
  PcModeRightClick get rightClick => PcModeRightClick.fromRaw(settings.pcModeRightClick);

  /// "Display #42 · 2928 × 1744 · 320 dpi · 2 windows" while running.
  String? get statusLine => switch (_phase) {
        PcModeIdle() => _starting ? 'Preparing the phone…' : null,
        PcModePreparing() => 'Preparing the phone…',
        PcModeLaunching() => 'Starting the virtual display…',
        PcModeStopping() => 'Stopping…',
        PcModeRunning(:final info) =>
          'Display #${info.displayId} · ${info.width} × ${info.height} · ${info.dpi} dpi · ${windows.length} window${windows.length == 1 ? '' : 's'}',
      };

  void _changed() {
    if (!_disposed) notifyListeners();
  }

  void toggle() => isActive ? stop() : start();

  Future<void> start() async {
    if (_phase != PcModePhase.idle || _starting) return;
    final s = serial();
    if (s == null) {
      lastError = 'Connect your phone over USB or Wireless scrcpy first';
      return _changed();
    }
    _starting = true;
    _changed();
    final p = await previewPlan();
    _starting = false;
    if (_phase != PcModePhase.idle) return;
    if (p == null) {
      lastError = 'This screen is too small for PC Mode';
      return _changed();
    }
    lastError = null;
    windows = const [];
    _lastDisplayId = null;
    _serial = s;
    plan = p;
    _transition(PcModeEvent.start);
    unawaited(_launch(s, p));
  }

  void stop() {
    switch (_phase) {
      case PcModePreparing():
        // _launch sees the stop once the phone setup returns and unwinds from there.
        _transition(PcModeEvent.stop);
      case PcModeLaunching() || PcModeRunning():
        _transition(PcModeEvent.stop);
        unawaited(_teardown());
      case PcModeIdle() || PcModeStopping():
        break;
    }
  }

  void _onScrcpyExit(ScrcpySessionKey key, int status, String? message) {
    if (key == ScrcpySessionKey.desktop) sessionEnded();
  }

  /// scrcpy exited without `stop()`: the window was closed, the phone unplugged, or it failed.
  void sessionEnded() {
    switch (_phase) {
      case PcModeLaunching() || PcModeRunning():
        _transition(PcModeEvent.stop);
        _stopPolling();
        unawaited(_finishSession());
      default:
        break;
    }
  }

  /// Replays a journal an earlier session left behind (crash, unplugged mid-session) once the
  /// phone is reachable again. At most every 30 s.
  void recoverIfNeeded() {
    if (_phase != PcModePhase.idle || _recovery != null || !freeform.hasPendingRestore) return;
    final s = serial();
    if (s == null) return;
    final last = _lastRecoveryAttempt;
    if (last != null && DateTime.now().difference(last) < const Duration(seconds: 30)) return;
    _lastRecoveryAttempt = DateTime.now();
    _recovery = freeform.restore(s).then((_) {}).whenComplete(() => _recovery = null);
  }

  /// App quit (scrcpy is being stopped too): put the phone settings back, bounded.
  Future<void> terminate() async {
    _stopPolling();
    final s = _serial ?? serial();
    if (s == null || !freeform.hasPendingRestore) return;
    await freeform.restoreForExit(s);
  }

  /// Asks for a few fast polls (after a launch or any window action).
  void refreshSoon() => _burstPolls = 4;

  // MARK: Window actions (taskbar, tiling)

  /// Brings `window` to the front with its app's launcher intent.
  @override
  void focus(PhoneTask window) => _perform('Could not focus the window', (s, d) => tasks.focusWindow(s, window, d));

  /// Hides `window` behind the desktop, as the caption's `–` does on OriginOS.
  void minimize(PhoneTask window) {
    final others = windows.where((w) => w.isVisible && w.taskId != window.taskId).toList();
    _perform('Could not minimize the window', (s, d) => tasks.minimize(s, d, others));
  }

  void close(PhoneTask window) => _perform('Could not close the window', (s, _) => tasks.close(s, window.rootTaskId));

  /// Android Back on the PC Mode display.
  void back() => _perform('Back did not reach the phone', (s, d) => tasks.sendKey(s, NavigationKey.back, d));

  /// Brings Conduit's desktop to the front, which hides the windows (G7).
  void showDesktop() => _perform('Could not show the desktop', (s, d) => tasks.showDesktop(s, d));

  /// Opens `package` as a freeform window through the trampoline, at `bounds` or cascaded.
  void launch(String package, PixelRect? bounds) =>
      _perform('Could not open the app', (s, d) => tasks.launchWithBounds(s, package, d, bounds));

  /// One batched `task resize` call; `completion` gets whether it went through.
  @override
  void resize(List<({int taskId, PixelRect bounds})> entries, {void Function(bool ok)? completion}) {
    if (entries.isEmpty) return completion?.call(true);
    _perform('Could not arrange the windows', (s, _) => tasks.resize(s, entries), completion: completion);
  }

  @override
  void makeResizeable(int taskId, {void Function(bool ok)? completion}) =>
      _perform('Could not make the window resizable', (s, _) => tasks.makeResizeable(s, taskId), completion: completion);

  /// Runs `op` against the running session after every action asked for before it.
  void _perform(String failure, Future<void> Function(String serial, int display) op, {void Function(bool ok)? completion}) {
    final s = sessionSerial, d = displayId;
    if (s == null || d == null) return completion?.call(false);
    final previous = _actionChain;
    _actionChain = () async {
      await previous;
      var ok = true;
      try {
        await op(s, d);
      } catch (e) {
        ok = false;
        _actionFinished('$failure: ${describeError(e)}', d);
      }
      if (ok) _actionFinished(null, d);
      refreshSoon();
      completion?.call(ok);
    }();
  }

  void _actionFinished(String? error, int display) {
    if (_phase.display?.displayId != display) return;
    if (error != null) {
      lastError = error;
      _actionErrorShown = true;
      _changed();
      onActionError?.call(error);
    } else if (_actionErrorShown) {
      _actionErrorShown = false;
      lastError = null;
      _changed();
    }
  }

  // MARK: Quick Settings (screen, screenshot, volume)

  /// Powers the phone's own display off or back on while the PC Mode display keeps streaming
  /// (G9). The power-off is journaled first. `completion` gets null or a short error.
  void setScreenOff(bool on, {void Function(String? error)? completion}) {
    final s = sessionSerial, d = displayId;
    if (s == null || d == null) return completion?.call('PC Mode is not running');
    if (on == isScreenOff) return completion?.call(null);
    isScreenOff = on;
    final request = ++_screenOffRequest;
    _changed();
    final previous = _screenOffChain;
    _screenOffChain = () async {
      await previous;
      // A stop that came first has already put the display back; do not turn it off again.
      if (_phase.display?.displayId != d) return completion?.call(null);
      String? failure;
      try {
        if (on) {
          await freeform.markDisplayPoweredOff(s);
          await tasks.setMainDisplayPower(s, on: false);
        } else {
          await freeform.powerOnDisplay(s);
          await freeform.clearDisplayPoweredOff(s);
        }
      } catch (e) {
        failure = '${on ? 'Could not turn the phone screen off' : 'Could not turn the phone screen on'}: ${describeError(e)}';
      }
      if (failure != null && _phase.display?.displayId == d) {
        if (request == _screenOffRequest) isScreenOff = !on;
        lastError = failure;
        _actionErrorShown = true;
        _changed();
      }
      completion?.call(failure);
    }();
  }

  /// Copies the PC Mode display to this PC's clipboard (a SurfaceFlinger capture of the virtual
  /// display, G8, checked to be a PNG). Returns null or a short error. Image bytes are never logged
  /// or written to disk.
  Future<String?> copyScreenshot() async {
    final s = sessionSerial, d = displayId;
    if (s == null || d == null) return 'PC Mode is not running';
    final png = await tasks.capturePng(s, d, maxBytes: maxScreenshotBytes);
    if (png != null && await copyImage(png)) return null;
    return 'Could not capture the PC Mode screen';
  }

  Future<MediaVolume?> volumeLevel() async {
    final s = sessionSerial;
    return s == null ? null : tasks.volume(s);
  }

  /// One volume key press, then the new level. Throws when the key did not reach the phone.
  Future<MediaVolume?> stepVolume({required bool up}) async {
    final s = sessionSerial;
    if (s == null) throw const PhoneShellError.failed('PC Mode is not running');
    await tasks.volumeKey(s, up: up);
    return volumeLevel();
  }

  Future<PhoneSystemState?> systemState() async {
    final s = sessionSerial;
    if (s == null) return null;
    try {
      return await tasks.systemState(s);
    } catch (_) {
      return null;
    }
  }

  Future<void> setSystemToggle(PhoneSystemToggle toggle, {required bool on}) async {
    final s = sessionSerial;
    if (s == null) throw const PhoneShellError.failed('PC Mode is not running');
    await tasks.setSystemToggle(s, toggle, on: on);
  }

  Future<void> setRinger(PhoneRingerMode mode) async {
    final s = sessionSerial;
    if (s == null) throw const PhoneShellError.failed('PC Mode is not running');
    await tasks.setRinger(s, mode);
  }

  // MARK: Plan

  /// The plan for the current options (or another resolution) on the chosen monitor.
  Future<DesktopDisplayPlan?> previewPlan({PcModeResolution? resolution}) async {
    final o = options;
    final screen = await resolveScreen(o.screenId);
    if (screen == null) return null;
    return DesktopDisplayPlanner.plan(resolution: resolution ?? o.resolution, density: o.density, style: o.style, screen: screen);
  }

  // MARK: Lifecycle

  Future<void> _launch(String s, DesktopDisplayPlan p) async {
    await _recovery;
    try {
      await freeform.prepare(s);
    } catch (e) {
      lastError = 'Could not enable desktop windows on the phone: ${describeError(e)}';
      await freeform.restore(s);
      _transition(_phase == PcModePhase.stopping ? PcModeEvent.ended : PcModeEvent.failed);
      return;
    }
    if (_phase != PcModePhase.preparing) {
      await freeform.restore(s);
      _transition(PcModeEvent.ended);
      return;
    }
    _transition(PcModeEvent.prepared);
    final config = ScrcpyConfig(mode: DesktopMode(_desktopOptions(p)), serial: s, windowTitle: windowTitle);
    try {
      await scrcpy.start(ScrcpySessionKey.desktop, config, onDisplay: _displayReady);
    } catch (e) {
      lastError = e.toString();
      await freeform.restore(s);
      _transition(_phase == PcModePhase.stopping ? PcModeEvent.ended : PcModeEvent.failed);
    }
  }

  void _displayReady(VirtualDisplayInfo info) {
    final s = _serial;
    if (_phase != PcModePhase.launching || s == null) return;
    _lastDisplayId = info.displayId;
    _transition(PcModeEvent.displayReadyWith(info));
    _startPolling(s, info.displayId);
    () async {
      try {
        await tasks.prepareDesktop(s, info.displayId);
        if (_phase.display?.displayId == info.displayId) _desktopReady = true;
      } catch (e) {
        lastError = 'Could not start the Conduit desktop on the PC Mode display: ${describeError(e)}';
        _changed();
      }
      refreshSoon();
    }();
  }

  Future<void> _teardown() async {
    _stopPolling();
    _desktopReady = false;
    await _desktopRepair;
    // Close the desktop first, so "Move Apps to Phone" never moves it onto the phone screen.
    final s = _serial, d = _phase.display?.displayId ?? _lastDisplayId;
    if (s != null && d != null) {
      try {
        await tasks.removeDesktops(s, d);
      } catch (_) {}
    }
    await scrcpy.stopAndWait(ScrcpySessionKey.desktop);
    await _finishSession();
  }

  /// After scrcpy is gone: phone settings back, and any desktop that still reached the phone closed.
  Future<void> _finishSession() async {
    await _screenOffChain;
    final s = _serial;
    if (s != null) {
      await freeform.restore(s);
      try {
        await tasks.removeDesktops(s, 0);
      } catch (_) {}
    }
    windows = const [];
    _transition(PcModeEvent.ended);
  }

  void _transition(PcModeEvent event) {
    final next = _phase.handling(event);
    if (next == _phase) return _changed();
    _phase = next;
    if (next == PcModePhase.idle) {
      plan = null;
      _pollErrorShown = false;
      _actionErrorShown = false;
      isScreenOff = false;
      _desktopReady = false;
      _desktopUnhealthyPolls = 0;
      _lastDesktopRepair = null;
    }
    _changed();
  }

  ScrcpyDesktopOptions _desktopOptions(DesktopDisplayPlan p) {
    final o = options;
    return ScrcpyDesktopOptions(
      width: p.width,
      height: p.height,
      dpi: p.dpi,
      audioEnabled: o.audioEnabled,
      codec: codec,
      bitRate: bitRate,
      maxFps: maxFps,
      windowFrame: p.scrcpyWindowFrame,
      borderless: p.borderless,
      keyboard: ScrcpyKeyboardMode.uhid,
      mouse: ScrcpyMouseMode.sdk,
      mouseBind: rightClick.mouseBind,
      imePolicy: ScrcpyDisplayImePolicy.local,
      moveAppsToPhoneOnClose: settings.pcModeMoveAppsToPhone,
      systemDecorations: false,
    );
  }

  // MARK: Window list

  void _startPolling(String s, int display) {
    _stopPolling();
    final generation = _pollGeneration;
    final interval = WirelessScrcpy.isBridgeSerial(s) ? const Duration(milliseconds: 1500) : const Duration(seconds: 1);
    () async {
      var failures = 0;
      while (generation == _pollGeneration && !_disposed) {
        try {
          // Taken before the round trip: the tiler only trusts polls that started after its resize.
          final startedAt = DateTime.now();
          final all = await tasks.snapshot(s);
          if (generation != _pollGeneration) return;
          failures = 0;
          _apply(all, display, startedAt);
        } catch (e) {
          failures++;
          if (failures == 3) _pollFailed(e);
        }
        Duration delay = interval;
        if (_burstPolls > 0) {
          _burstPolls--;
          delay = const Duration(milliseconds: 250);
        }
        await Future<void>.delayed(delay);
      }
    }();
  }

  void _stopPolling() {
    _pollGeneration++;
    _burstPolls = 0;
  }

  void _apply(List<PhoneTask> all, int display, DateTime startedAt) {
    if (_phase.display?.displayId != display) return;
    final next = PcModeTasks.windows(all, display);
    var changed = false;
    if (_pollErrorShown) {
      _pollErrorShown = false;
      lastError = null;
      changed = true;
    }
    if (!listEquals(next, windows)) {
      windows = next;
      changed = true;
    }
    if (changed) _changed();
    onWindowsChanged?.call(windows, startedAt);
    _checkDesktop(all, display);
  }

  /// Keeps Conduit's desktop the display's home task. Gone, or back as a standard task, for two
  /// polls in a row: strays closed, the desktop restarted as home, visible windows raised again.
  /// At most one repair every 5 s.
  void _checkDesktop(List<PhoneTask> all, int display) {
    final s = sessionSerial;
    if (!_desktopReady || _desktopRepair != null || s == null) return;
    final desktops = all.where((t) => t.component == PcModeTasks.desktopComponent && t.displayId == display);
    if (desktops.any((t) => t.rootActivityType == TaskActivityType.home || t.rootActivityType == null)) {
      _desktopUnhealthyPolls = 0;
      return;
    }
    _desktopUnhealthyPolls++;
    if (_desktopUnhealthyPolls < 2) return;
    final last = _lastDesktopRepair;
    if (last != null && DateTime.now().difference(last) < const Duration(seconds: 5)) return;
    _desktopUnhealthyPolls = 0;
    _lastDesktopRepair = DateTime.now();
    final raise = windows.where((w) => w.isVisible).toList();
    _desktopRepair = () async {
      try {
        await tasks.restoreDesktop(s, display, raising: raise);
      } catch (_) {
        // A later poll retries.
      }
      _desktopRepair = null;
      refreshSoon();
    }();
  }

  void _pollFailed(Object e) {
    if (_phase.display == null) return;
    _pollErrorShown = true;
    lastError = "Can't read the PC Mode windows: ${describeError(e)}";
    _changed();
  }

  @override
  void dispose() {
    _disposed = true;
    _stopPolling();
    scrcpy.removeExitListener(_onScrcpyExit);
    super.dispose();
  }
}
