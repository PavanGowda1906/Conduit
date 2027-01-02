import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/bridge/fake_conduit_api.dart';
import 'package:conduit_windows/core/conduit_env.dart';
import 'package:conduit_windows/features/phones/phones_common.dart';
import 'package:conduit_windows/features/phones/usb_offer_listener.dart';
import 'package:conduit_windows/theme/palette.dart';
import 'package:conduit_windows/theme/pixel_theme.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart' show MaterialApp;

import '../../support/harness.dart';

final _panel = find.byKey(const Key('usb-offer-panel'));

/// UsbOfferListener around a plain child, the way the shell mounts it.
Future<(FakeConduitApi, ConduitEnv)> _pump(WidgetTester t) async {
  await loadAppFonts();
  t.view.physicalSize = const Size(1280, 820);
  t.view.devicePixelRatio = 1;
  addTearDown(t.view.reset);
  final api = FakeConduitApi(scenario: 'zeroClickOffer');
  final env = ConduitEnv(api);
  await t.runAsync(env.start);
  hostClock = () => api.now;
  addTearDown(() => hostClock = () => DateTime.now().toUtc());
  await t.pumpWidget(ConduitScope(
    env: env,
    child: MaterialApp(
      builder: (context, child) => PixelTheme(palette: PixelPalette.forPreset(MonetSeedPreset.pixelBlue, isDark: false), child: child!),
      home: const UsbOfferListener(child: Center(child: Text('content'))),
    ),
  ));
  addTearDown(() async {
    await t.pumpWidget(const SizedBox());
    env.dispose();
  });
  return (api, env);
}

Future<void> _advance(WidgetTester t, FakeConduitApi api, Duration d) async {
  api.advance(d);
  await settle(t, const Duration(milliseconds: 1100));
}

Future<(FakeConduitApi, ConduitEnv)> _offer(WidgetTester t) async {
  final (api, env) = await _pump(t);
  await _advance(t, api, const Duration(seconds: 1));
  return (api, env);
}

Future<void> _tap(WidgetTester t, String text) async {
  await t.tap(find.text(text));
  await settle(t);
}

void main() {
  testWidgets('the offer warns about the old computer first; no code and no pairing yet', (t) async {
    final (api, _) = await _offer(t);
    expect(_panel, findsOneWidget);
    expect(find.textContaining('Demo Phone is plugged in'), findsOneWidget);
    expect(find.text(replaceWarning), findsOneWidget);
    expect(find.byKey(const Key('sas')), findsNothing);
    expect(find.text('Cancel'), findsOneWidget);
    for (var i = 0; i < 6; i++) {
      await _advance(t, api, const Duration(seconds: 10));
    }
    expect(api.calls, isNot(contains('startUsbPairing')), reason: 'waiting changes nothing');
    expect((await api.phoneRoster()).phones, isEmpty);
  });

  testWidgets('cancel at the warning', (t) async {
    final (api, env) = await _offer(t);
    await _tap(t, 'Cancel');
    expect(_panel, findsNothing);
    expect(api.calls, contains('declineUsbPair'));
    expect(api.calls, isNot(contains('startUsbPairing')));
    expect(env.messages.current?.text, 'Nothing was paired');
  });

  testWidgets('Continue shows the codes; only Codes match pairs', (t) async {
    final (api, env) = await _offer(t);
    await _tap(t, 'Continue');
    expect(find.text('135 790'), findsOneWidget);
    await _advance(t, api, const Duration(seconds: 30));
    expect((await api.phoneRoster()).phones, isEmpty);
    await _tap(t, 'Codes match');
    expect(_panel, findsNothing);
    expect((await api.phoneRoster()).phones.single.label, 'Demo Phone');
    expect(env.messages.current?.text, 'Paired with Demo Phone');
  });

  testWidgets('cancel at the codes ends it and mentions Unpair', (t) async {
    final (api, env) = await _offer(t);
    await _tap(t, 'Continue');
    await _tap(t, 'Cancel');
    expect(_panel, findsNothing);
    expect(api.calls, contains('cancelPairing'));
    expect(api.calls, isNot(contains('confirmPairing')));
    expect((await api.phoneRoster()).phones, isEmpty);
    expect(env.messages.current?.hint, unpairHint);
    await t.pump(const Duration(seconds: 13));
  });

  testWidgets('a failure stays on the panel with its copy', (t) async {
    final (api, _) = await _offer(t);
    api.failNext('startUsbPairing', FailureCode.adbUnauthorized);
    await _tap(t, 'Continue');
    expect(_panel, findsOneWidget);
    expect(find.textContaining('USB debugging is not allowed yet'), findsOneWidget);
  });

  testWidgets('the offer and the codes both run out', (t) async {
    final (api, env) = await _offer(t);
    await _advance(t, api, const Duration(seconds: 121));
    expect(_panel, findsNothing);
    expect(env.messages.current?.text, startsWith('USB pairing ran out of time'));
    expect(api.calls, isNot(contains('startUsbPairing')));
    await t.pump(const Duration(seconds: 7));
  });

  testWidgets('unanswered codes run out without pairing', (t) async {
    final (api, env) = await _offer(t);
    await _tap(t, 'Continue');
    await _advance(t, api, const Duration(seconds: 121));
    expect(_panel, findsNothing);
    expect(env.messages.current?.hint, unpairHint);
    expect((await api.phoneRoster()).phones, isEmpty);
    await t.pump(const Duration(seconds: 13));
  });
}
