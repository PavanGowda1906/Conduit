import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/features/phones/ble_and_security.dart';
import 'package:conduit_windows/features/phones/phone_setup.dart';
import 'package:conduit_windows/ui/pixel/controls.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter_test/flutter_test.dart';

import '../../support/harness.dart';
import 'phones_support.dart';

void main() {
  group('roster', () {
    testWidgets('lists every phone with the active one marked and last seen', (t) async {
      await openPhones(t, scenario: 'multiPhone');
      expect(find.text('Demo Phone'), findsOneWidget);
      expect(find.text('Work Phone'), findsOneWidget);
      expect(find.text('Old Tablet'), findsOneWidget);
      expect(find.text('In use'), findsOneWidget);
      expect(find.text('Android phone · Android 14 · Last seen 3 h ago'), findsOneWidget);
      expect(find.text('Android tablet · Android 11 · Last seen 9 d ago'), findsOneWidget);
      expect(find.text('Use this phone'), findsNWidgets(2));
    });

    testWidgets('switch the active phone', (t) async {
      final h = await openPhones(t, scenario: 'multiPhone');
      await tapText(t, 'Use this phone');
      expect((await h.api.phoneRoster()).activePhoneId, 'phone-demo-2');
      expect(find.text('Connecting…'), findsOneWidget);
      await advance(t, h, const Duration(seconds: 1));
      expect(find.text('Connected over Wi-Fi'), findsWidgets);
    });

    testWidgets('rename', (t) async {
      final h = await openPhones(t, scenario: 'multiPhone');
      await tapOn(t, find.bySemanticsLabel('Rename Work Phone'));
      await t.enterText(find.byKey(const Key('rename-field')), '  ');
      await t.tap(find.text('Save'));
      await settle(t);
      expect(find.text('Enter a name.'), findsOneWidget);
      await t.enterText(find.byKey(const Key('rename-field')), 'Desk Phone');
      await t.tap(find.text('Save'));
      await settle(t);
      expect(find.text('Desk Phone'), findsOneWidget);
      expect((await h.api.phoneRoster()).phones.firstWhere((p) => p.id == 'phone-demo-2').label, 'Desk Phone');
    });

    testWidgets('forget asks first; cancel changes nothing', (t) async {
      final h = await openPhones(t, scenario: 'multiPhone');
      await tapOn(t, find.bySemanticsLabel('Forget Old Tablet'));
      expect(find.text('Forget Old Tablet?'), findsOneWidget);
      await t.tap(find.text('Cancel'));
      await settle(t);
      expect(h.api.calls, isNot(contains('forgetPhone')));
      expect((await h.api.phoneRoster()).phones, hasLength(3));
    });

    testWidgets('forgetting the active phone falls back to the most recently seen one', (t) async {
      final h = await openPhones(t, scenario: 'multiPhone');
      await tapOn(t, find.bySemanticsLabel('Forget Demo Phone'));
      expect(find.textContaining('switches to Work Phone'), findsOneWidget);
      await t.tap(find.text('Forget'));
      await settle(t);
      final r = await h.api.phoneRoster();
      expect(r.phones.map((p) => p.id), isNot(contains('phone-demo-1')));
      expect(r.activePhoneId, 'phone-demo-2');
      expect(find.text('Demo Phone'), findsNothing);
    });

    testWidgets('forgetting the last phone shows the empty state with Add phone', (t) async {
      final h = await openPhones(t, scenario: 'connectedUsb');
      await tapOn(t, find.bySemanticsLabel('Forget Demo Phone'));
      expect(find.textContaining('No phone will be in use'), findsOneWidget);
      await t.tap(find.text('Forget'));
      await settle(t);
      expect((await h.api.phoneRoster()).phones, isEmpty);
      expect(find.text('No phone paired'), findsWidgets);
      expect(find.text('Pair with a code'), findsOneWidget);
    });

    testWidgets('a phone removed elsewhere leaves the roster', (t) async {
      final h = await openPhones(t, scenario: 'multiPhone');
      await advance(t, h, const Duration(seconds: 30));
      expect(find.text('Demo Phone'), findsNothing);
      expect(find.text('In use'), findsOneWidget);
    });
  });

  group('Bluetooth', () {
    testWidgets('no adapter in windows10Fallbacks: honest copy, no Find button', (t) async {
      await openPhones(t, scenario: 'windows10Fallbacks');
      expect(find.text(noBleAdapterCopy), findsOneWidget);
      expect(find.text('No adapter'), findsOneWidget);
      expect(find.text('Find'), findsNothing);
    });

    testWidgets('find and its result', (t) async {
      final h = await openPhones(t);
      await tapText(t, 'Find');
      expect(find.textContaining('Looking for the phone'), findsOneWidget);
      await advance(t, h, const Duration(seconds: 4));
      expect(find.textContaining('Found a paired phone nearby.'), findsOneWidget);
    });
  });

  group('vault', () {
    testWidgets('no Windows Hello: disabled with the reason', (t) async {
      await openPhones(t, scenario: 'windows10Fallbacks');
      expect(find.textContaining('Windows Hello is not set up on this PC'), findsOneWidget);
    });

    testWidgets('notSupported from vaultStatus: disabled with the reason', (t) async {
      await openPhones(t, before: (h) => h.api.failNext('vaultStatus', FailureCode.notSupported));
      expect(find.textContaining('Not available on this build yet'), findsOneWidget);
    });

    testWidgets('turning it on verifies first and never flips locally when verification is unavailable', (t) async {
      final h = await openPhones(t);
      expect(find.textContaining('Asks for your PIN'), findsOneWidget);
      await tapOn(t, find.descendant(of: find.byKey(const Key('vault-switch')), matching: find.byType(PixelSwitch)));
      expect(h.api.calls, contains('verifyHello'));
      expect(h.api.calls, isNot(contains('setVaultLockEnabled')));
      expect((await h.api.vaultStatus()).lockEnabled, isFalse);
      expect(find.textContaining('Not available on this build yet'), findsOneWidget);
    });
  });

  group('setup checklist', () {
    final now = DateTime.utc(2026, 12, 31, 9);
    SessionSnapshot session(ConnectionRoute route, SessionPhase phase, {FailureCode? err}) =>
        SessionSnapshot(sequence: 1, epoch: 1, route: route, phase: phase, since: now, usbPresent: route == ConnectionRoute.usb, wirelessMode: false, lastError: err);

    test('offline: nothing is claimed done', () {
      final steps = setupSteps(session: session(ConnectionRoute.disconnected, SessionPhase.idle), alerts: null, apps: null, usb: null, report: null, problems: const []);
      expect(steps.map((s) => s.id), ['companion', 'notificationAccess', 'allFilesAccess', 'restrictedSettings', 'usbDebugging', 'battery']);
      expect(steps.every((s) => s.state == SetupState.unknown), isTrue);
      expect(steps.every((s) => s.fix.isNotEmpty), isTrue);
    });

    test('connected over USB with a healthy listener', () {
      final steps = setupSteps(
        session: session(ConnectionRoute.usb, SessionPhase.connected),
        alerts: const AlertSnapshot(sequence: 1, listenerHealthy: true),
        apps: const [AppEntry(packageName: 'com.conduit.companion', label: 'Conduit', versionName: '2026.12', isSystem: false, isRunning: true, hasIcon: true)],
        usb: null,
        report: DiagnosticsReport(generatedAt: now, appInfo: const AppInfo(appVersion: 'x', buildNumber: 1, conduitApiVersion: 1), capabilities: const HostCapabilities(windowsMajor: 10, windowsBuild: 1, isWindows11: true), checks: const [
          DiagnosticCheck(id: 'allFilesAccess', label: 'All Files Access', status: CheckStatus.ok),
        ]),
        problems: const [],
      );
      final byId = {for (final s in steps) s.id: s};
      expect(byId['companion']!.state, SetupState.ok);
      expect(byId['companion']!.status, contains('2026.12'));
      expect(byId['notificationAccess']!.state, SetupState.ok);
      expect(byId['allFilesAccess']!.state, SetupState.ok);
      expect(byId['restrictedSettings']!.state, SetupState.ok);
      expect(byId['usbDebugging']!.state, SetupState.ok);
      expect(byId['battery']!.state, SetupState.unknown);
    });

    test('missing grants and an unauthorized cable', () {
      final steps = setupSteps(
        session: session(ConnectionRoute.searching, SessionPhase.backoff, err: FailureCode.adbUnauthorized),
        alerts: null,
        apps: null,
        usb: UsbPresence(attached: true, companionPresent: false, changedAt: now),
        report: null,
        problems: [Problem(id: 'allFilesAccess', severity: ProblemSeverity.warn, message: 'All Files Access is off on the phone.', since: now)],
      );
      final byId = {for (final s in steps) s.id: s};
      expect(byId['companion']!.state, SetupState.missing);
      expect(byId['allFilesAccess']!.state, SetupState.missing);
      expect(byId['usbDebugging']!.state, SetupState.missing);
      expect(byId['restrictedSettings']!.state, SetupState.unknown);
    });

    test('a broken notification listener is reported, not hidden', () {
      final steps = setupSteps(session: session(ConnectionRoute.wifiLan, SessionPhase.connected), alerts: const AlertSnapshot(sequence: 1, listenerHealthy: false), apps: null, usb: null, report: null, problems: const []);
      expect(steps.firstWhere((s) => s.id == 'notificationAccess').state, SetupState.missing);
      expect(steps.firstWhere((s) => s.id == 'usbDebugging').state, SetupState.unknown);
    });

    testWidgets('live: All Files Access off on the phone shows Needs you; Check again re-reads', (t) async {
      final h = await openPhones(t, scenario: 'filesPermissionDenied');
      expect(find.text('Not granted, so Files cannot open the phone\'s storage.'), findsOneWidget);
      expect(find.text('Needs you'), findsOneWidget);
      final before = h.api.calls.where((c) => c == 'runDiagnostics').length;
      await tapText(t, 'Check again');
      expect(h.api.calls.where((c) => c == 'runDiagnostics').length, before + 1);
    });
  });
}
