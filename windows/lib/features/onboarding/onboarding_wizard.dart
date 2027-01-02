// The seven setup steps: privacy, the companion app, Developer options + USB debugging, connect and pair (in
// Settings > Phones), the grant checklist (from diagnostics), the look, done. Every step can be skipped, revisited
// and checked again; "Use in demo mode" is always on screen. Nothing here claims a grant the phone did not report.

import 'dart:async';

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../core/session_copy.dart';
import '../../design/look.dart';
import '../../shell/page.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/surfaces.dart';
import '../../ui/pixel/tactile.dart';
import '../settings/settings_page.dart' show SettingsSectionId;

enum OnboardingStep {
  privacy('Private by design', 'shield'),
  companion('The phone app', 'smartphone'),
  developer('USB debugging', 'build'),
  pair('Connect and pair', 'link'),
  grants('Permissions', 'security'),
  look('Pick the look', 'palette'),
  done('Done', 'done_all');

  const OnboardingStep(this.title, this.icon);

  final String title;
  final String icon;
}

class OnboardingWizard extends StatefulWidget {
  const OnboardingWizard({
    super.key,
    this.initialStep = OnboardingStep.privacy,
    this.onStep,
    required this.onFinish,
    required this.onDemo,
    required this.onOpenSettings,
  });

  final OnboardingStep initialStep;
  final ValueChanged<OnboardingStep>? onStep;
  final VoidCallback onFinish;
  final VoidCallback onDemo;
  final ValueChanged<SettingsSectionId> onOpenSettings;

  @override
  State<OnboardingWizard> createState() => OnboardingWizardState();
}

class OnboardingWizardState extends State<OnboardingWizard> {
  late OnboardingStep step = widget.initialStep;

  void go(OnboardingStep s) {
    setState(() => step = s);
    widget.onStep?.call(s);
  }

  void _next() => step == OnboardingStep.done ? widget.onFinish() : go(OnboardingStep.values[step.index + 1]);

