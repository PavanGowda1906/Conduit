// Port of macos/Conduit/CameraController.swift: the phone camera preview through scrcpy
// (`--video-source=camera`) that stays upright.
//
// In Auto orientation it reads the sensor mounting (`getCameraSensors`) and asks the phone to watch
// its physical orientation (works with Auto-Rotate off). When the phone reports a new quadrant the
// patched macOS client rotates its window in place; every other client (all Windows builds) is
// relaunched with a new `--capture-orientation`. Watching is switched off as soon as the preview
// ends, the mode goes manual, or the tunnel drops.
//
// Recording relaunches the same process with `--record` ([beginRecording]). Lens, size, zoom, torch
// and capture orientation are pinned while it records, so nothing relaunches mid-take. Every stop
// path finalizes the file (see `ScrcpySessionManager.stopAndWait`).

import 'dart:async';

import 'package:flutter/foundation.dart';

import '../src/rust/api/camera.dart' as rcam;
import 'camera_display_rotation.dart';
import 'scrcpy_command_builder.dart';
import 'scrcpy_config.dart';
import 'session_manager.dart';

/// The phone-side camera calls (Rust bridge by default; faked in tests).
abstract class CameraPhoneApi {
  Future<rcam.CameraSensorInfo> sensors();
  Future<rcam.OrientationEvent?> setWatch(bool enabled);
  Stream<rcam.OrientationEvent> watch();
  String captureOrientation({required bool isFront, required int sensorDeg, required int physicalDeg});
}

class RustCameraPhoneApi implements CameraPhoneApi {
  const RustCameraPhoneApi();
  @override
  Future<rcam.CameraSensorInfo> sensors() => rcam.getCameraSensors();
  @override
  Future<rcam.OrientationEvent?> setWatch(bool enabled) => rcam.setCameraOrientationWatch(enabled: enabled);
  @override
  Stream<rcam.OrientationEvent> watch() => rcam.watchCameraOrientation();
  @override
  String captureOrientation({required bool isFront, required int sensorDeg, required int physicalDeg}) =>
      rcam.cameraCaptureOrientation(isFront: isFront, sensorDeg: sensorDeg, physicalDeg: physicalDeg);
}

/// Auto (follows the phone) or a fixed "0" / "90" / "180" / "270".
@immutable
class CameraOrientationMode {
  const CameraOrientationMode.auto() : manual = null;
  const CameraOrientationMode.manual(String this.manual);
  final String? manual;
  bool get isAuto => manual == null;

  @override
  bool operator ==(Object other) => other is CameraOrientationMode && other.manual == manual;
  @override
  int get hashCode => manual.hashCode;
}

/// The file a recording writes, its container and whether the phone mic is included.
@immutable
class RecordingTarget {
  const RecordingTarget({required this.path, required this.format, required this.includeMicrophone});
  final String path;
  final ScrcpyRecordFormat format;
  final bool includeMicrophone;

  @override
  bool operator ==(Object other) =>
      other is RecordingTarget && other.path == path && other.format == format && other.includeMicrophone == includeMicrophone;
  @override
  int get hashCode => Object.hash(path, format, includeMicrophone);
}

/// How a recording's scrcpy process ended.
sealed class RecordingEnd {
  const RecordingEnd();
}

/// Conduit stopped it (Stop Recording, Stop Camera, quit).
final class RecordingStopped extends RecordingEnd {
  const RecordingStopped(this.outcome);
  final StopOutcome outcome;
}

/// scrcpy exited on its own: window closed, phone unplugged, or an error.
final class RecordingExited extends RecordingEnd {
  const RecordingExited(this.status, this.message);
  final int status;
  final String? message;
}

/// scrcpy could not be launched for it.
final class RecordingFailed extends RecordingEnd {
  const RecordingFailed(this.message);
  final String message;
}

/// It was stopped before scrcpy was launched for it.
final class RecordingCancelled extends RecordingEnd {
  const RecordingCancelled();
}

class CameraController extends ChangeNotifier {
  CameraController({required this.manager, this.api = const RustCameraPhoneApi(), this.orientationDebounce = const Duration(milliseconds: 500)}) {
    manager.addExitListener(_onExit);
  }

  final ScrcpySessionManager manager;
  final CameraPhoneApi api;
  final Duration orientationDebounce;

  /// Caps high-MP camera sensors to 1920 px so the encoder stays on aligned frames.
  static const defaultMaxSize = 1920;
  static const windowTitle = ConduitWindowTitle.camera;

  /// Typical phone mounting, used until (or if) the phone answers `camera.sensors`.
  static const fallbackSensors = rcam.CameraSensorInfo(backOrientation: 90, frontOrientation: 270, hasBack: true, hasFront: true);

