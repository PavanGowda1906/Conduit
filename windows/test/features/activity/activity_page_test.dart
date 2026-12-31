import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/features/activity/activity_log.dart';
import 'package:conduit_windows/features/activity/activity_page.dart';
import 'package:conduit_windows/shell/conduit_shell.dart';
import 'package:conduit_windows/shell/sections.dart';
import 'package:flutter_test/flutter_test.dart';

import '../../support/harness.dart';

Future<AppHarness> openActivity(WidgetTester t, String scenario) async {
  final h = await pumpConduit(t, scenario: scenario);
  ActivityLog.clock = () => h.api.now;
  addTearDown(() => ActivityLog.clock = DateTime.now);
  h.api.advance(Duration.zero); // problems the scenario starts with
  h.shell(t).go(ShellSection.activity);
  await settle(t);
  return h;
}

void main() {
  test('basenames of phone and Windows paths', () {
    expect(basenameOf('/sdcard/DCIM/Camera/IMG_0001.jpg'), 'IMG_0001.jpg');
    expect(basenameOf(r'C:\Users\Sam\Documents\a b.pdf'), 'a b.pdf');
    expect(basenameOf('plain.txt'), 'plain.txt');
  });

  testWidgets('transfers timeline follows the fake as it advances', (t) async {
    final h = await openActivity(t, 'transfersRunning');
    expect(find.byType(ActivityPage), findsOneWidget);
    for (final name in ['IMG_0001.jpg', 'slides.pdf', 'clip.mp4', 'notes.txt']) {
      expect(find.text(name), findsOneWidget);
    }
    expect(find.textContaining('/sdcard'), findsNothing);
    expect(find.text('Downloaded · 2.4 KB'), findsOneWidget);
    expect(find.text('5 min ago'), findsOneWidget);
    expect(find.text('Queued'), findsOneWidget);

    h.api.advance(const Duration(seconds: 3));
    await settle(t);
    expect(find.text('Downloaded · 4.2 MB'), findsOneWidget);
    expect(find.text('Upload failed · The phone is not connected'), findsOneWidget);
    expect(t.takeException(), isNull);
  });

  testWidgets('problems show severity and since; filters and Clear', (t) async {
    final h = await openActivity(t, 'filesPermissionDenied');
    expect(find.text('All Files Access is off on the phone.'), findsOneWidget);
    expect(find.text('Warning'), findsOneWidget);
    expect(find.text('Since just now'), findsOneWidget);

    h.env.messages.success('Sent to phone');
    await settle(t);
    expect(find.text('Sent to phone'), findsNWidgets(2)); // the message line and the timeline row

    await t.tap(find.bySemanticsLabel('Problems'));
    await settle(t);
    expect(find.text('All Files Access is off on the phone.'), findsOneWidget);
    expect(find.text('Sent to phone'), findsOneWidget);

    await t.tap(find.bySemanticsLabel('Actions'));
    await settle(t);
    expect(find.text('All Files Access is off on the phone.'), findsNothing);
    expect(find.text('Sent to phone'), findsNWidgets(2));

    await t.tap(find.bySemanticsLabel('All'));
    await t.tap(find.bySemanticsLabel('Clear'));
    await settle(t);
    expect(find.text('All Files Access is off on the phone.'), findsNothing);
    expect(h.api.calls, contains('clearTransferHistory'));
  });

  testWidgets('a problem that happens again comes back after Clear, newest first', (t) async {
    final h = await openActivity(t, 'filesPermissionDenied');
    await t.tap(find.bySemanticsLabel('Clear'));
    await settle(t);
    expect(find.text('All Files Access is off on the phone.'), findsNothing);
    h.env.problems.insert(0, Problem(id: 'allFilesAccess', severity: ProblemSeverity.error, message: 'All Files Access is off on the phone.', since: h.api.now, count: 2));
    h.env.messages.success('poke'); // any change rebuilds the page
    await settle(t);
    expect(find.text('All Files Access is off on the phone.'), findsOneWidget);
    expect(find.text('Error'), findsOneWidget);
    expect(find.textContaining('2 times'), findsOneWidget);
  });

  testWidgets('connection changes are recorded in words only', (t) async {
    final h = await openActivity(t, 'demo');
    await h.api.disconnect();
    await settle(t);
    await t.tap(find.bySemanticsLabel('Actions'));
    await settle(t);
    expect(find.text('Disconnected'), findsWidgets);
  });

  testWidgets('empty and offline states are honest', (t) async {
    await openActivity(t, 'disconnected');
    expect(find.text('Nothing yet'), findsOneWidget);
    expect(find.text('Transfers show here while the phone is connected.'), findsOneWidget);
  });

  group('goldens', () {
    for (final (name, look) in [('pixel', AppLook.pixel), ('glass', AppLook.liquidGlass)]) {
      testWidgets('activity, transfersRunning, $name', (t) async {
        final h = await openActivity(t, 'transfersRunning');
        await h.api.updateSettings(SettingsPatch(appearance: AppearanceSettingsPatch(look: look)));
        await settle(t);
        await expectLater(find.byType(ConduitShell), matchesGoldenFile('goldens/activity_${name}_1280.png'));
      });
    }
  });
}
