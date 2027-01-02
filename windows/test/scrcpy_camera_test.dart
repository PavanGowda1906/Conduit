// CameraController, CameraRecordingController and the Mirror Mode shortcuts with fake scrcpy
// processes and a fake phone: the relaunch-on-rotation path every Windows build uses, the record
// relaunch and finalization, external stops reaching the camera, and the shortcut key arrays.

import 'dart:async';
import 'dart:io';

import 'package:conduit_windows/scrcpy/adb_runner.dart';
import 'package:conduit_windows/scrcpy/adb_target.dart';
import 'package:conduit_windows/scrcpy/camera_controller.dart';
import 'package:conduit_windows/scrcpy/camera_recording.dart';
import 'package:conduit_windows/scrcpy/camera_recording_controller.dart';
import 'package:conduit_windows/scrcpy/mirror_shortcuts.dart';
import 'package:conduit_windows/scrcpy/scrcpy_config.dart';
import 'package:conduit_windows/scrcpy/scrcpy_locator.dart';
import 'package:conduit_windows/scrcpy/session_manager.dart';
import 'package:conduit_windows/shortcuts/keyboard_shortcuts.dart';
import 'package:conduit_windows/shortcuts/shortcut_dispatcher.dart';
import 'package:conduit_windows/shortcuts/shortcut_store.dart';
import 'package:conduit_windows/src/rust/api/camera.dart' as rcam;
import 'package:flutter_test/flutter_test.dart';

import 'scrcpy_session_test.dart' show FakeControl, FakeProcess;

class FakeCameraApi implements CameraPhoneApi {
  final orientation = StreamController<rcam.OrientationEvent>.broadcast();
  int watchCalls = 0;

  @override
  Future<rcam.CameraSensorInfo> sensors() async => const rcam.CameraSensorInfo(backOrientation: 90, frontOrientation: 270, hasBack: true, hasFront: true);
  @override
  Future<rcam.OrientationEvent?> setWatch(bool enabled) async {
    watchCalls++;
    return enabled ? const rcam.OrientationEvent(offline: false, physicalDeg: 0, displayRotation: 0) : null;
  }

  @override
  Stream<rcam.OrientationEvent> watch() => orientation.stream;
  // Stand-in for the Rust formula: back lens, sensor 90, physical p -> (90 + p) % 360.
  @override
  String captureOrientation({required bool isFront, required int sensorDeg, required int physicalDeg}) => '${(sensorDeg + physicalDeg) % 360}';
}

class NullBackend implements SystemHotkeyBackend {
  @override
  bool get supported => false;
  @override
  Stream<int> start() => const Stream.empty();
  @override
  Future<bool> register(int id, int modifiers, int vk) async => true;
  @override
  Future<void> unregister(int id) async {}
  @override
  int foregroundPid() => 0;
}

