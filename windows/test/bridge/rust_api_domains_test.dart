// RustConduitApi's alerts, clipboard, media, files, apps, sharing and search, on the stand-in bindings.

import 'dart:async';
import 'dart:io';
import 'dart:typed_data';

import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/bridge/rust_conduit_api.dart';
import 'package:conduit_windows/src/rust/api/apps.dart' as apps;
import 'package:conduit_windows/src/rust/api/client.dart' as client;
import 'package:conduit_windows/src/rust/api/device.dart' as device;
import 'package:conduit_windows/src/rust/api/discovery.dart' as discovery;
import 'package:conduit_windows/src/rust/api/files.dart' as files;
import 'package:conduit_windows/src/rust/api/incoming.dart' as incoming;
import 'package:conduit_windows/src/rust/api/adb_bridge.dart' as bridge;
import 'package:conduit_windows/src/rust/api/mirror.dart' as mirror;
import 'package:conduit_windows/src/rust/api/pc_mode.dart' as pcm;
import 'package:conduit_windows/src/rust/api/notifications.dart' as rn;
import 'package:conduit_windows/src/rust/api/pc_clipboard.dart' as pc;
import 'package:conduit_windows/src/rust/api/platform.dart' as platform;
import 'package:conduit_windows/src/rust/api/remote_pc.dart' as remote;
import 'package:conduit_windows/src/rust/api/shell.dart' as shell;
import 'package:conduit_windows/src/rust/api/types.dart' as rust;
import 'package:flutter_test/flutter_test.dart';

import '../support/rust_stand_in.dart';

Matcher _fails(FailureCode c) => throwsA(isA<ConduitFailure>().having((f) => f.code, 'code', c));

rn.Notif _notif(String key, {String package = 'com.chat', bool ongoing = false, bool silent = false, bool call = false, bool redacted = false, String? otp, int at = 1}) => rn.Notif(
      key: key,
      package: package,
      appLabel: 'Chat',
      postTimeMs: at,
      isOngoing: ongoing,
      isSilent: silent,
      isCall: call,
      isSensitive: redacted,
      redacted: redacted,
      title: redacted ? '' : 'Title',
      text: redacted ? '' : 'Text',
      otp: otp,
      actions: const [],
    );

rn.NotifEvent _synced(List<rn.Notif> items, {bool bound = true}) => rn.NotifEvent(kind: rn.NotifEventKind.synced, key: '', listenerBound: bound, items: items, staleSyncFailed: false);

device.Media _media({String package = 'com.music', String title = 'Song', Uint8List? art}) =>
    device.Media(available: true, package: package, title: title, artist: '', album: '', isPlaying: true, canNext: true, canPrev: false, artworkJpeg: art);

