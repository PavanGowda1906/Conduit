// Port of macos/Conduit/ScrcpySessionManager.swift: independent scrcpy sessions (screen mirror,
// PC Mode, camera preview, one window per app). Each key owns at most one child process, so
// stopping the camera never touches the screen mirror.
//
// Processes are started with an argument array (`Process.start`, no shell). The serial is always
// the paired phone: the USB serial from `phoneSerial()` or the verified Wireless scrcpy bridge
// serial `127.0.0.1:<port>`. scrcpy's stderr stays in memory (last 4 KiB) and only a one-line
// summary reaches the UI.
//
// Stopping: macOS sends SIGTERM (SIGINT first for a recording, so scrcpy writes the MP4 index).
// Windows has no signals (`Process.kill` is TerminateProcess), so it asks scrcpy's window to
// close (`taskkill /PID <pid>` without `/F` posts WM_CLOSE, which scrcpy handles like Ctrl+C and
// finalizes the recording), and only hard-kills after the timeout.

import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';

import 'adb_target.dart';
import 'scrcpy_command_builder.dart';
import 'scrcpy_config.dart';
import 'scrcpy_locator.dart';
import 'scrcpy_output.dart';
import 'stream_route.dart';
import 'wireless_scrcpy_helpers.dart';

/// Session slots. `app(<package>)` keys are for App Windows (one per package).
@immutable
class ScrcpySessionKey {
  const ScrcpySessionKey._(this.id);

  static const screen = ScrcpySessionKey._('screen');
  static const desktop = ScrcpySessionKey._('desktop');
  static const camera = ScrcpySessionKey._('camera');
  factory ScrcpySessionKey.app(String package) => ScrcpySessionKey._('app:$package');

  final String id;
  bool get isApp => id.startsWith('app:');

  @override
  bool operator ==(Object other) => other is ScrcpySessionKey && other.id == id;
  @override
  int get hashCode => id.hashCode;
  @override
  String toString() => id;
}

/// How a session stopped by [ScrcpySessionManager.stopAndWait] ended.
enum StopOutcome {
  /// Nothing ran under the key.
  notRunning,

  /// scrcpy exited after the stop request, so a recording was finalized.
  exited,

  /// It needed a hard kill; a recording may be unplayable (MP4) or cut short (MKV).
  killed,
}

class ScrcpyLaunchError implements Exception {
  const ScrcpyLaunchError(this.message);

  static ScrcpyLaunchError notFound({required bool windows}) => ScrcpyLaunchError(windows
      ? 'scrcpy not found (run scripts\\fetch-scrcpy-windows.ps1, or set CONDUIT_SCRCPY)'
      : 'scrcpy not found (brew install scrcpy)');
  static const noPhone = ScrcpyLaunchError('Connect the phone with USB, or arm Wireless scrcpy.');
  static ScrcpyLaunchError invalidConfig(ScrcpyConfigError e) => ScrcpyLaunchError('Invalid scrcpy settings ($e)');
  static ScrcpyLaunchError spawnFailed(String m) => ScrcpyLaunchError('Could not start scrcpy: $m');

  final String message;
  @override
  String toString() => message;
}

/// Platform process control. The default is [SystemProcessControl].
abstract class ProcessControl {
  /// First, gentle stop request (macOS: SIGINT for a recording, else SIGTERM; Windows: close the
  /// window).
  Future<void> requestStop(Process p, {required bool recording});

  /// Second chance for a recording that did not exit (macOS: SIGTERM). No-op on Windows.
  Future<void> escalate(Process p);

  /// Hard kill (SIGKILL / TerminateProcess).
  void kill(Process p);

  /// Rotates the patched client's camera window (`steps` signed, clockwise positive).
  bool rotate(Process p, int steps);
}

class SystemProcessControl implements ProcessControl {
  SystemProcessControl({bool? windows, Map<String, String>? environment})
      : windows = windows ?? Platform.isWindows,
        environment = environment ?? Platform.environment;

  final bool windows;
  final Map<String, String> environment;

  /// `taskkill.exe /PID <pid>` (no `/F`): posts WM_CLOSE to the process's windows.
  static (String, List<String>) windowsCloseCommand(int pid, Map<String, String> env) {
    final root = env['SystemRoot'] ?? env['SYSTEMROOT'] ?? r'C:\Windows';
    return ('$root\\System32\\taskkill.exe', ['/PID', '$pid']);
  }

