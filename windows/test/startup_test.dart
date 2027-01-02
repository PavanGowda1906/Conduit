import 'dart:async';

import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/bridge/fake_conduit_api.dart';
import 'package:conduit_windows/shell/conduit_shell.dart';
import 'package:conduit_windows/startup.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';

import 'support/harness.dart';

void main() {
  testWidgets('loading, then an error with Try again, then the app', (t) async {
    await loadAppFonts();
    t.view.physicalSize = const Size(1180, 780);
    t.view.devicePixelRatio = 1;
    addTearDown(t.view.reset);
    final attempts = <Completer<ConduitApi>>[];
    await t.pumpWidget(ConduitStartup(create: () => (attempts..add(Completer())).last.future));
    await t.pump();
    expect(find.byKey(const Key('startup-loading')), findsOneWidget);
    expect(find.byType(ConduitShell), findsNothing);

    attempts.single.completeError(const ConduitFailure(FailureCode.hostUnavailable, 'Conduit could not load its core library.', detail: 'inner detail'));
    await t.pump();
    await t.pump();
    expect(find.byKey(const Key('startup-error')), findsOneWidget);
    expect(find.textContaining('could not load its core library'), findsOneWidget);
    expect(find.textContaining('inner detail'), findsNothing);

    await t.tap(find.text('Try again'));
    await t.pump();
    expect(attempts, hasLength(2));
    expect(find.byKey(const Key('startup-loading')), findsOneWidget);

    final api = FakeConduitApi(scenario: 'connectedUsb');
    await api.updateSettings(const SettingsPatch(onboardingDone: true));
    attempts.last.complete(api);
    await settle(t);
    expect(find.byType(ConduitShell), findsOneWidget);
    await t.pumpWidget(const SizedBox());
  });

  testWidgets('an unexpected error shows none of its text', (t) async {
    await t.pumpWidget(ConduitStartup(create: () async => throw StateError(r'C:\Users\someone\secret')));
    await t.pump();
    await t.pump();
    expect(find.byKey(const Key('startup-error')), findsOneWidget);
    expect(find.textContaining('someone'), findsNothing);
  });
}
