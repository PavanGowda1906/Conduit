// The Windows app. Runs on RustConduitApi, or on made-up data with --dart-define=CONDUIT_FAKE=<scenario>.

import 'package:flutter/widgets.dart';
import 'package:window_manager/window_manager.dart';

import 'bridge/conduit_api_factory.dart';
import 'shell/window_controls.dart';
import 'startup.dart';
import 'theme/terminal_themes.dart';

Future<void> main(List<String> arguments) async {
  WidgetsFlutterBinding.ensureInitialized();
  await BundledThemes.load();
  await windowManager.ensureInitialized();
  // The runner places the window (windows/runner/main.cpp); ConduitStartup shows it.
  await windowManager.waitUntilReadyToShow(const WindowOptions(minimumSize: Size(720, 560), title: 'Conduit', titleBarStyle: TitleBarStyle.hidden));
  runApp(ConduitStartup(create: () => createConduitApi(launchArguments: arguments), controls: NativeWindowControls(), tray: fakeScenarioFromEnvironment == null));
}