  @override
  Future<void> requestStop(Process p, {required bool recording}) async {
    if (windows) {
      final (exe, args) = windowsCloseCommand(p.pid, environment);
      try {
        await Process.run(exe, args, runInShell: false).timeout(const Duration(seconds: 3));
      } catch (_) {
        // The hard kill after the timeout covers it.
      }
    } else {
      p.kill(recording ? ProcessSignal.sigint : ProcessSignal.sigterm);
    }
  }

  @override
  Future<void> escalate(Process p) async {
    if (!windows) p.kill(ProcessSignal.sigterm);
  }

  @override
  void kill(Process p) => p.kill(windows ? ProcessSignal.sigterm : ProcessSignal.sigkill);

  @override
  bool rotate(Process p, int steps) {
    if (windows || steps == 0) return false;
    final sig = steps > 0 ? ProcessSignal.sigusr1 : ProcessSignal.sigusr2;
    for (var i = 0; i < steps.abs(); i++) {
      if (!p.kill(sig)) return false;
    }
    return true;
  }
}

typedef ScrcpySpawn = Future<Process> Function(String executable, List<String> args, Map<String, String> environment);

Future<Process> _defaultSpawn(String exe, List<String> args, Map<String, String> env) =>
    Process.start(exe, args, environment: env, includeParentEnvironment: false, runInShell: false);

/// A launched scrcpy process.
class ScrcpyProcess {
  ScrcpyProcess(this.process, this.serial);

  final Process process;
  final String serial;
  final OutputTail stderrTail = OutputTail();
  final DisplayLineWatcher displayWatcher = DisplayLineWatcher();
  final Completer<int> _exit = Completer<int>();
  int? exitCode;

  int get pid => process.pid;
  bool get hasExited => exitCode != null;

  /// True once exited, false if `timeout` elapsed first.
  Future<bool> waitExit(Duration timeout) async {
    if (hasExited) return true;
    try {
      await _exit.future.timeout(timeout);
      return true;
    } on TimeoutException {
      return false;
    }
  }
}

class _Session {
  _Session(this.process, {this.stopping = false, this.isRecording = false});
  final ScrcpyProcess process;
  bool stopping;

  /// A caller of [ScrcpySessionManager.stopAndWait] handles the end itself.
  bool awaited = false;

  /// Launched with `--record`: every stop path finalizes the file first.
  final bool isRecording;
}

typedef ScrcpyExitListener = void Function(ScrcpySessionKey key, int status, String? message);

class ScrcpySessionManager extends ChangeNotifier {
  ScrcpySessionManager({
    required this.target,
    ScrcpyExecutable? Function()? locate,
    String? Function()? adbPath,
    ScrcpySpawn? spawn,
    ProcessControl? control,
    bool? windows,
    Map<String, String>? parentEnvironment,
    this.settleDelay = const Duration(milliseconds: 600),
    this.recordingFinalizeTimeout = const Duration(seconds: 3),
    this.lostPhoneGrace = const Duration(seconds: 6),
  })  : _locate = locate ?? ScrcpyLocator.locate,
        _adbPath = adbPath ?? (() => null),
        _spawn = spawn ?? _defaultSpawn,
        windows = windows ?? Platform.isWindows,
        _parentEnv = parentEnvironment ?? Platform.environment,
        _control = control ?? SystemProcessControl(windows: windows) {
    target.addListener(_targetChanged);
  }

  final AdbTarget target;
  final ScrcpyExecutable? Function() _locate;
  final String? Function() _adbPath;
  final ScrcpySpawn _spawn;
  final ProcessControl _control;
  final bool windows;
  final Map<String, String> _parentEnv;

  /// Grace period after exit so the phone's camera HAL is released before a relaunch.
  final Duration settleDelay;

  /// Time a recording gets after the stop request to write the MP4 index before escalation.
  final Duration recordingFinalizeTimeout;

  /// How long a session's adb device may be missing before its session is stopped.
  final Duration lostPhoneGrace;

  bool _disposed = false;
  final Map<ScrcpySessionKey, _Session> _sessions = {};

  /// Keys whose process is being spawned; true once a stop was requested meanwhile.
  final Map<ScrcpySessionKey, bool> _launching = {};
  final Map<ScrcpySessionKey, void Function(VirtualDisplayInfo)> _displayHandlers = {};
  final List<ScrcpyExitListener> _exitListeners = [];
  Timer? _lostPhoneTimer;

