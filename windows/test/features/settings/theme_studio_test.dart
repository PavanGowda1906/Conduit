import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/features/settings/theme_studio.dart';
import 'package:conduit_windows/shell/conduit_shell.dart';
import 'package:conduit_windows/theme/palette.dart';
import 'package:conduit_windows/theme/pixel_theme.dart';
import 'package:conduit_windows/theme/terminal_themes.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart' show TextField;

import '../../support/harness.dart';

/// Boots the app and shows [ThemeStudio] over it, inside the app's palette, look and environment.
Future<AppHarness> pumpStudio(WidgetTester t) async {
  await t.runAsync(BundledThemes.load);
  final h = await pumpConduit(t, size: const Size(1280, 1100));
  Navigator.of(t.element(find.byType(ConduitShell))).overlay!.insert(OverlayEntry(
        builder: (_) => const Align(alignment: Alignment.topCenter, child: SizedBox(width: 900, child: SingleChildScrollView(child: ThemeStudio()))),
      ));
  await settle(t);
  return h;
}

PixelPalette appPalette(WidgetTester t) => PixelTheme.of(t.element(find.byType(ThemeStudio)));

void main() {
  testWidgets('picking a Material You preset persists and recolours the app', (t) async {
    final h = await pumpStudio(t);
    final before = appPalette(t);
    await t.tap(find.bySemanticsLabel('Sage'));
    await settle(t);
    expect((await h.api.getSettings()).appearance.themeId, 'monet:sage');
    expect(appPalette(t), PixelPalette.forPreset(MonetSeedPreset.sage, isDark: true));
    expect(appPalette(t).primaryContainer, isNot(before.primaryContainer));
    expect(find.bySemanticsLabel('Sage, selected'), findsOneWidget);
  });

  testWidgets('a bundled terminal theme is found, persisted as terminal:<name> and applied', (t) async {
    final h = await pumpStudio(t);
    await t.tap(find.bySemanticsLabel('Terminal themes'));
    await settle(t);
    await t.enterText(find.descendant(of: find.byType(ThemeStudio), matching: find.byType(TextField)), 'dracula');
    await settle(t, const Duration(milliseconds: 200));
    await t.tap(find.bySemanticsLabel('Dracula, dark'));
    await settle(t);
    expect((await h.api.getSettings()).appearance.themeId, 'terminal:Dracula');
    final dracula = BundledThemes.byName('Dracula')!;
    expect(appPalette(t).surface, dracula.background.color);
    expect(find.bySemanticsLabel('Current theme Dracula'), findsOneWidget);
  });

  testWidgets('both looks are previewed side by side', (t) async {
    await pumpStudio(t);
    final looks = t.widgetList<LookPreview>(find.byType(LookPreview)).map((p) => p.look.look).toList();
    expect(looks, [AppLook.pixel, AppLook.liquidGlass]);
    expect(find.bySemanticsLabel(RegExp('^Liquid Glass preview')), findsOneWidget);
  });

  testWidgets('an unknown or damaged theme id falls back to Pixel Blue', (t) async {
    final h = await pumpStudio(t);
    await h.api.updateSettings(const SettingsPatch(appearance: AppearanceSettingsPatch(themeId: 'terminal:No Such Theme')));
    await settle(t);
    expect(appPalette(t), PixelPalette.forPreset(MonetSeedPreset.pixelBlue, isDark: true));
    await h.api.updateSettings(const SettingsPatch(appearance: AppearanceSettingsPatch(themeId: 'garbage')));
    await settle(t);
    expect(appPalette(t), PixelPalette.forPreset(MonetSeedPreset.pixelBlue, isDark: true));
    expect(t.takeException(), isNull);
  });

  testWidgets('Theme Studio golden, pixel', (t) async {
    await pumpStudio(t);
    await expectLater(find.byType(ThemeStudio), matchesGoldenFile('goldens/theme_studio_pixel.png'));
  });
}
