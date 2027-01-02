import 'dart:async';

import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/bridge/conduit_api_factory.dart';
import 'package:conduit_windows/bridge/fake_conduit_api.dart';
import 'package:conduit_windows/bridge/fake_scenarios.dart';
import 'package:flutter_test/flutter_test.dart';

Future<void> _flush() => Future<void>.delayed(Duration.zero);

Future<FakeConduitApi> _api(String scenario) async {
  final api = FakeConduitApi(scenario: scenario);
  await api.initialize();
  return api;
}

Matcher _fails(FailureCode code) => throwsA(isA<ConduitFailure>().having((f) => f.code, 'code', code));

void main() {
  test('contract version is 1', () {
    expect(conduitApiVersion, 1);
  });

  group('scenarios', () {
    test('every §9.8 scenario exists, is constructible and initializes', () async {
      expect(fakeScenarioNames.toSet().length, 25);
      for (final name in fakeScenarioNames) {
        final api = await _api(name);
        final caps = await api.capabilities();
        final s = await api.sessionSnapshot();
        final roster = await api.phoneRoster();
        expect(caps.platform, 'windows', reason: name);
        // Session and roster agree: online needs a paired, active phone.
        if (s.isOnline) {
          expect(roster.active, isNotNull, reason: name);
          expect(s.phoneId, roster.activePhoneId, reason: name);
        }
        if (roster.phones.isEmpty) expect(s.isOnline, isFalse, reason: name);
        await api.dispose();
      }
    });

    test('an unknown scenario is refused', () {
      expect(() => FakeConduitApi(scenario: 'nope'), throwsArgumentError);
    });

    test('windows10Fallbacks turns every Windows 11-only capability off', () async {
      final caps = await (await _api('windows10Fallbacks')).capabilities();
      expect(caps.isWindows11, isFalse);
      expect(caps.supportLevel, SupportLevel.bestEffort);
      expect([caps.cloudFilesAvailable, caps.virtualCameraSupported, caps.mediaFoundationAvailable, caps.nativeMirrorAvailable, caps.windowsHelloAvailable, caps.bleAvailable], everyElement(isFalse));
    });

    test('the factory picks the fake for a scenario and never needs Rust', () async {
      final api = await createConduitApi(fakeScenario: 'connectedUsb', realTimers: false);
      expect(api, isA<FakeConduitApi>());
      expect((await api.sessionSnapshot()).route, ConnectionRoute.usb);
      await api.dispose();
    });
  });

  group('end to end', () {
    for (final name in ['demo', 'connectedUsb']) {
      test('$name: the P1 loop works', () async {
        final api = await _api(name);
        expect((await api.sessionSnapshot()).isOnline, isTrue);
        expect((await api.alertSnapshot()).items, isNotEmpty);
        expect((await api.telemetrySnapshot()).batteryPercent, isNotNull);
        expect(await api.listDirectory('/sdcard'), isNotEmpty);
        expect(await api.listApps(), isNotEmpty);
        await api.sendTextToPhone('hello');
        expect((await api.clipboardStatus()).lastDirection, ClipboardDirection.toPhone);
        await api.launchApp('com.example.notes');
        final m = await api.startMirror(const MirrorRequest(phoneId: demoPhoneId));
        expect(m.phase, MirrorPhase.starting);
        api.advance(const Duration(seconds: 1));
        expect((await api.mirrorSnapshot()).phase, MirrorPhase.running);
        await api.stopMirror();
        expect((await api.mirrorSnapshot()).phase, MirrorPhase.idle);
        expect((await api.runDiagnostics()).checks, isNotEmpty);
        await api.dispose();
      });
    }

    test('disconnected: honest empty states and failures', () async {
      final api = await _api('disconnected');
      expect((await api.phoneRoster()).phones, isEmpty);
      expect((await api.sessionSnapshot()).isOnline, isFalse);
      await expectLater(api.connect(), _fails(FailureCode.notPaired));
      await expectLater(api.listDirectory('/sdcard'), _fails(FailureCode.notPaired));
      await expectLater(api.sendTextToPhone('x'), _fails(FailureCode.notPaired));
      expect(await api.ping(), isNull);
    });

    test('errorScan: every FailureCode is reachable through a representative action', () async {
      final api = await _api('errorScan');
      final seen = <FailureCode>{};
      Future<void> hit(Future<Object?> Function() f) async {
        try {
          await f();
        } on ConduitFailure catch (e) {
          seen.add(e.code);
        }
      }

      await hit(api.connect);
      await hit(api.probeNow);
      await hit(api.disconnect);
      await hit(api.ping);
      await hit(() => api.setActivePhone(demoPhoneId));
      await hit(() => api.submitPairingCode('x', '123456'));
      await hit(api.startQrPairing);
      await hit(() => api.startUsbPairing('x'));
      await hit(() => api.sendTextToPhone('x'));
      await hit(api.copyClipboardToPhone);
      await hit(() => api.listDirectory('/sdcard'));
      await hit(() => api.statFile('/sdcard/x'));
      await hit(() => api.renamePath('/sdcard/a', '/sdcard/b'));
      await hit(() => api.installApk(r'C:\x.apk'));
      await hit(() => api.cancelTransfer('x'));
      await hit(() => api.launchApp('com.example'));
      await hit(() => api.enqueueDownload('/sdcard/x', r'C:\x'));
      await hit(() => api.startPcMode(const PcModeRequest(phoneId: demoPhoneId)));
      await hit(() => api.startRemotePc(const RemotePcRequest()));
      await hit(api.runDiagnostics);
      expect(seen, FailureCode.values.toSet());
    });
  });

  group('clock and ordering', () {
    test('advance() runs due tasks deterministically and in order', () async {
      final a = await _api('alertsBurst');
      final b = await _api('alertsBurst');
      final seqA = <int>[];
      final seqB = <int>[];
      a.alerts.listen((s) => seqA.add(s.items.length));
      b.alerts.listen((s) => seqB.add(s.items.length));
      a.advance(const Duration(seconds: 20));
      b.advance(const Duration(seconds: 20));
      await _flush();
      expect(seqA, seqB);
      expect(seqA, [5, 6, 7, 8, 9, 10, 11, 12]);
    });

    test('nothing happens before its time', () async {
      final api = await _api('zeroClickOffer');
      final offers = <UsbPairOffer>[];
      api.usbPairOffers.listen(offers.add);
      api.advance(const Duration(milliseconds: 999));
      await _flush();
      expect(offers, isEmpty);
      api.advance(const Duration(milliseconds: 1));
      await _flush();
      expect(offers, hasLength(1));
    });

    test('subscribe, then snapshot: every streamed value is newer than the snapshot', () async {
      final api = await _api('connectedUsb');
      final seen = <SessionSnapshot>[];
      api.session.listen(seen.add);
      final snap = await api.sessionSnapshot();
      await api.setRouteHold(true);
      await api.setRouteHold(false);
      await api.disconnect();
      await _flush();
      expect(seen, hasLength(3));
      expect(seen.map((s) => s.sequence), everyElement(greaterThan(snap.sequence)));
      expect(seen.map((s) => s.sequence).toList(), orderedEquals([...seen.map((s) => s.sequence)]..sort()));
    });

    test('transfer progress ticks at 10 Hz, then finishes; a failure is reported', () async {
      final api = await _api('transfersRunning');
      final updates = <List<TransferInfo>>[];
      api.transfers.listen(updates.add);
      api.advance(const Duration(seconds: 1));
      await _flush();
      expect(updates, hasLength(10));
      api.advance(const Duration(seconds: 10));
      final all = {for (final t in await api.transferHistory()) t.id: t};
      expect(all['t-1']!.state, TransferState.done);
      expect(all['t-2']!.state, TransferState.failed);
      expect(all['t-2']!.error, FailureCode.phoneOffline);
      expect(all['t-3']!.state, isNot(TransferState.queued));
    });
  });

  group('failure injection', () {
    test('failNext fails exactly the next call', () async {
      final api = await _api('connectedUsb');
      api.failNext('sendTextToPhone', FailureCode.phoneOffline);
      await expectLater(api.sendTextToPhone('a'), _fails(FailureCode.phoneOffline));
      await api.sendTextToPhone('a');
    });

    test('ConduitFailure.toString prints the code and safe message only', () {
      const f = ConduitFailure(FailureCode.internal, 'Something went wrong.', detail: 'adb exit 1');
      expect(f.toString(), 'ConduitFailure(internal): Something went wrong.');
    });

    test('models never print their content', () {
      final a = AlertItem(id: 'a', phoneId: 'p', title: 'secret title', body: 'Your code is 111111', otp: '111111', when: DateTime.utc(2026));
      expect(a.toString(), isNot(contains('111111')));
      expect(a.toString(), isNot(contains('secret')));
      const s = PairingSession(id: 'p', method: PairingMethod.code, stage: PairingStage.awaitingCode, code: '246810', sas: '135 790');
      expect('$s', isNot(contains('246810')));
    });
  });

  group('pairing', () {
    test('link pairing: a used-up link fails; the right one pairs only after confirmPairing', () async {
      final api = await _api('pairingCode');
      final stages = <PairingStage>[];
      api.pairing.listen((p) => stages.add(p.stage));
      final s = await api.startCodePairing();
      expect((await api.submitPairingCode(s.id, 'conduit://pair?old=1')).failure, FailureCode.pairingFailed);
      final s2 = await api.startCodePairing();
      await expectLater(api.submitPairingCode(s2.id, '12ab'), _fails(FailureCode.invalidArgument));
      expect((await api.submitPairingCode(s2.id, FakeConduitApi.pairingLink)).stage, PairingStage.confirmSas);
      api.advance(const Duration(seconds: 60));
      await _flush();
      expect((await api.phoneRoster()).phones, isEmpty);
      await api.confirmPairing(s2.id);
      await expectLater(api.confirmPairing(s2.id), _fails(FailureCode.conflict));
      api.advance(const Duration(seconds: 3));
      await _flush();
      expect(stages.last, PairingStage.paired);
      expect((await api.phoneRoster()).phones, hasLength(1));
      expect((await api.sessionSnapshot()).isOnline, isTrue);
    });

    test('pairing expires after 120 s and can be cancelled', () async {
      final api = await _api('pairingQr');
      final qr = await api.startQrPairing();
      await api.cancelPairing(qr.id);
      final code = await api.startCodePairing();
      final last = <PairingSession>[];
      api.pairing.listen(last.add);
      api.advance(const Duration(seconds: 121));
      await _flush();
      expect(last.where((p) => p.id == code.id).last.stage, PairingStage.expired);
    });

    test('zero-click offers are never auto-accepted and expire', () async {
      final api = await _api('zeroClickOffer');
      final offers = <UsbPairOffer>[];
      api.usbPairOffers.listen(offers.add);
      api.advance(const Duration(seconds: 2));
      await _flush();
      expect((await api.phoneRoster()).phones, isEmpty);
      api.advance(const Duration(seconds: 130));
      await expectLater(api.startUsbPairing(offers.single.offerId), _fails(FailureCode.notFound));
      await expectLater(api.acceptUsbPair(offers.single.offerId), _fails(FailureCode.notSupported));
    });

    test('multiPhone: switching and removing the active phone falls back', () async {
      final api = await _api('multiPhone');
      await api.setActivePhone('phone-demo-2');
      expect((await api.phoneRoster()).activePhoneId, 'phone-demo-2');
      await api.forgetPhone('phone-demo-2');
      final r = await api.phoneRoster();
      expect(r.phones.map((p) => p.id), isNot(contains('phone-demo-2')));
      expect(r.activePhoneId, isNotNull);
      expect(r.phones.where((p) => p.isActive), hasLength(1));
    });
  });

  group('safety rules the real bridge also enforces', () {
    test('phone paths are jailed under /sdcard and protected folders cannot be deleted', () async {
      final api = await _api('filesSmall');
      await expectLater(api.listDirectory('/data/data'), _fails(FailureCode.permissionDenied));
      await expectLater(api.listDirectory('/sdcard/../../etc'), _fails(FailureCode.permissionDenied));
      await expectLater(api.listDirectory('sdcard'), _fails(FailureCode.invalidArgument));
      for (final p in ['/sdcard', '/sdcard/', '/sdcard/DCIM/..']) {
        await expectLater(api.deletePath(p, recursive: true), _fails(FailureCode.permissionDenied), reason: p);
      }
      await expectLater(api.deletePath('/sdcard/DCIM'), _fails(FailureCode.conflict));
      await api.deletePath('/sdcard/Documents/notes.txt');
      expect((await api.listDirectory('/sdcard/Documents')).map((e) => e.name), isNot(contains('notes.txt')));
    });

    test('package names are validated', () async {
      final api = await _api('connectedUsb');
      for (final bad in ['', 'notes', 'com.example.notes; reboot', '../com.x', 'com..x']) {
        await expectLater(api.launchApp(bad), _fails(FailureCode.invalidArgument), reason: bad);
      }
    });

    test('only web links leave the app', () async {
      final api = await _api('connectedUsb');
      for (final u in ['file:///C:/Windows/System32/cmd.exe', 'ms-settings:privacy', 'javascript:alert(1)', 'conduit://pair']) {
        await expectLater(api.openExternalUri(Uri.parse(u)), _fails(FailureCode.invalidArgument), reason: u);
        await expectLater(api.sendUriToPhone(Uri.parse(u)), _fails(FailureCode.invalidArgument), reason: u);
      }
      await api.openExternalUri(Uri.parse('https://example.com/help'));
      expect(api.openedUris, hasLength(1));
    });

    test('live input needs an active mirror surface', () async {
      final api = await _api('connectedUsb');
      const touch = TouchInput(surfaceId: 'mirror-x', phase: TouchPhaseKind.down, x: 0.5, y: 0.5);
      await expectLater(api.sendTouch(touch), _fails(FailureCode.conflict));
      final api2 = await _api('mirrorRunning');
      await api2.sendTouch(const TouchInput(surfaceId: 'mirror-1', phase: TouchPhaseKind.down, x: 0.5, y: 0.5));
      await expectLater(api2.sendTouch(const TouchInput(surfaceId: 'mirror-1', phase: TouchPhaseKind.down, x: 1.5, y: 0.5)), _fails(FailureCode.invalidArgument));
    });

    test('Remote PC refuses a session without consent', () async {
      final api = await _api('remotePcConsent');
      await expectLater(api.startRemotePc(const RemotePcRequest(requireConsent: false)), _fails(FailureCode.invalidArgument));
      await api.startRemotePc(const RemotePcRequest());
      api.advance(const Duration(seconds: 2));
      final s = await api.remotePcSnapshot();
      expect(s.active, isTrue);
      expect(s.consentedAt, isNotNull);
      await api.stopRemotePc();
      expect((await api.remotePcSnapshot()).active, isFalse);
    });

    test('sensitive alerts lose their content while hiding is on', () async {
      final api = await _api('connectedUsb');
      final bank = (await api.alertSnapshot()).items.firstWhere((a) => a.isSensitive);
      expect(bank.body, isNull);
      expect(bank.otp, isNull);
      await api.setHideSensitiveApps(false);
      expect((await api.alertSnapshot()).items.firstWhere((a) => a.id == bank.id).otp, isNotNull);
    });

    test('generic system toasts are off by default and take an enum only', () async {
      final api = await _api('connectedUsb');
      await expectLater(api.requestGenericSystemToast(GenericToastKind.phoneAlert), _fails(FailureCode.notSupported));
      await api.updateSettings(const SettingsPatch(alerts: AlertSettingsPatch(genericSystemToast: true)));
      await api.requestGenericSystemToast(GenericToastKind.phoneAlert);
      expect(api.genericToasts, [GenericToastKind.phoneAlert]);
    });

    test('D15 members report notSupported until they are activated', () async {
      final api = await _api('demo');
      await expectLater(api.verifyHello('test'), _fails(FailureCode.notSupported));
      await expectLater(api.setCloudFilesMountEnabled(true), _fails(FailureCode.notSupported));
      await expectLater(api.setVirtualCameraActive(true), _fails(FailureCode.notSupported));
      expect((await api.proximityLockState()).available, isFalse);
    });
  });

  group('overlays and settings', () {
    test('overlays are recorded and auto-dismiss on the fake clock', () async {
      final api = await _api('ringingCall');
      expect((await api.callSnapshot()).phase, CallPhase.ringing);
      const spec = OverlaySpec(overlayId: 'o1', kind: OverlayKind.call, variant: OverlayVariant.callPanel, autoDismissAfter: Duration(seconds: 30), actions: [
        OverlayActionSpec(id: 'answer', label: 'Answer', kind: OverlayActionKind.primary),
        OverlayActionSpec(id: 'decline', label: 'Decline', kind: OverlayActionKind.dismiss),
      ]);
      await api.showOverlay(spec);
      final actions = <OverlayAction>[];
      api.overlayActions.listen(actions.add);
      api.simulateOverlayAction('o1', 'answer');
      await _flush();
      expect(actions.single.actionId, 'answer');
      await api.answerCall();
      expect((await api.callSnapshot()).phase, CallPhase.active);
      expect(api.presentedOverlays, [spec]);
      api.advance(const Duration(seconds: 31));
      expect(api.visibleOverlays, isEmpty);
    });

    test('updateSettings patches and returns the whole settings; bad values are refused', () async {
      final api = await _api('demo');
      final s = await api.updateSettings(const SettingsPatch(appearance: AppearanceSettingsPatch(look: AppLook.liquidGlass)));
      expect(s.appearance.look, AppLook.liquidGlass);
      expect(s.alerts, const AlertSettings());
      await expectLater(api.updateSettings(const SettingsPatch(files: FileSettingsPatch(incomingFolder: r'C:\Windows'))), _fails(FailureCode.invalidArgument));
      await expectLater(api.updateSettings(const SettingsPatch(files: FileSettingsPatch(incomingFolder: '/data'))), _fails(FailureCode.permissionDenied));
      await api.resetSettings();
      expect((await api.getSettings()).appearance.look, AppLook.pixel);
    });

    test('settings defaults are the privacy-safe ones', () {
      const s = AppSettings();
      expect(s.alerts.genericSystemToast, isFalse);
      expect(s.alerts.overlayEnabled, isTrue);
      expect(s.connection.hideSensitiveApps, isTrue);
      expect(s.advanced.vaultLockEnabled, isFalse);
      expect(s.advanced.bleProximityLock, isFalse);
      expect(s.connection.useNetworkCable, isFalse);
    });

    test('hotkeys Windows keeps for itself are reported as failed', () async {
      final api = await _api('demo');
      await api.configureShell(const ShellConfig(hotkeys: [HotkeyBinding(actionId: 'mirror', chord: 'Ctrl+Alt+M'), HotkeyBinding(actionId: 'lock', chord: 'Win+L')]));
      final info = await api.shellInfo();
      expect(info.registeredChords, ['Ctrl+Alt+M']);
      expect(info.failedHotkeys, ['lock']);
    });

    test('dispose is idempotent and closes the streams', () async {
      final api = await _api('demo');
      final done = Completer<void>();
      api.session.listen(null, onDone: done.complete);
      await api.dispose();
      await api.dispose();
      await done.future;
      await expectLater(api.sessionSnapshot(), _fails(FailureCode.hostUnavailable));
    });
  });
}
