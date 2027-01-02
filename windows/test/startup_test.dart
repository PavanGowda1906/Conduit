import 'dart:async';
import 'dart:ui' show AppExitResponse;

import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/bridge/fake_conduit_api.dart';
import 'package:conduit_windows/shell/conduit_shell.dart';
import 'package:conduit_windows/shell/window_controls.dart';
import 'package:conduit_windows/startup.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';

import 'support/harness.dart';

class _Window extends NoWindowControls {
  final calls = <String>[];
  late Future<bool> Function() keepInTray;
  late Future<void> Function() cleanUp;

  @override
  Future<void> show() async => calls.add('show');
  @override
  Future<void> hide() async => calls.add('hide');
  @override
  Future<void> quit() async => calls.add('quit');
  @override
  Future<void> onClosing({required Future<bool> Function() keepInTray, required Future<void> Function() cleanUp}) async {
    this.keepInTray = keepInTray;
    this.cleanUp = cleanUp;
  }
}

void main() {
  Future<(FakeConduitApi, _Window)> launch(WidgetTester t, ShellSettingsPatch patch, {bool tray = true}) async {
    await loadAppFonts();
    t.view.physicalSize = const Size(1180, 780);
    t.view.devicePixelRatio = 1;
    addTearDown(t.view.reset);
    final api = FakeConduitApi(scenario: 'connectedUsb');
    await api.updateSettings(SettingsPatch(onboardingDone: true, shell: patch));
    final window = _Window();
    await t.pumpWidget(ConduitStartup(create: () async => api, controls: window, tray: tray));
    await settle(t);
    return (api, window);
  }

  testWidgets('closing hides to the tray only when the user wants that and the icon is there', (t) async {
    final (api, window) = await launch(t, const ShellSettingsPatch(closeToTray: true));
    expect(window.calls, ['show']);
    expect(await window.keepInTray(), isTrue);
    expect(await t.binding.handleRequestAppExit(), AppExitResponse.cancel);
    expect(window.calls, ['show', 'hide']);
    await api.updateSettings(const SettingsPatch(shell: ShellSettingsPatch(closeToTray: false)));
    await t.pump();
    expect(await window.keepInTray(), isFalse);

    // The tray's commands bring it back; Quit ends it.
    for (final e in const [TrayClickedEvent(TrayButton.left), HotkeyEvent('open.files'), SecondInstanceEvent([]), TrayCommandEvent('quit')]) {
      api.simulateShellEvent(e);
      await settle(t);
    }
    expect(window.calls, ['show', 'hide', 'show', 'show', 'show', 'quit']);
    var closed = false;
    api.alerts.listen(null, onDone: () => closed = true);
    await window.cleanUp();
    await t.pump();
    expect(closed, isTrue);
    await t.pumpWidget(const SizedBox());
  });

  testWidgets('"Start minimized" starts in the tray, without one it shows the window', (t) async {
    final (_, hidden) = await launch(t, const ShellSettingsPatch(startMinimized: true));
    await t.pump(ConduitStartup.patience);
    expect(hidden.calls, isEmpty);
    await t.pumpWidget(const SizedBox());
    final (_, shown) = await launch(t, const ShellSettingsPatch(startMinimized: true), tray: false);
    expect(shown.calls, ['show']);
    expect(await shown.keepInTray(), isFalse);
    await t.pumpWidget(const SizedBox());
  });

  testWidgets('a slow start shows its loading screen', (t) async {
    final window = _Window();
    await t.pumpWidget(ConduitStartup(create: () => Completer<ConduitApi>().future, controls: window));
    await t.pump(const Duration(seconds: 2));
    expect(window.calls, isEmpty);
    await t.pump(const Duration(seconds: 1));
    expect(window.calls, ['show']);
  });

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

    await api.updateSettings(const SettingsPatch(shell: ShellSettingsPatch(closeToTray: false)));
    await t.pump();
    // Closing the window ends the platform first: that clears the phone's content from the clipboard.
    var closed = false;
    api.alerts.listen(null, onDone: () => closed = true);
    expect(await t.binding.handleRequestAppExit(), AppExitResponse.exit);
    await t.pump();
    expect(closed, isTrue);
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
