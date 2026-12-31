// Test harness for the contract app: real bundled fonts (so goldens match across machines), a FakeConduitApi
// on a fixed clock, and a window size.

import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/bridge/fake_conduit_api.dart';
import 'package:conduit_windows/conduit_app.dart';
import 'package:conduit_windows/core/conduit_env.dart';
import 'package:conduit_windows/shell/conduit_shell.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';

bool _fontsLoaded = false;

Future<void> loadAppFonts() async {
  if (_fontsLoaded) return;
  _fontsLoaded = true;
  for (final (family, file) in [('PlusJakartaSans', 'assets/fonts/PlusJakartaSans.ttf'), ('MaterialSymbolsRounded', 'assets/fonts/MaterialSymbolsRounded.ttf')]) {
    await (FontLoader(family)..addFont(rootBundle.load(file))).load();
  }
}

class AppHarness {
  AppHarness(this.api, this.env);

  final FakeConduitApi api;
  final ConduitEnv env;

  ConduitShellState shell(WidgetTester t) => t.state<ConduitShellState>(find.byType(ConduitShell));
}

/// Boots the contract app on [scenario] at [size] and lets the first snapshots arrive.
/// First-run setup stays closed unless [onboarding] is true (it covers the app when no phone is paired).
Future<AppHarness> pumpConduit(WidgetTester t, {String scenario = 'demo', Size size = const Size(1280, 820), ShellHooks? hooks, bool onboarding = false}) async {
  await loadAppFonts();
  t.view.physicalSize = size;
  t.view.devicePixelRatio = 1;
  addTearDown(t.view.reset);
  final api = FakeConduitApi(scenario: scenario);
  if (!onboarding) await api.updateSettings(const SettingsPatch(onboardingDone: true));
  final env = ConduitEnv(api);
  await t.runAsync(env.start);
  await t.pumpWidget(ConduitApp(env: env, hooks: hooks));
  await settle(t);
  addTearDown(() async {
    await t.pumpWidget(const SizedBox());
    env.dispose();
  });
  return AppHarness(api, env);
}

/// Pumps through transitions without waiting on endless animations (pulsing dots, squiggles).
Future<void> settle(WidgetTester t, [Duration total = const Duration(milliseconds: 800)]) async {
  await t.runAsync(() => Future<void>.delayed(Duration.zero));
  for (var i = 0; i < 8; i++) {
    await t.pump(total ~/ 8);
  }
}
