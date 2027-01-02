// Every fake scenario boots the whole app without an exception and shows the connection status pill.

import 'package:conduit_windows/bridge/fake_scenarios.dart';
import 'package:conduit_windows/shell/conduit_shell.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/harness.dart';

void main() {
  test('the catalog has every scenario of plan §9.8', () => expect(fakeScenarioNames, hasLength(25)));

  for (final name in fakeScenarioNames) {
    testWidgets('scenario $name boots', (t) async {
      final h = await pumpConduit(t, scenario: name);
      expect(t.takeException(), isNull);
      expect(find.byType(StatusPill), findsOneWidget);
      // Run the scenario's opening timeline (problems, offers, alerts) and stay healthy.
      h.api.advance(const Duration(seconds: 3));
      await settle(t);
      expect(t.takeException(), isNull);
      expect(find.byType(StatusPill), findsOneWidget);
    });
  }
}
