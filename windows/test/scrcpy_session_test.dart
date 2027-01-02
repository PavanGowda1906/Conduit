// Session manager and Wireless scrcpy controller with fake processes, adb and bridge: the exact
// argument arrays and stop sequences, without ever running scrcpy or `adb tcpip`.

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:conduit_windows/scrcpy/adb_runner.dart';
import 'package:conduit_windows/scrcpy/adb_target.dart';
import 'package:conduit_windows/scrcpy/scrcpy_config.dart';
import 'package:conduit_windows/scrcpy/scrcpy_locator.dart';
import 'package:conduit_windows/scrcpy/session_manager.dart';
import 'package:conduit_windows/scrcpy/wireless_scrcpy.dart';
import 'package:conduit_windows/scrcpy/wireless_scrcpy_helpers.dart';
import 'package:conduit_windows/src/rust/api/adb_bridge.dart' as rb;
import 'package:flutter_test/flutter_test.dart';

class FakeProcess implements Process {
  FakeProcess(this.pid);

  @override
  final int pid;
  final _exit = Completer<int>();
  final _out = StreamController<List<int>>();
  final _err = StreamController<List<int>>();
  final List<ProcessSignal> signals = [];

  void emitErr(String s) => _err.add(utf8.encode(s));
  void emitOut(String s) => _out.add(utf8.encode(s));
  void finish(int code) {
    if (_exit.isCompleted) return;
    _out.close();
    _err.close();
    _exit.complete(code);
  }

  @override
  Future<int> get exitCode => _exit.future;
  @override
  Stream<List<int>> get stdout => _out.stream;
  @override
  Stream<List<int>> get stderr => _err.stream;
  @override
  IOSink get stdin => IOSink(StreamController<List<int>>().sink);
  @override
  bool kill([ProcessSignal signal = ProcessSignal.sigterm]) {
    signals.add(signal);
    return true;
  }
}

class FakeControl implements ProcessControl {
  FakeControl({this.exitOnRequest = true});
  bool exitOnRequest;
  final List<String> log = [];

  @override
  Future<void> requestStop(Process p, {required bool recording}) async {
    log.add(recording ? 'requestStop:recording' : 'requestStop');
    if (exitOnRequest) (p as FakeProcess).finish(0);
  }

  @override
  Future<void> escalate(Process p) async => log.add('escalate');

  @override
  void kill(Process p) {
    log.add('kill');
    (p as FakeProcess).finish(137);
  }

  @override
  bool rotate(Process p, int steps) {
    log.add('rotate:$steps');
    return true;
  }
}

