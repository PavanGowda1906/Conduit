// Picks the ConduitApi implementation (Master Plan §9.2). The only file in lib/ that knows about both.
//
// Fake when --dart-define=CONDUIT_FAKE=<scenario> is set (1 or true mean `demo`) or a scenario is passed in;
// otherwise RustConduitApi. Fake runs never touch the generated Rust bindings: this file imports none of
// them, and RustConduitApi (Manoj, prompt A3) is the only class that will.

import 'conduit_api.dart';
import 'fake_conduit_api.dart';

const _fakeDefine = String.fromEnvironment('CONDUIT_FAKE');

/// The scenario CONDUIT_FAKE selects, or null when the app should run against the real platform.
String? get fakeScenarioFromEnvironment => switch (_fakeDefine.trim()) {
      '' => null,
      '1' || 'true' => 'demo',
      final s => s,
    };

ConduitApi createConduitApi({String? fakeScenario, bool realTimers = true}) {
  final scenario = fakeScenario ?? fakeScenarioFromEnvironment;
  if (scenario != null) return FakeConduitApi(scenario: scenario, realTimers: realTimers);
  // TODO(A3, Manoj): return RustConduitApi.create() from bridge/rust_conduit_api.dart.
  throw UnsupportedError('RustConduitApi is not wired yet (prompt A3). Run with --dart-define=CONDUIT_FAKE=demo.');
}