  ScrcpyExecutable? _exe;
  bool _located = false;

  /// The located client (looked up once; [relocate] refreshes it).
  ScrcpyExecutable? get executable {
    if (!_located) {
      _exe = _locate();
      _located = true;
    }
    return _exe;
  }

  void relocate() {
    _located = false;
    _notify();
  }

  String? get scrcpyPath => executable?.path;
  bool get isAvailable => executable != null;

  /// Whether the running scrcpy can rotate its camera window without a relaunch.
  bool get supportsRuntimeRotation => executable?.supportsRuntimeRotation ?? false;

  /// The last failed Mirror / Camera / PC Mode session, shown on Mirror & Camera. App Windows
  /// report their own failures.
  String? lastError;

  ScrcpyScreenOptions _screenOptions = ScrcpyScreenOptions.preset(ScrcpyQualityPreset.balanced);
  ScrcpyScreenOptions get screenOptions => _screenOptions;
  set screenOptions(ScrcpyScreenOptions o) {
    _screenOptions = o;
    _notify();
  }

  ScrcpyQualityPreset? _selectedPreset = ScrcpyQualityPreset.balanced;
  ScrcpyQualityPreset? get selectedPreset => _selectedPreset;
  set selectedPreset(ScrcpyQualityPreset? p) {
    _selectedPreset = p;
    _notify();
  }

  void clearError() {
    if (lastError == null) return;
    lastError = null;
    _notify();
  }

  /// Called when a session ends without `stop`/`stopAndWait` (window closed, device unplugged,
  /// launch error), with scrcpy's exit status and last error line.
  void addExitListener(ScrcpyExitListener l) => _exitListeners.add(l);
  void removeExitListener(ScrcpyExitListener l) => _exitListeners.remove(l);

  /// Running (or being launched) and not being stopped.
  bool isRunning(ScrcpySessionKey key) {
    final cancelled = _launching[key];
    if (cancelled != null) return !cancelled;
    final s = _sessions[key];
    return s != null && !s.stopping;
  }

  /// Any scrcpy window is open or opening: activity for Wireless scrcpy's idle auto-disarm.
  bool get hasActiveSessions => _launching.values.contains(false) || _sessions.values.any((s) => !s.stopping);

  /// Process id of a running session; null while it is launching, stopping or gone.
  int? pid(ScrcpySessionKey key) {
    final s = _sessions[key];
    if (_launching.containsKey(key) || s == null || s.stopping || s.process.hasExited) return null;
    return s.process.pid;
  }

  /// The adb serial a running session uses (USB or bridge).
  String? serialOf(ScrcpySessionKey key) => _sessions[key]?.process.serial;

  /// The virtual display scrcpy reported for a `--new-display` session; null otherwise.
  VirtualDisplayInfo? virtualDisplay(ScrcpySessionKey key) {
    final s = _sessions[key];
    if (s == null || s.stopping) return null;
    return s.process.displayWatcher.display;
  }

  /// Rotates the live camera preview in place (patched macOS client only).
  bool rotateCameraDisplay(int clockwiseSteps) => rotateDisplay(ScrcpySessionKey.camera, clockwiseSteps);

  bool rotateDisplay(ScrcpySessionKey key, int clockwiseSteps) {
    if (!supportsRuntimeRotation || clockwiseSteps == 0) return false;
    final s = _sessions[key];
    if (s == null || s.process.hasExited) return false;
    return _control.rotate(s.process.process, clockwiseSteps);
  }

  /// The route Mirror / Camera / PC Mode use right now.
  PhoneStreamRoute route({required bool tunnelActive, required bool wifiRoute, required bool bridgeReady}) => PhoneStreamRoute.choose(
        tunnelActive: tunnelActive,
        wifiRoute: wifiRoute,
        usbAdbAttached: target.usbSerial != null,
        scrcpyAvailable: isAvailable,
        bridgeReady: bridgeReady,
      );

