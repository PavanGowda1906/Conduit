// Helpers for the phone tests: open Settings > Phones on a scenario with the countdown clock on the fake's clock.

import 'package:conduit_windows/features/phones/phones_common.dart';
import 'package:conduit_windows/features/settings/settings_page.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';

import '../../support/harness.dart';

void useFakeClock(AppHarness h) {
  hostClock = () => h.api.now;
  addTearDown(() => hostClock = () => DateTime.now().toUtc());
}

Future<AppHarness> openPhones(WidgetTester t, {String scenario = 'demo', void Function(AppHarness h)? before}) async {
  final h = await pumpConduit(t, scenario: scenario);
  useFakeClock(h);
  before?.call(h);
  h.shell(t).openSettings(SettingsSectionId.phones);
  await settle(t);
  return h;
}

/// Scrolls [f] into view and taps it.
Future<void> tapOn(WidgetTester t, Finder f) async {
  await Scrollable.ensureVisible(t.element(f.first), alignment: 0.5);
  await t.pump();
  await t.tap(f.first);
  await settle(t);
}

Future<void> tapText(WidgetTester t, String text) => tapOn(t, find.text(text));

/// Moves the fake's clock and lets the UI catch up (one countdown tick included).
Future<void> advance(WidgetTester t, AppHarness h, Duration d) async {
  h.api.advance(d);
  await settle(t, const Duration(milliseconds: 1100));
}