  Widget _body() => switch (step) {
    OnboardingStep.privacy => const _PrivacyStep(),
    OnboardingStep.companion => const _CompanionStep(),
    OnboardingStep.developer => const _DeveloperStep(),
    OnboardingStep.pair => _PairStep(onOpenSettings: widget.onOpenSettings),
    OnboardingStep.grants => const _GrantsStep(),
    OnboardingStep.look => const _LookStep(),
    OnboardingStep.done => const _DoneStep(),
  };

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final last = step == OnboardingStep.done;
    return FocusTraversalGroup(
      child: Semantics(
        container: true,
        explicitChildNodes: true,
        label: 'Set up Conduit',
        child: Align(
          alignment: Alignment.topCenter,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 860),
            child: Padding(
              padding: const EdgeInsets.fromLTRB(32, 20, 32, 24),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Row(
                    children: [
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text('Set up Conduit', style: PixelType.labelLarge.copyWith(color: p.primary)),
                            const SizedBox(height: 2),
                            Semantics(
                              header: true,
                              child: Text(step.title, style: PixelType.headlineMedium.copyWith(color: p.onSurface)),
                            ),
                          ],
                        ),
                      ),
                      PixelPillButton('Use in demo mode', icon: 'play_arrow', role: PillRole.surface, onPressed: widget.onDemo),
                    ],
                  ),
                  const SizedBox(height: 16),
                  _StepBar(current: step, onSelect: go),
                  const SizedBox(height: 16),
                  Flexible(
                    child: Container(
                      decoration: surfaceDecoration(context, base: p.surfaceContainer, radius: 28),
                      child: SingleChildScrollView(
                        padding: const EdgeInsets.all(28),
                        child: KeyedSubtree(key: ValueKey(step), child: _body()),
                      ),
                    ),
                  ),
                  const SizedBox(height: 16),
                  Row(
                    children: [
                      PixelPillButton('Back', icon: 'arrow_back', enabled: step.index > 0, onPressed: () => go(OnboardingStep.values[step.index - 1])),
                      const Spacer(),
                      Text('Step ${step.index + 1} of ${OnboardingStep.values.length}', style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
                      const Spacer(),
                      if (!last) ...[PixelPillButton('Skip this step', role: PillRole.surface, onPressed: _next), const SizedBox(width: 8)],
                      PixelPillButton(
                        last ? 'Start using Conduit' : 'Continue',
                        icon: last ? 'check' : 'chevron_right',
                        role: PillRole.primary,
                        onPressed: _next,
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Seven segments; any step can be opened again.
class _StepBar extends StatelessWidget {
  const _StepBar({required this.current, required this.onSelect});

  final OnboardingStep current;
  final ValueChanged<OnboardingStep> onSelect;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Row(
      children: [
        for (final s in OnboardingStep.values)
          Expanded(
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 3),
              child: Semantics(
                selected: s == current,
                child: PixelTactile(
                  onTap: () => onSelect(s),
                  semanticLabel: 'Step ${s.index + 1}: ${s.title}',
                  focusShape: FocusShape.rounded,
                  focusRadius: 4,
                  builder: (context, hovered, _) => Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Container(
                        height: 4,
                        decoration: ShapeDecoration(
                          color: s.index <= current.index ? p.primary : (hovered ? p.outline : p.surfaceContainerHighest),
                          shape: const StadiumBorder(),
                        ),
                      ),
                      const SizedBox(height: 6),
                      Text(
                        s.title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: PixelType.labelSmall.copyWith(color: s == current ? p.onSurface : p.onSurfaceVariant),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
      ],
    );
  }
}

// ---- shared pieces -------------------------------------------------------------------------------------------

class _Lead extends StatelessWidget {
  const _Lead(this.title, this.text);

  final String title;
  final String text;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(title, style: PixelType.titleLarge.copyWith(color: p.onSurface)),
        const SizedBox(height: 6),
        Text(text, style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
        const SizedBox(height: 20),
      ],
    );
  }
}

class _Point extends StatelessWidget {
  const _Point(this.icon, this.text, {this.number});

  final String icon;
  final String text;
  final int? number;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Padding(
      padding: const EdgeInsets.only(bottom: 14),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Container(
            width: 32,
            height: 32,
            decoration: BoxDecoration(shape: BoxShape.circle, color: p.secondaryContainer),
            child: Center(
              child: number != null
                  ? Text('$number', style: PixelType.labelLarge.copyWith(color: p.onSecondaryContainer))
                  : PixelIcon(icon, size: 17, color: p.onSecondaryContainer),
            ),
          ),
          const SizedBox(width: 14),
          Expanded(
            child: Padding(
              padding: const EdgeInsets.only(top: 6),
              child: Text(text, style: PixelType.bodyMedium.copyWith(color: p.onSurface)),
            ),
          ),
        ],
      ),
    );
  }
}

enum _Tone { ok, waiting, unknown }

/// What Conduit can see right now, in words and an icon (never colour alone), with "Check again".
class _Status extends StatelessWidget {
  const _Status(this.tone, this.text, {this.onCheck});

  final _Tone tone;
  final String text;
  final VoidCallback? onCheck;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final (icon, color) = switch (tone) {
      _Tone.ok => ('check_circle', p.primary),
      _Tone.waiting => ('warning', p.error),
      _Tone.unknown => ('info', p.onSurfaceVariant),
    };
    return Container(
      margin: const EdgeInsets.only(top: 6),
      padding: const EdgeInsets.fromLTRB(16, 12, 12, 12),
      decoration: surfaceDecoration(context, base: p.surfaceContainerHigh, radius: 18),
      child: Row(
        children: [
          PixelIcon(icon, size: 20, filled: tone == _Tone.ok, color: color),
          const SizedBox(width: 12),
          Expanded(
            child: Semantics(
              liveRegion: true,
              child: Text(text, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
            ),
          ),
          if (onCheck != null) ...[const SizedBox(width: 8), PixelPillButton('Check again', icon: 'refresh', height: 32, onPressed: onCheck)],
        ],
      ),
    );
  }
}

class _Note extends StatelessWidget {
  const _Note(this.text);

  final String text;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Padding(
            padding: const EdgeInsets.only(top: 2),
            child: PixelIcon('info', size: 16, color: p.onSurfaceVariant),
          ),
          const SizedBox(width: 10),
          Expanded(
            child: Text(text, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
          ),
        ],
      ),
    );
  }
}

