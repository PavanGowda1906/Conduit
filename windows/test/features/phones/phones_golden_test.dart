import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/bridge/fake_conduit_api.dart';
import 'package:conduit_windows/shell/conduit_shell.dart';
import 'package:flutter/widgets.dart' show Key;
import 'package:flutter_test/flutter_test.dart';

import '../../support/harness.dart';
import 'phones_support.dart';

void main() {
  for (final (name, look) in [('pixel', AppLook.pixel), ('glass', AppLook.liquidGlass)]) {
    Future<void> setLook(AppHarness h) => h.api.updateSettings(SettingsPatch(appearance: AppearanceSettingsPatch(look: look)));

    testWidgets('Settings > Phones, demo, $name', (t) async {
      await openPhones(t, before: (h) => setLook(h));
      await expectLater(find.byType(ConduitShell), matchesGoldenFile('goldens/phones_demo_$name.png'));
    });

    testWidgets('Settings > Phones, disconnected, $name', (t) async {
      await openPhones(t, scenario: 'disconnected', before: (h) => setLook(h));
      await expectLater(find.byType(ConduitShell), matchesGoldenFile('goldens/phones_disconnected_$name.png'));
    });

    testWidgets('pairing code panel, $name', (t) async {
      await openPhones(t, scenario: 'pairingCode', before: (h) => setLook(h));
      await tapText(t, 'Pair with a code');
      await expectLater(find.byType(ConduitShell), matchesGoldenFile('goldens/pairing_code_$name.png'));
      await t.enterText(find.byKey(const Key('pairing-link-field')), FakeConduitApi.pairingLink);
      await tapText(t, 'Continue');
      await expectLater(find.byType(ConduitShell), matchesGoldenFile('goldens/pairing_ask_$name.png'));
      await tapText(t, 'Pair');
      await expectLater(find.byType(ConduitShell), matchesGoldenFile('goldens/pairing_codes_$name.png'));
    });
  }
}
