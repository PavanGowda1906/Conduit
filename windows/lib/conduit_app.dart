// The app on the Bridge Contract: palette and look from AppSettings, then the workspace shell. Booted by
// main.dart through createConduitApi() (the fake with CONDUIT_FAKE=<scenario>, RustConduitApi after A3).

import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:material_ui/material_ui.dart' show MaterialApp, ThemeData, ColorScheme, Material, MaterialType;

import 'core/conduit_env.dart';
import 'design/look.dart';
import 'features/alerts/overlay_presenter.dart';
import 'features/onboarding/onboarding.dart';
import 'features/windows_exclusive/shell_files_listener.dart';
import 'shell/conduit_shell.dart';
import 'shell/window_controls.dart';
import 'theme/motion.dart';
import 'theme/pixel_theme.dart';
import 'theme/typography.dart';

class ConduitApp extends StatelessWidget {
  const ConduitApp({super.key, required this.env, this.controls = const NoWindowControls(), this.hooks, this.copyOtp, this.otpCopy = true});

  final ConduitEnv env;
  final WindowControls controls;
  final ShellHooks? hooks;
  final OtpCopier? copyOtp;
  final bool otpCopy;

  static final _defaultHooks = Expando<ShellHooks>('shellHooks');

  @override
  Widget build(BuildContext context) {
    // One set of hooks for the shell and the listeners that fill them (Send to phone, search).
    final hooks = this.hooks ?? (_defaultHooks[env] ??= ShellHooks());
    return ConduitScope(
      env: env,
      child: ListenableBuilder(
        listenable: env.settings,
        builder: (context, _) {
          final a = env.currentSettings.appearance;
          final palette = paletteFor(a, platformBrightness: MediaQueryData.fromView(View.of(context)).platformBrightness);
          final media = MediaQueryData.fromView(View.of(context));
          final reduceMotion = a.reduceMotion || media.disableAnimations;
          PixelMotion.reduceMotion = reduceMotion;
          final look = LookData(
            look: a.look,
            tint: a.glassTint,
            // Windows "Transparency effects" off and High Contrast both arrive as highContrast.
            reduceTransparency: media.highContrast,
            reduceMotion: reduceMotion,
            compact: a.compact,
          );
          return MaterialApp(
            title: 'Conduit',
            debugShowCheckedModeBanner: false,
            theme: ThemeData(
              brightness: palette.isDark ? Brightness.dark : Brightness.light,
              colorScheme: ColorScheme.fromSeed(seedColor: palette.primaryContainer, brightness: palette.isDark ? Brightness.dark : Brightness.light),
              fontFamily: 'PlusJakartaSans',
              scaffoldBackgroundColor: palette.surface,
            ),
            builder: (context, child) => Look(
              data: look,
              child: AnimatedPixelTheme(
                palette: palette,
                child: Material(
                  type: MaterialType.transparency,
                  child: DefaultTextStyle(style: PixelType.bodyMedium.copyWith(color: palette.onSurface), child: child!),
                ),
              ),
            ),
            // First-run setup over the app while no phone is paired; Explorer "Send to phone" cards; the workspace.
            home: OnboardingGate(
              child: ShellFilesListener(hooks: hooks, child: ConduitShell(controls: controls, hooks: hooks, copyOtp: copyOtp, otpCopy: otpCopy)),
            ),
          );
        },
      ),
    );
  }
}
