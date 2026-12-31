import 'package:flutter/widgets.dart';
import 'package:material_ui/material_ui.dart' show MaterialApp, ThemeData, ColorScheme, Material, MaterialType;
import 'package:window_manager/window_manager.dart';

import 'app/env.dart';
import 'bridge/conduit_api_factory.dart';
import 'conduit_app.dart' as contract;
import 'core/conduit_env.dart';
import 'app/theme_resolver.dart';
import 'app/tray_controller.dart';
import 'pcmode/host/pcmode_host.dart';
import 'shell/window_controls.dart';
import 'shortcuts/app_shortcut_actions.dart';
import 'src/rust/frb_generated.dart';
import 'theme/motion.dart';
import 'theme/terminal_themes.dart';
import 'theme/pixel_theme.dart';
import 'theme/typography.dart';
import 'toasts/toast_host.dart';
import 'toasts/toast_process.dart';
import 'ui/shell/workspace.dart';

Future<void> main(List<String> args) async {
  if (args.contains('--toast-host')) return runToastHost();
  if (args.contains('--pcmode-host')) return runPcModeHost();
  WidgetsFlutterBinding.ensureInitialized();
  await BundledThemes.load();
  // The app on the Bridge Contract. With CONDUIT_FAKE it runs on FakeConduitApi and never loads Rust; after A3
  // (RustConduitApi) this becomes the only path and the legacy app below is retired (B9).
  if (fakeScenarioFromEnvironment != null) return _runContractApp();
  await RustLib.init();
  await windowManager.ensureInitialized();
  await windowManager.waitUntilReadyToShow(
    const WindowOptions(
      size: Size(1120, 740),
      minimumSize: Size(960, 640),
      center: true,
      title: 'Conduit',
      titleBarStyle: TitleBarStyle.hidden,
    ),
    () async {
      await windowManager.show();
      await windowManager.focus();
    },
  );
  final env = AppEnv();
  env.theme; // Creates the theme store (wallpaper / phone / Now Playing sources).
  final toasts = ToastProcess(env, () => resolvePalette(env.settings));
  env.notifications.toasts = toasts;
  env.incoming.toasts = toasts;
  // Results of the phone quick-action shortcuts (screenshot, screen off, toggles): one reusable panel.
  env.pc.showToast = (icon, title, detail) => toasts.showPanel('phone-action', {'icon': icon, 'title': title, 'detail': detail, 'timeoutMs': 3000}, (_) {});
  runApp(ConduitApp(env: env));
  startShortcuts(env);
  await TrayController(env).start();
  await env.start();
}

Future<void> _runContractApp() async {
  await windowManager.ensureInitialized();
  await windowManager.waitUntilReadyToShow(
    const WindowOptions(size: Size(1180, 780), minimumSize: Size(720, 560), center: true, title: 'Conduit', titleBarStyle: TitleBarStyle.hidden),
    () async {
      await windowManager.show();
      await windowManager.focus();
    },
  );
  final env = ConduitEnv(createConduitApi());
  runApp(contract.ConduitApp(env: env, controls: const NativeWindowControls()));
  await env.start();
}

class ConduitApp extends StatelessWidget {
  const ConduitApp({super.key, required this.env});

  final AppEnv env;

  @override
  Widget build(BuildContext context) {
    return AppEnvScope(
      env: env,
      child: ListenableBuilder(
        listenable: Listenable.merge([env.settings, env.theme]),
        builder: (context, _) {
          final palette = resolvePalette(env.settings);
          PixelMotion.reduceMotion = MediaQueryData.fromView(View.of(context)).disableAnimations;
          return MaterialApp(
            title: 'Conduit',
            debugShowCheckedModeBanner: false,
            navigatorKey: rootNavigatorKey,
            theme: ThemeData(
              brightness: palette.isDark ? Brightness.dark : Brightness.light,
              colorScheme: ColorScheme.fromSeed(
                seedColor: palette.primaryContainer,
                brightness: palette.isDark ? Brightness.dark : Brightness.light,
              ),
              fontFamily: 'PlusJakartaSans',
              scaffoldBackgroundColor: palette.surface,
            ),
            builder: (context, child) => AnimatedPixelTheme(
              palette: palette,
              // Material ancestor for text fields, menus and ink anywhere in the workspace.
              child: Material(
                type: MaterialType.transparency,
                child: DefaultTextStyle(style: PixelType.bodyMedium.copyWith(color: palette.onSurface), child: child!),
              ),
            ),
            home: const Workspace(),
          );
        },
      ),
    );
  }
}
