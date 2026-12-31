import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/features/alerts/alerts_page.dart';
import 'package:conduit_windows/features/alerts/call_card.dart';
import 'package:conduit_windows/features/settings/sections/alerts_section.dart';
import 'package:conduit_windows/features/settings/settings_page.dart';
import 'package:conduit_windows/shell/conduit_shell.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter_test/flutter_test.dart';

import '../../support/harness.dart';
import 'alerts_harness.dart';

Finder textHas(String s) => find.textContaining(s, findRichText: true);

/// Turns off "hide sensitive apps" and re-reads the list (the fake applies the setting on its next snapshot).
Future<void> showSensitive(WidgetTester t, AppHarness h) async {
  await h.api.updateSettings(const SettingsPatch(connection: ConnectionSettingsPatch(hideSensitiveApps: false)));
  await t.runAsync(h.env.alerts.refresh);
  await settle(t);
}

void main() {
  group('list', () {
    testWidgets('demo: ongoing pinned, Today, Earlier with the stale alert, sensitive hidden', (t) async {
      await pumpAlerts(t);
      expect(find.byType(AlertsPage), findsOneWidget);
      for (final s in ['Ongoing', 'Today', 'Sam', 'Lunch at 1?', 'Weekly report', 'No longer on the phone', 'Hidden for privacy']) {
        expect(find.text(s), findsWidgets, reason: s);
      }
      expect(textHas('482913'), findsNothing);
      expect(textHas('482 913'), findsNothing);
      expect(textHas('Sign-in code'), findsNothing);
      expect(find.text('Live from your phone. 2 new.'), findsOneWidget);
    });

    testWidgets('alerts from an earlier day go under Earlier', (t) async {
      final h = await pumpAlerts(t);
      h.api.pushAlert(AlertItem(id: 'old', phoneId: 'p', appLabel: 'Calendar', title: 'Old reminder', when: h.api.now.subtract(const Duration(days: 2))));
      await settle(t);
      expect(find.text('Earlier'), findsOneWidget);
      expect(find.text('2 d ago'), findsOneWidget);
    });

    testWidgets('empty list, and the call card answers without any caller identity', (t) async {
      final h = await pumpAlerts(t, scenario: 'ringingCall');
      expect(find.text('No alerts'), findsOneWidget);
      expect(find.text('Incoming call'), findsOneWidget);
      expect(textHas('does not share who is calling'), findsOneWidget);
      await t.tap(find.bySemanticsLabel('Answer'));
      await settle(t);
      expect(h.env.call.value!.phase, CallPhase.active);
      expect(find.text('On a call'), findsOneWidget);
      await t.tap(find.bySemanticsLabel('Hang up'));
      await settle(t);
      expect(find.byType(CallCard), findsNothing);
    });

    testWidgets('decline from the card', (t) async {
      final h = await pumpAlerts(t, scenario: 'ringingCall');
      await t.tap(find.bySemanticsLabel('Decline'));
      await settle(t);
      expect(h.env.call.value!.phase, CallPhase.idle);
      expect(h.api.calls, contains('declineCall'));
    });

    testWidgets('a burst arrives live', (t) async {
      final h = await pumpAlerts(t, scenario: 'alertsBurst');
      await advance(t, h, const Duration(seconds: 16));
      expect(find.text('New message 8'), findsOneWidget);
      expect(find.text('Live from your phone. 10 new.'), findsOneWidget);
    });

    testWidgets('quiet hours: Focus banner and the quiet count in the Silent section', (t) async {
      await pumpAlerts(t, scenario: 'alertsQuietHours');
      expect(textHas('Focus is on (Quiet hours)'), findsOneWidget);
      expect(find.text('Silent'), findsOneWidget);
      expect(textHas('3 came in quietly'), findsOneWidget);
    });

    testWidgets('Focus queue: the page offers to show what waited, which pops them up', (t) async {
      final h = await pumpAlerts(t, scenario: 'focusAssistQueue');
      await advance(t, h, const Duration(seconds: 9));
      expect(textHas('3 waiting'), findsOneWidget);
      expect(find.text('New message 3'), findsOneWidget);
      expect(h.api.presentedOverlays, isEmpty);
      await t.tap(find.bySemanticsLabel('Show now'));
      await settle(t);
      expect(h.api.presentedOverlays.where((s) => s.kind == OverlayKind.alert), hasLength(3));
      expect(textHas('waiting'), findsNothing);
    });

    testWidgets('an unhealthy listener gets an honest banner that says how to fix it', (t) async {
      await pumpAlerts(t, api: UnhealthyListenerApi(scenario: 'connectedUsb'));
      expect(textHas('not sending notifications to Conduit'), findsOneWidget);
      expect(textHas('Notification access'), findsOneWidget);
    });

    testWidgets('offline with no alerts says so', (t) async {
      await pumpAlerts(t, scenario: 'pairedOffline');
      expect(find.text('Phone not connected'), findsOneWidget);
    });
  });

  group('codes', () {
    testWidgets('without a private clipboard the copy button is disabled and says why', (t) async {
      final h = await pumpAlerts(t);
      await showSensitive(t, h);
      expect(find.text('Copy 482 913'), findsOneWidget);
      expect(textHas('needs the private clipboard'), findsOneWidget);
    });

    testWidgets('tap to copy hands the code over once and never logs it', (t) async {
      final logs = <String>[];
      final old = debugPrint;
      debugPrint = (m, {wrapWidth}) => logs.add(m ?? '');
      addTearDown(() => debugPrint = old);
      final copied = <(String, String)>[];
      final h = await pumpAlerts(t, copyOtp: (id, code) async => copied.add((id, code)));
      await showSensitive(t, h);
      await t.tap(find.bySemanticsLabel('Copy 482 913'));
      await settle(t);
      expect(copied, [('a-2', '482913')]);
      expect(find.text('Copied'), findsOneWidget);
      await t.pump(const Duration(seconds: 2));
      expect(find.text('Copy 482 913'), findsOneWidget);
      expect(logs.where((l) => l.contains('482913') || l.contains('482 913')), isEmpty);
    });

    testWidgets('the OTP setting off removes the copy affordance', (t) async {
      final h = await pumpAlerts(t, copyOtp: (_, _) async {});
      await h.api.updateSettings(const SettingsPatch(alerts: AlertSettingsPatch(otpActions: false)));
      await showSensitive(t, h);
      expect(textHas('Copy 482'), findsNothing);
    });
  });

  group('actions', () {
    testWidgets('dismiss one, dismiss all (ongoing stays), send a test alert', (t) async {
      final h = await pumpAlerts(t);
      await t.tap(find.bySemanticsLabel('Dismiss').first);
      await settle(t);
      expect(find.text('Sam'), findsNothing);
      expect(h.api.calls, contains('dismissAlert'));
      await t.tap(find.bySemanticsLabel('Dismiss all'));
      await settle(t);
      expect(find.text('Weekly report'), findsNothing);
      expect(find.text('Now playing'), findsOneWidget);
      await t.tap(find.bySemanticsLabel('Send test alert'));
      await settle(t);
      expect(find.text('Test alert'), findsOneWidget);
      expect(textHas('asks the phone to post a sample alert'), findsOneWidget);
    });
  });

  group('settings', () {
    Future<void> open(WidgetTester t, AppHarness h) async {
      h.shell(t).openSettings(SettingsSectionId.alerts);
      await settle(t);
      expect(find.byType(AlertsSettingsSection), findsOneWidget);
    }

    testWidgets('controls persist; generic toast is off by default with the Action Center warning', (t) async {
      final h = await pumpAlerts(t, openAlerts: false);
      await open(t, h);
      expect(textHas('Action Center'), findsOneWidget);
      expect((await h.api.getSettings()).alerts.genericSystemToast, isFalse);
      await t.tap(find.bySemanticsLabel('Bottom right'));
      await settle(t);
      await t.ensureVisible(find.bySemanticsLabel('Skip'));
      await settle(t);
      await t.tap(find.bySemanticsLabel('Skip'));
      await settle(t);
      final s = (await h.api.getSettings()).alerts;
      expect((s.overlayPosition, s.focusModeBehavior), (OverlayPosition.bottomRight, FocusBehavior.suppress));
      expect(find.text('Sample alert'), findsOneWidget);
    });

    testWidgets('generic toast is disabled with a reason when Windows cannot show it', (t) async {
      final h = await pumpAlerts(t, scenario: 'windows10Fallbacks', openAlerts: false);
      await open(t, h);
      expect(textHas('not available to Conduit on this PC'), findsOneWidget);
    });
  });

  group('goldens', () {
    for (final (name, look) in [('pixel', AppLook.pixel), ('glass', AppLook.liquidGlass)]) {
      for (final scenario in ['demo', 'ringingCall']) {
        testWidgets('alerts $scenario, $name, 1280x820', (t) async {
          final h = await pumpAlerts(t, scenario: scenario);
          await h.api.updateSettings(SettingsPatch(appearance: AppearanceSettingsPatch(look: look)));
          await settle(t);
          await expectLater(find.byType(ConduitShell), matchesGoldenFile('goldens/alerts_${scenario}_$name.png'));
        });
      }
    }
  });
}
