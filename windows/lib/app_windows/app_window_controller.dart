// Port of AppWindowController.swift: standalone App Windows (Apps tab › Open in Window), one scrcpy
// virtual display per app, titled `Conduit · <App Name>`, with the G5 input defaults
// (`ScrcpyAppWindowOptions.conduitDefault`).
//
// With `force_desktop_mode_on_external_displays=1` a new virtual display defaults to freeform, so
// the app opened as a small freeform box inside its window (P2c). As soon as scrcpy reports the
// display id, the display is set to fullscreen (`cmd window set-display-windowing-mode -d <id> 1`,
// G2c), which also switches a task that already opened freeform. Nothing global changes: App
// Windows never touch FreeformSettingsGuard, and the display goes away with the scrcpy process.

import 'dart:async';

import 'package:flutter/foundation.dart';

import '../pcmode/phone_shell.dart';
import '../pcmode/phone_shell_command.dart';
import '../pcmode/phone_tasks.dart';
import '../scrcpy/scrcpy_command_builder.dart';
import '../scrcpy/scrcpy_config.dart';
import '../scrcpy/scrcpy_output.dart';
import '../scrcpy/session_manager.dart';

enum AppWindowPhase {
  closed,

  /// Clicked, until the scrcpy process is spawned: the card shows a disabled "Opening…".
  opening,
  open,
}

class AppWindowSession {
  AppWindowSession({required this.label, required this.serial});
  final String label;
  final String serial;

  /// Known once scrcpy reports its virtual display.
  int? displayId;

  /// Null pending, '' applied, otherwise why the display stayed freeform.
  String? fullscreenFailure;
  bool fullscreenApplied = false;
}

class AppWindowController extends ChangeNotifier {
  AppWindowController({required this.scrcpy, required this.shell, required this.serial, this.doubleClickInterval = const Duration(milliseconds: 500)}) {
    scrcpy.addExitListener(_onExit);
    scrcpy.addListener(sessionsChanged);
  }

  final ScrcpySessionManager scrcpy;
  final PhoneShell shell;

  /// The paired phone's adb serial for scrcpy (USB, else the verified bridge).
  final String? Function() serial;

  /// A Stop within this of the Open click is the second click of a double-click, not a stop
  /// (Windows' default double-click time).
  final Duration doubleClickInterval;

  /// Open (or opening) App Windows by package.
  final Map<String, AppWindowSession> sessions = {};
  String? lastError;

  final Set<String> _opening = {};
  final Map<String, DateTime> _openClickedAt = {};
  bool _disposed = false;

  void _changed() {
    if (!_disposed) notifyListeners();
  }

  /// Opening or open (the Apps tab's Running count and filter).
  bool isOpen(String package) => phase(package) != AppWindowPhase.closed;

  AppWindowPhase phase(String package) {
    if (_opening.contains(package)) return AppWindowPhase.opening;
    return scrcpy.isRunning(ScrcpySessionKey.app(package)) ? AppWindowPhase.open : AppWindowPhase.closed;
  }

  /// Opens the app in its own window, or stops it when it is already open.
  void toggle({required String package, required String label}) => isOpen(package) ? stop(package) : open(package: package, label: label);

  void open({required String package, required String label}) {
    if (!ScrcpyCommandBuilder.isValidPackage(package)) {
      return _report("$label can't be opened in a window (invalid app identifier)");
    }
    final s = serial();
    if (s == null) return _report('Connect your phone over USB or Wireless scrcpy first');
    final key = ScrcpySessionKey.app(package);
    if (_opening.contains(package) || sessions.containsKey(package) || scrcpy.isRunning(key)) return;
    _opening.add(package);
    _openClickedAt[package] = DateTime.now();
    lastError = null;
    _changed();
    final config = ScrcpyConfig(
      mode: AppWindowMode(ScrcpyAppWindowOptions.conduitDefault(package)),
      serial: s,
      windowTitle: ConduitWindowTitle.appWindow(name: label, fallback: package),
    );
    () async {
      try {
        // A window closed a moment ago may still be shutting down; scrcpy ignores a start for a key
        // it still holds.
        await scrcpy.stopAndWait(key);
        if (sessions.containsKey(package) || scrcpy.isRunning(key)) return;
        sessions[package] = AppWindowSession(label: label, serial: s);
        _changed();
        try {
          await scrcpy.start(key, config, onDisplay: (info) => _displayReady(package, info));
        } catch (e) {
          sessions.remove(package);
          _report('$label could not open: $e');
          return;
        }
        if (!scrcpy.isRunning(key) && sessions[package]?.displayId == null) {
          sessions.remove(package);
          _changed();
        }
      } finally {
        _opening.remove(package);
        _changed();
      }
    }();
  }

