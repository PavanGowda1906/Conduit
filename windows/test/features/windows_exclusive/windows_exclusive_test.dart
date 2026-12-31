import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/features/windows_exclusive/shell_files_listener.dart';
import 'package:conduit_windows/features/windows_exclusive/windows_integration_settings.dart';
import 'package:conduit_windows/shell/conduit_shell.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter_test/flutter_test.dart';

import '../../support/harness.dart';
import '../onboarding/wrapped_app.dart';

const _paths = [r'C:\Users\Sam\Documents\report.pdf', r'C:\Users\Sam\Pictures\beach day.jpg'];

Future<AppHarness> pumpListener(WidgetTester t, {String scenario = 'demo', ShellHooks? hooks}) =>
    pumpWrapped(t, scenario: scenario, hooks: hooks, wrap: (shell) => ShellFilesListener(hooks: hooks, child: shell));

Future<void> tapLabel(WidgetTester t, String label) async {
  await t.tap(find.bySemanticsLabel(label).last);
  await settle(t);
}

int callsTo(AppHarness h, String m) => h.api.calls.where((c) => c == m).length;

void main() {
  testWidgets('incoming shell files wait on a card with basenames only; nothing uploads before Send', (t) async {
    final h = await pumpListener(t);
    h.api.simulateIncomingShellFiles(_paths);
    await settle(t);
    expect(find.text('Send 2 files to Demo Phone?'), findsOneWidget);
    expect(find.text('report.pdf'), findsOneWidget);
    expect(find.text('beach day.jpg'), findsOneWidget);
    expect(find.textContaining(r'C:\'), findsNothing);
    for (final folder in ['Documents', 'Pictures', r'Sam\']) {
      expect(find.textContaining(folder), findsNothing, reason: 'only basenames, never folders from the path');
    }
    expect(callsTo(h, 'respondToIncomingShellFiles'), 0);
    expect(callsTo(h, 'enqueueUpload'), 0);
  });

  testWidgets('Send while D15 is not supported says so and that nothing was sent', (t) async {
    final h = await pumpListener(t);
    h.api.simulateIncomingShellFiles(_paths);
    await settle(t);
    await tapLabel(t, 'Send');
    expect(callsTo(h, 'respondToIncomingShellFiles'), 1);
    expect(callsTo(h, 'enqueueUpload'), 0);
    expect(find.text('Not sent'), findsOneWidget);
    expect(find.textContaining('Arrives in a later Windows update. Nothing was sent.'), findsOneWidget);
    await t.tap(find.descendant(of: find.byType(ShellFilesCard), matching: find.text('Close')));
    await settle(t);
    expect(find.text('Not sent'), findsNothing);
  });

  testWidgets("Don't send declines and removes the card", (t) async {
    final h = await pumpListener(t);
    h.api.simulateIncomingShellFiles([_paths.first]);
    await settle(t);
    expect(find.text('Send report.pdf to Demo Phone?'), findsOneWidget);
    await tapLabel(t, "Don't send");
    expect(callsTo(h, 'respondToIncomingShellFiles'), 1);
    expect(find.text('Send report.pdf to Demo Phone?'), findsNothing);
    expect(find.text('Nothing was sent'), findsOneWidget);
    expect(t.takeException(), isNull);
  });

  testWidgets('without a connected phone Send stays off and says why', (t) async {
    final h = await pumpListener(t, scenario: 'disconnected');
    h.api.simulateIncomingShellFiles(_paths);
    await settle(t);
    expect(find.text('Connect the phone to send.'), findsOneWidget);
    await t.tap(find.bySemanticsLabel('Send').last, warnIfMissed: false);
    await settle(t);
    expect(callsTo(h, 'respondToIncomingShellFiles'), 0);
  });

  testWidgets('long hand-overs list five names and a count', (t) async {
    final h = await pumpListener(t);
    h.api.simulateIncomingShellFiles([for (var i = 1; i <= 8; i++) 'C:\\Demo\\file$i.txt']);
    await settle(t);
    expect(find.text('Send 8 files to Demo Phone?'), findsOneWidget);
    expect(find.text('file5.txt'), findsOneWidget);
    expect(find.text('file6.txt'), findsNothing);
    expect(find.text('and 3 more'), findsOneWidget);
  });

  testWidgets('tray "Send to phone…" picks files, then uploads them to the incoming folder', (t) async {
    final hooks = ShellHooks();
    final h = await pumpListener(t, hooks: hooks);
    expect(hooks.sendToPhone, isNotNull);
    h.api.simulateShellEvent(const TrayCommandEvent('sendToPhone'));
    await settle(t);
    expect(callsTo(h, 'pickFiles'), 1);
    expect(callsTo(h, 'enqueueUpload'), 2);
    expect(find.text('Sending 2 files to the phone'), findsOneWidget);
  });

  testWidgets('Windows integration rows are honest while D15 is not available', (t) async {
    final h = await pumpWrapped(t, wrap: (shell) => Stack(children: [shell, const Positioned(left: 200, top: 100, width: 800, child: WindowsIntegrationSettings())]));
    for (final k in ShellIntegrationKind.values) {
      expect(find.text(WindowsIntegrationSettings.title(k)), findsOneWidget);
    }
    expect(find.text('Phone drive in File Explorer'), findsOneWidget);
    expect(find.text('Arrives in a later Windows update.'), findsNWidgets(4));
    expect(find.text('Needs the packaged (MSIX) Conduit. Arrives in a later Windows update.'), findsOneWidget);
    expect(h.api.calls, containsAll(['shellIntegrationStatus', 'cloudFilesStatus']));
    await t.tap(find.text('Send to phone in File Explorer'));
    await settle(t);
    expect(callsTo(h, 'setShellIntegrationEnabled'), 0);
  });
}