void main() {
  const exe = ScrcpyExecutable(path: '/opt/scrcpy/scrcpy', serverPath: '/opt/scrcpy/scrcpy-server');

  late List<(String, List<String>, Map<String, String>)> spawned;
  late List<FakeProcess> procs;
  late FakeControl control;
  late String? usb;
  late AdbTarget target;

  ScrcpySessionManager manager({bool windows = false, ScrcpyExecutable? executable = exe}) => ScrcpySessionManager(
        target: target,
        locate: () => executable,
        adbPath: () => '/opt/adb',
        windows: windows,
        parentEnvironment: const {'PATH': '/usr/bin', 'SDL_MAC_BACKGROUND_APP': '1', 'HOME': '/Users/me'},
        control: control,
        settleDelay: Duration.zero,
        recordingFinalizeTimeout: const Duration(milliseconds: 100),
        lostPhoneGrace: const Duration(milliseconds: 50),
        spawn: (e, a, env) async {
          spawned.add((e, a, env));
          final p = FakeProcess(1000 + procs.length);
          procs.add(p);
          return p;
        },
      );

  setUp(() {
    spawned = [];
    procs = [];
    control = FakeControl();
    usb = 'V2503SERIAL1';
    target = AdbTarget(probeUsbSerial: () async => usb ?? (throw StateError('no phone')));
  });

  test('Mirror starts with the paired USB serial, an argument array and a clean env', () async {
    final m = manager();
    await m.start(ScrcpySessionKey.screen, ScrcpyConfig(mode: ScreenMode(m.screenOptions), windowTitle: ConduitWindowTitle.mirror));
    expect(spawned, hasLength(1));
    final (path, args, env) = spawned.single;
    expect(path, '/opt/scrcpy/scrcpy');
    expect(args.first, '--serial=V2503SERIAL1');
    expect(args.last, '--window-title=Conduit — Phone');
    expect(args.where((a) => a.contains('5555')), isEmpty);
    expect(env.containsKey('SDL_MAC_BACKGROUND_APP'), isFalse, reason: 'it hides scrcpy windows on macOS');
    expect(env['ADB'], '/opt/adb');
    expect(env['SCRCPY_SERVER_PATH'], '/opt/scrcpy/scrcpy-server');
    expect(m.isRunning(ScrcpySessionKey.screen), isTrue);
    expect(m.hasActiveSessions, isTrue);
    // A second start under the same key is a no-op.
    await m.start(ScrcpySessionKey.screen, ScrcpyConfig(mode: ScreenMode(m.screenOptions)));
    expect(spawned, hasLength(1));
    m.stop(ScrcpySessionKey.screen);
    expect(m.isRunning(ScrcpySessionKey.screen), isFalse);
    await pumpEventQueue();
    expect(control.log, ['requestStop']);
  });

  test('no phone: refuses with a short error and spawns nothing', () async {
    usb = null;
    final m = manager();
    await expectLater(m.start(ScrcpySessionKey.screen, ScrcpyConfig(mode: ScreenMode(m.screenOptions))), throwsA(isA<ScrcpyLaunchError>()));
    expect(spawned, isEmpty);
    expect(m.lastError, ScrcpyLaunchError.noPhone.message);
    expect(m.isRunning(ScrcpySessionKey.screen), isFalse);
  });

  test('scrcpy missing: reports where to get it', () async {
    final m = manager(windows: true, executable: null);
    await expectLater(m.start(ScrcpySessionKey.camera, const ScrcpyConfig(mode: CameraMode(ScrcpyCameraOptions()))), throwsA(isA<ScrcpyLaunchError>()));
    expect(m.lastError, contains('fetch-scrcpy-windows.ps1'));
    expect(m.isAvailable, isFalse);
  });

  test('off the cable it uses the verified bridge serial with bridge tuning', () async {
    usb = null;
    target.bridgeSerial = '127.0.0.1:51234';
    final m = manager();
    await m.start(ScrcpySessionKey.screen, ScrcpyConfig(mode: ScreenMode(m.screenOptions)));
    final args = spawned.single.$2;
    expect(args.first, '--serial=127.0.0.1:51234');
    expect(args, containsAll(['--max-size=1600', '--keyboard=uhid', '--video-buffer=50']));
  });

  test('a recording is finalized before the hard kill', () async {
    final m = manager();
    const take = '/Users/me/Movies/Conduit/take.mp4';
    await m.start(ScrcpySessionKey.camera, const ScrcpyConfig(mode: CameraMode(ScrcpyCameraOptions(recordPath: take))));
    expect(await m.stopAndWait(ScrcpySessionKey.camera), StopOutcome.exited);
    expect(control.log, ['requestStop:recording']);

    control
      ..exitOnRequest = false
      ..log.clear();
    await m.start(ScrcpySessionKey.camera, const ScrcpyConfig(mode: CameraMode(ScrcpyCameraOptions(recordPath: take))));
    expect(await m.stopAndWait(ScrcpySessionKey.camera), StopOutcome.killed);
    expect(control.log, ['requestStop:recording', 'escalate', 'kill']);
    expect(m.isRunning(ScrcpySessionKey.camera), isFalse);
  });

  test('Windows skips the POSIX escalation step', () async {
    control.exitOnRequest = false;
    final m = manager(windows: true);
    await m.start(ScrcpySessionKey.camera, const ScrcpyConfig(mode: CameraMode(ScrcpyCameraOptions(recordPath: r'C:\Users\me\Videos\Conduit\take.mp4'))));
    expect(spawned.single.$2, contains(r'--record=C:\Users\me\Videos\Conduit\take.mp4'));
    expect(spawned.single.$2, contains('--render-driver=${ScrcpyRenderDriver.platformDefault.arg}'));
    expect(await m.stopAndWait(ScrcpySessionKey.camera), StopOutcome.killed);
    expect(control.log, ['requestStop:recording', 'kill']);
  });

  test('Windows stop request is taskkill without /F (a window close, so recordings finalize)', () {
    final (exe, args) = SystemProcessControl.windowsCloseCommand(4242, const {'SystemRoot': r'C:\Windows'});
    expect(exe, r'C:\Windows\System32\taskkill.exe');
    expect(args, ['/PID', '4242']);
    expect(args, isNot(contains('/F')));
  });

  test('an unexpected exit surfaces a one-line summary and notifies listeners', () async {
    final m = manager();
    final exits = <(ScrcpySessionKey, int, String?)>[];
    m.addExitListener((k, s, msg) => exits.add((k, s, msg)));
    await m.start(ScrcpySessionKey.screen, ScrcpyConfig(mode: ScreenMode(m.screenOptions)));
    procs.single
      ..emitErr('INFO: Renderer: metal\nERROR: Could not open icon image: x.png\n')
      ..emitErr('ERROR: Device disconnected\n');
    await pumpEventQueue();
    procs.single.finish(2);
    await pumpEventQueue();
    expect(m.isRunning(ScrcpySessionKey.screen), isFalse);
    expect(m.lastError, 'ERROR: Device disconnected');
    expect(exits.single.$1, ScrcpySessionKey.screen);
    expect(exits.single.$2, 2);
  });

  test('reports the virtual display line once', () async {
    final m = manager();
    final displays = <int>[];
    await m.start(ScrcpySessionKey.desktop, const ScrcpyConfig(mode: DesktopMode(ScrcpyDesktopOptions())), onDisplay: (d) => displays.add(d.displayId));
    procs.single.emitOut('[server] INFO: New display: 1920x1080/160 (id=37)\n');
    await pumpEventQueue();
    expect(displays, [37]);
    expect(m.virtualDisplay(ScrcpySessionKey.desktop)?.width, 1920);
  });

  test('sessions stop when the phone goes away', () async {
    final m = manager();
    await target.refresh();
    await m.start(ScrcpySessionKey.screen, ScrcpyConfig(mode: ScreenMode(m.screenOptions)));
    usb = null;
    await target.refresh();
    await Future<void>.delayed(const Duration(milliseconds: 120));
    expect(m.isRunning(ScrcpySessionKey.screen), isFalse);
    expect(control.log, ['requestStop']);
  });

  test('runtime rotation only with the patched client', () async {
    final m = manager();
    await m.start(ScrcpySessionKey.camera, const ScrcpyConfig(mode: CameraMode(ScrcpyCameraOptions())));
    expect(m.rotateCameraDisplay(1), isFalse);
    final patched = manager(executable: const ScrcpyExecutable(path: '/x/scrcpy-conduit', supportsRuntimeRotation: true));
    await patched.start(ScrcpySessionKey.camera, const ScrcpyConfig(mode: CameraMode(ScrcpyCameraOptions())));
    expect(patched.rotateCameraDisplay(-1), isTrue);
    expect(control.log, ['rotate:-1']);
  });

  group('locator', () {
    test('priority: CONDUIT_SCRCPY, bundle, dev client, Homebrew, PATH', () {
      final mac = ScrcpyLocator.candidates(
        environment: const {'HOME': '/Users/me', 'PATH': '/usr/bin:/bin', 'CONDUIT_SCRCPY': '/custom/scrcpy'},
        resolvedExecutable: '/Apps/Conduit.app/Contents/MacOS/conduit_windows',
        windows: false,
      );
      expect(mac, [
        '/custom/scrcpy',
        '/Apps/Conduit.app/Contents/MacOS/scrcpy/scrcpy',
        '/Users/me/Developer/conduit-v2-pixel/macos/.build/scrcpy/scrcpy-conduit',
        '/opt/homebrew/bin/scrcpy',
        '/usr/local/bin/scrcpy',
        '/usr/bin/scrcpy',
        '/bin/scrcpy',
      ]);
      final win = ScrcpyLocator.candidates(
        environment: const {'USERPROFILE': r'C:\Users\me', 'Path': r'C:\Windows;C:\tools'},
        resolvedExecutable: r'C:\Program Files\Conduit\conduit_windows.exe',
        windows: true,
      );
      expect(win, [r'C:\Program Files\Conduit\scrcpy\scrcpy.exe', r'C:\Windows\scrcpy.exe', r'C:\tools\scrcpy.exe']);
    });

    test('PATH entries that are relative, empty, quoted-relative or on the network are skipped', () {
      final win = ScrcpyLocator.candidates(
        environment: const {'Path': r'.;;scripts;"C:\Quoted Tools";\\server\share;C:\tools'},
        resolvedExecutable: r'C:\C\conduit_windows.exe',
        windows: true,
      );
      expect(win, [r'C:\C\scrcpy\scrcpy.exe', r'C:\Quoted Tools\scrcpy.exe', r'C:\tools\scrcpy.exe']);
      final mac = ScrcpyLocator.candidates(environment: const {'PATH': '.:bin:/usr/bin'}, resolvedExecutable: '/A/conduit', windows: false);
      expect(mac.last, '/usr/bin/scrcpy');
      expect(mac.where((c) => !c.startsWith('/')), isEmpty);
    });

    test('the bundle brings its server; runtime rotation only for scrcpy-conduit off Windows', () {
      const files = {r'C:\C\scrcpy\scrcpy.exe', r'C:\C\scrcpy\scrcpy-server', r'C:\C\scrcpy\adb.exe'};
      final w = ScrcpyLocator.locate(environment: const {}, resolvedExecutable: r'C:\C\conduit_windows.exe', windows: true, exists: files.contains)!;
      expect(w.path, r'C:\C\scrcpy\scrcpy.exe');
      expect(w.serverPath, r'C:\C\scrcpy\scrcpy-server');
      expect(w.adbFallback, r'C:\C\scrcpy\adb.exe');
      expect(w.supportsRuntimeRotation, isFalse);
      const dev = {'/Users/me/Developer/conduit-v2-pixel/macos/.build/scrcpy/scrcpy-conduit', '/Users/me/Developer/conduit-v2-pixel/macos/.build/scrcpy/scrcpy-server'};
      final m = ScrcpyLocator.locate(environment: const {'HOME': '/Users/me'}, resolvedExecutable: '/A/b', windows: false, exists: dev.contains)!;
      expect(m.supportsRuntimeRotation, isTrue);
      expect(m.serverPath, endsWith('scrcpy-server'));
    });

    test('environment drops SDL_MAC_BACKGROUND_APP and sets ADB', () {
      final env = ScrcpyLocator.environment(parent: const {'SDL_MAC_BACKGROUND_APP': '1', 'PATH': '/usr/bin'}, adbPath: '/opt/adb', serverPath: '/s', windows: false);
      expect(env.containsKey('SDL_MAC_BACKGROUND_APP'), isFalse);
      expect(env['ADB'], '/opt/adb');
      expect(env['SCRCPY_SERVER_PATH'], '/s');
      expect(env['PATH'], startsWith('/opt/homebrew/bin:'));
    });
  });

  group('Wireless scrcpy controller', () {
    late List<List<String>> adbCalls;
    late Map<String, Object?> prefs;
    late FakeBridge bridge;

    WirelessScrcpyController controller(Map<String, String> replies) {
      return WirelessScrcpyController(
        target: target,
        api: bridge,
        read: (k) => prefs[k],
        write: (k, v) => v == null ? prefs.remove(k) : prefs[k] = v,
        pollInterval: Duration.zero,
        adb: (args, {timeout = const Duration(seconds: 8)}) async {
          adbCalls.add(args);
          final key = args.join(' ');
          for (final e in replies.entries) {
            if (key.contains(e.key)) return AdbResult(0, e.value);
          }
          return const AdbResult(0, '');
        },
      );
    }

    setUp(() {
      adbCalls = [];
      prefs = {};
      bridge = FakeBridge();
    });

    test('arm via USB: -s on every device command, a dynamic-range tcpip port, never 5555', () async {
      await target.refresh();
      // adbd currently on Shizuku's 5555: re-armed on a fresh random port.
      var tcpPort = '5555';
      final c = WirelessScrcpyController(
        target: target,
        api: bridge,
        read: (k) => prefs[k],
        write: (k, v) => v == null ? prefs.remove(k) : prefs[k] = v,
        adb: (args, {timeout = const Duration(seconds: 8)}) async {
          adbCalls.add(args);
          if (args.contains('ro.serialno')) return const AdbResult(0, 'ABC123\n');
          if (args.contains('service.adb.tcp.port')) return AdbResult(0, '$tcpPort\n');
          if (args.contains('tcpip')) {
            tcpPort = args.last;
            return const AdbResult(0, 'restarting in TCP mode port: x\n');
          }
          if (args.contains('get-state')) return const AdbResult(0, 'device\n');
          return const AdbResult(0, '');
        },
      );
      addTearDown(c.dispose);
      c.attach();
      c.update(tunnelActive: true);
      expect(c.canArm, isTrue);
      c.arm();
      for (var i = 0; i < 200 && c.busy != null; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 10));
      }
      expect(c.lastError, isNull);
      final tcpip = adbCalls.singleWhere((a) => a.contains('tcpip'));
      expect(tcpip.sublist(0, 3), ['-s', 'V2503SERIAL1', 'tcpip']);
      final port = int.parse(tcpip.last);
      expect(WirelessScrcpy.isValidArmedPort(port), isTrue);
      for (final call in adbCalls) {
        expect(call.first, '-s', reason: call.join(' '));
        expect(call[1], 'V2503SERIAL1');
        expect(call.any((a) => a.contains('5555')), isFalse, reason: call.join(' '));
      }
      expect(bridge.armedPorts, [port]);
      expect(prefs[WirelessScrcpyController.keyArmedPort], port);
      expect(prefs[WirelessScrcpyController.keyArmedSerialNo], 'ABC123');
      expect(c.notice, contains('Armed on port $port'));
    });

    test('an adbd already on a dynamic-range port is reused without tcpip', () async {
      await target.refresh();
      final c = controller({'ro.serialno': 'ABC123', 'service.adb.tcp.port': '64946'});
      addTearDown(c.dispose);
      c.attach();
      c.update(tunnelActive: true);
      c.arm();
      for (var i = 0; i < 200 && c.busy != null; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 10));
      }
      expect(adbCalls.any((a) => a.contains('tcpip')), isFalse);
      expect(bridge.armedPorts, [64946]);
    });

    test('off the cable it connects the bridge, verifies the serial and publishes it', () async {
      usb = null;
      prefs[WirelessScrcpyController.keyArmedSerialNo] = 'ABC123';
      prefs[WirelessScrcpyController.keyArmedPort] = 50001;
      bridge.current = const rb.AdbBridgeState(supported: true, enabled: true, armedPort: 50001, ready: false);
      final c = controller({'connect 127.0.0.1:51234': 'connected to 127.0.0.1:51234', 'get-state': 'device', 'ro.serialno': 'ABC123'});
      addTearDown(c.dispose);
      c.attach();
      c.update(tunnelActive: true, wifiHost: '172.18.4.54');
      for (var i = 0; i < 200 && c.busy != null; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 10));
      }
      expect(c.bridgeSerial, '127.0.0.1:51234');
      expect(target.bridgeSerial, '127.0.0.1:51234');
      expect(bridge.serials.last, '127.0.0.1:51234');
      expect(adbCalls.first, ['connect', '127.0.0.1:51234']);
      expect(c.statusLabel, 'Connected · encrypted');
    });

    test('a different device behind the bridge is disconnected', () async {
      usb = null;
      prefs[WirelessScrcpyController.keyArmedSerialNo] = 'ABC123';
      bridge.current = const rb.AdbBridgeState(supported: true, enabled: true, armedPort: 50001, ready: false);
      final c = controller({'connect': 'connected to 127.0.0.1:51234', 'get-state': 'device', 'ro.serialno': 'OTHER9'});
      addTearDown(c.dispose);
      c.attach();
      c.update(tunnelActive: true, wifiHost: '172.18.4.54');
      for (var i = 0; i < 200 && c.busy != null; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 10));
      }
      expect(c.bridgeSerial, isNull);
      expect(c.lastError, contains('different device'));
      expect(adbCalls.last, ['disconnect', '127.0.0.1:51234']);
      expect(bridge.stopped, isTrue);
    });

    test('idle auto-disarm uses the Mac key and raw values', () {
      final c = controller({});
      addTearDown(c.dispose);
      expect(c.idleAutoDisarm, IdleAutoDisarm.off);
      c.idleAutoDisarm = IdleAutoDisarm.thirtyMinutes;
      expect(prefs['conduit.wirelessScrcpy.idleAutoDisarm'], 'thirtyMinutes');
    });
  });
}

class FakeBridge implements AdbBridgeApi {
  rb.AdbBridgeState current = const rb.AdbBridgeState(supported: true, enabled: false, ready: false);
  final List<int> armedPorts = [];
  final List<String?> serials = [];
  bool stopped = false;

  @override
  rb.AdbBridgeState state() => current;
  @override
  Stream<rb.AdbBridgeState> watch() => const Stream.empty();
  @override
  Future<rb.AdbBridgeState> setEnabled(bool enabled) async =>
      current = rb.AdbBridgeState(supported: true, enabled: enabled, armedPort: current.armedPort, ready: false);
  @override
  Future<rb.AdbBridgeState> arm(int port) async {
    armedPorts.add(port);
    return current = rb.AdbBridgeState(supported: true, enabled: true, armedPort: port, ready: false);
  }

  @override
  Future<rb.AdbBridgeState> disarm() async => current = rb.AdbBridgeState(supported: true, enabled: current.enabled, ready: false);
  @override
  Future<int> start() async => 51234;
  @override
  Future<void> stop() async => stopped = true;
  @override
  Future<void> setSerial(String? serial) async => serials.add(serial);
}
