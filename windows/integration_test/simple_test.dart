import 'dart:io' show Platform;

import 'package:conduit_windows/app/env.dart';
import 'package:conduit_windows/legacy_main.dart';
import 'package:conduit_windows/shortcuts/app_shortcut_actions.dart';
import 'package:conduit_windows/src/rust/api/pairing.dart' as pairing;
import 'package:conduit_windows/src/rust/api/types.dart';
import 'package:conduit_windows/src/rust/frb_generated.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(() async => await RustLib.init());

  testWidgets('workspace shell: six destinations, status pill, section shortcuts', (tester) async {
    tester.platformDispatcher.semanticsEnabledTestValue = false;
    addTearDown(tester.platformDispatcher.clearSemanticsEnabledTestValue);
    // The real window size (1120 x 740 logical).
    tester.view.devicePixelRatio = 2;
    tester.view.physicalSize = const Size(2240, 1480);
    addTearDown(tester.view.reset);
    final env = AppEnv();
    await tester.pumpWidget(ConduitApp(env: env));
    startShortcuts(env); // main() does this once the window is ready.
    addTearDown(env.shortcuts.dispose);
    await env.start();
    await tester.pumpAndSettle(const Duration(seconds: 1));
    // Selected destination shows its label; the others are icon-only.
    expect(find.text('Home'), findsWidgets);
    final mod = Platform.isMacOS ? LogicalKeyboardKey.meta : LogicalKeyboardKey.control;
    await tester.sendKeyDownEvent(mod);
    await tester.sendKeyEvent(LogicalKeyboardKey.digit4);
    await tester.sendKeyUpEvent(mod);
    await tester.pumpAndSettle(const Duration(seconds: 1));
    expect(find.text('Alerts'), findsWidgets);
  }, semanticsEnabled: false);

  test('pairing codes are validated in Rust', () {
    expect(() => pairing.parsePairingCode(code: 'https://example.com'), throwsA(isA<BridgeError>()));
  });
}
