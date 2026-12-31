// Boots the app on a FakeConduitApi that can replay a starting value on streams the contract has no snapshot
// for (wirelessScrcpy, appWindows) and override capabilities or levels, then opens Mirror & Camera.

import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/bridge/fake_conduit_api.dart';
import 'package:conduit_windows/conduit_app.dart';
import 'package:conduit_windows/core/conduit_env.dart';
import 'package:conduit_windows/features/mirror/mirror_page.dart';
import 'package:conduit_windows/shell/sections.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter_test/flutter_test.dart';

import '../../support/harness.dart';

class SeededFake extends FakeConduitApi {
  SeededFake({super.scenario, this.wireless, this.windows, this.caps, this.levels});

  final WirelessScrcpyStatus? wireless;
  final List<AppWindowInfo>? windows;
  final HostCapabilities? caps;
  final DeviceLevels? levels;

  static Stream<T> _seed<T>(T? first, Stream<T> rest) => first == null
      ? rest
      : Stream<T>.multi((c) {
          Future(() => c.add(first)); // after the env's placeholder snapshot, which would overwrite it
          final s = rest.listen(c.add, onError: c.addError, onDone: c.close);
          c.onCancel = s.cancel;
        });

  @override
  Stream<WirelessScrcpyStatus> get wirelessScrcpy => _seed(wireless, super.wirelessScrcpy);

  @override
  Stream<List<AppWindowInfo>> get appWindows => _seed(windows, super.appWindows);

  @override
  Future<HostCapabilities> initialize() async => caps ?? await super.initialize();

  @override
  Future<DeviceLevels> deviceLevelsSnapshot() async => levels ?? await super.deviceLevelsSnapshot();
}

const pcModeWindows = [
  AppWindowInfo(windowId: 'win-1', packageName: 'com.example.notes', title: 'Notes', displayId: 7, isFocused: true),
  AppWindowInfo(windowId: 'win-2', packageName: 'com.example.browser', title: 'Browser', displayId: 7),
];

Future<AppHarness> pumpMirror(WidgetTester t, FakeConduitApi api, {Size size = const Size(1280, 820), bool open = true}) async {
  await loadAppFonts();
  t.view.physicalSize = size;
  t.view.devicePixelRatio = 1;
  addTearDown(t.view.reset);
  final env = ConduitEnv(api);
  await t.runAsync(env.start);
  await t.pumpWidget(ConduitApp(env: env));
  await settle(t);
  addTearDown(() async {
    await t.pumpWidget(const SizedBox());
    env.dispose();
  });
  final h = AppHarness(api, env);
  if (open) {
    h.shell(t).go(ShellSection.mirror);
    await settle(t);
  }
  return h;
}

Future<void> openTab(WidgetTester t, MirrorSection s) async {
  t.state<MirrorPageState>(find.byType(MirrorPage)).show(s);
  await settle(t);
}

/// Advances the fake clock and lets the streamed values reach the UI.
Future<void> advance(WidgetTester t, FakeConduitApi api, Duration d) async {
  api.advance(d);
  await settle(t);
}

Future<void> tapText(WidgetTester t, String text) async {
  final f = find.text(text);
  await t.ensureVisible(f.first);
  await t.pump();
  await t.tap(f.first);
  await settle(t);
}
