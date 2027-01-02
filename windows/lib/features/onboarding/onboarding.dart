// First-run setup (W-P3-13). OnboardingGate shows the wizard over the app (below the title bar, so the window can
// still be moved and closed) when no phone is paired and setup was not dismissed; Onboarding.show runs it again
// ("Run setup again"). "Dismissed" lives in memory per ConduitEnv until AppSettings.onboardingDone exists.
//
// Mount once over the shell, under the app's theme: `home: OnboardingGate(child: ConduitShell(...))`.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../core/failure_copy.dart';
import '../../design/look.dart';
import '../../shell/conduit_shell.dart';
import '../../shell/sections.dart';
import '../../theme/pixel_theme.dart';
import '../../ui/pixel/buttons.dart';
import '../activity/activity_log.dart';
import 'onboarding_wizard.dart';

export 'onboarding_wizard.dart' show OnboardingStep, OnboardingWizard;

abstract final class Onboarding {
  static final _dismissed = Expando<bool>('onboardingDismissed');

  /// Whether setup was finished, skipped or escaped (AppSettings.onboardingDone, kept across restarts).
  static bool dismissed(ConduitEnv env) => (_dismissed[env] ?? false) || env.currentSettings.onboardingDone;

  static void markDismissed(ConduitEnv env) {
    _dismissed[env] = true;
    env.api.updateSettings(const SettingsPatch(onboardingDone: true)).ignore();
  }

  /// "Run setup again": over the app through the gate when there is one, else as a full-window page.
  static void show(BuildContext context) {
    final gate = context.findAncestorStateOfType<OnboardingGateState>();
    if (gate != null) return gate.show();
    final nav = context.getInheritedWidgetOfExactType<ShellNav>();
    final env = context.envRead;
    Navigator.of(context).push(PageRouteBuilder<void>(
      pageBuilder: (ctx, _, _) => LookBackdrop(
        child: OnboardingWizard(
          onFinish: () {
            markDismissed(env);
            Navigator.of(ctx).pop();
          },
          onDemo: () {
            markDismissed(env);
            Navigator.of(ctx).pop();
            nav?.go(ShellSection.home);
            _demoMessage(env);
          },
          onOpenSettings: (id) {
            Navigator.of(ctx).pop();
            nav?.openSettings(id);
          },
        ),
      ),
    ));
  }

  static void _demoMessage(ConduitEnv env) =>
      env.messages.show(const AppMessage('Exploring Conduit without a phone', hint: 'Pair a phone any time in Settings > Phones.'), duration: const Duration(seconds: 6));
}

class OnboardingGate extends StatefulWidget {
  const OnboardingGate({super.key, required this.child});

  final Widget child;

  @override
  State<OnboardingGate> createState() => OnboardingGateState();
}

class OnboardingGateState extends State<OnboardingGate> {
  ConduitEnv? _env;
  bool _decided = false;
  bool open = false;

  /// True while setup waits behind Settings (pairing); a "Back to setup" button brings it back.
  bool away = false;
  OnboardingStep step = OnboardingStep.privacy;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_env != null) return;
    final env = _env = context.envRead;
    ActivityLog.of(env);
    env.phones.addListener(_decide);
    _decide();
  }

  @override
  void dispose() {
    _env?.phones.removeListener(_decide);
    super.dispose();
  }

  /// Decided once, on the first roster: no phones and not dismissed opens setup. Pairing during setup keeps it open.
  void _decide() {
    final env = _env!;
    final roster = env.phones.value;
    if (_decided || roster == null) return;
    _decided = true;
    if (roster.phones.isEmpty && !Onboarding.dismissed(env)) setState(() => open = true);
  }

  void show({OnboardingStep at = OnboardingStep.privacy}) => setState(() {
        open = true;
        away = false;
        step = at;
      });

  void _close() {
    Onboarding.markDismissed(_env!);
    setState(() => open = false);
  }

  /// The shell under this gate (go / openSettings), found on demand.
  ConduitShellState? _shell() {
    ConduitShellState? found;
    void visit(Element e) {
      if (found != null) return;
      if (e is StatefulElement && e.state is ConduitShellState) {
        found = e.state as ConduitShellState;
        return;
      }
      e.visitChildren(visit);
    }

    context.visitChildElements(visit);
    return found;
  }

  @override
  Widget build(BuildContext context) {
    return Stack(alignment: Alignment.topLeft, children: [
      Positioned.fill(child: widget.child),
      if (open && !away)
        Positioned(
          top: 44,
          left: 0,
          right: 0,
          bottom: 0,
          child: LookBackdrop(
            child: OnboardingWizard(
              initialStep: step,
              onStep: (s) => step = s,
              onFinish: _close,
              onDemo: () {
                _close();
                _shell()?.go(ShellSection.home);
                Onboarding._demoMessage(_env!);
              },
              onOpenSettings: (id) {
                setState(() => away = true);
                _shell()?.openSettings(id);
              },
            ),
          ),
        ),
      if (open && away)
        Positioned(
          top: 52,
          right: 20,
          child: Container(
            padding: const EdgeInsets.all(6),
            decoration: surfaceDecoration(context, base: context.palette.surfaceContainerHighest, radius: 26),
            child: PixelPillButton('Back to setup', icon: 'arrow_back', role: PillRole.primary, onPressed: () => setState(() => away = false)),
          ),
        ),
    ]);
  }
}
