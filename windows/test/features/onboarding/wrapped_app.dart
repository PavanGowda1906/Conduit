// Boots the contract app like pumpConduit, but with the shell wrapped (OnboardingGate, ShellFilesListener), the
// way the app mounts them under its theme.

import 'package:conduit_windows/bridge/fake_conduit_api.dart';
import 'package:conduit_windows/core/conduit_env.dart';
import 'package:conduit_windows/design/look.dart';
import 'package:conduit_windows/shell/conduit_shell.dart';
import 'package:conduit_windows/theme/pixel_theme.dart';
import 'package:conduit_windows/theme/typography.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart' show MaterialApp, Material, MaterialType;

import '../../support/harness.dart';

Future<AppHarness> pumpWrapped(WidgetTester t, {String scenario = 'demo', Size size = const Size(1280, 820), required Widget Function(Widget shell) wrap, ShellHooks? hooks}) async {
  await loadAppFonts();
  t.view.physicalSize = size;
  t.view.devicePixelRatio = 1;
  addTearDown(t.view.reset);
  final api = FakeConduitApi(scenario: scenario);
  final env = ConduitEnv(api);
  await t.runAsync(env.start);
  await t.pumpWidget(ConduitScope(
    env: env,
    child: ListenableBuilder(
      listenable: env.settings,
      builder: (context, _) {
        final a = env.currentSettings.appearance;
        final palette = paletteFor(a, platformBrightness: Brightness.dark);
        return MaterialApp(
          debugShowCheckedModeBanner: false,
          builder: (context, child) => Look(
            data: LookData(look: a.look, tint: a.glassTint, compact: a.compact),
            child: AnimatedPixelTheme(
              palette: palette,
              child: Material(type: MaterialType.transparency, child: DefaultTextStyle(style: PixelType.bodyMedium.copyWith(color: palette.onSurface), child: child!)),
            ),
          ),
          home: wrap(ConduitShell(hooks: hooks)),
        );
      },
    ),
  ));
  await settle(t);
  addTearDown(() async {
    await t.pumpWidget(const SizedBox());
    env.dispose();
  });
  return AppHarness(api, env);
}
