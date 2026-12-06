// Port of macos/Conduit/CameraRecordingController.swift: phone camera recording to a local file
// through scrcpy `--record` (USB or Wireless scrcpy).
//
// - Record: picks `Conduit-Camera-<timestamp>.<ext>` in the chosen folder (created on demand),
//   then `CameraController.beginRecording` launches (or relaunches) scrcpy with `--record`.
// - Stop Recording: scrcpy is asked to stop and finalizes the file; the file is checked (exists,
//   non-empty, readable MP4 duration), kept as [lastRecording], and the preview resumes.
// - Stop Camera, closing the scrcpy window, or quitting end the take the same way.
//
// The 1 s tick notifies [tick] only (the panel and the tray listen to it), so it never re-renders
// the whole workspace. Recordings never leave this PC.

import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../app/host_os.dart';
import 'camera_controller.dart';
import 'camera_recording.dart';
import 'scrcpy_command_builder.dart';
import 'scrcpy_config.dart';
import 'session_manager.dart';

enum RecordingPhase {
  idle,

  /// Picking the file, or waiting for scrcpy to launch with `--record`.
  starting,
  recording,

  /// scrcpy is finalizing the file, or it is being checked.
  finalizing,
}

@immutable
class RecordingTake {
  const RecordingTake({required this.path, required this.duration, required this.bytes});
  final String path;
  final double duration;
  final int bytes;
  String get fileName => path.split(RegExp(r'[\\/]')).last;
}

class CameraRecordingController extends ChangeNotifier {
  CameraRecordingController({
    required this.camera,
    required this._read,
    required this._write,
    bool? windows,
    this._environment,
  }) : windows = windows ?? Platform.isWindows {
    _settings = CameraRecordingSettings.fromJson(_read(CameraRecordingSettings.defaultsKey), windows: this.windows);
    camera.onRecordingStarted = _recordingStarted;
    camera.onRecordingEnded = _recordingEnded;
  }

  final CameraController camera;
  final Object? Function(String) _read;
  final void Function(String, Object?) _write;
  final bool windows;
  final Map<String, String>? _environment;

  /// Whether a recording can start (scrcpy present and the route is USB or Wireless scrcpy).
  bool Function() canRecord = () => false;

  RecordingPhase phase = RecordingPhase.idle;
  double elapsed = 0;
  int liveBytes = 0;
  RecordingTake? lastRecording;
  String? lastError;

  /// Ticks every second while recording (elapsed / size); not part of the main change signal.
  final ValueNotifier<int> tick = ValueNotifier(0);

  late CameraRecordingSettings _settings;
  CameraRecordingSettings get settings => _settings;
  set settings(CameraRecordingSettings s) {
    if (s == _settings) return;
    _settings = s;
    _write(CameraRecordingSettings.defaultsKey, s.toJson());
    _notify();
  }

  bool get isRecording => phase == RecordingPhase.recording;
  bool get isActive => phase != RecordingPhase.idle;

  /// Record / Stop Recording does something right now.
  bool get canToggle => switch (phase) {
        RecordingPhase.idle => canRecord(),
        RecordingPhase.starting || RecordingPhase.recording => true,
        RecordingPhase.finalizing => false,
      };

  /// The folder the next recording goes to.
  String get directory => CameraRecordingPlanner.directory(_settings, environment: _environment, windows: windows);

  RecordingTarget? _target;
  Object _startToken = Object();
  Stopwatch? _clock;
  double? _stopRequestedAt;
  Timer? _ticker;
  final List<Completer<void>> _idleWaiters = [];
  bool _disposed = false;

  void _notify() {
    if (!_disposed) notifyListeners();
  }

  // Actions

  void toggle() {
    switch (phase) {
      case RecordingPhase.idle:
        start();
      case RecordingPhase.starting || RecordingPhase.recording:
        stop();
      case RecordingPhase.finalizing:
        break;
    }
  }

  void start() {
    if (phase != RecordingPhase.idle) return;
    if (!canRecord()) {
      lastError = 'Recording needs scrcpy over USB or Wireless scrcpy.';
      _notify();
      return;
    }
    final token = Object();
    _startToken = token;
    lastError = null;
    elapsed = 0;
    liveBytes = 0;
    phase = RecordingPhase.starting;
    _notify();
    final s = _settings;
    final dir = directory;
    unawaited(() async {
      final picked = await _prepareFile(dir, s.format);
      // Stopped (or started again) while the file was being picked.
      if (!identical(_startToken, token) || phase != RecordingPhase.starting) return;
      if (picked.$2 != null) {
        _finish(picked.$2);
        return;
      }
      final target = RecordingTarget(
        path: picked.$1!,
        format: s.format == CameraRecordingFormat.mkv ? ScrcpyRecordFormat.mkv : ScrcpyRecordFormat.mp4,
        includeMicrophone: s.includeMicrophone,
      );
      _target = target;
      camera.beginRecording(target);
    }());
  }