Future<void> _probe(ConduitEnv env) async {
  await env.messages.run(env.api.probeNow);
  await Future.wait([env.phones.refresh(), env.session.refresh()]);
}

// ---- 1. privacy --------------------------------------------------------------------------------------------

class _PrivacyStep extends StatelessWidget {
  const _PrivacyStep();

  @override
  Widget build(BuildContext context) => const Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      _Lead('Conduit stays between this PC and your phone', 'Alerts, calls, the clipboard, files and mirroring, with nothing in between.'),
      _Point('lock', 'Everything travels through an encrypted tunnel, over the USB cable or your own Wi-Fi.'),
      _Point('shield', 'No account, no cloud, no telemetry. Conduit never talks to a server.'),
      _Point('visibility_off', 'Alert text, sign-in codes, the clipboard and your files are never logged or saved by Conduit.'),
      _Point('notifications', "Phone alerts show in Conduit's own pop-ups, not Windows notifications, so Action Center keeps no copy."),
      SizedBox(height: 4),
      _Note('Every step can be skipped and opened again later from Settings > General > Run setup again.'),
    ],
  );
}

// ---- 2. companion app --------------------------------------------------------------------------------------

class _CompanionStep extends StatefulWidget {
  const _CompanionStep();

  @override
  State<_CompanionStep> createState() => _CompanionStepState();
}

class _CompanionStepState extends State<_CompanionStep> {
  StreamSubscription<UsbPresence>? _sub;
  UsbPresence? _usb;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _sub ??= context.envRead.api.usbPresence.listen((u) => mounted ? setState(() => _usb = u) : null);
  }

  @override
  void dispose() {
    _sub?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: Listenable.merge([env.phones, env.session]),
      builder: (context, _) {
        final paired = env.phones.value?.phones.isNotEmpty ?? false;
        final usb = _usb;
        final (tone, text) = paired
            ? (_Tone.ok, 'A paired phone already runs the Conduit app.')
            : usb != null && usb.attached && usb.companionPresent
            ? (_Tone.ok, 'Found the Conduit app on the phone on USB.')
            : usb != null && usb.attached
            ? (_Tone.waiting, 'A phone is on USB, but the Conduit app is not on it yet.')
            : (
                _Tone.unknown,
                (env.session.value?.usbPresent ?? false)
                    ? 'A phone is on USB. Conduit has not checked for the app yet.'
                    : 'Not checked yet. Plug the phone in with USB to check.',
              );
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const _Lead('Put the Conduit app on your phone', 'The phone needs the small Conduit companion app. It works on Android 9 and newer, on any brand.'),
            const _Point('', 'Once USB debugging is on (next step), Settings > Phones can install it over the cable for you.', number: 1),
            const _Point('', 'Or install it by hand: copy the Conduit APK to the phone and open it.', number: 2),
            const _Note(
              'Android then asks you to allow "Install unknown apps" for the app you opened it with (Files or a browser). '
              'That switch is only for that one app; you can turn it off again afterwards.',
            ),
            const _Note('Conduit is not from the Play Store, so Play Protect may warn you. Check that the app is called Conduit, then install.'),
            const SizedBox(height: 8),
            _Status(tone, text, onCheck: () => _probe(env)),
          ],
        );
      },
    );
  }
}

// ---- 3. Developer options + USB debugging ------------------------------------------------------------------

