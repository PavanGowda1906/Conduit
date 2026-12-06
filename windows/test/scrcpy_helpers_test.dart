// Ports of WirelessScrcpyHelpersTests.swift, the ScrcpyOutput / VirtualDisplayInfo cases of
// PhoneTasksTests.swift and CameraRecordingTests.swift, plus the Windows-only pieces (adb argument
// arrays, Windows folders, MP4 duration reader, PC Mode settings).

import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;
import 'dart:typed_data';

import 'package:conduit_windows/scrcpy/camera_recording.dart';
import 'package:conduit_windows/scrcpy/pc_mode_settings.dart';
import 'package:conduit_windows/scrcpy/scrcpy_output.dart';
import 'package:conduit_windows/scrcpy/stream_route.dart';
import 'package:conduit_windows/scrcpy/wireless_scrcpy_helpers.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('Wireless scrcpy helpers', () {
    test('armed ports stay in the dynamic range', () {
      expect(WirelessScrcpy.isValidArmedPort(5555), isFalse);
      expect(WirelessScrcpy.isValidArmedPort(27777), isFalse);
      expect(WirelessScrcpy.isValidArmedPort(49151), isFalse);
      expect(WirelessScrcpy.isValidArmedPort(49152), isTrue);
      expect(WirelessScrcpy.isValidArmedPort(65535), isTrue);
      final rng = math.Random(7);
      for (var i = 0; i < 500; i++) {
        expect(WirelessScrcpy.isValidArmedPort(WirelessScrcpy.randomArmedPort(rng)), isTrue);
        expect(WirelessScrcpy.isValidArmedPort(WirelessScrcpy.randomArmedPort()), isTrue);
      }
    });

    test('bridge serials are loopback only', () {
      final s = WirelessScrcpy.bridgeSerial(51234);
      expect(s, '127.0.0.1:51234');
      expect(WirelessScrcpy.isBridgeSerial(s), isTrue);
      for (final other in [
        'TESTSERIAL00001', '192.168.43.1:64946', '127.0.0.1:5037', '127.0.0.1:5555', //
        '127.0.0.1:5585', '127.0.0.1:0', '127.0.0.1:', '127.0.0.1:99999', 'localhost:51234',
      ]) {
        expect(WirelessScrcpy.isBridgeSerial(other), isFalse, reason: other);
      }
    });

    test('parses adb connect output', () {
      expect(WirelessScrcpy.parseConnect('connected to 127.0.0.1:51234\n'), const ConnectResult.connected());
      expect(WirelessScrcpy.parseConnect('already connected to 127.0.0.1:51234'), const ConnectResult.alreadyConnected());
      expect(WirelessScrcpy.parseConnect("failed to connect to '127.0.0.1:51234': Connection refused\n"),
          const ConnectResult.failed("failed to connect to '127.0.0.1:51234': Connection refused"));
      expect(WirelessScrcpy.parseConnect(''), const ConnectResult.failed(''));
    });

    test('parses tcp port, serial and state', () {
      expect(WirelessScrcpy.parseTcpPort('64946\n'), 64946);
      expect(WirelessScrcpy.parseTcpPort('0\n'), isNull);
      expect(WirelessScrcpy.parseTcpPort('\n'), isNull);
      expect(WirelessScrcpy.parseTcpPort('junk'), isNull);
      expect(WirelessScrcpy.parseSerialNo('TESTSERIAL00001\n'), 'TESTSERIAL00001');
      expect(WirelessScrcpy.parseSerialNo(''), isNull);
      expect(WirelessScrcpy.parseSerialNo('a b'), isNull);
      expect(WirelessScrcpy.parseSerialNo('x;rm'), isNull);
      expect(WirelessScrcpy.parseState('device\n'), 'device');
      expect(WirelessScrcpy.parseState('unauthorized'), 'unauthorized');
      expect(WirelessScrcpy.parseState('error: device offline'), isNull);
      expect(WirelessScrcpy.didRestartInUsbMode('restarting in USB mode\n'), isTrue);
      expect(WirelessScrcpy.didRestartInUsbMode('error: no devices/emulators found'), isFalse);
    });

    test('arm plan reuses high ports and replaces 5555', () {
      expect(WirelessScrcpy.armPlan(currentTcpPort: null, freshPort: 50001), const ArmPlan(50001, reuse: false));
      expect(WirelessScrcpy.armPlan(currentTcpPort: 5555, freshPort: 50001), const ArmPlan(50001, reuse: false));
      expect(WirelessScrcpy.armPlan(currentTcpPort: 64946, freshPort: 50001), const ArmPlan(64946, reuse: true));
    });

    test('idle auto-disarm is off by default and timed', () {
      final start = DateTime.fromMillisecondsSinceEpoch(1000000000);
      expect(IdleAutoDisarm.values.first, IdleAutoDisarm.off);
      expect(IdleAutoDisarm.off.isDue(lastActivity: start, now: start.add(const Duration(days: 365))), isFalse);
      expect(IdleAutoDisarm.thirtyMinutes.isDue(lastActivity: start, now: start.add(const Duration(minutes: 29))), isFalse);
      expect(IdleAutoDisarm.thirtyMinutes.isDue(lastActivity: start, now: start.add(const Duration(minutes: 30))), isTrue);
      expect(IdleAutoDisarm.twoHours.isDue(lastActivity: start, now: start.add(const Duration(minutes: 119))), isFalse);
      expect(IdleAutoDisarm.twoHours.isDue(lastActivity: start, now: start.add(const Duration(minutes: 120))), isTrue);
      expect(IdleAutoDisarm.values.map((v) => v.label), ['Off', '30 min', '2 h']);
      expect(IdleAutoDisarm.values.map((v) => v.raw), ['off', 'thirtyMinutes', 'twoHours']);
      expect(IdleAutoDisarm.fromRaw('twoHours'), IdleAutoDisarm.twoHours);
      expect(IdleAutoDisarm.fromRaw('junk'), IdleAutoDisarm.off);
    });

    test('adb argument arrays always carry -s and never touch 5555', () {
      expect(WirelessScrcpy.tcpip('TESTSERIAL00001', 50001), ['-s', 'TESTSERIAL00001', 'tcpip', '50001']);
      expect(() => WirelessScrcpy.tcpip('TESTSERIAL00001', 5555), throwsArgumentError);
      expect(() => WirelessScrcpy.tcpip('TESTSERIAL00001', 49151), throwsArgumentError);
      expect(() => WirelessScrcpy.tcpip('127.0.0.1:51234', 50001), throwsArgumentError, reason: 'tcpip is USB only');
      expect(() => WirelessScrcpy.tcpip('192.168.1.5:5555', 50001), throwsArgumentError);
      expect(() => WirelessScrcpy.tcpip('', 50001), throwsArgumentError);
      expect(() => WirelessScrcpy.tcpip('a b', 50001), throwsArgumentError);
      expect(WirelessScrcpy.getSerialNo('TESTSERIAL00001'), ['-s', 'TESTSERIAL00001', 'shell', 'getprop', 'ro.serialno']);
      expect(WirelessScrcpy.getTcpPort('TESTSERIAL00001'), ['-s', 'TESTSERIAL00001', 'shell', 'getprop', 'service.adb.tcp.port']);
      expect(WirelessScrcpy.getState('127.0.0.1:51234'), ['-s', '127.0.0.1:51234', 'get-state']);
      expect(WirelessScrcpy.usb('127.0.0.1:51234'), ['-s', '127.0.0.1:51234', 'usb']);
      expect(() => WirelessScrcpy.usb('192.168.1.5:5555'), throwsArgumentError);
      expect(() => WirelessScrcpy.getState('1.2.3.4:5555'), throwsArgumentError);
      expect(WirelessScrcpy.connect('127.0.0.1:51234'), ['connect', '127.0.0.1:51234']);
      expect(WirelessScrcpy.disconnect('127.0.0.1:51234'), ['disconnect', '127.0.0.1:51234']);
      expect(() => WirelessScrcpy.connect('192.168.1.5:5555'), throwsArgumentError);
      expect(() => WirelessScrcpy.disconnect('TESTSERIAL00001'), throwsArgumentError);
    });
  });

  group('stream route', () {
    PhoneStreamRoute route({required bool usb, required bool wifi, required bool bridge, bool scrcpy = true}) =>
        PhoneStreamRoute.choose(tunnelActive: true, wifiRoute: wifi, usbAdbAttached: usb, scrcpyAvailable: scrcpy, bridgeReady: bridge);

    test('USB first, then the bridge; no H.264 fallback in this port', () {
      expect(route(usb: true, wifi: true, bridge: true), PhoneStreamRoute.usbScrcpy);
      expect(route(usb: false, wifi: false, bridge: true), PhoneStreamRoute.usbScrcpy);
      expect(route(usb: false, wifi: true, bridge: true), PhoneStreamRoute.bridgeScrcpy);
      expect(route(usb: false, wifi: true, bridge: false).isScrcpy, isFalse);
      expect(route(usb: false, wifi: true, bridge: true, scrcpy: false).isScrcpy, isFalse);
      expect(route(usb: true, wifi: false, bridge: false, scrcpy: false), const UnavailableRoute('scrcpy missing'));
      expect(
          PhoneStreamRoute.choose(tunnelActive: false, wifiRoute: false, usbAdbAttached: false, scrcpyAvailable: true, bridgeReady: true),
          const UnavailableRoute('Connect your phone'));
      expect(PhoneStreamRoute.bridgeScrcpy.subtitle, 'Encrypted Wi-Fi scrcpy');
      expect(PhoneStreamRoute.usbScrcpy.subtitle, 'USB scrcpy');
    });
  });

  group('scrcpy output', () {
    test('parses virtual display lines', () {
      expect(VirtualDisplayInfo.parse('[server] INFO: New display: 1920x1080/160 (id=37)'),
          const VirtualDisplayInfo(width: 1920, height: 1080, dpi: 160, displayId: 37));
      for (final bad in ['INFO: New display: 1920x1080 (id=3)', 'New display: 0x1080/160 (id=3)', 'New display: 1920x1080/160 (id=)', 'Renderer: metal']) {
        expect(VirtualDisplayInfo.parse(bad), isNull, reason: bad);
      }
    });

    test('scanner splits chunks into lines', () {
      final s = ScrcpyLineScanner();
      expect(s.feed(utf8.encode('[server] INFO: New disp')), isEmpty);
      expect(s.feed(utf8.encode('lay: 1920x1080/160 (id=7)\r\nINFO: x\n')), ['[server] INFO: New display: 1920x1080/160 (id=7)', 'INFO: x']);
      expect(s.feed(utf8.encode('tail')), isEmpty);
    });

    test('scanner drops oversized lines whole', () {
      final s = ScrcpyLineScanner();
      expect(s.feed(List.filled(ScrcpyLineScanner.maxLineBytes + 10, 0x41)), isEmpty);
      expect(s.feed(utf8.encode('more\nnext\n')), ['next']);
    });

    test('display watcher reports once', () {
      final w = DisplayLineWatcher();
      expect(w.feed(utf8.encode('INFO: x\n[server] INFO: New disp'), 1), isNull);
      expect(w.feed(utf8.encode('lay: 2560x1440/200 (id=9)\n'), 1)?.displayId, 9);
      expect(w.feed(utf8.encode('New display: 1x1/1 (id=2)\n'), 2), isNull);
      expect(w.display?.width, 2560);
    });

    test('summary ignores icon noise', () {
      const text = 'ERROR: Could not open icon image: /usr/local/share/icons/hicolor/256x256/apps/scrcpy.png\n'
          'ERROR: Could not load icon\n'
          'INFO: Renderer: metal';
      expect(ScrcpyLog.summary(text), 'INFO: Renderer: metal');
      expect(ScrcpyLog.summary('$text\nERROR: Device disconnected\nINFO: bye'), 'ERROR: Device disconnected');
      expect(ScrcpyLog.summary('ERROR: Could not load icon\n'), isNull);
      const unplugged = '$text\nWARN: Device disconnected\n'
          'ERROR: Could not open icon image: /usr/local/share/icons/hicolor/256x256/apps/disconnected.png\n'
          'ERROR: Could not load disconnected icon';
      expect(ScrcpyLog.summary(unplugged), 'WARN: Device disconnected');
      expect(ScrcpyLog.isNoise('ERROR: Could not load the video codec'), isFalse);
    });

    test('output tail keeps only the last 4 KiB', () {
      final t = OutputTail();
      t.append(utf8.encode('ERROR: old\n'));
      t.append(List.filled(5000, 0x61));
      t.append(utf8.encode('\nERROR: Device disconnected\n'));
      expect(t.summary, 'ERROR: Device disconnected');
    });
  });

  group('camera recording planner', () {
    final date = DateTime.utc(2025, 12, 4, 6, 15, 30);

    test('base name is timestamped and zero padded', () {
      expect(CameraRecordingPlanner.baseName(date), 'Conduit-Camera-2025-12-04-061530');
      expect(CameraRecordingPlanner.baseName(DateTime.utc(2025, 1, 1, 0, 0, 1)), 'Conduit-Camera-2025-01-01-000001');
    });

    test('file name uses the format extension', () {
      expect(CameraRecordingPlanner.fileName(date, CameraRecordingFormat.mp4, (_) => false), 'Conduit-Camera-2025-12-04-061530.mp4');
      expect(CameraRecordingPlanner.fileName(date, CameraRecordingFormat.mkv, (_) => false), 'Conduit-Camera-2025-12-04-061530.mkv');
    });

    test('collisions get a numbered suffix', () {
      const taken = {'Conduit-Camera-2025-12-04-061530.mp4', 'Conduit-Camera-2025-12-04-061530-2.mp4'};
      final asked = <String>[];
      final name = CameraRecordingPlanner.fileName(date, CameraRecordingFormat.mp4, (n) {
        asked.add(n);
        return taken.contains(n);
      });
      expect(name, 'Conduit-Camera-2025-12-04-061530-3.mp4');
      expect(asked, ['Conduit-Camera-2025-12-04-061530.mp4', 'Conduit-Camera-2025-12-04-061530-2.mp4', 'Conduit-Camera-2025-12-04-061530-3.mp4']);
      expect(CameraRecordingPlanner.fileName(date, CameraRecordingFormat.mp4, (n) => n == 'Conduit-Camera-2025-12-04-061530.mkv'),
          'Conduit-Camera-2025-12-04-061530.mp4');
      expect(CameraRecordingPlanner.fileName(date, CameraRecordingFormat.mp4, (_) => true), isNull);
    });

    test('elapsed readout', () {
      const cases = [
        (0.0, '00:00'), (5.9, '00:05'), (65.0, '01:05'), (599.0, '09:59'), (3599.0, '59:59'), //
        (3600.0, '1:00:00'), (37230.0, '10:20:30'), (-3.0, '00:00'), (double.nan, '00:00'), (double.infinity, '00:00'),
      ];
      for (final (s, text) in cases) {
        expect(CameraRecordingPlanner.formatElapsed(s), text, reason: '$s');
      }
    });

    test('live size readout', () {
      expect(CameraRecordingPlanner.formatLiveSize(0), '0.0 MB');
      expect(CameraRecordingPlanner.formatLiveSize(3565158), '3.4 MB');
      expect(CameraRecordingPlanner.formatLiveSize(1073741824), '1.00 GB');
      expect(CameraRecordingPlanner.formatLiveSize(1288490189), '1.20 GB');
    });

    test('directory defaults to the XDG Videos folder (Linux)', () {
      const env = {'HOME': '/home/me'};
      expect(CameraRecordingPlanner.defaultDirectory(environment: env, windows: false, linux: true), '/home/me/Videos/Conduit');
      // Localized folder names come from user-dirs.dirs.
      const dirs = 'XDG_DESKTOP_DIR="\$HOME/Schreibtisch"\nXDG_VIDEOS_DIR="\$HOME/Videos/Clips"\n';
      expect(CameraRecordingPlanner.defaultDirectory(environment: env, windows: false, linux: true, userDirsText: dirs), '/home/me/Videos/Clips/Conduit');
      expect(CameraRecordingPlanner.directory(const CameraRecordingSettings(directoryPath: 'relative'), environment: env, windows: false, linux: true),
          '/home/me/Videos/Conduit');
    });

    test('directory defaults to Movies/Conduit (macOS) and Videos\\Conduit (Windows)', () {
      const env = {'HOME': '/Users/me', 'USERPROFILE': r'C:\Users\me'};
      expect(CameraRecordingPlanner.defaultDirectory(environment: env, windows: false, linux: false), '/Users/me/Movies/Conduit');
      expect(CameraRecordingPlanner.defaultDirectory(environment: env, windows: true), r'C:\Users\me\Videos\Conduit');
      expect(CameraRecordingPlanner.directory(const CameraRecordingSettings(), environment: env, windows: false, linux: false), '/Users/me/Movies/Conduit');
      expect(CameraRecordingPlanner.directory(const CameraRecordingSettings(directoryPath: '/Volumes/Footage/Phone'), environment: env, windows: false),
          '/Volumes/Footage/Phone');
      expect(CameraRecordingPlanner.directory(const CameraRecordingSettings(directoryPath: 'relative/folder'), environment: env, windows: false, linux: false),
          '/Users/me/Movies/Conduit');
      expect(CameraRecordingPlanner.directory(const CameraRecordingSettings(directoryPath: r'D:\Footage'), environment: env, windows: true), r'D:\Footage');
      expect(CameraRecordingPlanner.join(r'C:\Users\me\Videos\Conduit', 'a.mp4', windows: true), r'C:\Users\me\Videos\Conduit\a.mp4');
      expect(CameraRecordingPlanner.join('/tmp/', 'a.mp4', windows: false), '/tmp/a.mp4');
    });

    test('usable directory paths', () {
      for (final good in ['/Users/me/Movies/Conduit', '/Volumes/My Drive/Phone Clips', '/tmp', '/Users/me/Movies/Conduit/']) {
        expect(CameraRecordingPlanner.isUsableDirectoryPath(good, windows: false), isTrue, reason: good);
      }
      for (final bad in ['', 'relative', '~/Movies', '/tmp/../etc', '/tmp/./x', '/tmp/a\nb', '/tmp/a\u0000b', '/${'a' * 900}']) {
        expect(CameraRecordingPlanner.isUsableDirectoryPath(bad, windows: false), isFalse, reason: bad);
      }
      for (final good in [r'C:\Users\me\Videos', r'D:\', 'E:/clips', r'C:\My Drive\Phone Clips\']) {
        expect(CameraRecordingPlanner.isUsableDirectoryPath(good, windows: true), isTrue, reason: good);
      }
      for (final bad in ['', r'Videos', r'\\server\share', r'C:\a\..\b', r'C:\a|b', '/tmp', 'C:\\a\nb']) {
        expect(CameraRecordingPlanner.isUsableDirectoryPath(bad, windows: true), isFalse, reason: bad);
      }
    });
  });

  group('camera recording settings', () {
    test('defaults are MP4 with Phone Mic', () {
      const s = CameraRecordingSettings();
      expect(s.format, CameraRecordingFormat.mp4);
      expect(s.includeMicrophone, isTrue);
      expect(s.directoryPath, isNull);
      expect(CameraRecordingFormat.values.map((f) => f.title), ['MP4', 'MKV']);
      expect(CameraRecordingFormat.mkv.fileExtension, 'mkv');
      expect(CameraRecordingSettings.defaultsKey, 'conduit.cameraRecording.v1');
    });

    test('JSON round trip', () {
      const s = CameraRecordingSettings(directoryPath: '/Volumes/Footage', format: CameraRecordingFormat.mkv, includeMicrophone: false);
      expect(CameraRecordingSettings.fromJson(jsonDecode(jsonEncode(s.toJson())), windows: false), s);
    });

    test('decoding is tolerant', () {
      CameraRecordingSettings decode(String j) => CameraRecordingSettings.fromJson(jsonDecode(j), windows: false);
      expect(decode('{}'), const CameraRecordingSettings());
      expect(decode('{"format":"avi","includeMicrophone":false}'), const CameraRecordingSettings(includeMicrophone: false));
      expect(decode('{"directoryPath":"relative","format":"mkv"}'), const CameraRecordingSettings(format: CameraRecordingFormat.mkv));
      expect(decode('{"directoryPath":"/a/../b"}').directoryPath, isNull);
      expect(decode('{"directoryPath":42,"includeMicrophone":"yes"}'), const CameraRecordingSettings());
      expect(CameraRecordingSettings.fromJson('not a map'), const CameraRecordingSettings());
    });
  });

  group('MP4 inspector', () {
    List<int> box(String type, List<int> payload) {
      final b = ByteData(8)..setUint32(0, payload.length + 8);
      return [...b.buffer.asUint8List(0, 4), ...ascii.encode(type), ...payload];
    }

    List<int> mvhdV0(int timescale, int duration) {
      final b = ByteData(100);
      b.setUint32(12, timescale);
      b.setUint32(16, duration);
      return box('mvhd', b.buffer.asUint8List());
    }

    test('reads the duration from moov/mvhd', () async {
      final dir = await Directory.systemTemp.createTemp('mp4test');
      addTearDown(() => dir.delete(recursive: true));
      final good = File('${dir.path}/good.mp4')
        ..writeAsBytesSync([...box('ftyp', ascii.encode('isom0000')), ...box('mdat', List.filled(64, 0)), ...box('moov', mvhdV0(1000, 12500))]);
      expect(await Mp4Inspector.duration(good), 12.5);
      final cut = File('${dir.path}/cut.mp4')..writeAsBytesSync([...box('ftyp', ascii.encode('isom0000')), ...box('mdat', List.filled(64, 0))]);
      expect(await Mp4Inspector.duration(cut), isNull, reason: 'no index: killed before scrcpy finished');
      final v1 = ByteData(120)
        ..setUint8(0, 1)
        ..setUint32(20, 90000)
        ..setUint64(24, 90000 * 3);
      expect(Mp4Inspector.parseMoov(box('mvhd', v1.buffer.asUint8List())), 3.0);
      expect(await Mp4Inspector.duration(File('${dir.path}/missing.mp4')), isNull);
    });
  });

  group('PC Mode settings', () {
    test('JSON with the Mac field names, tolerant decoding', () {
      const s = PcModeSettings(resolution: PcModeResolution.fixed(2560, 1440, 200), density: DesktopDensity.large, style: DesktopWindowStyle.windowed, audioEnabled: false);
      final json = s.toJson();
      expect(json, {'fixedWidth': 2560, 'fixedHeight': 1440, 'fixedDpi': 200, 'density': 'large', 'style': 'windowed', 'audioEnabled': false});
      expect(PcModeSettings.fromJson(jsonDecode(jsonEncode(json))).resolution, s.resolution);
      expect(PcModeSettings.fromJson({'fixedWidth': 10, 'fixedHeight': 1440, 'fixedDpi': 200}).resolution.isMatchScreen, isTrue);
      expect(PcModeSettings.fromJson({'density': 'huge'}).density, DesktopDensity.standard);
      expect(PcModeSettings.fromJson(null).audioEnabled, isTrue);
      expect(PcModeSettings.settingsKey, 'conduit.pcMode.options');
    });

    test('match screen plan', () {
      final p = PcModeSettings.matchScreenPlan(visibleWidth: 1920, visibleHeight: 1032, scale: 1.5)!;
      expect(p.width % 16, 0);
      expect(p.height % 16, 0);
      expect(p.width, 2880);
      expect(p.dpi, 180); // 160 x 1.5 x 0.75
      expect(PcModeSettings.matchScreenPlan(visibleWidth: 100, visibleHeight: 100, scale: 1), isNull);
      final big = PcModeSettings.matchScreenPlan(visibleWidth: 3840, visibleHeight: 2160, scale: 2)!;
      expect(big.width, lessThanOrEqualTo(3840));
      expect(big.height, lessThanOrEqualTo(2160));
    });
  });
}
