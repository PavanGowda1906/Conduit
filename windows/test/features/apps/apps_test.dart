import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/bridge/fake_conduit_api.dart';
import 'package:conduit_windows/conduit_app.dart';
import 'package:conduit_windows/core/conduit_env.dart';
import 'package:conduit_windows/features/apps/apps_page.dart';
import 'package:conduit_windows/shell/conduit_shell.dart';
import 'package:conduit_windows/shell/sections.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart' show TextField;

import '../../support/harness.dart';

Future<AppHarness> openApps(WidgetTester t, {String scenario = 'demo'}) async {
  final h = await pumpConduit(t, scenario: scenario);
  h.shell(t).go(ShellSection.apps);
  await settle(t);
  return h;
}

/// The fake with one app whose package name is not valid (as a broken or hostile listing could send).
class _BadPackageApi extends FakeConduitApi {
  static const bad = AppEntry(packageName: 'com.example.x;rm -rf', label: 'Broken', versionName: '1', isSystem: false, isRunning: true, hasIcon: true);

  @override
  Future<List<AppEntry>> listApps({bool refresh = false}) async => [...await super.listApps(refresh: refresh), bad];
}

void main() {
  testWidgets('lists apps with counts, filters and search', (t) async {
    await openApps(t);
    expect(find.byType(AppsPage), findsOneWidget);
    expect(find.text('6 installed · 4 running'), findsOneWidget);
    for (final l in ['Messages', 'Notes', 'Browser', 'Music', 'Camera']) {
      expect(find.text(l), findsOneWidget, reason: l);
    }
    await t.tap(find.bySemanticsLabel('System'));
    await settle(t);
    expect(find.text('Camera'), findsOneWidget);
    expect(find.text('Notes'), findsNothing);
    await t.tap(find.bySemanticsLabel('Running'));
    await settle(t);
    expect(find.text('Notes'), findsNothing);
    expect(find.text('Messages'), findsOneWidget);
    await t.tap(find.bySemanticsLabel('User'));
    await settle(t);
    expect(find.text('Camera'), findsNothing);
    await t.tap(find.bySemanticsLabel('All'));
    await settle(t);
    await t.enterText(find.byType(TextField), 'example.bro');
    await settle(t);
    expect(find.text('Browser'), findsOneWidget);
    expect(find.text('Messages'), findsNothing);
    await t.enterText(find.byType(TextField), 'zzz');
    await settle(t);
    expect(find.text('No matching apps'), findsOneWidget);
  });

  testWidgets('icons load lazily, once per app', (t) async {
    final h = await openApps(t);
    expect(h.api.calls.where((c) => c == 'appIcon').length, 6);
    await t.enterText(find.byType(TextField), 'n');
    await settle(t);
    expect(h.api.calls.where((c) => c == 'appIcon').length, 6);
  });

  testWidgets('open on phone, force stop with confirmation, own window', (t) async {
    final h = await openApps(t);
    await t.tap(find.bySemanticsLabel('Open on phone').at(3)); // sorted: Browser, Camera, Conduit, Messages...
    await settle(t);
    expect(h.api.calls, contains('launchApp'));
    expect(find.text('Opened Messages on the phone'), findsOneWidget);

    await t.tap(find.bySemanticsLabel('Force stop Messages'));
    await settle(t);
    expect(find.text('Force stop Messages?'), findsOneWidget);
    await t.tap(find.bySemanticsLabel('Cancel'));
    await settle(t);
    expect(h.api.calls.contains('stopApp'), isFalse);
    await t.tap(find.bySemanticsLabel('Force stop Messages'));
    await settle(t);
    await t.tap(find.bySemanticsLabel('Force stop'));
    await settle(t);
    expect(h.api.calls, contains('stopApp'));
    expect(find.bySemanticsLabel('Force stop Messages'), findsNothing);
    expect(find.text('6 installed · 3 running'), findsOneWidget);

    await t.tap(find.bySemanticsLabel('Open Notes in its own window'));
    await settle(t);
    expect(h.api.calls, contains('openAppWindow'));
  });

  testWidgets('details and uninstall with confirmation', (t) async {
    final h = await openApps(t);
    await t.tap(find.bySemanticsLabel('Details for Notes'));
    await settle(t);
    expect(find.text('com.example.notes'), findsOneWidget);
    expect(find.text('2.0.1 (42)'), findsOneWidget);
    expect(find.text('Notifications, Storage'), findsOneWidget);
    await t.tap(find.bySemanticsLabel('Uninstall…'));
    await settle(t);
    expect(find.text('Uninstall Notes?'), findsOneWidget);
    await t.tap(find.bySemanticsLabel('Cancel'));
    await settle(t);
    expect(h.api.calls.contains('uninstallApp'), isFalse);
    expect(find.text('Notes'), findsOneWidget);

    await t.tap(find.bySemanticsLabel('Details for Notes'));
    await settle(t);
    await t.tap(find.bySemanticsLabel('Uninstall…'));
    await settle(t);
    await t.tap(find.bySemanticsLabel('Uninstall'));
    await settle(t);
    expect(h.api.calls, contains('uninstallApp'));
    expect(find.text('Notes'), findsNothing);
    expect(find.text('Uninstalled Notes'), findsOneWidget);
  });

  testWidgets('system apps and the companion cannot be uninstalled, and say why', (t) async {
    final h = await openApps(t);
    await t.tap(find.bySemanticsLabel('Details for Camera'));
    await settle(t);
    expect(find.textContaining('System apps cannot be uninstalled'), findsOneWidget);
    expect(find.bySemanticsLabel('Uninstall…'), findsNothing);
    await t.tap(find.text('Close').last);
    await settle(t);
    await t.tap(find.bySemanticsLabel('Details for Conduit'));
    await settle(t);
    expect(find.textContaining('Uninstall it on the phone itself'), findsOneWidget);
    expect(find.bySemanticsLabel('Uninstall…'), findsNothing);
    await t.tap(find.text('Close').last);
    await settle(t);
    expect(h.api.calls.contains('uninstallApp'), isFalse);
    // The fake (like the core) refuses them too.
    await expectLater(h.api.uninstallApp('com.example.camera'), throwsA(isA<ConduitFailure>().having((f) => f.code, 'code', FailureCode.permissionDenied)));
  });

  testWidgets('install APK: pick an .apk, progress, done', (t) async {
    final h = await openApps(t);
    await t.tap(find.bySemanticsLabel('Install APK'));
    await settle(t);
    expect(h.api.calls, containsAllInOrder(['pickFile', 'installApk']));
    expect(find.text('Installing the app on the phone…'), findsOneWidget);
    expect(find.bySemanticsLabel('Installing…'), findsOneWidget);
    h.api.advance(const Duration(seconds: 4));
    await settle(t);
    expect(find.text('Installed Sample'), findsOneWidget);
    expect(find.text('Sample'), findsOneWidget);
    expect(find.text('Installing the app on the phone…'), findsNothing);
  });

  testWidgets('install APK: cancelled dialog, wrong file and a phone refusal', (t) async {
    final h = await openApps(t);
    h.api.nextPickedFile = null;
    await t.tap(find.bySemanticsLabel('Install APK'));
    await settle(t);
    expect(h.api.calls.contains('installApk'), isFalse);
    h.api.nextPickedFile = r'C:\Demo\Downloads\notes.txt';
    await t.tap(find.bySemanticsLabel('Install APK'));
    await settle(t);
    expect(h.api.calls.contains('installApk'), isFalse);
    expect(find.text('That value is not valid'), findsOneWidget);
    h.api.nextPickedFile = r'C:\Demo\Downloads\sample.apk';
    h.api.failNext('installApk', FailureCode.adbUnauthorized);
    await t.tap(find.bySemanticsLabel('Install APK'));
    await settle(t);
    expect(find.text('USB debugging is not allowed yet'), findsOneWidget);
  });

  testWidgets('offline shows the connect state', (t) async {
    await openApps(t, scenario: 'pairedOffline');
    expect(find.text('Phone not connected'), findsOneWidget);
    expect(find.bySemanticsLabel('Install APK'), findsNothing);
  });

  testWidgets('an invalid package name is never sent to the phone', (t) async {
    await loadAppFonts();
    t.view.physicalSize = const Size(1280, 820);
    t.view.devicePixelRatio = 1;
    addTearDown(t.view.reset);
    final api = _BadPackageApi();
    final env = ConduitEnv(api);
    await t.runAsync(env.start);
    await t.pumpWidget(ConduitApp(env: env));
    await settle(t);
    addTearDown(() async {
      await t.pumpWidget(const SizedBox());
      env.dispose();
    });
    t.state<ConduitShellState>(find.byType(ConduitShell)).go(ShellSection.apps);
    await settle(t);
    expect(find.text('Broken'), findsOneWidget);
    final before = api.calls.length;
    for (final label in ['Force stop Broken', 'Open Broken in its own window', 'Details for Broken']) {
      await t.tap(find.bySemanticsLabel(label));
      await settle(t);
      expect(find.text('Conduit will not act on this app'), findsOneWidget, reason: label);
    }
    await t.tap(find.bySemanticsLabel('Open on phone').first); // Broken sorts first
    await settle(t);
    expect(api.calls.skip(before).where((c) => ['launchApp', 'stopApp', 'openAppWindow', 'appDetails', 'uninstallApp'].contains(c)), isEmpty);
    expect(api.calls.where((c) => c == 'appIcon').length, 6);
  });

  group('goldens', () {
    for (final (name, look) in [('pixel', AppLook.pixel), ('glass', AppLook.liquidGlass)]) {
      testWidgets('apps demo, $name', (t) async {
        final h = await openApps(t);
        await h.api.updateSettings(SettingsPatch(appearance: AppearanceSettingsPatch(look: look)));
        await settle(t);
        await expectLater(find.byType(ConduitShell), matchesGoldenFile('goldens/apps_demo_$name.png'));
      });
    }
  });
}