  void stop(String package) {
    final clicked = _openClickedAt[package];
    if (clicked != null && DateTime.now().difference(clicked) < doubleClickInterval) return;
    _openClickedAt.remove(package);
    scrcpy.stop(ScrcpySessionKey.app(package));
    if (sessions.remove(package) != null) _changed();
  }

  void clearError() {
    if (lastError == null) return;
    lastError = null;
    _changed();
  }

  void _onExit(ScrcpySessionKey key, int status, String? message) {
    if (!key.isApp) return;
    sessionEnded(key.id.substring('app:'.length), status, message);
  }

  /// The App Window's scrcpy exited on its own: window closed (status 0), phone unplugged, or a
  /// failure.
  void sessionEnded(String package, int status, String? message) {
    _openClickedAt.remove(package);
    final label = sessions.remove(package)?.label ?? package;
    if (status != 0) lastError = '$label closed: ${message == null ? 'scrcpy exited with status $status' : withoutLogLevel(message)}';
    _changed();
  }

  /// `WARN: Device disconnected` -> `Device disconnected`.
  static String withoutLogLevel(String line) {
    for (final level in ['[server] ERROR: ', '[server] WARN: ', 'ERROR: ', 'WARN: ', 'INFO: ']) {
      if (line.startsWith(level)) return line.substring(level.length);
    }
    return line;
  }

  /// After every session change: forget windows whose scrcpy is gone.
  void sessionsChanged() {
    final dead = sessions.keys.where((p) => !scrcpy.isRunning(ScrcpySessionKey.app(p)) && !_opening.contains(p)).toList();
    if (dead.isEmpty) return;
    for (final p in dead) {
      sessions.remove(p);
    }
    _changed();
  }

  // MARK: Fullscreen display

  void _displayReady(String package, VirtualDisplayInfo info) {
    final session = sessions[package];
    if (session == null) return;
    session.displayId = info.displayId;
    _changed();
    () async {
      final failure = await makeFullscreen(shell, session.serial, info.displayId);
      // Closed (or reopened on another display) meanwhile.
      final current = sessions[package];
      if (current == null || current.displayId != info.displayId) return;
      current.fullscreenApplied = failure == null;
      current.fullscreenFailure = failure;
      if (failure != null) lastError = '${current.label} may show as a small window inside its window: $failure';
      _changed();
    }();
  }

  /// `set-display-windowing-mode 1`, then reads the mode back. Null when applied.
  static Future<String?> makeFullscreen(PhoneShell shell, String serial, int display) async {
    try {
      await shell.run(serial, PhoneShellCommand.setDisplayWindowingMode(display: display, mode: DisplayWindowingMode.fullscreen));
      final reply = await shell.run(serial, PhoneShellCommand.getDisplayWindowingMode(display: display));
      final parsed = DisplayWindowingMode.parseReply(reply);
      if (parsed == null || parsed.displayId != display) return "the phone did not report the display's window mode";
      return parsed.mode == TaskWindowingMode.fullscreen ? null : 'the phone kept the display ${parsed.mode.raw}';
    } catch (e) {
      return describeError(e);
    }
  }

  void _report(String message) {
    lastError = message;
    _changed();
  }

  @override
  void dispose() {
    _disposed = true;
    scrcpy.removeExitListener(_onExit);
    scrcpy.removeListener(sessionsChanged);
    super.dispose();
  }
}