class _DeveloperStep extends StatelessWidget {
  const _DeveloperStep();

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: env.session,
      builder: (context, _) {
        final s = env.session.value;
        final (tone, text) = env.online
            ? (_Tone.ok, 'USB debugging works: the phone is connected.')
            : s?.lastError == FailureCode.adbUnauthorized
            ? (_Tone.waiting, 'Waiting for you to tap Allow on the phone.')
            : (s?.usbPresent ?? false)
            ? (_Tone.unknown, 'A phone is on USB. Turn on USB debugging and tap Allow.')
            : (_Tone.unknown, 'No phone on USB yet.');
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const _Lead('Turn on USB debugging', 'Conduit uses it to set up the phone over the cable. You can still use Wi-Fi afterwards.'),
            const _Point(
              '',
              'On the phone, open Settings > About phone and tap Build number seven times. Some phones keep it under Software information or Version.',
              number: 1,
            ),
            const _Point('', 'Open Developer options (under Settings > System, or Additional settings on some phones) and turn on USB debugging.', number: 2),
            const _Point(
              '',
              'Plug the phone into this PC, unlock it and tap Allow on "Allow USB debugging?". Tick "Always allow from this computer".',
              number: 3,
            ),
            const _Note(
              'Some phones have a second switch, such as "USB debugging (Security settings)" or "Disable permission monitoring". '
              'Turn it on for typing and clipboard features; a few phones ask you to sign in to the maker\'s account first.',
            ),
            const _Note(
              'Some phones turn Developer options off again after a while, or have a separate "Install via USB" switch. Turn those on if Conduit asks.',
            ),
            const _Note('No Allow prompt? Pull down the notification shade, set USB to File transfer, then plug in again.'),
            const SizedBox(height: 8),
            _Status(tone, text, onCheck: () => _probe(env)),
          ],
        );
      },
    );
  }
}

// ---- 4. connect and pair (pairing itself lives in Settings > Phones) ------------------------------------------

class _PairStep extends StatelessWidget {
  const _PairStep({required this.onOpenSettings});

  final ValueChanged<SettingsSectionId> onOpenSettings;

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: Listenable.merge([env.phones, env.session]),
      builder: (context, _) {
        final roster = env.phones.value;
        final phone = roster?.active ?? ((roster?.phones.isNotEmpty ?? false) ? roster!.phones.first : null);
        final (tone, text) = phone == null
            ? (_Tone.unknown, 'No phone paired yet.')
            : env.online
            ? (_Tone.ok, 'Paired with ${phone.label}. ${sessionCopy(env.session.value).title}.')
            : (_Tone.waiting, 'Paired with ${phone.label}, but not connected right now.');
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const _Lead('Connect and pair', 'Pairing happens once, in Settings > Phones. Setup waits for you and comes back with one click.'),
            const _Point('wifi', 'On the same Wi-Fi, pair with a QR code, or with the link the phone gives you.'),
            const _Point('usb', 'On USB with USB debugging on, the link works without Wi-Fi.'),
            const _Point('lock', 'Either way you compare the security codes on both screens first. This PC saves and connects nothing before you click Codes match.'),
            const SizedBox(height: 4),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                PixelPillButton(
                  'Open Settings > Phones',
                  icon: 'open_in_new',
                  role: PillRole.primary,
                  onPressed: () => onOpenSettings(SettingsSectionId.phones),
                ),
                if (phone != null && !env.online)
                  PixelPillButton(
                    'Connect',
                    icon: 'link',
                    onPressed: () => env.messages.run(env.api.connect, done: 'Connecting…'),
                  ),
              ],
            ),
            const SizedBox(height: 8),
            _Status(tone, text, onCheck: () => _probe(env)),
          ],
        );
      },
    );
  }
}

// ---- 5. grants (from diagnostics; a phone grant is only "Allowed" when a connected phone reported it) ----------

/// Diagnostics rows about this PC, not phone permissions.
const _hostChecks = {'adb', 'scrcpy', 'phone', 'windows', 'ble'};

class _GrantsStep extends StatefulWidget {
  const _GrantsStep();

  @override
  State<_GrantsStep> createState() => _GrantsStepState();
}

class _GrantsStepState extends State<_GrantsStep> {
  DiagnosticsReport? _report;
  ConduitFailure? _failure;
  bool _checking = false;

  @override
  void initState() {
    super.initState();
    _check();
  }