  bool isRunning = false;
  String statusLine = '';
  ScrcpyCameraFacing facing = ScrcpyCameraFacing.back;
  CameraOrientationMode orientationMode = const CameraOrientationMode.auto();
  ScrcpyCameraAspectRatio? _aspectRatio;
  double? _zoom;
  bool _torch = false;
  int physicalDeg = 0;

  ScrcpyCameraAspectRatio? get aspectRatio => _aspectRatio;
  set aspectRatio(ScrcpyCameraAspectRatio? v) {
    if (isRecordingLocked) return;
    _aspectRatio = v;
    _optionsChanged();
  }

  double? get zoom => _zoom;
  set zoom(double? v) {
    if (isRecordingLocked) return;
    _zoom = v;
    _optionsChanged();
  }

  bool get torch => _torch;
  set torch(bool v) {
    if (isRecordingLocked) return;
    _torch = v;
    _optionsChanged();
  }

  /// The scrcpy process recording to the target is running.
  void Function(RecordingTarget)? onRecordingStarted;

  /// Once per target passed to [beginRecording], after its process is gone (or never started).
  void Function(RecordingTarget, RecordingEnd)? onRecordingEnded;

  RecordingTarget? _recording;
  RecordingTarget? _activeRecording;
  RecordingTarget? _launchingRecording;
  ScrcpyCameraOptions? _recordingBase;

  RecordingTarget? get recording => _recording;

  /// Lens and orientation changes are refused while a recording is asked for or running.
  bool get isRecordingLocked => _recording != null || _activeRecording != null;

  StreamSubscription<rcam.OrientationEvent>? _subscription;
  bool _tunnelActive = false;
  bool _watching = false;
  rcam.CameraSensorInfo? _sensors;
  ScrcpyCameraOptions? _launched;
  int _launchPhysicalDeg = 0;
  int _displaySteps = 0;
  Future<void>? _reconcileTask;
  bool _reconcileAgain = false;
  Timer? _debounce;
  bool _disposed = false;

  void _notify() {
    if (!_disposed) notifyListeners();
  }

  /// Subscribes to the phone's orientation pushes (call once a client exists).
  void attach() {
    _subscription?.cancel();
    try {
      _subscription = api.watch().listen(_handle, onError: (_) {});
    } catch (_) {
      _subscription = null;
    }
  }

  void connectionChanged(bool active) {
    if (active == _tunnelActive) return;
    _tunnelActive = active;
    if (!active) {
      // The phone unregisters its listener when the session closes.
      _watching = false;
      return;
    }
    if (!isRunning) return;
    unawaited(_prepare().then((_) => _scheduleReconcile()));
  }

  // Actions

  void toggle() => isRunning ? stop() : start();

  void start() {
    if (isRunning) return;
    isRunning = true;
    statusLine = 'Starting phone camera…';
    _notify();
    unawaited(_prepare().then((_) => _scheduleReconcile()));
  }

  void stop() {
    if (!isRunning) return;
    _debounce?.cancel();
    isRunning = false;
    statusLine = '';
    _dropRecordingRequest();
    _notify();
    unawaited(_disableWatch().then((_) => _scheduleReconcile()));
  }

  void setFacing(ScrcpyCameraFacing next) {
    if (next == facing || isRecordingLocked) return;
    final s = _sensors;
    if (s != null && !(next == ScrcpyCameraFacing.front ? s.hasFront : s.hasBack)) {
      statusLine = 'This phone has no ${next.name} camera';
      _notify();
      return;
    }
    facing = next;
    if (facing == ScrcpyCameraFacing.front && _torch) _torch = false;
    _optionsChanged();
  }

  void setOrientationMode(CameraOrientationMode mode) {
    final m = mode.manual;
    if (m != null && !ScrcpyCommandBuilder.captureOrientations.contains(m)) return;
    // Its relaunch would end the recording.
    if (mode == orientationMode || isRecordingLocked) return;
    orientationMode = mode;
    _notify();
    if (!isRunning) return;
    unawaited(() async {
      if (mode.isAuto) {
        await _enableWatch();
      } else {
        await _disableWatch();
      }
      // The capture transform changes with the mode; one clean relaunch also clears any runtime
      // display rotation from the old mode.
      _launchPhysicalDeg = physicalDeg;
      _displaySteps = 0;
      _launched = null;
      _scheduleReconcile();
    }());
  }

  // Recording