void main() {
  late RustStandIn lib;
  var now = DateTime.utc(2027);

  setUp(() {
    now = DateTime.utc(2027);
    lib = RustStandIn.install()..phones = [const rust.SavedPhone(id: 'peer', name: 'Phone', inUse: true)];
  });

  Future<void> state(rust.TunnelState s) async {
    lib.session.add(client.SessionInfo(state: s, route: rust.Route(kind: s == rust.TunnelState.active ? rust.RouteKind.wifi : rust.RouteKind.disconnected, port: 0), epoch: 1));
    await pumpEventQueue();
  }

  Future<RustConduitApi> start({bool online = true}) async {
    final api = RustConduitApi.loaded(now: () => now);
    addTearDown(api.dispose);
    await api.initialize();
    await pumpEventQueue();
    if (online) await state(rust.TunnelState.active);
    return api;
  }

  group('the native shell', () {
    const spec = OverlaySpec(overlayId: 'alert:a', kind: OverlayKind.alert, variant: OverlayVariant.toast, title: 'Title', autoDismissAfter: Duration(seconds: 6));

    test('pop-ups keep their order, report clicks, and go with the phone', () async {
      final api = await start(online: false);
      final clicks = <OverlayAction>[];
      api.overlayActions.listen(clicks.add);
      await expectLater(api.updateOverlay(spec), _fails(FailureCode.notFound));
      unawaited(api.showOverlay(spec));
      await api.dismissOverlay('alert:a');
      expect(lib.cards, isEmpty, reason: 'dismissed while it was still being shown');
      await api.showOverlay(spec);
      await api.updateOverlay(spec);
      expect((lib.cards['alert:a']!.timeoutMs, lib.cards['alert:a']!.title), (6000, 'Title'));
      lib.signal(shell.ShellSignalKind.overlay, text: 'alert:a', action: 'dismiss');
      await pumpEventQueue();
      expect(clicks.single.actionId, 'dismiss');
      await api.forgetPhone('peer');
      await pumpEventQueue();
      expect(lib.cards, isEmpty);
    });

    test('hotkeys, tray and "Start with Windows"', () async {
      final api = await start(online: false);
      expect((await api.capabilities()).systemToastAvailable, isTrue);
      const config = ShellConfig(
        hotkeys: [HotkeyBinding(actionId: 'taken', chord: 'Win+L'), HotkeyBinding(actionId: 'search', chord: 'Ctrl+Alt+K'), HotkeyBinding(actionId: 'off', chord: 'Ctrl+Alt+O', enabled: false)],
        startOnLogin: true,
      );
      await api.configureShell(config);
      await api.configureShell(config);
      final info = await api.shellInfo();
      expect((info.trayAvailable, info.failedHotkeys.single, info.registeredChords.single, info.startupEnabled), (true, 'taken', 'Ctrl+Alt+K', true));
      expect(lib.startupWrites, 1, reason: 'not at every change of the connection');

      final events = <ShellEvent>[];
      api.shellEvents.listen(events.add);
      lib
        ..signal(shell.ShellSignalKind.menu, text: 'quit')
        ..signal(shell.ShellSignalKind.trayClick)
        ..signal(shell.ShellSignalKind.hotkey, text: 'search')
        ..signal(shell.ShellSignalKind.launch, args: ['--open=files'])
        ..signal(shell.ShellSignalKind.link, text: 'conduit://open/alerts');
      await pumpEventQueue();
      expect(events, [
        const TrayCommandEvent('quit'), const TrayClickedEvent(TrayButton.left), const HotkeyEvent('search'), //
        const SecondInstanceEvent(['--open=files']), DeepLinkEvent(Uri.parse('conduit://open/alerts')),
      ]);
    });

    test('power and Focus; waking up looks for the phone at once', () async {
      final api = await start(online: false);
      expect(((await api.powerSnapshot()).batteryPercent, (await api.focusSnapshot()).mode), (80, FocusMode.normal));
      shell.PowerInfo p(bool asleep) => shell.PowerInfo(suspended: asleep, onBattery: false, keptAwake: false);
      lib
        ..signal(shell.ShellSignalKind.focus, focus: shell.FocusKind.quiet)
        ..signal(shell.ShellSignalKind.power, power: p(true));
      await pumpEventQueue();
      expect((await api.focusSnapshot()).mode, FocusMode.quietHours);
      expect(lib.calls, isNot(contains('probe')));
      lib.signal(shell.ShellSignalKind.power, power: p(false));
      await pumpEventQueue();
      expect(lib.calls.where((c) => c == 'probe'), hasLength(1));
    });

    test('Windows shows what plays only when the user turned that on', () async {
      final api = await start();
      lib.telemetry.add(device.TelemetryEvent(kind: device.TelemetryKind.media, isRinging: false, media: _media()));
      await pumpEventQueue();
      expect(lib.calls, isNot(contains('shellNowPlaying')));
      await api.updateSettings(const SettingsPatch(shell: ShellSettingsPatch(mediaControls: true)));
      await pumpEventQueue();
      expect((lib.shownMedia?.title, lib.shownMedia?.playing), ('Song', true));
      lib.signal(shell.ShellSignalKind.mediaPause);
      await pumpEventQueue();
      expect(lib.calls, contains('media pause'));
      await api.updateSettings(const SettingsPatch(shell: ShellSettingsPatch(mediaControls: false)));
      await pumpEventQueue();
      expect(lib.shownMedia, isNull);
    });

    test('without it: no tray, no toast, and the app still starts', () async {
      lib.shellWorks = false;
      final api = await start(online: false);
      expect(((await api.capabilities()).smtcAvailable, (await api.shellInfo()).trayAvailable), (false, false));
      await expectLater(api.showOverlay(spec), _fails(FailureCode.hostUnavailable));
      await expectLater(api.requestGenericSystemToast(GenericToastKind.call), _fails(FailureCode.hostUnavailable));
      await api.dispose();
      expect(lib.calls, contains('shellStop'));
    });
  });

  group('mirror', () {
    const request = MirrorRequest(phoneId: 'peer', options: MirrorOptions(maxSize: 1280, screenOff: true));

    test('one window: starting, running, closed by the user', () async {
      final api = await start();
      final phases = <MirrorPhase>[];
      api.mirror.listen((s) => phases.add(s.phase));
      final first = await api.startMirror(request);
      final again = await api.startMirror(request);
      expect((first.phase, again.sessionId, lib.windows.length), (MirrorPhase.starting, first.sessionId, 1));
      final (spec, events) = lib.windows.values.single;
      expect((spec.camera, spec.maxSize, spec.screenOff, spec.title, spec.recordAs), (false, 1280, true, 'Phone', null));
      events.add(const mirror.MirrorEvent(shown: true));
      await pumpEventQueue();
      expect((await api.mirrorSnapshot()).phase, MirrorPhase.running);
      await lib.endWindow(first.sessionId!, mirror.MirrorEnd.closed);
      await pumpEventQueue();
      expect(phases, [MirrorPhase.starting, MirrorPhase.running, MirrorPhase.idle]);
      expect((await api.cameraSnapshot()).phase, MirrorPhase.idle);
    });

    test('why it ended is a code; a stop the user asked for is no failure', () async {
      final api = await start();
      for (final (end, code) in [(mirror.MirrorEnd.phoneGone, FailureCode.phoneOffline), (mirror.MirrorEnd.notAllowed, FailureCode.permissionDenied), (mirror.MirrorEnd.cameraBusy, FailureCode.conflict)]) {
        final s = await api.startCamera(const MirrorRequest(phoneId: 'peer', mode: MirrorMode.camera, cameraFacing: CameraFacing.front));
        expect(lib.windows.values.single.$1.cameraFace, mirror.CameraFace.front);
        await lib.endWindow(s.sessionId!, end);
        await pumpEventQueue();
        final now = await api.cameraSnapshot();
        expect((now.phase, now.lastError), (MirrorPhase.error, code));
      }
      await api.startMirror(request);
      await api.stopMirror();
      expect(((await api.mirrorSnapshot()).phase, (await api.mirrorSnapshot()).lastError), (MirrorPhase.idle, null));
    });

    test('a recording is complete when its window is closed', () async {
      final api = await start();
      final s = await api.startMirror(const MirrorRequest(phoneId: 'peer', record: true));
      lib.windows.values.single.$2.add(const mirror.MirrorEvent(shown: true));
      await pumpEventQueue();
      expect((await api.mirrorSnapshot()).recordElapsed, Duration.zero);
      expect(await api.stopRecording('other'), isNull);
      expect(await api.stopRecording(s.sessionId!), allOf(startsWith('Phone 20'), endsWith('.mp4')));
      expect((await api.mirrorSnapshot()).phase, MirrorPhase.idle);
      expect(await api.stopRecording(s.sessionId!), isNull);
    });

    test('a damaged scrcpy never runs, and only for the phone in use', () async {
      final api = await start();
      await expectLater(api.startMirror(const MirrorRequest(phoneId: 'other')), _fails(FailureCode.invalidArgument));
      lib.scrcpyGenuine = false;
      await expectLater(api.startMirror(request), _fails(FailureCode.hostUnavailable));
      expect(lib.windows, isEmpty);
    });

    test('cameras are named and asked for once', () async {
      final api = await start();
      lib.cameras = const [mirror.PhoneCamera(id: '0', face: mirror.CameraFace.back), mirror.PhoneCamera(id: '1', face: mirror.CameraFace.front), mirror.PhoneCamera(id: '2', face: mirror.CameraFace.back)];
      expect([for (final c in await api.cameraOptions('peer')) c.label], ['Back camera', 'Front camera', 'Back camera 2']);
      await api.cameraOptions('peer');
      expect(lib.calls.where((c) => c == 'phoneCameras'), hasLength(1));
    });

    test('forgetting the phone and quitting close the windows', () async {
      final api = await start();
      await api.startMirror(request);
      await api.forgetPhone('peer');
      await pumpEventQueue();
      expect(lib.calls, contains('mirrorStop'));
      await api.dispose();
      expect(lib.calls, contains('mirrorStopAll'));
    });
  });

  group('PC Mode', () {
    const request = PcModeRequest(phoneId: 'peer', monitorIndex: 1, matchMonitorResolution: true, customWidth: 1280, customHeight: 720, keepAwake: true);

    test('starts, lists the windows on it, and ends with the phone as it was', () async {
      final api = await start();
      final states = <MirrorPhase>[];
      api.pcMode.listen((s) => states.add(s.phase));
      expect((await api.startPcMode(request)).phase, MirrorPhase.starting);
      await api.startPcMode(request);
      expect((lib.pcSpec!.monitor, lib.pcSpec!.width, lib.pcSpec!.title), (1, null, 'PC Mode - Phone'), reason: "the monitor's own size");
      lib.pcEvents!.add(const pcm.PcModeEvent(display: 7));
      await pumpEventQueue();
      expect(((await api.pcModeSnapshot()).virtualDisplayId, lib.calls.contains('keepAwake true')), (7, true));
      await api.openAppWindow('com.chat');
      expect((lib.calls.last, lib.windows.length), ('pcOpen com.chat', 0));
      lib.pcEvents!.add(const pcm.PcModeEvent(windows: [pcm.PhoneWindow(id: 31, package: 'com.chat', left: 1, top: 2, width: 3, height: 4, inFront: true)]));
      await pumpEventQueue();
      final w = (await api.appWindowsSnapshot()).single;
      expect((w.windowId, w.packageName, w.isFocused, w.displayId, (await api.pcModeSnapshot()).windowCount), ('task-31', 'com.chat', true, 7, 1));
      await api.focusAppWindow(w.windowId);
      await api.closeAppWindow(w.windowId);
      expect(lib.calls, containsAllInOrder(['pcFocus 31', 'pcClose 31']));
      await api.stopPcMode();
      await pumpEventQueue();
      expect(((await api.appWindowsSnapshot()).length, (await api.pcModeSnapshot()).active), (0, false));
      expect(states, [MirrorPhase.starting, MirrorPhase.running, MirrorPhase.running, MirrorPhase.stopping, MirrorPhase.idle]);
      expect(lib.calls, containsAllInOrder(['keepAwake true', 'keepAwake false', 'pcModeStop']));
    });

    test('a failed start says why and can be tried again', () async {
      final api = await start();
      await api.startPcMode(request);
      lib.pcEvents!.add(pcm.PcModeEvent(error: bridgeError(rust.ErrorKind.needsUsb)));
      await pumpEventQueue();
      final s = await api.pcModeSnapshot();
      expect((s.active, s.phase, s.lastError), (false, MirrorPhase.error, FailureCode.usbRequired));
      expect((await api.startPcMode(request)).phase, MirrorPhase.starting);
    });

    test('without it each app has a window of its own', () async {
      final api = await start();
      await expectLater(api.openAppWindow('com.chat; reboot'), _fails(FailureCode.invalidArgument));
      await api.openAppWindow('com.chat');
      await api.openAppWindow('com.notes');
      expect([for (final w in lib.windows.values) w.$1.app], ['com.chat', 'com.notes']);
      await api.openAppWindow('com.chat');
      expect((lib.windows.length, lib.calls.last), (2, 'focus'), reason: 'the same window again');
      final list = await api.appWindowsSnapshot();
      await api.focusAppWindow(list[1].windowId);
      expect([for (final w in await api.appWindowsSnapshot()) w.isFocused], [false, true]);
      await api.closeAppWindow(list[0].windowId);
      await pumpEventQueue();
      expect([for (final w in await api.appWindowsSnapshot()) w.packageName], ['com.notes']);
      await expectLater(api.focusAppWindow('gone'), _fails(FailureCode.notFound));
    });

    test('levels are the phone\'s, or said to be missing', () async {
      final api = await start();
      expect((await api.deviceLevelsSnapshot()).levelsAvailable, isFalse);
      lib.levels = const pcm.PhoneLevels(volume: 47, volumeSteps: 15);
      final l = await api.deviceLevelsSnapshot();
      expect((l.mediaVolume, l.volumeAvailable, l.brightnessAvailable), (47, true, false));
      await api.setMediaVolume(60);
      expect((await api.deviceLevelsSnapshot()).mediaVolume, 60);
      await expectLater(api.setMediaVolume(101), _fails(FailureCode.invalidArgument));
      await expectLater(api.setBrightness(10), throwsA(isA<ConduitFailure>()));
    });
  });

  group('only on Windows', () {
    test('the Hello lock is turned on, used and turned off only after a yes', () async {
      final api = await start();
      lib.helloAnswer = false;
      await expectLater(api.setVaultLockEnabled(true), _fails(FailureCode.cancelled));
      expect((await api.vaultStatus()).lockEnabled, isFalse);
      lib.helloAnswer = true;
      expect(await api.verifyHello('x'), isTrue);
      await api.setVaultLockEnabled(true);
      expect((lib.calls.where((c) => c == 'hello').length, (await api.vaultStatus()).lockEnabled), (2, true), reason: 'one yes, one action');

      lib.helloAnswer = false;
      await expectLater(api.forgetPhone('peer'), _fails(FailureCode.cancelled));
      expect((await api.phoneRoster()).phones, isNotEmpty);
      await expectLater(api.setVaultLockEnabled(false), _fails(FailureCode.cancelled));
      await expectLater(api.updateSettings(const SettingsPatch(advanced: AdvancedSettingsPatch(vaultLockEnabled: false))), _fails(FailureCode.permissionDenied));
      await api.resetSettings();
      expect((await api.vaultStatus()).lockEnabled, isTrue);

      lib.helloAnswer = null;
      await expectLater(api.verifyHello('x'), _fails(FailureCode.hostUnavailable));
      lib.hello = platform.HelloState.notSetUp;
      await api.setVaultLockEnabled(false);
      expect((await api.vaultStatus()).lockEnabled, isFalse, reason: 'without a PIN the lock could never be opened');
    });

    test('files of Explorer wait for a yes, and folders are refused', () async {
      final api = await start();
      final dir = Directory.systemTemp.createTempSync('conduit_send_to');
      addTearDown(() => dir.deleteSync(recursive: true));
      final file = File('${dir.path}\\a b.txt')..writeAsStringSync('x');
      // Before anybody listens: Conduit was started for it.
      lib.signal(shell.ShellSignalKind.files, args: [file.path]);
      await pumpEventQueue();
      final got = <IncomingShellFiles>[];
      final sub = api.incomingShellFiles.listen(got.add);
      addTearDown(sub.cancel);
      await pumpEventQueue();
      expect((got.single.paths.single, (await api.transferHistory()).length), (file.path, 0));
      await api.respondToIncomingShellFiles(got.single.id, true);
      expect((await api.transferHistory()).length, 1);
      await expectLater(api.respondToIncomingShellFiles(got.single.id, true), _fails(FailureCode.notFound));

      lib.signal(shell.ShellSignalKind.files, args: [file.path, dir.path]);
      await pumpEventQueue();
      await expectLater(api.respondToIncomingShellFiles(got.last.id, true), _fails(FailureCode.invalidArgument));
      expect((await api.transferHistory()).length, 1, reason: 'all or nothing');
      await api.respondToIncomingShellFiles(got.last.id, false);
    });

    test('Send to, jump list and badge follow their switches', () async {
      final api = await start();
      const config = ShellConfig(jumpListTasks: [JumpListTask(id: 'open.home', label: 'Open')], overlayIconState: OverlayIconState.problem);
      await api.configureShell(config);
      expect((lib.jumpList.length, lib.badge), (1, shell.TaskbarBadge.problem));
      for (final k in [ShellIntegrationKind.jumpList, ShellIntegrationKind.overlayIcon]) {
        await api.setShellIntegrationEnabled(k, false);
      }
      await api.setShellIntegrationEnabled(ShellIntegrationKind.sendToPhone, true);
      await api.configureShell(config);
      expect((lib.jumpList.length, lib.badge, lib.sendTo), (0, shell.TaskbarBadge.none, true));
      expect([for (final s in await api.shellIntegrations()) (s.available, s.enabled)], [(true, true), (false, false), (true, false), (true, false)]);
    });

    test('the diagnostics text names no phone, address or file', () async {
      lib.phones = [const rust.SavedPhone(id: 'peer-7', name: 'Yellow phone', inUse: true)];
      final api = await start();
      await api.setLanEndpoints([const LanEndpoint(host: '192.168.7.77', port: 27777, source: LanSource.manual)]);
      final text = await api.diagnosticsText();
      expect(text, allOf(contains('adb: ok (37.0.0)'), contains('Connection:')));
      for (final secret in ['peer-7', 'Yellow', '192.168', r'\', '27777']) {
        expect(text, isNot(contains(secret)));
      }
    });
  });

  group('Remote PC', () {
    test('the phone only asks; the yes here starts it, and a sign shows it', () async {
      final api = await start();
      expect((await api.remotePcSnapshot()).monitorCount, 2);
      lib.remoteNews.add(remote.RemotePcNews.asks);
      await pumpEventQueue();
      var s = await api.remotePcSnapshot();
      expect((s.phase, s.active, lib.calls.any((c) => c.startsWith('allow'))), (MirrorPhase.starting, false, false));
      lib.remotePageOpen = true;
      await api.startRemotePc(const RemotePcRequest(phoneId: 'peer', monitorIndex: 1));
      await pumpEventQueue();
      s = await api.remotePcSnapshot();
      expect((s.active, s.capturingInput, s.selectedMonitor, s.consentedAt), (true, true, 1, now));
      await Future<void>.delayed(const Duration(milliseconds: 10));
      expect(lib.cards.keys, ['remote-pc']);
      lib.signal(shell.ShellSignalKind.overlay, text: 'remote-pc', action: 'stop');
      await pumpEventQueue();
      expect((lib.calls.contains('endRemotePc'), (await api.remotePcSnapshot()).phase, lib.cards.length), (true, MirrorPhase.idle, 0));
    });

    test('each session needs its own yes', () async {
      final api = await start();
      await api.startRemotePc(const RemotePcRequest());
      expect((await api.remotePcSnapshot()).phase, MirrorPhase.starting, reason: 'the phone has not opened its page');
      lib.remoteNews.add(remote.RemotePcNews.live);
      await pumpEventQueue();
      expect((await api.remotePcSnapshot()).active, isTrue);
      lib.remoteNews
        ..add(remote.RemotePcNews.ended)
        ..add(remote.RemotePcNews.live);
      await pumpEventQueue();
      expect((await api.remotePcSnapshot()).active, isFalse);
    });

    test('no session without its sign', () async {
      final api = await start();
      lib
        ..shellWorks = false
        ..remotePageOpen = true;
      await api.startRemotePc(const RemotePcRequest());
      await Future<void>.delayed(const Duration(milliseconds: 10));
      expect((lib.calls.last, (await api.remotePcSnapshot()).active), ('endRemotePc', false));
    });

    test('ends with the connection; sound and a skipped question are refused', () async {
      final api = await start();
      await expectLater(api.startRemotePc(const RemotePcRequest(requireConsent: false)), _fails(FailureCode.invalidArgument));
      await expectLater(api.startRemotePc(const RemotePcRequest(audio: true)), _fails(FailureCode.notSupported));
      await expectLater(api.startRemotePc(const RemotePcRequest(monitorIndex: 2)), _fails(FailureCode.invalidArgument));
      lib.remotePageOpen = true;
      await api.startRemotePc(const RemotePcRequest());
      await state(rust.TunnelState.disconnected);
      expect((lib.calls.contains('endRemotePc'), (await api.remotePcSnapshot()).active, lib.cards.length), (true, false, 0));
    });
  });

  group('without the cable', () {
    test('nothing is tried until the user turned it on; then after each connection', () async {
      final api = await start();
      await pumpEventQueue();
      expect((await api.wirelessScrcpyStatus()).state, WirelessScrcpyState.needsCable);
      expect(lib.calls, isNot(contains('resume')));
      await api.armWirelessAdb();
      expect((await api.wirelessScrcpyStatus()).state, WirelessScrcpyState.ready);
      final b = await api.adbBridgeInfo();
      expect((b.running, b.localPort), (true, 51234));
      await state(rust.TunnelState.disconnected);
      expect(((await api.wirelessScrcpyStatus()).state, (await api.adbBridgeInfo()).running), (WirelessScrcpyState.unavailable, false));
      expect(lib.calls, contains('release'));
      lib.wireless = const bridge.AdbBridgeState(supported: true, enabled: true, armedPort: 5555, ready: false);
      await state(rust.TunnelState.active);
      expect(lib.calls, contains('resume'));
      expect((await api.wirelessScrcpyStatus()).state, WirelessScrcpyState.ready);
      await api.setAdbBridgeEnabled(false);
      expect((await api.wirelessScrcpyStatus()).state, WirelessScrcpyState.needsCable);
    });

    test('says when the cable is needed, and when it failed', () async {
      final api = await start();
      for (final (kind, shown) in [(rust.ErrorKind.needsUsb, WirelessScrcpyState.needsCable), (rust.ErrorKind.transport, WirelessScrcpyState.failed)]) {
        lib.armError = bridgeError(kind);
        await expectLater(api.armWirelessAdb(), throwsA(isA<ConduitFailure>()));
        expect((await api.wirelessScrcpyStatus()).state, shown);
      }
    });
  });

  group('alerts', () {
    test('are mapped, newest first; hidden apps and redacted content stay out', () async {
      final api = await start();
      await api.updateSettings(const SettingsPatch(connection: ConnectionSettingsPatch(notificationRules: {'com.hidden': AlertRule.hide})));
      lib.notifs.add(_synced([_notif('a'), _notif('b', at: 5, call: true), _notif('c', at: 3, redacted: true), _notif('d', package: 'com.hidden'), _notif('e', at: 2, silent: true)]));
      await pumpEventQueue();
      final s = await api.alertSnapshot();
      expect(s.items.map((a) => (a.id, a.kind)), [('b', AlertKind.call), ('c', AlertKind.message), ('e', AlertKind.silent), ('a', AlertKind.message)]);
      expect((s.items[1].title, s.items[1].body, s.items[1].isSensitive), (null, null, true));
      lib.notifs.add(_synced(const [], bound: false));
      await pumpEventQueue();
      final off = await api.alertSnapshot();
      expect((off.listenerHealthy, off.items.length), (false, 4), reason: 'an unread list does not empty ours');
    });

    test('dismissing goes to the phone first; "all" keeps ongoing ones', () async {
      final api = await start();
      lib.notifs.add(_synced([_notif('a'), _notif('b'), _notif('on', ongoing: true)]));
      await pumpEventQueue();
      lib.dismissError = bridgeError(rust.ErrorKind.notConnected);
      await expectLater(api.dismissAlert('a'), _fails(FailureCode.phoneOffline));
      expect((await api.alertSnapshot()).items, hasLength(3));
      lib.dismissError = null;
      await api.dismissAllAlerts();
      expect((await api.alertSnapshot()).items.single.id, 'on');
      expect(lib.calls, isNot(contains('dismiss on')));
    });

    test('a code is copied marked as private; the test alert never reaches the phone', () async {
      final api = await start();
      lib.notifs.add(_synced([_notif('a', otp: '123456'), _notif('b')]));
      await pumpEventQueue();
      await api.copyAlertOtp('a');
      expect(lib.pcWrites, [('123456', true)]);
      await expectLater(api.copyAlertOtp('b'), _fails(FailureCode.notFound));
      await api.sendTestAlert();
      final t = (await api.alertSnapshot()).items.first;
      expect(t.otp, isNotNull);
      await api.dismissAlert(t.id);
      expect(lib.calls.where((c) => c.startsWith('dismiss')), isEmpty);
    });

    test('calls: says when they are off on the phone, and when this PC may not answer', () async {
      final api = await start();
      Future<(bool, bool)> after({bool supported = true, bool on = true, bool control = true, device.CallPhase phase = device.CallPhase.ringing}) async {
        lib.telemetry.add(device.TelemetryEvent(
          kind: device.TelemetryKind.call,
          isRinging: false,
          call: device.Call(supported: supported, permissionGranted: on, enabled: on, canControl: control, phase: phase, isIncoming: true, sinceMs: 5),
        ));
        await pumpEventQueue();
        final c = await api.callSnapshot();
        return (c.shared, c.canControl);
      }

      expect(await after(on: false, control: false, phase: device.CallPhase.idle), (false, true));
      expect(await after(control: false), (true, false));
      expect(await after(), (true, true));
      expect(await after(supported: false, on: false, control: false, phase: device.CallPhase.idle), (true, true), reason: 'a tablet has nothing to turn on');
    });

    test('calls: answered only while ringing, and idle once the phone is gone', () async {
      final api = await start();
      await expectLater(api.answerCall(), _fails(FailureCode.conflict));
      await api.declineCall();
      expect(lib.calls, isNot(contains('decline')));
      lib.telemetry.add(const device.TelemetryEvent(
        kind: device.TelemetryKind.call,
        isRinging: false,
        call: device.Call(supported: true, permissionGranted: true, enabled: true, canControl: true, phase: device.CallPhase.ringing, isIncoming: true, sinceMs: 5),
      ));
      await pumpEventQueue();
      expect((await api.callSnapshot()).phase, CallPhase.ringing);
      await api.answerCall();
      expect(lib.calls, contains('answer'));
      await state(rust.TunnelState.reconnecting);
      expect((await api.callSnapshot()).phase, CallPhase.idle);
    });
  });

  test('now playing: the position runs on, seeking only where the player can', () async {
    final api = await start();
    lib.telemetry
      ..add(device.TelemetryEvent(kind: device.TelemetryKind.media, isRinging: false, media: _media(art: Uint8List.fromList([1]))))
      ..add(const device.TelemetryEvent(
        kind: device.TelemetryKind.player,
        isRinging: false,
        player: device.Player(available: true, package: 'com.music', isAdvancing: true, positionMs: 1000, durationMs: 9000, canSeek: true),
      ))
      ..add(device.TelemetryEvent(kind: device.TelemetryKind.media, isRinging: false, media: _media()));
    await pumpEventQueue();
    now = now.add(const Duration(seconds: 3));
    final m = (await api.nowPlayingSnapshot()).metadata!;
    expect((m.title, m.artist, m.position, m.duration), ('Song', null, const Duration(seconds: 4), const Duration(seconds: 9)));
    expect(m.artwork, [1]);
    await api.playerAction(PlayerAction.seek, position: const Duration(seconds: 2));
    expect(lib.calls.last, 'seek com.music 2000');
    await expectLater(api.playerAction(PlayerAction.previous), _fails(FailureCode.notSupported));

    lib.telemetry.add(device.TelemetryEvent(kind: device.TelemetryKind.media, isRinging: false, media: _media(package: 'com.other', title: 'Next')));
    await pumpEventQueue();
    final other = (await api.nowPlayingSnapshot()).metadata!;
    expect((other.artwork, other.position, other.canSeek), (null, null, false), reason: 'nothing of the earlier player');
    await state(rust.TunnelState.reconnecting);
    expect((await api.nowPlayingSnapshot()).metadata, isNull);
  });

  test('battery and storage', () async {
    final api = await start();
    lib.telemetry.add(const device.TelemetryEvent(kind: device.TelemetryKind.battery, isRinging: false, battery: device.Battery(levelPct: 80, isCharging: true, chargeSource: device.ChargeSource.usb, tempTenthsC: 300)));
    await Future<void>.delayed(const Duration(milliseconds: 150));
    final t = await api.telemetrySnapshot();
    expect((t.batteryPercent, t.charging, t.storageFreeBytes, t.storageTotalBytes), (80, true, 40, 100));
  });

  test('forgetting the phone leaves nothing of it in memory', () async {
    final api = await start();
    lib.notifs.add(_synced([_notif('a')]));
    lib.phoneApps = [const apps.PhoneApp(package: 'com.a', label: 'A', versionName: '1', isSystem: false, lastUpdateMs: 1)];
    lib.telemetry.add(device.TelemetryEvent(kind: device.TelemetryKind.media, isRinging: false, media: _media()));
    lib.shares.add(incoming.IncomingShare(kind: incoming.ShareKind.text, shareId: BigInt.one, text: 'x', files: const []));
    await pumpEventQueue();
    await api.listApps();
    await api.forgetPhone('peer');
    expect((await api.alertSnapshot()).items, isEmpty);
    expect((await api.nowPlayingSnapshot()).metadata, isNull);
    await expectLater(api.listApps(), _fails(FailureCode.notPaired));
    await expectLater(api.respondToShare('text-1', ShareDecision.accept), _fails(FailureCode.notFound));
    lib.notifs.add(_synced([_notif('late')]));
    await pumpEventQueue();
    expect((await api.alertSnapshot()).items, isEmpty);
  });

  group('clipboard', () {
    const poll = Duration(milliseconds: 900);

    test('sends new copies only, never private ones, and not what it wrote itself', () async {
      lib.pcText = const pc.ClipRead(kind: pc.ClipForPhone.text, text: 'copied before');
      final api = await start(online: false);
      await api.setClipboardSync(true);
      await state(rust.TunnelState.active);
      await Future<void>.delayed(poll);
      expect(lib.toPhone, isEmpty);

      lib
        ..pcText = const pc.ClipRead(kind: pc.ClipForPhone.concealed)
        ..token += 1;
      await Future<void>.delayed(poll);
      expect(lib.toPhone, isEmpty);
      expect((await api.clipboardStatus()).pausedReason, 'concealed');

      lib
        ..pcText = const pc.ClipRead(kind: pc.ClipForPhone.text, text: 'new')
        ..token += 1;
      await Future<void>.delayed(poll);
      expect(lib.toPhone, ['new']);
      final s = await api.clipboardStatus();
      expect((s.lastDirection, s.pausedReason), (ClipboardDirection.toPhone, null));

      lib.phoneClips
        ..add(const device.ClipPush(text: 'new'))
        ..add(const device.ClipPush(text: 'from phone'));
      await Future<void>.delayed(poll);
      expect(lib.pcWrites, [('from phone', false)]);
      expect(lib.toPhone, ['new']);
    });

    test('does nothing while sync is off; sending by hand still works', () async {
      final api = await start();
      await api.setClipboardSync(false);
      lib
        ..pcText = const pc.ClipRead(kind: pc.ClipForPhone.text, text: 'mine')
        ..token += 1;
      lib.phoneClips.add(const device.ClipPush(text: 'theirs'));
      await Future<void>.delayed(poll);
      expect(lib.toPhone, isEmpty);
      expect(lib.pcWrites, isEmpty);
      expect((await api.clipboardStatus()).pausedReason, 'disabled');
      await api.copyClipboardToPhone();
      expect(lib.toPhone, ['mine']);
      lib.pcText = const pc.ClipRead(kind: pc.ClipForPhone.concealed);
      await expectLater(api.copyClipboardToPhone(), _fails(FailureCode.permissionDenied));
      await expectLater(api.sendTextToPhone('é' * (128 * 1024 + 1)), _fails(FailureCode.invalidArgument));
      expect(lib.toPhone, ['mine']);
    });

    test('pictures go both ways unchanged', () async {
      final api = await start();
      await api.setClipboardSync(true);
      final rgba = Uint8List.fromList([255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 9, 8, 7, 255]);
      lib.pcImage = pc.RgbaImage(width: 2, height: 2, rgba: rgba);
      await api.copyClipboardToPhone();
      final png = Uint8List.fromList(lib.imagesToPhone.single);
      expect(png.take(4), [0x89, 0x50, 0x4E, 0x47]);

      final other = await start();
      await other.setClipboardSync(true);
      lib.phoneClips.add(device.ClipPush(imageMime: 'image/png', imageBytes: png));
      await Future<void>.delayed(const Duration(milliseconds: 300));
      expect(lib.pcImages, isNotEmpty);
      final (w, h, pixels) = lib.pcImages.first;
      expect((w, h), (2, 2));
      expect(pixels, rgba);

      final n = lib.pcImages.length;
      lib.phoneClips.add(device.ClipPush(imageMime: 'image/png', imageBytes: Uint8List.fromList([1, 2, 3])));
      await Future<void>.delayed(const Duration(milliseconds: 100));
      expect(lib.pcImages, hasLength(n), reason: 'not a picture');
    });

    test('closing the app clears what it wrote', () async {
      final api = await start();
      await api.dispose();
      expect(lib.calls, contains('clearIfOurs'));
    });
  });

  group('files', () {
    test('folders are read page by page, with the contract\'s paths', () async {
      final api = await start();
      lib.listing = [RustStandIn.file('/DCIM', dir: true), RustStandIn.file('/a.jpg', size: 7, mime: 'image/jpeg'), for (var i = 0; i < 1500; i++) RustStandIn.file('/f$i')];
      final all = await api.listDirectory('/sdcard');
      expect(all, hasLength(1502));
      expect((all[0].path, all[0].isDirectory, all[0].size), ('/sdcard/DCIM', true, null));
      expect((all[1].path, all[1].size, all[1].hasThumbnail), ('/sdcard/a.jpg', 7, true));
      expect(lib.calls.where((c) => c.startsWith('list')), ['list /sdcard 0', 'list /sdcard 1000']);
      expect((await api.vfsRoots()).map((r) => r.id), ['sdcard', 'dcim'], reason: 'this phone has no Download folder');
    });

    test('one transfer at a time, with progress, and each ends as it did', () async {
      final api = await start();
      final a = await api.enqueueDownload('/sdcard/a.bin', r'C:\x\a.bin');
      final b = await api.enqueueDownload('/sdcard/b.bin', r'C:\x\b.bin');
      final c = await api.enqueueDownload('/sdcard/c.bin', r'C:\x\c.bin');
      Future<TransferInfo> info(String id) async => (await api.transferHistory()).firstWhere((t) => t.id == id);
      expect(lib.jobs.keys, [a]);
      lib.running = [files.TransferProgress(toPc: true, name: 'a.bin', totalBytes: BigInt.from(10), doneBytes: BigInt.from(4))];
      await Future<void>.delayed(const Duration(milliseconds: 300));
      expect(((await info(a)).bytesDone, (await info(a)).state, (await info(b)).state), (4, TransferState.running, TransferState.queued));

      await api.cancelTransfer(b);
      lib.jobs[a]!.complete(BigInt.from(10));
      await pumpEventQueue();
      expect(((await info(a)).state, (await info(a)).bytesDone), (TransferState.done, 10));
      expect(lib.jobs.keys, [a, c], reason: 'the cancelled one never started');
      await api.cancelTransfer(c);
      await pumpEventQueue();
      expect((await info(c)).state, TransferState.cancelled);

      final d = await api.enqueueDownload('/sdcard/d.bin', r'C:\x\d.bin');
      lib.jobs[d]!.completeError(bridgeError(rust.ErrorKind.storageFull));
      await pumpEventQueue();
      expect(((await info(d)).state, (await info(d)).error), (TransferState.failed, FailureCode.storageFull));
      await api.clearTransferHistory();
      expect(await api.transferHistory(), isEmpty);
    });

    test('an upload goes into the folder, which is made when missing', () async {
      final api = await start();
      final dir = Directory.systemTemp.createTempSync('conduit_test');
      addTearDown(() => dir.deleteSync(recursive: true));
      final local = File('${dir.path}\\note.txt')..writeAsStringSync('hello');
      final first = await api.enqueueUpload(local.path, '/sdcard/Download/Conduit');
      await pumpEventQueue();
      expect(lib.calls, containsAllInOrder(['mkdir /sdcard/Download', 'mkdir /sdcard/Download/Conduit', 'upload /sdcard/Download/Conduit/note.txt']));
      lib.jobs[first]!.complete(BigInt.from(5));
      await pumpEventQueue();
      await api.enqueueUpload(local.path, '/sdcard/DCIM');
      await api.enqueueUpload(local.path, '/sdcard/new/note.txt');
      await pumpEventQueue();
      expect(lib.calls.last, 'upload /sdcard/DCIM/note.txt');
      await expectLater(api.enqueueUpload('${dir.path}\\gone.txt', '/sdcard'), _fails(FailureCode.notFound));
    });

    test('names Windows would read differently are refused; offline says so', () async {
      final api = await start();
      for (final bad in [r'C:\x\a.txt:hidden', r'C:\x\CON', 'a.txt', r'C:\x\a. ']) {
        await expectLater(api.enqueueDownload('/sdcard/a.txt', bad), _fails(FailureCode.invalidArgument), reason: bad);
      }
      await state(rust.TunnelState.reconnecting);
      await expectLater(api.listDirectory('/sdcard'), _fails(FailureCode.phoneOffline));
      await expectLater(api.enqueueDownload('/sdcard/a.txt', r'C:\x\a.txt'), _fails(FailureCode.phoneOffline));
    });
  });

  group('apps', () {
    setUp(() => lib.phoneApps = [
          const apps.PhoneApp(package: 'com.b', label: 'Beta', versionName: '', isSystem: false, lastUpdateMs: 1),
          const apps.PhoneApp(package: 'com.a', label: 'alpha', versionName: '1', isSystem: true, lastUpdateMs: 1),
          const apps.PhoneApp(package: r'com.x;rm -rf', label: 'Bad', versionName: '1', isSystem: false, lastUpdateMs: 1),
          const apps.PhoneApp(package: companionPackageName, label: 'Conduit', versionName: '1', isSystem: false, lastUpdateMs: 1),
        ]);

    test('the list is sorted and checked; icons come in one batch, once', () async {
      final api = await start();
      expect((await api.listApps()).map((a) => a.label), ['alpha', 'Beta', 'Conduit']);
      final icons = await Future.wait([api.appIcon('com.a'), api.appIcon('com.b'), api.appIcon('com.a')]);
      expect(icons, everyElement(isNotNull));
      await api.appIcon('com.b');
      expect(lib.calls.where((c) => c.startsWith('icons')), ['icons 2']);
    });

    test('without the cable it says so; system apps and the companion are safe', () async {
      final api = await start();
      await api.listApps();
      final ops = <AppOperation>[];
      api.appOperations.listen(ops.add);
      lib.adbError = bridgeError(rust.ErrorKind.needsUsb);
      await expectLater(api.launchApp('com.b'), _fails(FailureCode.usbRequired));
      await pumpEventQueue();
      expect(ops.map((o) => (o.state, o.failure)), [(AppOperationState.running, null), (AppOperationState.failed, FailureCode.usbRequired)]);
      lib.adbError = null;
      await expectLater(api.uninstallApp('com.a'), _fails(FailureCode.permissionDenied));
      await expectLater(api.uninstallApp(companionPackageName), _fails(FailureCode.permissionDenied));
      await expectLater(api.stopApp(companionPackageName), _fails(FailureCode.permissionDenied));
      await expectLater(api.launchApp('com.unknown'), _fails(FailureCode.notFound));
      expect(lib.calls.where((c) => c.startsWith('uninstall') || c.startsWith('stop ')), isEmpty);
      await api.stopApp('com.b');
      expect(lib.calls.last, 'stop com.b');
    });
  });

  group('sharing', () {
    incoming.IncomingShare share(incoming.ShareKind k, {int id = 7, String text = '', List<incoming.SharedFile> files = const []}) =>
        incoming.IncomingShare(kind: k, shareId: BigInt.from(id), text: text, files: files);
    incoming.SharedFile shared(String name, String mime) => incoming.SharedFile(name: name, mime: mime, sizeBytes: BigInt.from(3));

    test('a link opens only after yes; other schemes are only text', () async {
      final api = await start();
      final links = <HandoffRequest>[];
      final shares = <IncomingShare>[];
      api.incomingHandoff.listen(links.add);
      api.incomingShares.listen(shares.add);
      lib.shares
        ..add(share(incoming.ShareKind.url, text: 'https://example.com/a'))
        ..add(share(incoming.ShareKind.url, text: 'https://example.com/b'))
        ..add(share(incoming.ShareKind.url, text: 'file:///C:/Windows'));
      await pumpEventQueue();
      expect((links.length, shares.single.kind), (2, ShareKind.text));
      expect(lib.calls.where((c) => c.startsWith('open')), isEmpty);
      await api.respondToHandoff(links[0].id, HandoffDecision.dismiss);
      await api.respondToHandoff(links[1].id, HandoffDecision.accept);
      expect(lib.calls.where((c) => c.startsWith('open')), ['open https://example.com/b']);
      await expectLater(api.openExternalUri(Uri.parse('file:///C:/Windows')), _fails(FailureCode.invalidArgument));
      await expectLater(api.sendUriToPhone(Uri.parse('tel:1')), _fails(FailureCode.invalidArgument));
    });

    test('files are saved one by one; the phone is told after the last answer; a failed save can be tried again', () async {
      final api = await start();
      final shares = <IncomingShare>[];
      api.incomingShares.listen(shares.add);
      lib.shares.add(share(incoming.ShareKind.files, files: [shared('a.jpg', 'image/jpeg'), shared(r'..\evil.txt', 'text/plain')]));
      await pumpEventQueue();
      expect(shares.map((s) => s.kind), [ShareKind.image, ShareKind.file]);
      expect(shares[1].preview, isNot(contains(r'\')));
      expect(lib.calls.where((c) => c.startsWith('save')), isEmpty);
      lib.saveError = bridgeError(rust.ErrorKind.storageFull);
      await expectLater(api.respondToShare(shares[0].id, ShareDecision.accept), _fails(FailureCode.storageFull));
      lib.saveError = null;
      await api.respondToShare(shares[0].id, ShareDecision.accept);
      expect(lib.calls, isNot(contains('release 7')));
      await api.respondToShare(shares[1].id, ShareDecision.dismiss);
      expect(lib.calls.last, 'release 7');
    });

    test('"send clipboard" on the phone goes to the clipboard, also when the text came from this PC', () async {
      final api = await start();
      await api.sendTextToPhone('hi');
      lib.shares.add(share(incoming.ShareKind.clipboard, text: 'hi'));
      await pumpEventQueue();
      expect(lib.pcWrites, [('hi', false)]);
      expect((await api.clipboardStatus()).lastDirection, ClipboardDirection.fromPhone);
    });
  });

  test('the search: addresses, cable and Bluetooth, also for who listens late', () async {
    final api = await start();
    expect((await api.capabilities()).bleAdapterName, 'Radio');
    final ble = <BleStatus>[];
    api.ble.listen(ble.add);
    await api.startBleFind();
    const addresses = [discovery.FoundAddress(host: '10.0.0.2', port: 27777, by: discovery.FoundBy.behindRouter)];
    lib.found
      ..add(const discovery.DiscoveryInfo(addresses: addresses, bleFinding: true))
      ..add(const discovery.DiscoveryInfo(addresses: addresses, bleFinding: false, bleResult: discovery.BleResult.silent));
    lib.usb.add(true);
    await pumpEventQueue();
    expect(ble.last.lastResult, 'noPhoneNearby');
    expect((await api.lanEndpoints.first).single.source, LanSource.gateway);
    expect((await api.usbPresence.first).attached, isTrue);
    await api.setLanEndpoints(const [LanEndpoint(host: '10.0.0.9', port: 27777, source: LanSource.manual)]);
    expect(lib.calls.last, 'manual [10.0.0.9] 27777');
  });
}
