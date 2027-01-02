// Mirror & Camera and the Wireless scrcpy settings section render at the real window size without
// overflow. Nothing is started: no scrcpy, no recording, and the Wireless scrcpy switch is never
// touched (turning it on with a cable attached arms `adb tcpip`).

import 'package:conduit_windows/app/env.dart';
import 'package:conduit_windows/legacy_main.dart';
import 'package:conduit_windows/src/rust/frb_generated.dart';
import 'package:conduit_windows/ui/shell/nav_pill.dart';
import 'package:conduit_windows/ui/shell/workspace.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(() async => await RustLib.init());

  // Through the workspace's own navigation (independent of the shortcut bindings).
  Future<void> goTo(WidgetTester tester, Section section) async {
    final ctx = tester.element(find.descendant(of: find.byType(WorkspaceNav), matching: find.byWidgetPredicate((_) => true)).first);
    WorkspaceNav.of(ctx)(section);
    await tester.pumpAndSettle(const Duration(seconds: 1));
  }

  for (final size in const [Size(2240, 1480), Size(1920, 1280)]) {
    testWidgets('Mirror & Camera and Wireless scrcpy render at ${size.width ~/ 2} px', (tester) async {
      tester.platformDispatcher.semanticsEnabledTestValue = false;
      addTearDown(tester.platformDispatcher.clearSemanticsEnabledTestValue);
      tester.view.devicePixelRatio = 2;
      tester.view.physicalSize = size;
      addTearDown(tester.view.reset);
      final env = AppEnv();
      await tester.pumpWidget(ConduitApp(env: env));
      await tester.pumpAndSettle(const Duration(seconds: 1));

      await goTo(tester, Section.mirror);
      expect(find.text('Mirror & Camera'), findsWidgets);
      expect(find.text('Screen Mirror'), findsOneWidget);
      expect(find.text('PC Mode (Virtual Display)'), findsOneWidget);
      expect(find.text('Phone Camera'), findsOneWidget);
      expect(find.text('Start Mirror'), findsOneWidget);
      expect(find.text('Start PC Mode'), findsOneWidget);
      expect(find.textContaining('Renderer: ').evaluate().isNotEmpty || find.text('scrcpy missing').evaluate().isNotEmpty, isTrue);
      // Scroll through the whole screen so every card lays out.
      await tester.dragUntilVisible(find.text('Start Camera Preview'), find.byType(SingleChildScrollView).first, const Offset(0, -300));
      await tester.pumpAndSettle();
      expect(find.text('RECORDING'), findsOneWidget);
      expect(find.text('Record'), findsOneWidget);
      expect(env.isMirroring, isFalse);
      expect(env.isCameraRunning, isFalse);

      await goTo(tester, Section.settings);
      expect(find.text('WIRELESS SCRCPY'), findsOneWidget);
      expect(find.text('Idle Auto-Disarm'), findsOneWidget);
      expect(find.text('Disarm (adb usb)'), findsOneWidget);
    }, semanticsEnabled: false);
  }
}