  /// Records to `target`. A running preview is relaunched with `--record`; an idle camera starts
  /// recording directly.
  void beginRecording(RecordingTarget target) {
    if (_recording != null || _activeRecording != null || _launchingRecording != null) return;
    _recording = target;
    _recordingBase = null;
    _notify();
    if (isRunning) {
      _scheduleReconcile();
    } else {
      start();
    }
  }

  /// Ends the recording: the file is finalized, then the plain preview relaunches
  /// (`resumePreview`) or the camera stops.
  void endRecording({required bool resumePreview}) {
    if (_recording == null) return;
    _dropRecordingRequest();
    if (resumePreview) {
      _notify();
      _scheduleReconcile();
    } else {
      stop();
    }
  }

  void _dropRecordingRequest() {
    final target = _recording;
    if (target == null) return;
    _recording = null;
    _recordingBase = null;
    if (_activeRecording != target && _launchingRecording != target) onRecordingEnded?.call(target, const RecordingCancelled());
  }

  void _onExit(ScrcpySessionKey key, int status, String? message) {
    if (key == ScrcpySessionKey.camera) sessionEnded(status, message);
  }

  /// The camera scrcpy process ended on its own (window closed, device gone, camera error).
  void sessionEnded(int status, String? message) {
    _launched = null;
    _displaySteps = 0;
    final ended = _activeRecording;
    if (ended != null) {
      // scrcpy finalizes the file itself on window close and on a lost device.
      _activeRecording = null;
      if (_recording == ended) {
        _recording = null;
        _recordingBase = null;
      }
      onRecordingEnded?.call(ended, RecordingExited(status, message));
    }
    if (!isRunning) return;
    isRunning = false;
    _dropRecordingRequest();
    statusLine = status == 0 ? '' : 'Phone camera stopped: ${message ?? 'scrcpy exited with status $status'}';
    _notify();
    unawaited(_disableWatch());
  }

  // Orientation

  void _handle(rcam.OrientationEvent e) {
    if (e.offline) {
      _debounce?.cancel();
      _watching = false;
      _notify();
      return;
    }
    if (!_watching) return; // late push after we stopped watching
    physicalDeg = e.physicalDeg;
    _notify();
    if (isRunning && orientationMode.isAuto) {
      _debounce?.cancel();
      _debounce = Timer(orientationDebounce, () {
        if (isRunning && orientationMode.isAuto) _scheduleReconcile();
      });
    }
  }

  /// Fetches sensor facts and starts watching (Auto only). Without a tunnel the preview still
  /// starts, using the typical mounting and the last known orientation.
  Future<void> _prepare() async {
    if (_sensors == null && _tunnelActive) {
      try {
        _sensors = await api.sensors();
      } catch (_) {
        // Fallback mounting.
      }
    }
    if (orientationMode.isAuto) await _enableWatch();
    // stop() may have run while waiting on the phone.
    if (!isRunning) await _disableWatch();
  }

  Future<void> _enableWatch() async {
    if (!_tunnelActive || _watching) return;
    try {
      final now = await api.setWatch(true);
      _watching = true;
      if (now != null && !now.offline) physicalDeg = now.physicalDeg;
      _notify();
    } catch (_) {
      statusLine = 'Auto orientation unavailable; using the last known orientation';
      _notify();
    }
  }

  Future<void> _disableWatch() async {
    if (!_watching) return;
    _watching = false;
    if (!_tunnelActive) return;
    try {
      await api.setWatch(false);
    } catch (_) {
      // The phone stops it with the session anyway.
    }
  }

  void _optionsChanged() {
    _notify();
    if (isRunning) _scheduleReconcile();
  }

  /// The preview options, pinned to the recording base while recording, plus recording fields.
  ScrcpyCameraOptions _desiredOptions() {
    final o = _recordingBase ?? _previewOptions();
    final r = _recording;
    return r == null ? o : o.withRecording(path: r.path, format: r.format, audio: r.includeMicrophone);
  }

  ScrcpyCameraOptions _previewOptions() {
    String orientation;
    final manual = orientationMode.manual;
    if (manual != null) {
      orientation = manual;
    } else {
      final s = _sensors ?? fallbackSensors;
      final isFront = facing == ScrcpyCameraFacing.front;
      // With runtime rotation the device-side transform stays pinned to the launch orientation;
      // without it (Windows), follow the phone so the relaunch is upright.
      final physical = manager.supportsRuntimeRotation ? _launchPhysicalDeg : physicalDeg;
      try {
        orientation = api.captureOrientation(isFront: isFront, sensorDeg: isFront ? s.frontOrientation : s.backOrientation, physicalDeg: physical);
      } catch (_) {
        orientation = '0';
      }
      if (!ScrcpyCommandBuilder.captureOrientations.contains(orientation)) orientation = '0';
    }
    return ScrcpyCameraOptions(
      facing: facing,
      aspectRatio: _aspectRatio,
      maxSize: defaultMaxSize,
      zoom: _zoom,
      torch: _torch && facing == ScrcpyCameraFacing.back,
      captureOrientation: orientation,
    );
  }