void main() {
  late List<List<String>> spawned;
  late List<FakeProcess> procs;
  late FakeControl control;
  late String? usb;
  late AdbTarget target;
  late ScrcpySessionManager manager;
  late FakeCameraApi api;
  late CameraController camera;

  Future<void> settle([int ms = 300]) => Future<void>.delayed(Duration(milliseconds: ms));

  String? arg(List<String> args, String prefix) => args.where((a) => a.startsWith(prefix)).firstOrNull?.substring(prefix.length);

  setUp(() {
    spawned = [];
    procs = [];
    control = FakeControl();
    usb = 'V2503SERIAL1';
    target = AdbTarget(probeUsbSerial: () async => usb ?? (throw StateError('no phone')));
    manager = ScrcpySessionManager(
      target: target,
      locate: () => const ScrcpyExecutable(path: '/opt/scrcpy/scrcpy'),
      adbPath: () => '/opt/adb',
      windows: Platform.isWindows,
      parentEnvironment: const {'PATH': '/usr/bin'},
      control: control,
      settleDelay: Duration.zero,
      recordingFinalizeTimeout: const Duration(milliseconds: 100),
      lostPhoneGrace: const Duration(milliseconds: 50),
      spawn: (e, a, env) async {
        spawned.add(a);
        final p = FakeProcess(2000 + procs.length);
        procs.add(p);
        return p;
      },
    );
    api = FakeCameraApi();
    camera = CameraController(manager: manager, api: api, orientationDebounce: const Duration(milliseconds: 20))..attach();
    camera.connectionChanged(true);
  });

  test('start launches the camera source with the computed capture orientation', () async {
    camera.start();
    await settle();
    expect(spawned, hasLength(1));
    final a = spawned.single;
    expect(a, containsAll(['--serial=V2503SERIAL1', '--video-source=camera', '--camera-facing=back', '--max-size=1920']));
    expect(arg(a, '--capture-orientation='), '90');
    expect(a.last, '--window-title=Conduit — Phone Camera');
    expect(camera.isRunning, isTrue);
    expect(manager.isRunning(ScrcpySessionKey.camera), isTrue);
  });

  test('without runtime rotation, a new phone orientation relaunches with the new value', () async {
    camera.start();
    await settle();
    api.orientation.add(const rcam.OrientationEvent(offline: false, physicalDeg: 90, displayRotation: 1));
    await settle(400);
    expect(spawned, hasLength(2));
    expect(control.log, ['requestStop']);
    expect(arg(spawned.last, '--capture-orientation='), '180');
    expect(camera.physicalDeg, 90);
    expect(camera.isRunning, isTrue);
  });

  test('a manual angle pins the orientation and ignores the phone', () async {
    camera.setOrientationMode(const CameraOrientationMode.manual('270'));
    camera.start();
    await settle();
    expect(arg(spawned.single, '--capture-orientation='), '270');
  });

  test('stopping the session outside the camera (stop, stopAll, lost phone) winds the camera down', () async {
    camera.start();
    await settle();
    manager.stopAll();
    await settle(100);
    expect(camera.isRunning, isFalse);
    expect(manager.isRunning(ScrcpySessionKey.camera), isFalse);

    camera.start();
    await settle();
    expect(camera.isRunning, isTrue);
    usb = null;
    await target.refresh();
    await settle(200);
    expect(camera.isRunning, isFalse);
  });

  group('recording', () {
    late Directory dir;
    late Map<String, Object?> prefs;
    late CameraRecordingController rec;

    setUp(() async {
      dir = await Directory.systemTemp.createTemp('conduit-rec');
      prefs = {CameraRecordingSettings.defaultsKey: {'directoryPath': dir.path, 'format': 'mkv', 'includeMicrophone': true}};
      rec = CameraRecordingController(camera: camera, read: (k) => prefs[k], write: (k, v) => prefs[k] = v, windows: Platform.isWindows)..canRecord = () => true;
    });

    tearDown(() => dir.delete(recursive: true));

    test('Record relaunches with --record; Stop finalizes, keeps the take, resumes the preview', () async {
      camera.start();
      await settle();
      rec.start();
      await settle(500);
      expect(rec.phase, RecordingPhase.recording);
      expect(spawned, hasLength(2));
      final path = arg(spawned.last, '--record=')!;
      expect(path, startsWith(dir.path));
      expect(path, endsWith('.mkv'));
      expect(spawned.last, containsAll(['--record-format=mkv', '--audio-source=mic', '--no-audio-playback']));
      expect(camera.isRecordingLocked, isTrue);
      // Locked while recording: no relaunch, no change.
      camera.setFacing(ScrcpyCameraFacing.front);
      expect(camera.facing, ScrcpyCameraFacing.back);

      // scrcpy wrote something.
      await File(path).writeAsBytes(List.filled(2048, 7));
      rec.stop();
      expect(rec.phase, RecordingPhase.finalizing);
      await settle(500);
      expect(control.log, contains('requestStop:recording'));
      expect(rec.phase, RecordingPhase.idle);
      expect(rec.lastRecording?.path, path);
      expect(rec.lastRecording?.bytes, 2048);
      expect(rec.lastError, isNull, reason: 'MKV has no index to check');
      // The plain preview relaunched.
      expect(spawned, hasLength(3));
      expect(arg(spawned.last, '--record='), isNull);
      expect(camera.isRunning, isTrue);
    });

    test('an MP4 without its index is flagged as possibly incomplete; empty files are removed', () async {
      prefs[CameraRecordingSettings.defaultsKey] = {'directoryPath': dir.path, 'format': 'mp4', 'includeMicrophone': false};
      rec = CameraRecordingController(camera: camera, read: (k) => prefs[k], write: (k, v) => prefs[k] = v, windows: Platform.isWindows)..canRecord = () => true;
      rec.start(); // idle camera: starts straight into the recording
      await settle(500);
      expect(rec.phase, RecordingPhase.recording);
      final path = arg(spawned.single, '--record=')!;
      expect(spawned.single, contains('--no-audio'));
      await File(path).writeAsBytes(List.filled(100, 1)); // no moov box
      rec.stop();
      await settle(500);
      expect(rec.lastError, contains('may be incomplete'));

      rec.start();
      await settle(500);
      final empty = arg(spawned.last, '--record=')!;
      rec.stop();
      await settle(500);
      expect(rec.lastError, startsWith('Nothing was recorded'));
      expect(File(empty).existsSync(), isFalse);
    });

    test('quitting finalizes the take', () async {
      rec.start();
      await settle(500);
      final path = arg(spawned.single, '--record=')!;
      await File(path).writeAsBytes(List.filled(10, 1));
      await rec.finishForTermination(timeout: const Duration(seconds: 2));
      expect(rec.phase, RecordingPhase.idle);
      expect(control.log, contains('requestStop:recording'));
      expect(camera.isRunning, isFalse);
    });
  });

  group('Mirror Mode shortcuts', () {
    test('key arrays carry -s and digits only', () {
      expect(phoneKeyArgs('V2503SERIAL1', PhoneKey.back), ['-s', 'V2503SERIAL1', 'shell', 'input', '-d', '0', 'keyevent', '4']);
      expect(phoneKeyArgs('127.0.0.1:51234', PhoneKey.appSwitch, display: 37).last, '187');
      expect(() => phoneKeyArgs('192.168.1.5:5555', PhoneKey.home), throwsArgumentError);
      expect(() => phoneKeyArgs('a;b', PhoneKey.home), throwsArgumentError);
    });

    test('registered actions drive the mirror session', () async {
      final d = ShortcutDispatcher(ShortcutStore(MemoryShortcutPersistence()), backend: NullBackend(), pollInterval: const Duration(hours: 1));
      final rec = CameraRecordingController(camera: camera, read: (_) => null, write: (_, _) {}, windows: Platform.isWindows);
      final adbCalls = <List<String>>[];
      final off = registerMirrorShortcuts(
        shortcuts: d,
        scrcpy: manager,
        recorder: rec,
        adb: (args, {timeout = const Duration(seconds: 8)}) async {
          adbCalls.add(args);
          return const AdbResult(0, '');
        },
      );
      expect(d.perform(ShortcutAction.mirrorBack), isTrue);
      expect(adbCalls, isEmpty, reason: 'no mirror running');
      await manager.start(ScrcpySessionKey.screen, ScrcpyConfig(mode: ScreenMode(manager.screenOptions)));
      d.perform(ShortcutAction.mirrorHome);
      d.perform(ShortcutAction.mirrorVolumeUp);
      expect(adbCalls, [
        ['-s', 'V2503SERIAL1', 'shell', 'input', '-d', '0', 'keyevent', '3'],
        ['-s', 'V2503SERIAL1', 'shell', 'input', '-d', '0', 'keyevent', '24'],
      ]);
      expect(d.resolveScope(procs.last.pid), ShortcutScope.mirrorMode);
      d.perform(ShortcutAction.mirrorStop);
      await settle(50);
      expect(manager.isRunning(ScrcpySessionKey.screen), isFalse);
      expect(d.resolveScope(procs.last.pid), isNull);
      off();
      expect(d.isWired(ShortcutAction.mirrorBack), isFalse);
      d.dispose();
    });
  });
}
