// Boots the contract app with an AlertOverlayHost above it (the way the shell mounts it), on any FakeConduitApi.

import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/bridge/fake_conduit_api.dart';
import 'package:conduit_windows/conduit_app.dart';
import 'package:conduit_windows/core/conduit_env.dart';
import 'package:conduit_windows/features/alerts/alerts_page.dart';
import 'package:conduit_windows/features/alerts/overlay_presenter.dart';
import 'package:conduit_windows/shell/sections.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter_test/flutter_test.dart';

import '../../support/harness.dart';

/// A fake whose phone has lost Notification access.
class UnhealthyListenerApi extends FakeConduitApi {
  UnhealthyListenerApi({super.scenario});

  static AlertSnapshot _sick(AlertSnapshot s) => AlertSnapshot(items: s.items, quietCount: s.quietCount, sequence: s.sequence, listenerHealthy: false);

  @override
  Future<AlertSnapshot> alertSnapshot() async => _sick(await super.alertSnapshot());

  @override
  Stream<AlertSnapshot> get alerts => super.alerts.map(_sick);
}

class CopiedCode {
  CopiedCode(this.alertId, this.code);
  final String alertId;
  final String code;
}

Future<AppHarness> pumpAlerts(WidgetTester t, {String scenario = 'demo', FakeConduitApi? api, OtpCopier? copyOtp, bool openAlerts = true, Size size = const Size(1280, 820)}) async {
  await loadAppFonts();
  t.view.physicalSize = size;
  t.view.devicePixelRatio = 1;
  addTearDown(t.view.reset);
  final fake = api ?? FakeConduitApi(scenario: scenario);
  AlertsPage.clock = () => fake.now;
  addTearDown(() => AlertsPage.clock = DateTime.now);
  final env = ConduitEnv(fake);
  await t.runAsync(env.start);
  await t.pumpWidget(ConduitScope(env: env, child: AlertOverlayHost(copyOtp: copyOtp, child: ConduitApp(env: env))));
  await settle(t);
  addTearDown(() async {
    await t.pumpWidget(const SizedBox());
    env.dispose();
  });
  final h = AppHarness(fake, env);
  if (openAlerts) {
    h.shell(t).go(ShellSection.alerts);
    await settle(t);
  }
  return h;
}

/// Runs the fake clock forward and lets the streams and the page catch up.
Future<void> advance(WidgetTester t, AppHarness h, Duration d) async {
  h.api.advance(d);
  await settle(t);
}
