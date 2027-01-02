// Picks the ConduitApi implementation (Master Plan §9.2). The only file in lib/ that knows about both.
//
// Fake when --dart-define=CONDUIT_FAKE=<scenario> is set (1 or true mean `demo`) or a scenario is passed in;
// otherwise RustConduitApi. Fake runs never load the Rust library: only RustConduitApi.create() does.

import 'conduit_api.dart';
import 'fake_conduit_api.dart';
import 'rust_conduit_api.dart';

const _fakeDefine = String.fromEnvironment('CONDUIT_FAKE');

/// The scenario CONDUIT_FAKE selects, or null when the app should run against the real platform.
String? get fakeScenarioFromEnvironment => switch (_fakeDefine.trim()) {
      '' => null,
      '1' || 'true' => 'demo',
      final s => s,
    };

/// Throws [ConduitFailure] when the real platform cannot start; calling it again tries again.
Future<ConduitApi> createConduitApi({String? fakeScenario, bool realTimers = true, List<String> launchArguments = const []}) async {
  final scenario = fakeScenario ?? fakeScenarioFromEnvironment;
  if (scenario != null) return FakeConduitApi(scenario: scenario, realTimers: realTimers);
  return RustConduitApi.create(launchArguments: launchArguments);
}