  Future<void> _check() async {
    final env = context.envRead;
    setState(() => _checking = true);
    try {
      final r = await env.api.runDiagnostics();
      if (mounted) {
        setState(() {
          _report = r;
          _failure = null;
        });
      }
    } on ConduitFailure catch (f) {
      if (mounted) setState(() => _failure = f);
    } finally {
      if (mounted) setState(() => _checking = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final p = context.palette;
    final r = _report;
    final f = _failure;
    final online = env.online;
    final checks = r == null
        ? const <DiagnosticCheck>[]
        : [...r.checks.where((c) => !_hostChecks.contains(c.id)), ...r.checks.where((c) => _hostChecks.contains(c.id))];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const _Lead(
          'Permissions',
          'Conduit shows a tick only after the phone itself reported the permission. Fix anything open on the phone, then check again.',
        ),
        const _Note(
          'Android 15 and 16 can block these switches for apps from outside the Play Store. '
          'If a switch is greyed out, open Settings > Apps > Conduit, tap the menu and choose "Allow restricted settings" first.',
        ),
        const SizedBox(height: 8),
        if (f != null)
          FailureState(failure: f, onRetry: _check)
        else if (r == null)
          const LoadingState(label: 'Checking…')
        else
          PixelSegmentedGroup(
            children: [
              for (var i = 0; i < checks.length; i++)
                PixelGroupRow(
                  position: SegmentPosition.of(i, checks.length),
                  baseColor: p.surfaceContainerHigh,
                  child: _GrantRow(checks[i], phoneGrant: !_hostChecks.contains(checks[i].id), online: online),
                ),
            ],
          ),
        const SizedBox(height: 12),
        Align(
          alignment: Alignment.centerRight,
          child: PixelPillButton(_checking ? 'Checking…' : 'Check again', icon: 'refresh', enabled: !_checking, onPressed: _check),
        ),
      ],
    );
  }
}

class _GrantRow extends StatelessWidget {
  const _GrantRow(this.c, {required this.phoneGrant, required this.online});

  final DiagnosticCheck c;
  final bool phoneGrant;
  final bool online;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final unverified = phoneGrant && !online;
    final (label, tone, icon) = unverified
        ? ('Not checked', ChipTone.neutral, 'info')
        : switch (c.status) {
            CheckStatus.ok => (phoneGrant ? 'Allowed' : 'OK', ChipTone.positive, 'check_circle'),
            CheckStatus.warn => ('Needs attention', ChipTone.error, 'warning'),
            CheckStatus.fail => (phoneGrant ? 'Not allowed' : 'Problem', ChipTone.error, 'error'),
            CheckStatus.skipped => ('Not checked', ChipTone.neutral, 'info'),
          };
    final detail = unverified ? 'Connect the phone to check.' : (c.status == CheckStatus.ok ? c.safeDetail : (c.fixHint ?? c.safeDetail));
    return MergeSemantics(
      child: Row(
        children: [
          PixelIcon(
            icon,
            size: 20,
            filled: tone == ChipTone.positive,
            color: tone == ChipTone.error ? p.error : (tone == ChipTone.positive ? p.primary : p.onSurfaceVariant),
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(c.label, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
                if (detail != null) Text(detail, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
              ],
            ),
          ),
          PixelStatusChip(label, tone: tone),
        ],
      ),
    );
  }
}

// ---- 6. look -----------------------------------------------------------------------------------------------

class _LookStep extends StatelessWidget {
  const _LookStep();

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final current = env.currentSettings.appearance.look;
    void pick(AppLook l) => env.messages.run(() => env.updateSettings(SettingsPatch(appearance: AppearanceSettingsPatch(look: l))));
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const _Lead('Pick the look', 'It changes cards, the pill, buttons and panels only. Change it any time in Settings > Wallpaper & Style.'),
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Expanded(
              child: _LookTile(
                look: AppLook.pixel,
                title: 'Pixel',
                text: 'Solid surfaces, like Android.',
                selected: current == AppLook.pixel,
                onTap: () => pick(AppLook.pixel),
              ),
            ),
            const SizedBox(width: 16),
            Expanded(
              child: _LookTile(
                look: AppLook.liquidGlass,
                title: 'Liquid Glass',
                text: 'See-through surfaces over a soft backdrop.',
                selected: current == AppLook.liquidGlass,
                onTap: () => pick(AppLook.liquidGlass),
              ),
            ),
          ],
        ),
        if (context.look.reduceTransparency) ...[
          const SizedBox(height: 12),
          const _Note('Windows transparency effects are off, so Conduit shows the Pixel surfaces either way.'),
        ],
      ],
    );
  }
}