  /// Stop Recording: finalize the file, then the camera preview resumes.
  void stop() {
    switch (phase) {
      case RecordingPhase.starting when _target == null:
        _startToken = Object();
        _finish(null);
      case RecordingPhase.starting || RecordingPhase.recording:
        phase = RecordingPhase.finalizing;
        _stopRequestedAt = _seconds;
        _stopTicking();
        _notify();
        camera.endRecording(resumePreview: true);
      case RecordingPhase.idle || RecordingPhase.finalizing:
        break;
    }
  }

  /// App quit: stops the camera (the file is finalized) and returns once the take is saved, or
  /// after `timeout`.
  Future<void> finishForTermination({Duration timeout = const Duration(seconds: 8)}) async {
    if (!isActive) return;
    if (phase == RecordingPhase.starting && _target == null) {
      _startToken = Object();
      _finish(null);
      return;
    }
    if (phase != RecordingPhase.finalizing) {
      phase = RecordingPhase.finalizing;
      _stopRequestedAt = _seconds;
      _stopTicking();
      _notify();
    }
    camera.stop();
    await _waitUntilIdle(timeout);
  }

  /// Applies a folder picked by the UI (file_selector's directory picker).
  void chooseFolder(String? path) {
    if (path == null) return;
    if (CameraRecordingPlanner.isUsableDirectoryPath(path, windows: windows)) {
      settings = CameraRecordingSettings(directoryPath: path, format: _settings.format, includeMicrophone: _settings.includeMicrophone);
      lastError = null;
    } else {
      lastError = "That folder can't be used for recordings; pick another one.";
    }
    _notify();
  }

  /// Opens the recordings folder in Explorer / Finder, creating the default one if needed.
  Future<void> openFolder() async {
    final dir = directory;
    final err = await _ensureDirectory(dir);
    if (err != null) {
      lastError = err;
      _notify();
      return;
    }
    await _open([dir]);
  }

  Future<void> openLastRecording() async {
    final take = lastRecording;
    if (take == null) return;
    if (!await File(take.path).exists()) {
      lastError = '${take.fileName} could not be opened. It may have been moved or deleted.';
      _notify();
      return;
    }
    await _open([take.path]);
  }

  Future<void> revealLastRecording() async {
    final take = lastRecording;
    if (take == null) return;
    if (windows) {
      await _run('explorer.exe', ['/select,${take.path}']);
    } else if (Platform.isMacOS) {
      await _run('/usr/bin/open', ['-R', take.path]);
    } else {
      await HostOs.reveal(take.path);
    }
  }

  Future<void> _open(List<String> paths) async {
    if (windows) {
      await _run('explorer.exe', paths);
    } else if (Platform.isMacOS) {
      await _run('/usr/bin/open', paths);
    } else {
      for (final p in paths) {
        await HostOs.open(p);
      }
    }
  }

  Future<void> _run(String exe, List<String> args) async {
    try {
      await Process.run(exe, args, runInShell: false);
    } on ProcessException {
      // Nothing to show; the folder is in the tooltip.
    }
  }

  void clearError() {
    if (lastError == null) return;
    lastError = null;
    _notify();
  }

  // Camera callbacks

  void _recordingStarted(RecordingTarget started) {
    if (started != _target || phase != RecordingPhase.starting) return;
    phase = RecordingPhase.recording;
    _clock = Stopwatch()..start();
    _startTicking(started.path);
    _notify();
  }

  double get _seconds => (_clock?.elapsedMicroseconds ?? 0) / 1e6;

  void _recordingEnded(RecordingTarget ended, RecordingEnd end) {
    if (ended != _target) return;
    final wallClock = _clock == null ? 0.0 : (_stopRequestedAt ?? _seconds);
    _stopTicking();
    if (phase != RecordingPhase.finalizing) {
      phase = RecordingPhase.finalizing;
      _notify();
    }
    switch (end) {
      case RecordingCancelled():
        // A file scrcpy never wrote to is removed; anything else is kept.
        unawaited(_removeIfEmpty(ended.path).then((_) => _finish(null)));
        return;
      case RecordingFailed(:final message):
        _finish('Recording did not start: $message');
        return;
      default:
        break;
    }
    final killed = end is RecordingStopped && end.outcome == StopOutcome.killed;
    unawaited(() async {
      final file = File(ended.path);
      final bytes = await _size(file);
      final duration = bytes > 0 && ended.format == ScrcpyRecordFormat.mp4 ? await Mp4Inspector.duration(file) : null;
      _saved(ended, bytes, duration, wallClock, end, killed);
    }());
  }

