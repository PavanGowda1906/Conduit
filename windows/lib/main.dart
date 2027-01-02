// The Windows app. Runs on RustConduitApi, or on made-up data with --dart-define=CONDUIT_FAKE=<scenario>.

import 'package:flutter/widgets.dart';
import 'package:window_manager/window_manager.dart';

import 'bridge/conduit_api_factory.dart';
import 'shell/window_controls.dart';
import 'startup.dart';
import 'theme/terminal_themes.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await BundledThemes.load();
  await windowManager.ensureInitialized();
  await windowManager.waitUntilReadyToShow(
    const WindowOptions(size: Size(1180, 780), minimumSize: Size(720, 560), center: true, title: 'Conduit', titleBarStyle: TitleBarStyle.hidden),
    () async {
      await windowManager.show();
      await windowManager.focus();
    },
  );
  runApp(const ConduitStartup(create: createConduitApi, controls: NativeWindowControls()));
}