  /// Launches `config` under `key`; a no-op if that key already runs (stop it first). The serial
  /// is filled in from [target] (USB first, then the verified bridge) when the config has none.
  /// `onDisplay` runs when scrcpy reports its virtual display (`--new-display` sessions).
  Future<void> start(ScrcpySessionKey key, ScrcpyConfig config, {void Function(VirtualDisplayInfo)? onDisplay}) async {
    final exe = executable;
    if (exe == null) {
      final e = ScrcpyLaunchError.notFound(windows: windows);
      if (!key.isApp) lastError = e.message;
      _notify();
      throw e;
    }
    if (_sessions.containsKey(key) || _launching.containsKey(key)) return;
    _launching[key] = false;
    lastError = null;
    if (onDisplay != null) {
      _displayHandlers[key] = onDisplay;
    } else {
      _displayHandlers.remove(key);
    }
    _notify();

    void fail(Object e) {
      _launching.remove(key);
      _displayHandlers.remove(key);
      if (!key.isApp) lastError = e.toString();
      _notify();
    }

    var cfg = config;
    if (cfg.serial == null) {
      // Target the Conduit phone explicitly; with another adb device attached scrcpy would
      // otherwise refuse to start (or pick the wrong one). USB first, then the Wi-Fi bridge.
      final serial = target.usbSerial ?? await target.refresh() ?? target.bridgeSerial;
      if (serial == null) {
        fail(ScrcpyLaunchError.noPhone);
        throw ScrcpyLaunchError.noPhone;
      }
      cfg = cfg.copyWith(serial: serial);
    }
    // Over the encrypted bridge: jitter buffer, HID keyboard, gentler default picture.
    if (WirelessScrcpy.isBridgeSerial(cfg.serial!) && cfg.wifiTuning == null) cfg = cfg.tunedForBridge();
    final List<String> args;
    try {
      args = ScrcpyCommandBuilder.arguments(cfg, windows: windows);
    } on ScrcpyConfigError catch (e) {
      final err = ScrcpyLaunchError.invalidConfig(e);
      fail(err);
      throw err;
    }
    if (_launching[key] == true) {
      // Stopped while resolving the serial.
      _launching.remove(key);
      _displayHandlers.remove(key);
      _notify();
      return;
    }
    final adb = _adbPath() ?? exe.adbFallback;
    final env = ScrcpyLocator.environment(parent: _parentEnv, adbPath: adb, serverPath: exe.serverPath, windows: windows);
    final ScrcpyProcess proc;
    try {
      proc = ScrcpyProcess(await _spawn(exe.path, args, env), cfg.serial!);
    } on ProcessException catch (e) {
      final err = ScrcpyLaunchError.spawnFailed(e.message);
      fail(err);
      throw err;
    }
    unawaited(proc.process.stdin.close().catchError((_) {}));
    // The server's `New display ... (id=N)` line arrives on stdout; it is scanned and dropped.
    proc.process.stdout.listen((chunk) {
      final info = proc.displayWatcher.feed(chunk, 1);
      if (info != null) _displayReported(key, proc, info);
    }, onError: (_) {});
    proc.process.stderr.listen((chunk) {
      proc.stderrTail.append(chunk);
      final info = proc.displayWatcher.feed(chunk, 2);
      if (info != null) _displayReported(key, proc, info);
    }, onError: (_) {});
    unawaited(proc.process.exitCode.then((code) {
      proc.exitCode = code;
      if (!proc._exit.isCompleted) proc._exit.complete(code);
      _exited(key, proc);
    }));

    final cancelled = _launching.remove(key) ?? false;
    final recording = cfg.recordPath != null;
    _sessions[key] = _Session(proc, stopping: cancelled, isRecording: recording);
    if (!cancelled && proc.displayWatcher.display != null) _displayReported(key, proc, proc.displayWatcher.display!);
    // A stop request arrived while spawning: honour it now.
    if (cancelled) unawaited(_end(proc, recording: recording, timeout: const Duration(seconds: 2)));
    _notify();
  }

  /// Asks the session to stop and returns without waiting (recordings are finalized first).
  void stop(ScrcpySessionKey key) {
    _displayHandlers.remove(key);
    if (_launching.containsKey(key)) {
      _launching[key] = true;
      _notify();
      return;
    }
    final s = _sessions[key];
    if (s == null || s.stopping) return;
    s.stopping = true;
    if (!s.process.hasExited) unawaited(_end(s.process, recording: s.isRecording, timeout: const Duration(seconds: 2)));
    _notify();
  }

