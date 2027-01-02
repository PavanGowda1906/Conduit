import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/features/settings/sections/general_section.dart';
import 'package:conduit_windows/features/settings/settings_page.dart';
import 'package:conduit_windows/features/settings/settings_widgets.dart';
import 'package:conduit_windows/shell/sections.dart';
import 'package:conduit_windows/ui/pixel/controls.dart';
import 'package:flutter_test/flutter_test.dart';

import '../../support/harness.dart';

Finder switchOf(String title) => find.descendant(of: find.widgetWithText(SettingsSwitchRow, title), matching: find.byType(PixelSwitch));

Future<void> tapIn(WidgetTester t, Finder f) async {
  await t.ensureVisible(f);
  await t.pump();
  await t.tap(f);
  await settle(t);
}

void main() {
  testWidgets('General: start, minimized and tray persist and reach the shell config', (t) async {
    final h = await pumpConduit(t);
    h.shell(t).openSettings(SettingsSectionId.general);
    await settle(t);
    await tapIn(t, switchOf('Start with Windows'));
    await tapIn(t, switchOf('Start minimized'));
    await tapIn(t, switchOf('Close to tray'));
    final s = (await h.api.getSettings()).shell;
    expect((s.startOnLogin, s.startMinimized, s.closeToTray), (true, true, false));
    expect(h.api.lastShellConfig!.startOnLogin, isTrue);
    expect(h.api.lastShellConfig!.closeToTray, isFalse);
    expect(find.text('Closing the window quits Conduit.'), findsOneWidget);
    // Away and back: the rows read the stored values again.
    h.shell(t).go(ShellSection.home);
    await settle(t);
    expect(find.text('Starts with Windows · closing quits'), findsOneWidget);
    h.shell(t).openSettings(SettingsSectionId.general);
    await settle(t);
    expect(t.widget<SettingsSwitchRow>(find.widgetWithText(SettingsSwitchRow, 'Start with Windows')).value, isTrue);
  });

  testWidgets('General: keep awake and clipboard persist; SMTC is off with its reason', (t) async {
    final h = await pumpConduit(t, scenario: 'windows10Fallbacks');
    h.shell(t).openSettings(SettingsSectionId.general);
    await settle(t);
    await tapIn(t, switchOf('Keep this PC awake while mirroring'));
    await tapIn(t, switchOf('Sync clipboard'));
    final s = await h.api.getSettings();
    expect(s.mirror.keepAwake, isFalse);
    expect(s.clipboard.syncEnabled, isFalse);
    expect(find.text(GeneralSection.smtcReason), findsOneWidget);
    final smtc = t.widget<SettingsSwitchRow>(find.widgetWithText(SettingsSwitchRow, 'Phone media in Windows media controls'));
    expect((smtc.enabled, smtc.value), (false, false));
  });

  testWidgets('Connection: transport mode, network cable and sensitive apps persist', (t) async {
    final h = await pumpConduit(t);
    h.shell(t).openSettings(SettingsSectionId.connection);
    await settle(t);
    expect(find.textContaining('Off. Conduit uses whatever network'), findsOneWidget);
    await tapIn(t, find.bySemanticsLabel('USB only'));
    expect((await h.api.getSettings()).connection.transportMode, TransportMode.usbOnly);
    await tapIn(t, switchOf('Use a network cable'));
    var c = (await h.api.getSettings()).connection;
    expect((c.useNetworkCable, c.cableInterfaceIndex), (true, 12));
    expect(find.textContaining('through Ethernet (192.168.50.20)'), findsOneWidget);
    await tapIn(t, switchOf('Use a network cable'));
    c = (await h.api.getSettings()).connection;
    expect((c.useNetworkCable, c.cableInterfaceIndex), (false, null));
    await tapIn(t, switchOf('Hide sensitive apps'));
    expect((await h.api.getSettings()).connection.hideSensitiveApps, isFalse);
    h.shell(t).go(ShellSection.home);
    await settle(t);
    expect(find.text('Mode: USB only'), findsOneWidget);
  });
}
