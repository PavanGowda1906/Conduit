import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/bridge/fake_conduit_api.dart';
import 'package:conduit_windows/features/mirror/mirror_page.dart';
import 'package:conduit_windows/features/settings/sections/mirror_section.dart';
import 'package:conduit_windows/features/settings/settings_page.dart';
import 'package:conduit_windows/features/settings/settings_widgets.dart';
import 'package:conduit_windows/shell/conduit_shell.dart';
import 'package:conduit_windows/ui/pixel/controls.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter_test/flutter_test.dart';

import '../../support/harness.dart';
import 'mirror_harness.dart';

Future<void> toggle(WidgetTester t, String title) async {
  final f = find.descendant(of: find.ancestor(of: find.text(title), matching: find.byType(SettingsSwitchRow)), matching: find.byType(PixelSwitch));
  await t.ensureVisible(f);
  await t.pump();
  await t.tap(f);
  await settle(t);
}

String? message(AppHarness h) => h.env.messages.current?.text;

void main() {
  group('mirror', () {
    testWidgets('start with recording, running, stop recording keeps the session, stop ends it', (t) async {
      final h = await pumpMirror(t, FakeConduitApi());
      expect(find.text('scrcpy 5.0.1 · bundled copy verified'), findsOneWidget);
      await toggle(t, 'Record while mirroring');
      await tapText(t, 'Start and record');
      expect(h.api.calls, contains('startMirror'));
      expect(h.env.mirror.value!.phase, MirrorPhase.starting);
      await advance(t, h.api, const Duration(milliseconds: 800));
      expect(h.env.mirror.value!.phase, MirrorPhase.running);
      expect(find.text('Recording'), findsWidgets);
      await tapText(t, 'Stop recording');
      expect(h.api.calls, contains('stopRecording'));
      expect(message(h), startsWith('Recording saved: Recording mirror-'));
      expect(message(h), endsWith('in the Conduit folder'));
      expect(find.textContaining(r'C:\'), findsNothing);
      expect(h.env.mirror.value!.phase, MirrorPhase.running);
      await tapText(t, 'Stop mirroring');
      expect(h.env.mirror.value!.phase, MirrorPhase.idle);
      expect(find.text('Start and record'), findsOneWidget);
    });

    testWidgets('stopping a recording session finalises the file first', (t) async {
      final h = await pumpMirror(t, FakeConduitApi(scenario: 'mirrorRunning'));
      expect(find.textContaining('window named “Demo Phone”'), findsOneWidget);
      await tapText(t, 'Stop mirroring');
      final c = h.api.calls;
      expect(c.indexOf('stopRecording'), lessThan(c.indexOf('stopMirror')));
      expect(find.textContaining('Recording saved: Recording mirror-1.mp4'), findsWidgets);
    });

    testWidgets('a quality preset saves size, bitrate and frame rate to settings', (t) async {
      final h = await pumpMirror(t, FakeConduitApi());
      await tapText(t, 'Sharp');
      final o = (await h.api.getSettings()).mirror.options;
      expect((o.maxSize, o.bitrate, o.maxFps), (1920, 16000000, 60));
    });

    testWidgets('a start failure shows the plain copy', (t) async {
      final h = await pumpMirror(t, FakeConduitApi());
      h.api.failNext('startMirror', FailureCode.adbUnauthorized);
      await tapText(t, 'Start mirroring');
      expect(message(h), 'USB debugging is not allowed yet');
    });
  });

  group('camera', () {
    testWidgets('picker, start and stop', (t) async {
      final h = await pumpMirror(t, FakeConduitApi());
      await openTab(t, MirrorSection.camera);
      expect(h.api.calls, contains('cameraOptions'));
      expect(find.text('Back camera'), findsOneWidget);
      await tapText(t, 'Front camera');
      await tapText(t, 'Start camera');
      await advance(t, h.api, const Duration(milliseconds: 800));
      expect(h.env.camera.value!.phase, MirrorPhase.running);
      expect(find.text('Camera · On'), findsOneWidget);
      await tapText(t, 'Stop camera');
      expect(h.api.calls, contains('stopCamera'));
      expect(h.env.camera.value!.phase, MirrorPhase.idle);
    });

    testWidgets('recording ends through stopRecording and shows only the file and folder name', (t) async {
      final h = await pumpMirror(t, FakeConduitApi());
      await openTab(t, MirrorSection.camera);
      await toggle(t, 'Record');
      await tapText(t, 'Start and record');
      await advance(t, h.api, const Duration(milliseconds: 800));
      await tapText(t, 'Stop and save');
      expect(h.api.calls, contains('stopRecording'));
      expect(h.api.calls, isNot(contains('stopCamera')));
      expect(h.env.camera.value!.phase, MirrorPhase.idle);
      expect(find.textContaining('Recording saved: Recording camera-'), findsWidgets);
      expect(find.textContaining(r'C:\'), findsNothing);
    });

    testWidgets('the webcam row says why it is off on this PC', (t) async {
      await pumpMirror(t, FakeConduitApi());
      await openTab(t, MirrorSection.camera);
      expect(find.textContaining('A virtual webcam needs Windows 11'), findsOneWidget);
    });
  });

  group('wireless and ADB bridge', () {
    testWidgets('needs the cable: explains, and arming without it says to plug in', (t) async {
      final h = await pumpMirror(t, SeededFake(scenario: 'wirelessNeedsCable', wireless: const WirelessScrcpyStatus(state: WirelessScrcpyState.needsCable, detailCode: 'armNeedsUsbOnce')));
      expect(find.text('Needs the cable once'), findsOneWidget);
      expect(find.textContaining('Plug the phone in with a USB cable once'), findsOneWidget);
      expect(find.textContaining('port 5555'), findsOneWidget);
      await tapText(t, 'Turn on wireless mirroring');
      expect(h.api.calls, contains('armWirelessAdb'));
      expect(message(h), 'Plug the phone in with a USB cable first');
    });

    testWidgets('ADB bridge toggles and shows its 127.0.0.1 address', (t) async {
      final h = await pumpMirror(t, FakeConduitApi());
      expect(find.textContaining('127.0.0.1 only'), findsOneWidget);
      await toggle(t, 'Let adb tools on this PC reach the phone');
      expect(h.api.calls, contains('setAdbBridgeEnabled'));
      expect(find.text('adb connect 127.0.0.1:45037'), findsOneWidget);
      await toggle(t, 'Let adb tools on this PC reach the phone');
      expect(find.textContaining('adb connect'), findsNothing);
    });
  });

  group('PC Mode', () {
    testWidgets('start, running, stop', (t) async {
      final h = await pumpMirror(t, FakeConduitApi());
      await openTab(t, MirrorSection.pcMode);
      await toggle(t, 'Match the monitor');
      expect(find.text('1920×1080'), findsOneWidget);
      await tapText(t, 'Start PC Mode');
      expect(h.api.calls, contains('startPcMode'));
      await advance(t, h.api, const Duration(seconds: 2));
      expect(h.env.pcMode.value!.phase, MirrorPhase.running);
      expect(find.text('PC Mode · On'), findsOneWidget);
      await tapText(t, 'Stop PC Mode');
      expect(h.env.pcMode.value!.active, isFalse);
    });

    testWidgets('app windows: focus, close and open', (t) async {
      final h = await pumpMirror(t, SeededFake(scenario: 'pcModeRunning', windows: pcModeWindows));
      await openTab(t, MirrorSection.pcMode);
      expect(find.text('Notes'), findsOneWidget);
      expect(find.byKey(const ValueKey('focus-win-1')), findsNothing);
      await t.tap(find.byKey(const ValueKey('focus-win-2')));
      await settle(t);
      expect(h.api.calls, contains('focusAppWindow'));
      expect(find.byKey(const ValueKey('focus-win-1')), findsOneWidget);
      await t.tap(find.byKey(const ValueKey('close-win-1')));
      await settle(t);
      expect(h.api.calls, contains('closeAppWindow'));
      expect(find.text('Notes'), findsOneWidget); // now offered in "Open an app"
      expect(find.byKey(const ValueKey('close-win-1')), findsNothing);
      await tapText(t, 'Messages');
      expect(h.api.calls, contains('openAppWindow'));
    });

    testWidgets('level sliders send the new level', (t) async {
      final h = await pumpMirror(t, FakeConduitApi(scenario: 'pcModeRunning'));
      await openTab(t, MirrorSection.pcMode);
      final s = find.byType(PixelSlider).first;
      await t.ensureVisible(s);
      await t.pump();
      await t.tap(s);
      await settle(t);
      expect(h.api.calls, contains('setMediaVolume'));
      expect(h.env.deviceLevels.value!.mediaVolume, inInclusiveRange(45, 55));
    });

    testWidgets('unavailable levels are disabled with a reason', (t) async {
      final h = await pumpMirror(t, SeededFake(scenario: 'pcModeRunning', levels: const DeviceLevels(mediaVolume: 60, brightness: 40, levelsAvailable: true, volumeAvailable: false, brightnessAvailable: false)));
      await openTab(t, MirrorSection.pcMode);
      expect(find.text('This phone does not let apps change the media volume.'), findsOneWidget);
      expect(find.textContaining('Modify system settings'), findsOneWidget);
      final s = find.byType(PixelSlider).first;
      await t.ensureVisible(s);
      await t.pump();
      await t.tap(s, warnIfMissed: false);
      await settle(t);
      expect(h.api.calls, isNot(contains('setMediaVolume')));
    });

    testWidgets('Game Mode is explained and cannot send keys yet', (t) async {
      await pumpMirror(t, FakeConduitApi());
      await openTab(t, MirrorSection.pcMode);
      expect(find.textContaining('arrives with the PC Mode host'), findsOneWidget);
    });
  });

  group('Remote PC', () {
    testWidgets('never starts without consent; active bar on every tab; one-click stop; asks again', (t) async {
      final h = await pumpMirror(t, FakeConduitApi());
      await openTab(t, MirrorSection.remotePc);
      expect(find.text('Sound stays on this PC.'), findsNothing);
      await tapText(t, 'Start Remote PC…');
      expect(find.text('Let your phone control this PC?'), findsOneWidget);
      expect(find.text('Sound stays on this PC.'), findsOneWidget);
      expect(find.textContaining('UAC'), findsWidgets);
      expect(h.api.calls, isNot(contains('startRemotePc')));
      await tapText(t, 'Cancel');
      expect(h.api.calls, isNot(contains('startRemotePc')));
      await tapText(t, 'Start Remote PC…');
      await tapText(t, 'Allow and start');
      expect(h.api.calls, contains('startRemotePc'));
      await advance(t, h.api, const Duration(seconds: 1));
      expect(find.text('Remote PC is on'), findsOneWidget);
      await openTab(t, MirrorSection.mirror);
      expect(find.text('Remote PC is on'), findsOneWidget);
      await tapText(t, 'Stop Remote PC');
      expect(h.api.calls, contains('stopRemotePc'));
      expect(find.text('Remote PC is on'), findsNothing);
      await openTab(t, MirrorSection.remotePc);
      final starts = h.api.calls.where((c) => c == 'startRemotePc').length;
      await tapText(t, 'Start Remote PC…');
      expect(find.text('Let your phone control this PC?'), findsOneWidget);
      expect(h.api.calls.where((c) => c == 'startRemotePc').length, starts);
    });

    testWidgets('a request from the phone shows the consent card; Decline stops it', (t) async {
      final h = await pumpMirror(t, FakeConduitApi(scenario: 'remotePcConsent'));
      await openTab(t, MirrorSection.remotePc);
      expect(find.text('Your phone asks to control this PC'), findsOneWidget);
      expect(find.text('Monitor 2'), findsOneWidget);
      await tapText(t, 'Decline');
      expect(h.api.calls, contains('stopRemotePc'));
      expect(h.api.calls, isNot(contains('startRemotePc')));
    });
  });

  group('settings and states', () {
    testWidgets('engine picker is hidden when this PC has no built-in engine', (t) async {
      final h = await pumpMirror(t, FakeConduitApi(), open: false);
      h.shell(t).openSettings(SettingsSectionId.mirror);
      await settle(t);
      expect(find.byType(MirrorSettingsSection), findsOneWidget);
      expect(find.text('Mirroring engine: scrcpy'), findsOneWidget);
      expect(find.text('Built-in'), findsNothing);
    });

    testWidgets('engine picker shows and saves when capable; defaults save', (t) async {
      const caps = HostCapabilities(windowsMajor: 10, windowsBuild: 26100, isWindows11: true, nativeMirrorAvailable: true);
      final h = await pumpMirror(t, SeededFake(caps: caps), open: false);
      h.shell(t).openSettings(SettingsSectionId.mirror);
      await settle(t);
      await tapText(t, 'Built-in');
      expect((await h.api.getSettings()).mirror.engine, MirrorEngine.native);
      await tapText(t, '60 fps');
      expect((await h.api.getSettings()).mirror.options.maxFps, 60);
      await toggle(t, 'Keep this PC awake');
      expect((await h.api.getSettings()).mirror.keepAwake, isFalse);
      await toggle(t, 'Mirror over Wi-Fi');
      expect((await h.api.getSettings()).connection.wirelessScrcpyEnabled, isFalse);
    });

    testWidgets('offline says so and offers Connect', (t) async {
      await pumpMirror(t, FakeConduitApi(scenario: 'pairedOffline'));
      expect(find.text('Phone not connected'), findsOneWidget);
      expect(find.text('Connect'), findsOneWidget);
      expect(find.text('Start mirroring'), findsNothing);
    });
  });

  group('goldens', () {
    for (final (look, name) in [(AppLook.pixel, 'pixel'), (AppLook.liquidGlass, 'glass')]) {
      for (final (scenario, tab) in [('demo', MirrorSection.mirror), ('mirrorRunning', MirrorSection.mirror), ('pcModeRunning', MirrorSection.pcMode)]) {
        testWidgets('$scenario, $name', (t) async {
          final h = await pumpMirror(t, SeededFake(scenario: scenario, windows: scenario == 'pcModeRunning' ? pcModeWindows : null));
          await h.api.updateSettings(SettingsPatch(appearance: AppearanceSettingsPatch(look: look)));
          await settle(t);
          await openTab(t, tab);
          await expectLater(find.byType(ConduitShell), matchesGoldenFile('goldens/mirror_${scenario}_$name.png'));
        });
      }
    }
  });
}
