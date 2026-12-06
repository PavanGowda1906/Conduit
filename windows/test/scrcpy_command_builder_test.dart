// Port of macos/Tests/ConduitScrcpyTests/ScrcpyCommandBuilderTests.swift, plus the Windows rules
// (drive-letter record paths, Direct3D renderer, no `host:5555` serials).

import 'dart:io' show Platform;

import 'package:conduit_windows/scrcpy/scrcpy_command_builder.dart';
import 'package:conduit_windows/scrcpy/scrcpy_config.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  final rd = '--render-driver=${ScrcpyRenderDriver.platformDefault.arg}';

  List<String> args(ScrcpyMode mode, {String? serial, String? title, bool windows = false}) =>
      ScrcpyCommandBuilder.arguments(ScrcpyConfig(mode: mode, serial: serial, windowTitle: title), windows: windows);

  List<String> bridged(ScrcpyMode mode) => ScrcpyCommandBuilder.arguments(
        ScrcpyConfig(mode: mode, serial: '127.0.0.1:51234', windowTitle: 'Phone').tunedForBridge(),
        windows: false,
      );

  Matcher throwsConfig([ScrcpyConfigError? e]) =>
      throwsA(e == null ? isA<ScrcpyConfigError>() : equals(e));

  bool hasPrefix(List<String> a, String p) => a.any((s) => s.startsWith(p));

  group('screen', () {
    test('balanced preset screen mirror', () {
      expect(args(ScreenMode(ScrcpyScreenOptions.preset(ScrcpyQualityPreset.balanced))), [
        '--max-size=1920', '--max-fps=60', '--video-bit-rate=8000000', '--video-codec=h264', rd, //
      ]);
    });

    test('presets differ', () {
      final sharp = args(ScreenMode(ScrcpyScreenOptions.preset(ScrcpyQualityPreset.sharp)));
      expect(hasPrefix(sharp, '--max-size'), isFalse, reason: 'sharp keeps native resolution');
      expect(sharp, contains('--video-codec=h265'));
      expect(sharp, contains('--video-bit-rate=16000000'));
      final low = args(ScreenMode(ScrcpyScreenOptions.preset(ScrcpyQualityPreset.lowLatency)));
      expect(low, contains('--max-size=1280'));
      expect(low, contains('--video-bit-rate=4000000'));
    });

    test('switching presets keeps renderer, rotation and window options', () {
      final o = ScrcpyScreenOptions.preset(ScrcpyQualityPreset.balanced).copyWith(
        renderDriver: ScrcpyRenderDriver.metal,
        rotationLock: const RotationLocked(90),
        alwaysOnTop: true,
        audioEnabled: false,
      );
      for (final p in ScrcpyQualityPreset.values) {
        final s = o.applying(p);
        expect(s.renderDriver, ScrcpyRenderDriver.metal);
        expect(s.rotationLock, const RotationLocked(90));
        expect(s.alwaysOnTop, isTrue);
        expect(s.audioEnabled, isFalse);
      }
      expect(o.applying(ScrcpyQualityPreset.sharp).applying(ScrcpyQualityPreset.balanced), o);
    });

    test('default renderer is pinned per platform (Metal on macOS, Direct3D on Windows, OpenGL on Linux)', () {
      final expected = Platform.isWindows
          ? ScrcpyRenderDriver.direct3d
          : Platform.isMacOS
              ? ScrcpyRenderDriver.metal
              : ScrcpyRenderDriver.opengl;
      expect(const ScrcpyScreenOptions().renderDriver, expected);
      expect(const ScrcpyDesktopOptions().renderDriver, expected);
      expect(const ScrcpyCameraOptions().renderDriver, expected);
      expect(const ScrcpyAppWindowOptions(package: 'com.a.b').renderDriver, expected);
      expect(ScrcpyRenderDriver.direct3d.arg, 'direct3d');
      expect(ScrcpyRenderDriver.direct3d.displayName, 'Direct3D');
      expect(ScrcpyRenderDriver.metal.displayName, 'Metal');
    });

    test('granular screen options', () {
      const o = ScrcpyScreenOptions(
        maxSize: 1024, maxFps: 30, bitRate: 2000000, codec: ScrcpyVideoCodec.h265, renderDriver: ScrcpyRenderDriver.opengl, //
        rotationLock: RotationLocked(270), flexDisplay: true, audioEnabled: false, stayAwake: true,
        screenOff: true, alwaysOnTop: true, borderless: true, recordPath: '/Users/me/Movies/phone.mp4',
      );
      expect(args(const ScreenMode(o), serial: 'R58N123ABC', title: 'Conduit — Phone'), [
        '--serial=R58N123ABC',
        '--new-display', '--flex-display',
        '--max-size=1024', '--max-fps=30', '--video-bit-rate=2000000', '--video-codec=h265',
        '--render-driver=opengl', '--capture-orientation=@270',
        '--no-audio', '--stay-awake', '--turn-screen-off', '--always-on-top', '--window-borderless',
        '--record=/Users/me/Movies/phone.mp4',
        '--window-title=Conduit — Phone',
      ]);
      expect(args(const ScreenMode(ScrcpyScreenOptions(rotationLock: ScrcpyRotationLock.initial))), contains('--capture-orientation=@'));
    });

    test('screen validation', () {
      expect(() => args(const ScreenMode(ScrcpyScreenOptions(rotationLock: RotationLocked(45)))),
          throwsConfig(const ScrcpyConfigError.invalidOrientation()));
      expect(() => args(const ScreenMode(ScrcpyScreenOptions(maxFps: 0))), throwsConfig());
      expect(() => args(const ScreenMode(ScrcpyScreenOptions(bitRate: 1))), throwsConfig());
      for (final bad in ['relative.mp4', '/tmp/x.txt', '/tmp/a\nb.mp4']) {
        expect(() => args(ScreenMode(ScrcpyScreenOptions(recordPath: bad))), throwsConfig(), reason: bad);
      }
      expect(() => args(const ScreenMode(ScrcpyScreenOptions()), serial: 'a b'), throwsConfig(const ScrcpyConfigError.invalidSerial()));
    });

    test('deviation from the Mac: host:port serials other than the bridge are refused (never 5555)', () {
      for (final bad in ['192.168.1.5:5555', '127.0.0.1:5555', '10.0.0.2:40000', 'adb-XYZ._adb-tls-connect._tcp', '127.0.0.1:5037']) {
        expect(ScrcpyCommandBuilder.isValidSerial(bad), isFalse, reason: bad);
        expect(() => args(const ScreenMode(ScrcpyScreenOptions()), serial: bad), throwsConfig(const ScrcpyConfigError.invalidSerial()), reason: bad);
      }
      for (final good in ['TESTSERIAL00001', 'R58N123ABC', '127.0.0.1:51234', 'emulator-5554']) {
        expect(ScrcpyCommandBuilder.isValidSerial(good), isTrue, reason: good);
      }
    });
  });

  group('PC Mode', () {
    test('desktop PC mode', () {
      expect(args(const DesktopMode(ScrcpyDesktopOptions(width: 2560, height: 1440, dpi: 200))), [
        '--new-display=2560x1440/200', '--keep-active', '--video-buffer=100', rd,
      ]);
      expect(args(const DesktopMode(ScrcpyDesktopOptions(width: 1920, height: 1080, dpi: 160, startApp: 'com.conduit.companion'))),
          ['--new-display=1920x1080/160', '--start-app=com.conduit.companion', '--keep-active', '--video-buffer=100', rd]);
      expect(() => args(const DesktopMode(ScrcpyDesktopOptions(startApp: 'bad package'))), throwsConfig());
      expect(() => args(const DesktopMode(ScrcpyDesktopOptions(width: 10, height: 1080, dpi: 160))), throwsConfig());
      expect(() => args(const DesktopMode(ScrcpyDesktopOptions(dpi: 5000))), throwsConfig());
    });

    test('input, window and teardown flags', () {
      const o = ScrcpyDesktopOptions(
        width: 2928, height: 1744, dpi: 320, startApp: 'com.conduit.companion', codec: ScrcpyVideoCodec.h265, //
        bitRate: 16000000, maxFps: 60, windowFrame: ScrcpyWindowFrame(x: 3, y: 36, width: 1464, height: 872),
        borderless: true, keyboard: ScrcpyKeyboardMode.uhid, mouse: ScrcpyMouseMode.sdk, mouseBind: '++++:bhsn',
        imePolicy: ScrcpyDisplayImePolicy.local, moveAppsToPhoneOnClose: true,
      );
      expect(args(const DesktopMode(o), title: 'Conduit · PC Mode'), [
        '--new-display=2928x1744/320', '--start-app=com.conduit.companion',
        '--keep-active', '--video-buffer=100', rd,
        '--max-fps=60', '--video-bit-rate=16000000', '--video-codec=h265',
        '--keyboard=uhid', '--mouse=sdk', '--mouse-bind=++++:bhsn', '--display-ime-policy=local',
        '--no-vd-destroy-content',
        '--window-x=3', '--window-y=36', '--window-width=1464', '--window-height=872', '--window-borderless',
        '--window-title=Conduit · PC Mode',
      ]);
      expect(args(const DesktopMode(ScrcpyDesktopOptions(systemDecorations: false))), contains('--no-vd-system-decorations'));
      expect(args(const DesktopMode(ScrcpyDesktopOptions())), isNot(contains('--no-vd-system-decorations')));
      expect(args(const DesktopMode(ScrcpyDesktopOptions(windowFrame: ScrcpyWindowFrame(x: -1920, y: 116, width: 1920, height: 992)))),
          contains('--window-x=-1920'));
    });

    test('rejects bad mouse binds and frames', () {
      for (final bad in ['', '+++', '+++++', 'bhsn:', '++++:++++:++++', 'bhsx', '++++;reboot']) {
        expect(() => args(DesktopMode(ScrcpyDesktopOptions(mouseBind: bad))), throwsConfig(), reason: bad);
      }
      expect(args(const DesktopMode(ScrcpyDesktopOptions(mouseBind: 'bhsn'))), isNotEmpty);
      expect(() => args(const DesktopMode(ScrcpyDesktopOptions(windowFrame: ScrcpyWindowFrame(x: 0, y: 0, width: 10, height: 600)))), throwsConfig());
      expect(() => args(const DesktopMode(ScrcpyDesktopOptions(windowFrame: ScrcpyWindowFrame(x: 99999, y: 0, width: 800, height: 600)))), throwsConfig());
      expect(() => args(const DesktopMode(ScrcpyDesktopOptions(bitRate: 5))), throwsConfig());
      expect(() => args(const DesktopMode(ScrcpyDesktopOptions(maxFps: 0))), throwsConfig());
    });
  });

  group('camera', () {
    test('back with all options', () {
      const o = ScrcpyCameraOptions(aspectRatio: ScrcpyCameraAspectRatio.fourByThree, zoom: 1.5, torch: true, captureOrientation: '90');
      expect(args(const CameraMode(o)), [
        '--video-source=camera', '--camera-facing=back', '--camera-ar=4:3', '--camera-zoom=1.5', //
        '--camera-torch', '--capture-orientation=90', rd, '--no-audio',
      ]);
    });

    test('front never sends torch and supports sensor ratio', () {
      const o = ScrcpyCameraOptions(facing: ScrcpyCameraFacing.front, aspectRatio: ScrcpyCameraAspectRatio.sensor, zoom: 2, torch: true, captureOrientation: '270');
      final a = args(const CameraMode(o));
      expect(a, isNot(contains('--camera-torch')));
      expect(a, contains('--camera-ar=sensor'));
      expect(a, contains('--camera-zoom=2'));
      expect(a, contains('--camera-facing=front'));
      expect(a, contains('--capture-orientation=270'));
      expect(ScrcpyCameraFacing.front.toggled, ScrcpyCameraFacing.back);
    });

    test('max size', () {
      expect(args(const CameraMode(ScrcpyCameraOptions(facing: ScrcpyCameraFacing.front, maxSize: 1920, captureOrientation: '270'))), contains('--max-size=1920'));
      expect(() => args(const CameraMode(ScrcpyCameraOptions(maxSize: 16))), throwsConfig());
    });

    test('validation', () {
      for (final bad in ['45', '@90', 'flip0', '', '90; reboot']) {
        expect(() => args(CameraMode(ScrcpyCameraOptions(captureOrientation: bad))), throwsConfig(const ScrcpyConfigError.invalidOrientation()), reason: bad);
      }
      expect(() => args(const CameraMode(ScrcpyCameraOptions(zoom: double.nan))), throwsConfig());
      expect(() => args(const CameraMode(ScrcpyCameraOptions(zoom: 0))), throwsConfig());
      expect(() => args(const CameraMode(ScrcpyCameraOptions(aspectRatio: CameraAspectRatio(0, 3)))), throwsConfig());
      for (final o in ['0', '90', '180', '270']) {
        expect(args(CameraMode(ScrcpyCameraOptions(captureOrientation: o))), isNotEmpty);
      }
    });

    test('decimal formatting is locale independent', () {
      expect(ScrcpyCommandBuilder.formatDecimal(1.5), '1.5');
      expect(ScrcpyCommandBuilder.formatDecimal(2), '2');
      expect(ScrcpyCommandBuilder.formatDecimal(0.25), '0.25');
      expect(ScrcpyCommandBuilder.formatDecimal(10.0), '10');
    });
  });

  group('camera recording', () {
    const take = '/Users/me/Movies/Conduit/Conduit-Camera-2025-12-04-061530.mp4';

    test('Phone Mic into MP4: recorded, not played, AAC', () {
      const o = ScrcpyCameraOptions(maxSize: 1920, captureOrientation: '90', recordPath: take, recordFormat: ScrcpyRecordFormat.mp4, recordAudio: true);
      expect(args(const CameraMode(o), serial: 'TESTSERIAL00001', title: 'Conduit — Phone Camera'), [
        '--serial=TESTSERIAL00001',
        '--video-source=camera', '--camera-facing=back', '--max-size=1920',
        '--capture-orientation=90', rd,
        '--record=$take', '--record-format=mp4',
        '--audio-source=mic', '--no-audio-playback', '--audio-codec=aac',
        '--window-title=Conduit — Phone Camera',
      ]);
    });

    test('MKV keeps Opus', () {
      const path = '/Users/me/Movies/Conduit/take.mkv';
      final a = args(const CameraMode(ScrcpyCameraOptions(recordPath: path, recordFormat: ScrcpyRecordFormat.mkv, recordAudio: true)));
      expect(a.sublist(a.length - 4), ['--record=$path', '--record-format=mkv', '--audio-source=mic', '--no-audio-playback']);
      expect(hasPrefix(a, '--audio-codec'), isFalse);
    });

    test('video only', () {
      final a = args(const CameraMode(ScrcpyCameraOptions(recordPath: take, recordFormat: ScrcpyRecordFormat.mp4)));
      expect(a.sublist(a.length - 3), ['--record=$take', '--record-format=mp4', '--no-audio']);
      expect(a, isNot(contains('--audio-source=mic')));
    });

    test('recording audio choice wins over preview playback', () {
      final both = args(const CameraMode(ScrcpyCameraOptions(audioEnabled: true, recordPath: take, recordAudio: true)));
      expect(both, contains('--audio-source=mic'));
      expect(both, isNot(contains('--no-audio-playback')));
      final muted = args(const CameraMode(ScrcpyCameraOptions(audioEnabled: true, recordPath: take)));
      expect(muted, contains('--no-audio'));
      expect(muted, isNot(contains('--audio-source=mic')));
    });

    test('preview ignores recordAudio', () {
      final a = args(const CameraMode(ScrcpyCameraOptions(recordAudio: true)));
      expect(a.last, '--no-audio');
      expect(a.any((s) => s.startsWith('--record') || s.startsWith('--audio')), isFalse);
      expect(args(const CameraMode(ScrcpyCameraOptions(audioEnabled: true))).last, '--audio-source=mic');
    });

    test('record format from extension', () {
      final mp4 = args(const CameraMode(ScrcpyCameraOptions(recordPath: take, recordAudio: true)));
      expect(hasPrefix(mp4, '--record-format'), isFalse);
      expect(mp4, contains('--audio-codec=aac'));
      final mkv = args(const CameraMode(ScrcpyCameraOptions(recordPath: '/tmp/Take.MKV', recordAudio: true)));
      expect(mkv, isNot(contains('--audio-codec=aac')));
      expect(ScrcpyRecordFormat.fromExtension('MP4'), ScrcpyRecordFormat.mp4);
      expect(ScrcpyRecordFormat.fromExtension('mov'), isNull);
    });

    test('record format must match the recording', () {
      expect(() => args(const CameraMode(ScrcpyCameraOptions(recordPath: take, recordFormat: ScrcpyRecordFormat.mkv))),
          throwsConfig(const ScrcpyConfigError.invalidValue('recordFormat')));
      expect(() => args(const CameraMode(ScrcpyCameraOptions(recordFormat: ScrcpyRecordFormat.mp4))),
          throwsConfig(const ScrcpyConfigError.invalidValue('recordFormat')));
    });

    test('invalid POSIX record paths are rejected', () {
      final bad = [
        '', 'relative.mp4', '~/Movies/x.mp4', '/tmp/x.txt', '/tmp/x', '/tmp/x.mov', '/tmp/.mp4',
        '/tmp/a\nb.mp4', '/tmp/a\u0000b.mp4', '/tmp/a\u001B[31m.mp4', '/tmp/a\tb.mkv',
        '/tmp/../etc/x.mp4', '/tmp/./x.mp4', '/tmp//x.mp4', '/tmp/x.mp4/', '/',
        '/${'a' * 1021}.mp4',
      ];
      for (final path in bad) {
        expect(ScrcpyCommandBuilder.isValidRecordPath(path, windows: false), isFalse, reason: path);
        expect(() => args(CameraMode(ScrcpyCameraOptions(recordPath: path))), throwsConfig(const ScrcpyConfigError.invalidValue('recordPath')), reason: path);
      }
      for (final path in [take, '/Volumes/My Drive/Take 1.MKV', '/tmp/clip.mkv', '/Users/me/Movies/Conduit/café — take.mp4']) {
        expect(ScrcpyCommandBuilder.isValidRecordPath(path, windows: false), isTrue, reason: path);
        expect(args(CameraMode(ScrcpyCameraOptions(recordPath: path))), isNotEmpty);
      }
    });

    test('Windows record paths', () {
      final good = [
        r'C:\Users\me\Videos\Conduit\Conduit-Camera-2025-12-04-061530.mp4',
        r'D:\My Videos\Take 1.MKV',
        'E:/clips/café — take.mp4',
      ];
      for (final path in good) {
        expect(ScrcpyCommandBuilder.isValidRecordPath(path, windows: true), isTrue, reason: path);
        expect(args(CameraMode(ScrcpyCameraOptions(recordPath: path)), windows: true), contains('--record=$path'));
      }
      final bad = [
        r'Videos\x.mp4', r'\\server\share\x.mp4', r'C:x.mp4', r'C:\Users\..\x.mp4', r'C:\Users\.\x.mp4', r'C:\Users\\x.mp4',
        r'C:\x.mp4\', r'C:\a|b.mp4', r'C:\a?.mp4', r'C:\dir\x.txt', r'C:\dir\.mp4', 'C:\\a\nb.mp4', '/tmp/x.mp4',
      ];
      for (final path in bad) {
        expect(ScrcpyCommandBuilder.isValidRecordPath(path, windows: true), isFalse, reason: path);
      }
    });

    test('a record path with spaces stays one argument', () {
      const path = '/Volumes/My Drive/Take 1 --no-control.mp4';
      final a = args(const CameraMode(ScrcpyCameraOptions(recordPath: path)));
      expect(a, contains('--record=$path'));
      expect(a, isNot(contains('--no-control')));
    });

    test('bridge adds an audio buffer only with playback', () {
      final quiet = bridged(const CameraMode(ScrcpyCameraOptions(recordPath: take, recordAudio: true)));
      expect(quiet, contains('--audio-source=mic'));
      expect(hasPrefix(quiet, '--audio-buffer'), isFalse);
      final playing = bridged(const CameraMode(ScrcpyCameraOptions(audioEnabled: true, recordPath: take, recordAudio: true)));
      expect(playing, contains('--audio-buffer=80'));
    });

    test('recording helpers', () {
      const o = ScrcpyCameraOptions(facing: ScrcpyCameraFacing.front, zoom: 2, recordPath: take, recordFormat: ScrcpyRecordFormat.mp4, recordAudio: true);
      expect(o.isRecording, isTrue);
      expect(o.capturesAudio, isTrue);
      expect(o.playsAudio, isFalse);
      final preview = o.previewOnly;
      expect(preview.isRecording, isFalse);
      expect(preview.recordFormat, isNull);
      expect(preview.recordAudio, isFalse);
      expect(preview.facing, ScrcpyCameraFacing.front);
      expect(preview.zoom, 2);
      expect(const ScrcpyConfig(mode: CameraMode(o)).recordPath, take);
      expect(const ScrcpyConfig(mode: ScreenMode(ScrcpyScreenOptions(recordPath: take))).recordPath, take);
      expect(const ScrcpyConfig(mode: DesktopMode(ScrcpyDesktopOptions())).recordPath, isNull);
      expect(ScrcpyConfig(mode: CameraMode(preview)).recordPath, isNull);
    });
  });

  group('app windows', () {
    test('app window', () {
      expect(args(const AppWindowMode(ScrcpyAppWindowOptions(package: 'com.spotify.music'))), ['--new-display', '--start-app=com.spotify.music', rd]);
      expect(args(const AppWindowMode(ScrcpyAppWindowOptions(package: 'org.a.b', width: 1080, height: 1920, dpi: 320))).first, '--new-display=1080x1920/320');
      expect(args(const AppWindowMode(ScrcpyAppWindowOptions(package: 'org.a.b', dpi: 240))).first, '--new-display=/240');
      expect(() => args(const AppWindowMode(ScrcpyAppWindowOptions(package: 'org.a.b', width: 1080))), throwsConfig());
    });

    test('Conduit app window flags', () {
      final o = ScrcpyAppWindowOptions.conduitDefault('com.spotify.music');
      final title = ConduitWindowTitle.appWindow(name: 'Spotify', fallback: 'com.spotify.music');
      expect(args(AppWindowMode(o), serial: 'TESTSERIAL00001', title: title), [
        '--serial=TESTSERIAL00001',
        '--new-display', '--start-app=com.spotify.music', rd,
        '--keyboard=uhid', '--mouse=sdk', '--mouse-bind=++++:bhsn', '--display-ime-policy=local',
        '--window-title=Conduit · Spotify',
      ]);
      final a = args(AppWindowMode(o));
      expect(hasPrefix(a, '--new-display='), isFalse);
      expect(a, isNot(contains('--no-vd-system-decorations')));
      expect(a, isNot(contains('--no-audio')));
      expect(a, isNot(contains('--display-ime-policy=hide')));
    });

    test('rejects invalid mouse binds', () {
      for (final bad in ['', '++++:', '++b', '++++:bhsn:++++', 'xxxx', '++++ --no-control']) {
        final o = ScrcpyAppWindowOptions.conduitDefault('com.a.b').withMouseBind(bad);
        expect(() => args(AppWindowMode(o)), throwsConfig(const ScrcpyConfigError.invalidValue('mouseBind')), reason: bad);
      }
    });

    test('bridge app window keeps one keyboard', () {
      final a = bridged(AppWindowMode(ScrcpyAppWindowOptions.conduitDefault('com.spotify.music')));
      expect(a.where((s) => s.startsWith('--keyboard')), ['--keyboard=uhid']);
      expect(a, contains('--video-buffer=50'));
      expect(a, contains('--display-ime-policy=local'));
      expect(hasPrefix(a, '--audio-buffer'), isFalse);
    });

    test('rejects unsafe packages', () {
      for (final bad in ['', 'com', '+com.a.b', '?spotify', 'com.a.b --no-control', 'com.a;reboot', 'com..a', 'com.9a', '../etc']) {
        expect(() => args(AppWindowMode(ScrcpyAppWindowOptions(package: bad))), throwsConfig(const ScrcpyConfigError.invalidPackage()), reason: bad);
      }
    });
  });

  group('window titles', () {
    test('Conduit window titles', () {
      expect(ConduitWindowTitle.pcMode, 'Conduit · PC Mode');
      expect(ConduitWindowTitle.prefix, 'Conduit \u00B7 ');
      expect(ConduitWindowTitle.appWindow(name: 'Spotify', fallback: 'com.spotify.music'), 'Conduit · Spotify');
      expect(ConduitWindowTitle.appWindow(name: 'Google Maps', fallback: 'x.y'), 'Conduit · Google Maps');
      expect(ConduitWindowTitle.appWindow(name: '  Google\n\tMaps \u2028 Go\u00A0\u00A0Lite ', fallback: 'x.y'), 'Conduit · Google Maps Go Lite');
      expect(ConduitWindowTitle.appWindow(name: '\u202EWh\u200Bats\u0007App\u2066\uFEFF', fallback: 'x.y'), 'Conduit · WhatsApp');
      expect(ConduitWindowTitle.appWindow(name: 'Café Ünïcode 日本語 🎵', fallback: 'x.y'), 'Conduit · Café Ünïcode 日本語 🎵');
    });

    test('fallbacks', () {
      expect(ConduitWindowTitle.appWindow(name: '', fallback: 'com.android.settings'), 'Conduit · com.android.settings');
      expect(ConduitWindowTitle.appWindow(name: ' \n\u200B\u202E ', fallback: 'com.a.b'), 'Conduit · com.a.b');
      expect(ConduitWindowTitle.appWindow(name: '', fallback: '\u0000'), 'Conduit · App');
    });

    test('capped', () {
      expect(ConduitWindowTitle.appWindow(name: 'a' * 200, fallback: 'x.y'), 'Conduit · ${'a' * 64}…');
      const family = '👨‍👩‍👧‍👦';
      final emoji = ConduitWindowTitle.appWindow(name: family * 40, fallback: 'x.y');
      expect(emoji.endsWith('…'), isTrue);
      expect(emoji.runes.length, lessThanOrEqualTo(128));
      final body = emoji.substring(ConduitWindowTitle.prefix.length, emoji.length - 1);
      expect(body.replaceAll(family, ''), isEmpty);
      final built = args(AppWindowMode(ScrcpyAppWindowOptions.conduitDefault('com.a.b')), title: emoji);
      expect(built.last, '--window-title=$emoji');
    });

    test('share the prefix', () {
      final rule = RegExp('^Conduit · ');
      for (final t in [
        ConduitWindowTitle.pcMode,
        ConduitWindowTitle.appWindow(name: 'Settings', fallback: 'com.android.settings'),
        ConduitWindowTitle.appWindow(name: '', fallback: 'com.a.b'),
      ]) {
        expect(rule.hasMatch(t), isTrue, reason: t);
      }
    });

    test('window title is sanitized', () {
      final a = args(const ScreenMode(ScrcpyScreenOptions()), title: 'Phone\n\u0007${'x' * 300}');
      expect(a.last.startsWith('--window-title=Phonexx'), isTrue);
      expect(a.last.length, '--window-title='.length + 128);
    });
  });

  group('Wi-Fi bridge tuning', () {
    test('untouched Balanced becomes the Wi-Fi picture plus bridge flags', () {
      expect(bridged(ScreenMode(ScrcpyScreenOptions.preset(ScrcpyQualityPreset.balanced))), [
        '--serial=127.0.0.1:51234',
        '--max-size=1600', '--max-fps=60', '--video-bit-rate=6000000', '--video-codec=h264',
        rd,
        '--keyboard=uhid', '--video-buffer=50', '--audio-buffer=80',
        '--window-title=Phone',
      ]);
    });

    test('a chosen preset is kept', () {
      final sharp = bridged(ScreenMode(ScrcpyScreenOptions.preset(ScrcpyQualityPreset.sharp)));
      expect(sharp, contains('--video-codec=h265'));
      expect(sharp, contains('--video-bit-rate=16000000'));
      final custom = ScrcpyScreenOptions.preset(ScrcpyQualityPreset.balanced).copyWith(bitRate: 12000000);
      expect(bridged(ScreenMode(custom)), contains('--video-bit-rate=12000000'));
    });

    test('no audio, no audio buffer', () {
      final a = bridged(ScreenMode(ScrcpyScreenOptions.preset(ScrcpyQualityPreset.balanced).copyWith(audioEnabled: false)));
      expect(a, contains('--no-audio'));
      expect(hasPrefix(a, '--audio-buffer'), isFalse);
    });

    test('PC Mode has exactly one video buffer', () {
      final a = bridged(const DesktopMode(ScrcpyDesktopOptions()));
      expect(a.where((s) => s.startsWith('--video-buffer')), ['--video-buffer=100']);
      expect(a, contains('--keyboard=uhid'));
      expect(a, contains('--audio-buffer=80'));
    });

    test('PC Mode keeps one keyboard and caps the bit rate', () {
      final a = bridged(const DesktopMode(ScrcpyDesktopOptions(codec: ScrcpyVideoCodec.h265, bitRate: 16000000, keyboard: ScrcpyKeyboardMode.uhid)));
      expect(a.where((s) => s.startsWith('--keyboard')), ['--keyboard=uhid']);
      expect(a, contains('--video-bit-rate=8000000'));
      expect(a, contains('--video-codec=h265'));
      expect(bridged(const DesktopMode(ScrcpyDesktopOptions(bitRate: 4000000))), contains('--video-bit-rate=4000000'));
    });

    test('app window gets keyboard but no audio buffer', () {
      final a = bridged(const AppWindowMode(ScrcpyAppWindowOptions(package: 'com.spotify.music')));
      expect(a, contains('--keyboard=uhid'));
      expect(a, contains('--video-buffer=50'));
      expect(hasPrefix(a, '--audio-buffer'), isFalse);
    });

    test('camera has no keyboard', () {
      final a = bridged(const CameraMode(ScrcpyCameraOptions()));
      expect(hasPrefix(a, '--keyboard'), isFalse);
      expect(a, contains('--video-buffer=50'));
    });

    test('USB has no tuning', () {
      final a = args(ScreenMode(ScrcpyScreenOptions.preset(ScrcpyQualityPreset.balanced)));
      expect(a.any((s) => s.startsWith('--keyboard') || s.startsWith('--audio-buffer') || s.startsWith('--video-buffer')), isFalse);
    });

    test('tuning buffers are validated', () {
      expect(
          () => ScrcpyCommandBuilder.arguments(ScrcpyConfig(
              mode: ScreenMode(ScrcpyScreenOptions.preset(ScrcpyQualityPreset.balanced)), wifiTuning: const ScrcpyWifiTuning(videoBufferMs: 5000))),
          throwsConfig());
      expect(
          () => ScrcpyCommandBuilder.arguments(ScrcpyConfig(
              mode: ScreenMode(ScrcpyScreenOptions.preset(ScrcpyQualityPreset.balanced)), wifiTuning: const ScrcpyWifiTuning(audioBufferMs: -1))),
          throwsConfig());
    });

    test('bridge serial is accepted', () {
      expect(ScrcpyCommandBuilder.isValidSerial('127.0.0.1:51234'), isTrue);
    });
  });
}