  /// Stops the session and returns only after the process has exited, plus a short settle delay.
  /// Use before relaunching the same camera.
  Future<StopOutcome> stopAndWait(ScrcpySessionKey key, {Duration timeout = const Duration(seconds: 2)}) async {
    _displayHandlers.remove(key);
    if (_launching.containsKey(key)) {
      _launching[key] = true;
      // Let the in-flight spawn register its process, then wait for that one.
      for (var i = 0; i < 40 && _launching.containsKey(key); i++) {
        await Future<void>.delayed(const Duration(milliseconds: 50));
      }
    }
    final s = _sessions[key];
    if (s == null) return StopOutcome.notRunning;
    final proc = s.process;
    s.awaited = true;
    if (!s.stopping) {
      s.stopping = true;
      _notify();
    }
    final outcome = await _end(proc, recording: s.isRecording, timeout: timeout);
    await Future<void>.delayed(settleDelay);
    if (identical(_sessions[key]?.process, proc)) _sessions.remove(key);
    _notify();
    return outcome;
  }

  void stopAll() {
    for (final key in [..._sessions.keys, ..._launching.keys]) {
      stop(key);
    }
  }

  /// App quit: stops every session (recordings finalized) and waits up to [timeout] in total.
  Future<void> stopAllAndWait({Duration timeout = const Duration(seconds: 6)}) async {
    final keys = [..._sessions.keys, ..._launching.keys];
    await Future.wait(keys.map((k) => stopAndWait(k))).timeout(timeout, onTimeout: () => const []);
    for (final s in _sessions.values) {
      if (!s.process.hasExited) _control.kill(s.process.process);
    }
  }

  /// Signals `proc` until it exits.
  Future<StopOutcome> _end(ScrcpyProcess proc, {required bool recording, required Duration timeout}) async {
    if (proc.hasExited) return StopOutcome.exited;
    await _control.requestStop(proc.process, recording: recording);
    if (await proc.waitExit(recording ? recordingFinalizeTimeout : timeout)) return StopOutcome.exited;
    if (recording && !windows) {
      // SIGTERM also reaches SDL's quit handler: one more clean chance.
      await _control.escalate(proc.process);
      if (await proc.waitExit(const Duration(seconds: 1))) return StopOutcome.exited;
    }
    if (!proc.hasExited) _control.kill(proc.process);
    await proc.waitExit(const Duration(seconds: 1));
    return StopOutcome.killed;
  }

  void _displayReported(ScrcpySessionKey key, ScrcpyProcess proc, VirtualDisplayInfo info) {
    final s = _sessions[key];
    if (s == null || !identical(s.process, proc) || s.stopping) return;
    _displayHandlers.remove(key)?.call(info);
    _notify();
  }

  void _exited(ScrcpySessionKey key, ScrcpyProcess proc) {
    final s = _sessions[key];
    if (s == null || !identical(s.process, proc)) return;
    _displayHandlers.remove(key);
    if (s.stopping) {
      // A plain stop() (Mirror toggle, stopAll on unpair or tunnel loss, a lost phone) still tells
      // the listeners, with status 0, so the camera and its recording wind down too. stopAndWait
      // callers handle the end themselves.
      if (!s.awaited) {
        for (final l in List.of(_exitListeners)) {
          l(key, 0, null);
        }
      }
      // stopAndWait clears the entry itself after its settle delay; plain stop() does it here.
      Future<void>.delayed(settleDelay, () {
        if (identical(_sessions[key]?.process, proc)) {
          _sessions.remove(key);
          _notify();
        }
      });
      return;
    }
    _sessions.remove(key);
    final status = proc.exitCode ?? -1;
    final summary = proc.stderrTail.summary;
    if (status != 0 && !key.isApp) lastError = summary ?? 'scrcpy exited with status $status';
    for (final l in List.of(_exitListeners)) {
      l(key, status, summary);
    }
    _notify();
  }

  /// The phone went away (cable pulled, bridge torn down): after a grace period, stop every
  /// session whose adb device is no longer the phone's USB or bridge serial.
  void _targetChanged() {
    _lostPhoneTimer?.cancel();
    if (!_sessions.values.any((s) => !s.stopping && !_serialPresent(s.process.serial))) return;
    _lostPhoneTimer = Timer(lostPhoneGrace, () {
      for (final e in _sessions.entries.toList()) {
        if (!e.value.stopping && !_serialPresent(e.value.process.serial)) stop(e.key);
      }
    });
  }

  bool _serialPresent(String serial) => serial == target.usbSerial || serial == target.bridgeSerial;

  void _notify() {
    if (!_disposed) notifyListeners();
  }

  @override
  void dispose() {
    _disposed = true;
    _lostPhoneTimer?.cancel();
    target.removeListener(_targetChanged);
    super.dispose();
  }
}