  void _saved(RecordingTarget t, int bytes, double? duration, double wallClock, RecordingEnd end, bool killed) {
    final name = t.path.split(RegExp(r'[\\/]')).last;
    if (bytes <= 0) {
      var reason = 'Nothing was recorded.';
      if (end is RecordingExited && end.status != 0) reason += ' scrcpy stopped: ${end.message ?? 'exit status ${end.status}'}';
      unawaited(_removeIfEmpty(t.path));
      _finish(reason);
      return;
    }
    lastRecording = RecordingTake(path: t.path, duration: duration ?? wallClock, bytes: bytes);
    String? warning;
    if (killed || (duration == null && t.format == ScrcpyRecordFormat.mp4)) {
      warning = '$name may be incomplete: scrcpy did not finish writing it.';
    } else if (duration != null && wallClock > 0 && duration > wallClock + 60) {
      // The camera and microphone used different phone clocks; only the patched macOS client
      // corrects this (scrcpy-camera-record-clock.patch). The official Windows build does not.
      warning = '$name has a broken timeline (${CameraRecordingPlanner.formatElapsed(duration)} long). Record with Muted audio to avoid it.';
    } else if (end is RecordingExited && end.status != 0) {
      warning = 'Recording saved, but scrcpy stopped early: ${end.message ?? 'exit status ${end.status}'}';
    }
    _finish(warning);
  }

  void _finish(String? error) {
    _stopTicking();
    _target = null;
    _clock = null;
    _stopRequestedAt = null;
    lastError = error;
    phase = RecordingPhase.idle;
    _notify();
    for (final w in _idleWaiters) {
      if (!w.isCompleted) w.complete();
    }
    _idleWaiters.clear();
  }

  // Live timer

  void _startTicking(String path) {
    _ticker?.cancel();
    _ticker = Timer.periodic(const Duration(seconds: 1), (_) async {
      final bytes = await _size(File(path));
      if (phase != RecordingPhase.recording || _clock == null) return;
      elapsed = _seconds;
      liveBytes = bytes;
      tick.value++;
    });
  }

  void _stopTicking() {
    _ticker?.cancel();
    _ticker = null;
  }

  Future<void> _waitUntilIdle(Duration timeout) async {
    if (!isActive) return;
    final c = Completer<void>();
    _idleWaiters.add(c);
    await c.future.timeout(timeout, onTimeout: () {});
  }

  // File system (async I/O, never blocking the UI isolate)

  Future<(String?, String?)> _prepareFile(String dir, CameraRecordingFormat format) async {
    final err = await _ensureDirectory(dir);
    if (err != null) return (null, err);
    final probe = File(CameraRecordingPlanner.join(dir, '.conduit-write-test', windows: windows));
    try {
      await probe.writeAsBytes(const [], flush: true);
      await probe.delete();
    } on FileSystemException {
      return (null, "Conduit can't write to ${_lastComponent(dir)}. Choose another folder.");
    }
    final taken = <String>{};
    try {
      await for (final e in Directory(dir).list()) {
        taken.add(e.path.split(RegExp(r'[\\/]')).last);
      }
    } on FileSystemException {
      // Treat as empty; a collision fails loudly in scrcpy anyway.
    }
    final name = CameraRecordingPlanner.fileName(DateTime.now(), format, taken.contains);
    if (name == null) return (null, 'Could not pick a new file name in ${_lastComponent(dir)}.');
    final path = CameraRecordingPlanner.join(dir, name, windows: windows);
    if (!ScrcpyCommandBuilder.isValidRecordPath(path, windows: windows)) {
      return (null, "The folder path can't be passed to scrcpy. Choose another folder.");
    }
    return (path, null);
  }

  static String _lastComponent(String path) => path.split(RegExp(r'[\\/]')).where((c) => c.isNotEmpty).lastOrNull ?? path;

  /// Null on success, else a message for the user.
  static Future<String?> _ensureDirectory(String dir) async {
    final type = await FileSystemEntity.type(dir);
    if (type == FileSystemEntityType.directory) return null;
    if (type != FileSystemEntityType.notFound) return '${_lastComponent(dir)} is a file, not a folder.';
    try {
      await Directory(dir).create(recursive: true);
      return null;
    } on FileSystemException catch (e) {
      return 'Could not create $dir: ${e.osError?.message ?? e.message}';
    }
  }

  static Future<int> _size(File f) async {
    try {
      return await f.length();
    } on FileSystemException {
      return 0;
    }
  }

  static Future<void> _removeIfEmpty(String path) async {
    final f = File(path);
    try {
      if (await f.exists() && await f.length() == 0) await f.delete();
    } on FileSystemException {
      // Leave it.
    }
  }

  @override
  void dispose() {
    _disposed = true;
    _stopTicking();
    tick.dispose();
    super.dispose();
  }
}
