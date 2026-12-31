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

void main() {
  testWidgets('the offer appears with its SAS, label and countdown', (t) async {
    final (api, _) = await _pump(t);
    expect(_panel, findsNothing);
    await _advance(t, api, const Duration(seconds: 1));
    expect(_panel, findsOneWidget);
    expect(find.text('Demo Phone is plugged in and asks to pair with this PC.'), findsOneWidget);
    expect(find.text('482 913'), findsOneWidget);
    expect(find.text('Expires in 2:00'), findsOneWidget);
  });

  testWidgets('never auto-accepted: waiting changes nothing', (t) async {
    final (api, _) = await _pump(t);
    await _advance(t, api, const Duration(seconds: 1));
    for (var i = 0; i < 6; i++) {
      await _advance(t, api, const Duration(seconds: 10));
    }
    expect(_panel, findsOneWidget);
    expect(api.calls, isNot(contains('acceptUsbPair')));
    expect((await api.phoneRoster()).phones, isEmpty);
  });

  testWidgets('decline', (t) async {
    final (api, env) = await _pump(t);
    await _advance(t, api, const Duration(seconds: 1));
    await t.tap(find.text('Decline'));
    await settle(t);
    expect(_panel, findsNothing);
    expect(api.calls, contains('declineUsbPair'));
    expect(api.calls, isNot(contains('acceptUsbPair')));
    expect(env.messages.current?.text, 'Pairing declined');
  });

  testWidgets('accept pairs the phone', (t) async {
    final (api, env) = await _pump(t);
    await _advance(t, api, const Duration(seconds: 1));
    await t.tap(find.text('Codes match, pair'));
    await settle(t);
    expect(_panel, findsNothing);
    expect(api.calls, contains('acceptUsbPair'));
    expect((await api.phoneRoster()).phones.single.label, 'Demo Phone');
    expect(env.messages.current?.text, 'Paired with Demo Phone');
  });

  testWidgets('an accept failure stays on the panel with its copy', (t) async {
    final (api, _) = await _pump(t);
    await _advance(t, api, const Duration(seconds: 1));
    api.failNext('acceptUsbPair', FailureCode.adbUnauthorized);
    await t.tap(find.text('Codes match, pair'));
    await settle(t);
    expect(_panel, findsOneWidget);
    expect(find.textContaining('USB debugging is not allowed yet'), findsOneWidget);
  });

  testWidgets('expires after two minutes and returns to idle', (t) async {
    final (api, env) = await _pump(t);
    await _advance(t, api, const Duration(seconds: 1));
    await _advance(t, api, const Duration(seconds: 121));
    expect(_panel, findsNothing);
    expect(env.messages.current?.text, startsWith('The USB pairing offer expired'));
    expect(api.calls, isNot(contains('acceptUsbPair')));
  });
}
