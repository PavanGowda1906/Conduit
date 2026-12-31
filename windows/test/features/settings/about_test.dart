import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/features/settings/sections/about_section.dart';
import 'package:conduit_windows/features/settings/settings_page.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

import '../../support/harness.dart';

Future<AppHarness> _open(WidgetTester t, {String scenario = 'demo', void Function(AppHarness h)? before}) async {
  final h = await pumpConduit(t, scenario: scenario);
  before?.call(h);
  h.shell(t).openSettings(SettingsSectionId.about);
  await settle(t);
  expect(find.byType(AboutSection), findsOneWidget);
  return h;
}

void main() {
  testWidgets('versions from appInfo and the diagnostics table', (t) async {
    final h = await _open(t);
    expect(h.api.calls, contains('appInfo'));
    expect(find.text('2026.12.31-demo (build 1)'), findsOneWidget);
    expect(find.text('v1'), findsOneWidget);
    expect(find.text('fake'), findsOneWidget);
    expect(find.text('5.0.1'), findsOneWidget);
    expect(find.text('Windows 11, build 26100'), findsOneWidget);
    expect(find.text('adb'), findsOneWidget);
    expect(find.text('bundled, 36.0.0'), findsOneWidget);
    expect(find.text('OK'), findsWidgets);
    // Bluetooth LE is available in demo; phone connection is fine over USB.
    expect(find.text('Skipped'), findsNothing);
  });

  testWidgets('windows10Fallbacks: warn and skipped checks, best-effort note', (t) async {
    await _open(t, scenario: 'windows10Fallbacks');
    expect(find.text('Warning'), findsOneWidget);
    expect(find.text('Skipped'), findsOneWidget);
    expect(find.textContaining('Best effort'), findsOneWidget);
  });

  testWidgets('a failed check shows its fix hint', (t) async {
    await _open(t, scenario: 'filesPermissionDenied', before: (h) => h.api.advance(Duration.zero));
    expect(find.text('Failed'), findsOneWidget);
    expect(find.text('Fix: Phone > Settings > Apps > Conduit > All files access.'), findsOneWidget);
    expect(find.text('All Files Access is off on the phone.'), findsOneWidget); // the Problems list
  });

  testWidgets('diagnostics failing: plain copy and Retry', (t) async {
    final h = await _open(t, scenario: 'errorScan');
    expect(find.text('Something went wrong'), findsOneWidget);
    expect(find.text('Retry'), findsOneWidget);
    expect(h.api.calls.where((c) => c == 'runDiagnostics'), isNotEmpty);
  });

  testWidgets('not supported: honest not-available banner', (t) async {
    await _open(t, before: (h) => h.api.failNext('runDiagnostics', FailureCode.notSupported));
    expect(find.text('Diagnostics are not available on this build yet.'), findsOneWidget);
  });

  testWidgets('Copy diagnostics puts the sanitized host text on the clipboard', (t) async {
    final h = await _open(t);
    String? copied;
    t.binding.defaultBinaryMessenger.setMockMethodCallHandler(SystemChannels.platform, (call) async {
      if (call.method == 'Clipboard.setData') copied = (call.arguments as Map)['text'] as String?;
      return null;
    });
    addTearDown(() => t.binding.defaultBinaryMessenger.setMockMethodCallHandler(SystemChannels.platform, null));
    await t.tap(find.text('Copy diagnostics'));
    await settle(t);
    expect(copied, await h.api.diagnosticsText());
    expect(copied, startsWith('Conduit diagnostics'));
    expect(find.text('Diagnostics copied'), findsOneWidget);
  });
}