  // Process reconciliation

  /// Brings the scrcpy process in line with the desired options. One loop at a time; changes that
  /// arrive while it works are picked up on its next pass.
  void _scheduleReconcile() {
    if (_reconcileTask != null) {
      _reconcileAgain = true;
      return;
    }
    _reconcileTask = () async {
      do {
        _reconcileAgain = false;
        await _reconcileLoop();
      } while (_reconcileAgain);
      _reconcileTask = null;
    }();
  }

  bool get _busyStatus => statusLine.startsWith('Starting') || statusLine.startsWith('Rotating') || statusLine.startsWith('Saving');

  Future<void> _reconcileLoop() async {
    while (true) {
      final running = manager.isRunning(ScrcpySessionKey.camera);
      var want = isRunning ? _desiredOptions() : null;
      // A (re)start pins the physical angle used by --capture-orientation.
      if (want != null && (_launched != want || !running)) {
        _launchPhysicalDeg = physicalDeg;
        want = _desiredOptions();
      }

      if (want == _launched) {
        if (want != null) {
          if (manager.isRunning(ScrcpySessionKey.camera)) {
            _applyDisplayRotationIfNeeded();
            if (_busyStatus) {
              statusLine = '';
              _notify();
            }
            return;
          }
        } else if (!manager.isRunning(ScrcpySessionKey.camera)) {
          return;
        }
      }

      if (_launched != null || manager.isRunning(ScrcpySessionKey.camera)) {
        if (want != null) {
          if (_launched?.isRecording == true && !want.isRecording) {
            statusLine = 'Saving recording…';
          } else if (want.isRecording && _launched?.isRecording != true) {
            statusLine = 'Starting recording…';
          } else {
            statusLine = 'Rotating phone camera…';
          }
          _notify();
        }
        // Wait for the real exit so the phone camera is free (no CAMERA_IN_USE on relaunch). A
        // recording is finalized before the relaunch.
        final ending = _activeRecording;
        final outcome = await manager.stopAndWait(ScrcpySessionKey.camera);
        _launched = null;
        _displaySteps = 0;
        if (ending != null && _activeRecording == ending) {
          _activeRecording = null;
          onRecordingEnded?.call(ending, RecordingStopped(outcome));
        }
        // The request may have changed while stopping: decide again.
        continue;
      }
      if (want == null || !isRunning) continue;
      final target = want.isRecording ? _recording : null;
      _launchingRecording = target;
      try {
        await manager.start(ScrcpySessionKey.camera, ScrcpyConfig(mode: CameraMode(want), windowTitle: windowTitle));
        _launchingRecording = null;
        _launched = want;
        _displaySteps = 0;
        if (target != null) {
          _activeRecording = target;
          // Still wanted: pin the options. Otherwise the next pass stops it and reports the end.
          if (_recording == target) {
            _recordingBase = want.previewOnly;
            onRecordingStarted?.call(target);
          }
        }
        _applyDisplayRotationIfNeeded();
      } catch (e) {
        _launchingRecording = null;
        if (target != null) {
          if (_recording == target) {
            _recording = null;
            _recordingBase = null;
          }
          onRecordingEnded?.call(target, RecordingFailed(e.toString()));
        }
        isRunning = false;
        _dropRecordingRequest();
        statusLine = e.toString();
        _notify();
        await _disableWatch();
        return;
      }
    }
  }

  /// Rotates the running scrcpy window by the shortest number of 90° steps that keeps the preview
  /// upright. No-op for a manual angle or a client without runtime rotation.
  void _applyDisplayRotationIfNeeded() {
    if (!isRunning || !orientationMode.isAuto || !manager.supportsRuntimeRotation) return;
    final target = CameraDisplayRotation.targetSteps(
      isFront: facing == ScrcpyCameraFacing.front,
      launchDegrees: _launchPhysicalDeg,
      currentDegrees: physicalDeg,
    );
    final delta = CameraDisplayRotation.deltaSteps(from: _displaySteps, to: target);
    if (delta == 0 || !manager.rotateCameraDisplay(delta)) return;
    _displaySteps = (_displaySteps + delta + 4) % 4;
  }

  @override
  void dispose() {
    _disposed = true;
    _debounce?.cancel();
    _subscription?.cancel();
    manager.removeExitListener(_onExit);
    super.dispose();
  }
}
