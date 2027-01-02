// B9: every screen survives every FailureCode from the calls it loads with: an error UI, never an exception or
// an endless spinner, and never the raw detail text.

import 'package:conduit_windows/bridge/conduit_api.dart';
import 'package:conduit_windows/features/settings/settings_page.dart';
import 'package:conduit_windows/shell/sections.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/harness.dart';

/// The calls the pages make when they open.
const _loads = [
  'alertSnapshot', 'telemetrySnapshot', 'nowPlayingSnapshot', 'clipboardStatus', 'vfsRoots', 'listDirectory', //
  'transferHistory', 'listApps', 'mirrorSnapshot', 'cameraSnapshot', 'pcModeSnapshot', 'remotePcSnapshot',
  'scrcpyStatus', 'adbBridgeInfo', 'cameraOptions', 'runDiagnostics', 'diagnosticsText', 'networkAdapters',
  'bleStatus', 'vaultStatus', 'shellInfo', 'shellIntegrationStatus', 'cloudFilesStatus', 'deviceLevelsSnapshot',
  'appWindowsSnapshot', 'wirelessScrcpyStatus', 'listSurfaces',
];

void main() {
  for (final code in FailureCode.values) {
    testWidgets('every page survives ${code.name}', (t) async {
      final h = await pumpConduit(t);
      for (final m in _loads) {
        h.api.failAlways(m, code);
      }
      for (final s in ShellSection.values) {
        h.shell(t).go(s);
        await settle(t);
        expect(t.takeException(), isNull, reason: '${s.name} with ${code.name}');
        expect(find.textContaining('errorScan'), findsNothing, reason: 'raw failure detail leaked on ${s.name}');
      }
      for (final id in SettingsSectionId.values) {
        h.shell(t).openSettings(id);
        await settle(t);
        expect(t.takeException(), isNull, reason: 'settings ${id.name} with ${code.name}');
      }
    });
  }
}
