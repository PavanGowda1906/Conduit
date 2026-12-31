import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/design/look.dart';
import 'package:conduit_windows/features/settings/sections/appearance_section.dart';
import 'package:conduit_windows/features/settings/settings_page.dart';
import 'package:conduit_windows/shell/conduit_shell.dart';
import 'package:conduit_windows/shell/sections.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter_test/flutter_test.dart';

import '../support/harness.dart';

void main() {
  testWidgets('boots on the fake into Home with an honest status pill', (t) async {
    final h = await pumpConduit(t);
    expect(h.shell(t).section, ShellSection.home);
    expect(find.text('Connected over USB'), findsOneWidget);
    expect(find.bySemanticsLabel(RegExp('Connection: Connected over USB')), findsOneWidget);
  });

  testWidgets('disconnected scenario says so', (t) async {
    await pumpConduit(t, scenario: 'disconnected');
    expect(find.text('No phone paired'), findsWidgets);
  });

  testWidgets('pill navigation reaches every section, Alerts shows the unread badge', (t) async {
    final h = await pumpConduit(t);
    for (final s in ShellSection.values) {
      await t.tap(find.bySemanticsLabel(RegExp('^${RegExp.escape(s.label)}(, \\d+ unread)?\$')).first);
      await settle(t);
      expect(h.shell(t).section, s);
    }
    expect(find.bySemanticsLabel(RegExp(r'^Alerts, \d+ unread$')), findsOneWidget);
  });

  testWidgets('Ctrl+1..6 and Ctrl+, switch sections', (t) async {
    final h = await pumpConduit(t);
    for (final s in ShellSection.pill.reversed) {
      await t.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
      await t.sendKeyEvent([LogicalKeyboardKey.digit1, LogicalKeyboardKey.digit2, LogicalKeyboardKey.digit3, LogicalKeyboardKey.digit4, LogicalKeyboardKey.digit5, LogicalKeyboardKey.digit6][s.shortcutNumber! - 1]);
      await t.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
      await settle(t);
      expect(h.shell(t).section, s);
    }
    await t.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await t.sendKeyEvent(LogicalKeyboardKey.comma);
    await t.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    await settle(t);
    expect(h.shell(t).section, ShellSection.settings);
  });

  testWidgets('shell events navigate; deep links accept known routes only', (t) async {
    final h = await pumpConduit(t);
    h.api.simulateShellEvent(const TrayCommandEvent('open.files'));
    await settle(t);
    expect(h.shell(t).section, ShellSection.files);
    h.api.simulateShellEvent(const JumpListEvent('open.alerts'));
    await settle(t);
    expect(h.shell(t).section, ShellSection.alerts);
    h.api.simulateShellEvent(DeepLinkEvent(Uri.parse('conduit://open/apps')));
    await settle(t);
    expect(h.shell(t).section, ShellSection.apps);
    for (final bad in ['conduit://open/../../x', 'file:///C:/x', 'conduit://run/cmd', 'conduit://open/nope']) {
      h.api.simulateShellEvent(DeepLinkEvent(Uri.parse(bad)));
      await settle(t);
      expect(h.shell(t).section, ShellSection.apps, reason: bad);
    }
    h.api.simulateShellEvent(const SecondInstanceEvent(['--open=mirror', '--evil']));
    await settle(t);
    expect(h.shell(t).section, ShellSection.mirror);
  });

  testWidgets('the shell sends tray menu, icon state and a content-free tooltip to the host', (t) async {
    final h = await pumpConduit(t);
    final cfg = h.api.lastShellConfig!;
    expect(cfg.overlayIconState, OverlayIconState.connected);
    expect(cfg.systrayTooltip, 'Conduit: Connected over USB');
    expect(cfg.trayMenu.map((m) => m.id), containsAll(['open.home', 'mirror.start', 'sendToPhone', 'open.settings']));
    await h.api.disconnect();
    await settle(t);
    expect(h.api.lastShellConfig!.overlayIconState, OverlayIconState.none);
  });

  testWidgets('switching the look in Settings changes the surfaces at once and persists', (t) async {
    final h = await pumpConduit(t);
    h.shell(t).openSettings(SettingsSectionId.appearance);
    await settle(t);
    expect(find.byType(AppearanceSection), findsOneWidget);
    LookData look() => Look.of(t.element(find.byType(ConduitShell)));
    expect(look().glass, isFalse);
    await t.tap(find.bySemanticsLabel('Liquid Glass'));
    await settle(t);
    expect(look().glass, isTrue);
    expect((await h.api.getSettings()).appearance.look, AppLook.liquidGlass);
    expect(find.text('Glass'), findsOneWidget);
    await t.tap(find.bySemanticsLabel('Light'));
    await settle(t);
    expect((await h.api.getSettings()).appearance.colorMode, ColorMode.light);
  });

  testWidgets('settings survive a new environment on the same backend', (t) async {
    final h = await pumpConduit(t);
    await h.api.updateSettings(const SettingsPatch(appearance: AppearanceSettingsPatch(look: AppLook.liquidGlass, compact: true)));
    await settle(t);
    expect(Look.of(t.element(find.byType(ConduitShell))).compact, isTrue);
    expect(h.env.currentSettings.appearance.look, AppLook.liquidGlass);
  });

  testWidgets('high contrast / transparency off always shows the Pixel surfaces', (t) async {
    const data = LookData(look: AppLook.liquidGlass, reduceTransparency: true);
    expect(data.glass, isFalse);
    const clear = LookData(look: AppLook.liquidGlass, tint: 0);
    const tinted = LookData(look: AppLook.liquidGlass, tint: 1);
    expect(clear.glassOpacity, lessThan(tinted.glassOpacity));
    expect(clear.glassOpacity, greaterThanOrEqualTo(0.4));
  });

  testWidgets('Tab moves focus through the pill', (t) async {
    await pumpConduit(t);
    final before = FocusManager.instance.primaryFocus;
    for (var i = 0; i < 6; i++) {
      await t.sendKeyEvent(LogicalKeyboardKey.tab);
      await t.pump();
    }
    expect(FocusManager.instance.primaryFocus, isNot(before));
  });

  testWidgets('narrow windows keep the shell usable', (t) async {
    final h = await pumpConduit(t, size: const Size(720, 600));
    h.shell(t).go(ShellSection.settings);
    await settle(t);
    expect(t.takeException(), isNull);
    expect(find.text('Wallpaper & Style'), findsOneWidget);
  });

  group('goldens', () {
    for (final (name, look) in [('pixel', AppLook.pixel), ('glass', AppLook.liquidGlass)]) {
      for (final (w, h) in [(1280.0, 820.0), (760.0, 640.0)]) {
        testWidgets('settings appearance, $name, ${w.toInt()}x${h.toInt()}', (t) async {
          final app = await pumpConduit(t, size: Size(w, h));
          await app.api.updateSettings(SettingsPatch(appearance: AppearanceSettingsPatch(look: look)));
          app.shell(t).openSettings(SettingsSectionId.appearance);
          await settle(t);
          await expectLater(find.byType(ConduitShell), matchesGoldenFile('goldens/settings_${name}_${w.toInt()}.png'));
        });
      }
    }
  });
}
