import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/design/look.dart';
import 'package:conduit_windows/features/home/home_page.dart';
import 'package:conduit_windows/features/onboarding/onboarding.dart';
import 'package:conduit_windows/shell/conduit_shell.dart';
import 'package:conduit_windows/shell/sections.dart';
import 'package:flutter_test/flutter_test.dart';

import '../../support/harness.dart';
import 'wrapped_app.dart';

Future<AppHarness> pumpGate(WidgetTester t, String scenario) => pumpWrapped(t, scenario: scenario, wrap: (shell) => OnboardingGate(child: shell));

Finder get wizard => find.byType(OnboardingWizard);

Future<void> tapLabel(WidgetTester t, String label) async {
  final f = find.bySemanticsLabel(label).last;
  await t.ensureVisible(f);
  await t.pump();
  await t.tap(f);
  await settle(t);
}

/// Runs setup again from inside the shell (paired scenarios never open it on their own).
Future<void> runSetupAgain(WidgetTester t, {OnboardingStep at = OnboardingStep.privacy}) async {
  Onboarding.show(t.element(find.byType(HomePage)));
  await settle(t);
  if (at != OnboardingStep.privacy) await tapLabel(t, 'Step ${at.index + 1}: ${at.title}');
}

void main() {
  testWidgets('opens on a fresh profile with no phone, over the app and below the title bar', (t) async {
    await pumpGate(t, 'disconnected');
    expect(wizard, findsOneWidget);
    expect(find.text('Set up Conduit'), findsOneWidget);
    expect(find.text('Conduit stays between this PC and your phone'), findsOneWidget);
    expect(find.byType(StatusPill), findsOneWidget);
    expect(find.text('Use in demo mode'), findsOneWidget);
  });

  testWidgets('does not open when a phone is paired (demo)', (t) async {
    await pumpGate(t, 'demo');
    expect(wizard, findsNothing);
  });

  testWidgets('every step can be skipped, the escape stays visible, and Done closes it for good', (t) async {
    final h = await pumpGate(t, 'disconnected');
    for (final s in OnboardingStep.values.skip(1)) {
      await tapLabel(t, 'Skip this step');
      expect(find.text(s.title), findsWidgets, reason: s.name);
      expect(find.text('Use in demo mode'), findsOneWidget, reason: s.name);
      expect(t.takeException(), isNull, reason: s.name);
    }
    expect(find.text('Skip this step'), findsNothing);
    expect(find.text('No phone paired yet.'), findsOneWidget);
    await tapLabel(t, 'Back');
    expect(find.text('Pick the look'), findsWidgets);
    await tapLabel(t, 'Continue');
    await tapLabel(t, 'Start using Conduit');
    expect(wizard, findsNothing);
    expect(Onboarding.dismissed(h.env), isTrue);
  });

  testWidgets('"Use in demo mode" escapes at once and lands on Home with an honest message', (t) async {
    final h = await pumpGate(t, 'disconnected');
    await tapLabel(t, 'Step 4: Connect and pair');
    await tapLabel(t, 'Use in demo mode');
    expect(wizard, findsNothing);
    expect(h.shell(t).section, ShellSection.home);
    expect(find.text('Exploring Conduit without a phone'), findsOneWidget);
  });

  testWidgets('the look choice applies at once and persists', (t) async {
    final h = await pumpGate(t, 'disconnected');
    await tapLabel(t, 'Step 6: Pick the look');
    await tapLabel(t, 'Liquid Glass');
    expect((await h.api.getSettings()).appearance.look, AppLook.liquidGlass);
    expect(Look.of(t.element(wizard)).glass, isTrue);
    await tapLabel(t, 'Pixel');
    expect((await h.api.getSettings()).appearance.look, AppLook.pixel);
  });

  testWidgets('never claims a phone grant while the phone cannot be checked', (t) async {
    await pumpGate(t, 'disconnected');
    await tapLabel(t, 'Step 5: Permissions');
    expect(find.text('Notification access'), findsOneWidget);
    expect(find.text('All Files Access'), findsOneWidget);
    expect(find.text('Allowed'), findsNothing);
    expect(find.text('Not checked'), findsWidgets);
    expect(find.text('Connect the phone to check.'), findsNWidgets(2));
  });

  testWidgets('with a connected phone the checklist shows what the phone reported, including what is missing', (t) async {
    final h = await pumpGate(t, 'filesPermissionDenied');
    expect(wizard, findsNothing);
    await runSetupAgain(t, at: OnboardingStep.grants);
    expect(find.text('Allowed'), findsOneWidget); // notification access
    expect(find.text('Not allowed'), findsOneWidget); // All Files Access
    expect(find.text('Phone > Settings > Apps > Conduit > All files access.'), findsOneWidget);
    final before = h.api.calls.where((c) => c == 'runDiagnostics').length;
    await tapLabel(t, 'Check again');
    expect(h.api.calls.where((c) => c == 'runDiagnostics').length, before + 1);
  });

  testWidgets('a failing diagnostics run says so with Retry', (t) async {
    await pumpGate(t, 'errorScan');
    await runSetupAgain(t, at: OnboardingStep.grants);
    expect(find.text('Something went wrong'), findsOneWidget);
    expect(find.text('Allowed'), findsNothing);
  });

  testWidgets('pairing opens Settings > Phones and setup comes back where it was', (t) async {
    final h = await pumpGate(t, 'disconnected');
    await tapLabel(t, 'Step 4: Connect and pair');
    await tapLabel(t, 'Open Settings > Phones');
    expect(wizard, findsNothing);
    expect(h.shell(t).section, ShellSection.settings);
    expect(find.text('Back to setup'), findsOneWidget);
    await tapLabel(t, 'Back to setup');
    expect(find.text('Connect and pair'), findsWidgets);
    expect(find.text('No phone paired yet.'), findsOneWidget);
  });

  testWidgets('steps re-check live: Check again probes the phone', (t) async {
    final h = await pumpGate(t, 'pairingCode');
    await tapLabel(t, 'Step 3: USB debugging');
    expect(find.text('A phone is on USB. Turn on USB debugging and tap Allow.'), findsOneWidget);
    await tapLabel(t, 'Check again');
    expect(h.api.calls, contains('probeNow'));
  });

  testWidgets('Run setup again works without a gate, as a page over the app', (t) async {
    final h = await pumpConduit(t);
    await runSetupAgain(t);
    expect(wizard, findsOneWidget);
    await tapLabel(t, 'Use in demo mode');
    expect(wizard, findsNothing);
    expect(h.shell(t).section, ShellSection.home);
  });

  group('goldens', () {
    for (final (name, look) in [('pixel', AppLook.pixel), ('glass', AppLook.liquidGlass)]) {
      testWidgets('onboarding first step, $name', (t) async {
        final h = await pumpGate(t, 'disconnected');
        await h.api.updateSettings(SettingsPatch(appearance: AppearanceSettingsPatch(look: look)));
        await settle(t);
        await expectLater(find.byType(OnboardingGate), matchesGoldenFile('goldens/onboarding_${name}_1280.png'));
      });
    }
  });
}