class _LookTile extends StatelessWidget {
  const _LookTile({required this.look, required this.title, required this.text, required this.selected, required this.onTap});

  final AppLook look;
  final String title;
  final String text;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final glass = look == AppLook.liquidGlass;
    Widget card(double w) => Container(
      width: w,
      height: 22,
      decoration: ShapeDecoration(
        color: glass ? p.surfaceContainerHigh.withValues(alpha: 0.55) : p.surfaceContainerHigh,
        shape: RoundedSuperellipseBorder(
          borderRadius: BorderRadius.circular(8),
          side: glass ? BorderSide(color: p.onSurface.withValues(alpha: 0.12)) : BorderSide.none,
        ),
      ),
    );
    return Semantics(
      selected: selected,
      button: true,
      child: PixelTactile(
        onTap: onTap,
        semanticLabel: title,
        focusShape: FocusShape.rounded,
        focusRadius: 22,
        builder: (context, hovered, _) => Container(
          padding: const EdgeInsets.all(14),
          decoration: ShapeDecoration(
            color: hovered ? p.surfaceContainerHighest : p.surfaceContainerHigh,
            shape: RoundedSuperellipseBorder(
              borderRadius: BorderRadius.circular(22),
              side: BorderSide(color: selected ? p.primary : p.outlineVariant.withValues(alpha: 0.4), width: selected ? 2 : 1),
            ),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Container(
                height: 104,
                width: double.infinity,
                padding: const EdgeInsets.all(14),
                decoration: ShapeDecoration(
                  color: glass ? null : p.surface,
                  gradient: glass
                      ? LinearGradient(begin: Alignment.topLeft, end: Alignment.bottomRight, colors: [Color.lerp(p.surface, p.primaryContainer, 0.6)!, p.surface, Color.lerp(p.surface, p.secondaryContainer, 0.7)!])
                      : null,
                  shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(14)),
                ),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  mainAxisAlignment: MainAxisAlignment.spaceBetween,
                  children: [card(150), card(110), card(130)],
                ),
              ),
              const SizedBox(height: 12),
              Row(
                children: [
                  Expanded(
                    child: Text(title, style: PixelType.titleMedium.copyWith(color: p.onSurface)),
                  ),
                  if (selected) PixelIcon('check_circle', size: 20, filled: true, color: p.primary),
                ],
              ),
              const SizedBox(height: 2),
              Text(text, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
            ],
          ),
        ),
      ),
    );
  }
}

// ---- 7. done -----------------------------------------------------------------------------------------------

class _DoneStep extends StatelessWidget {
  const _DoneStep();

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final phone = env.phones.value?.active ?? ((env.phones.value?.phones.isNotEmpty ?? false) ? env.phones.value!.phones.first : null);
    final look = env.currentSettings.appearance.look == AppLook.liquidGlass ? 'Liquid Glass' : 'Pixel';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        _Lead(
          phone == null ? 'Ready when your phone is' : 'You are set',
          phone == null ? 'Conduit opens without a phone. Pair one any time in Settings > Phones.' : 'Conduit is ready to use with ${phone.label}.',
        ),
        _Status(
          phone == null ? _Tone.unknown : (env.online ? _Tone.ok : _Tone.waiting),
          phone == null
              ? 'No phone paired yet.'
              : (env.online ? 'Paired with ${phone.label} and connected.' : 'Paired with ${phone.label}, not connected right now.'),
        ),
        _Status(_Tone.ok, 'Look: $look.'),
        const SizedBox(height: 12),
        const _Note('Run this setup again from Settings > General. Anything you skipped stays open there and in Settings > Phones.'),
      ],
    );
  }
}
