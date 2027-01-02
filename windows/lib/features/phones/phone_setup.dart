// Guided phone setup: what the phone needs for Conduit to work, each with its live state (only what the contract
// can tell: the session, alerts' listener health, diagnostics checks and Problems), why it matters and how to fix
// it. Anything the contract cannot check says "Unknown" and gives the steps; nothing is claimed done unverified.

import 'dart:async';

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/surfaces.dart';

enum SetupState { ok, missing, unknown }

class SetupStep {
  const SetupStep({required this.id, required this.icon, required this.title, required this.state, required this.status, this.fix = const []});

  final String id;
  final String icon;
  final String title;
  final SetupState state;

  /// What Conduit knows right now, in plain words.
  final String status;

  /// How to fix it on the phone, step by step.
  final List<String> fix;
}

const _companionPackage = 'com.conduit.companion';

/// The checklist from what the contract reports. Pure, so tests can check every state.
List<SetupStep> setupSteps({
  required SessionSnapshot? session,
  required AlertSnapshot? alerts,
  required List<AppEntry>? apps,
  required UsbPresence? usb,
  required DiagnosticsReport? report,
  required List<Problem> problems,
}) {
  final online = session?.isOnline ?? false;
  DiagnosticCheck? check(String id) => report?.checks.where((c) => c.id == id).firstOrNull;
  bool problem(String id) => problems.any((p) => p.id == id);
  const offline = 'Connect the phone to check.';

  // Companion app.
  final companion = apps?.where((a) => a.packageName == _companionPackage).firstOrNull;
  final SetupStep app;
  if (online) {
    app = SetupStep(id: 'companion', icon: 'apps', title: 'Conduit on the phone', state: SetupState.ok, status: 'Installed${companion?.versionName == null ? '' : ', version ${companion!.versionName}'}. The phone answers over the encrypted tunnel.');
  } else if (usb != null && usb.attached && !usb.companionPresent) {
    app = const SetupStep(id: 'companion', icon: 'apps', title: 'Conduit on the phone', state: SetupState.missing, status: 'A phone is on USB, but Conduit is not installed on it.', fix: _companionFix);
  } else {
    app = const SetupStep(id: 'companion', icon: 'apps', title: 'Conduit on the phone', state: SetupState.unknown, status: offline, fix: _companionFix);
  }

  // Notification access: the alerts listener health is live; a diagnostics check backs it up.
  final notifCheck = check('notificationAccess')?.status;
  final listener = online ? alerts?.listenerHealthy : null;
  final notifOk = listener == true && notifCheck != CheckStatus.fail;
  final notifMissing = listener == false || (online && notifCheck == CheckStatus.fail);
  final notif = SetupStep(
    id: 'notificationAccess',
    icon: 'notifications',
    title: 'Notification access',
    state: notifOk ? SetupState.ok : (notifMissing ? SetupState.missing : SetupState.unknown),
    status: notifOk ? 'Granted. Phone alerts and sign-in codes reach this PC.' : (notifMissing ? 'Not granted, so phone alerts cannot reach this PC.' : offline),
    fix: notifOk ? const [] : const ['On the phone, open Settings > Apps > Special app access > Notification access.', 'Pick Conduit and turn it on.', 'If the switch is greyed out, allow restricted settings first (see below).'],
  );

  // All Files Access: diagnostics and Problems only.
  final filesCheck = check('allFilesAccess')?.status;
  final filesMissing = problem('allFilesAccess') || (online && filesCheck == CheckStatus.fail);
  final filesOk = !filesMissing && online && filesCheck == CheckStatus.ok;
  final files = SetupStep(
    id: 'allFilesAccess',
    icon: 'folder',
    title: 'All Files Access',
    state: filesOk ? SetupState.ok : (filesMissing ? SetupState.missing : SetupState.unknown),
    status: filesOk ? 'Granted. Files can browse and copy the phone\'s shared storage.' : (filesMissing ? 'Not granted, so Files cannot open the phone\'s storage.' : (online ? 'Not checked yet. Tap Check again.' : offline)),
    fix: filesOk ? const [] : const ['On the phone, open Settings > Apps > Special app access > All files access.', 'Pick Conduit and turn on "Allow access to manage all files".'],
  );

  // Restricted settings: Android reports it to the phone only; the contract has no member for it.
  final restricted = SetupStep(
    id: 'restrictedSettings',
    icon: 'shield',
    title: 'Restricted settings (Android 15 and 16)',
    state: notifOk ? SetupState.ok : SetupState.unknown,
    status: notifOk
        ? 'Not in the way: Notification access is already granted.'
        : 'Android 15 and 16 lock Notification access for apps installed from a file until you allow restricted settings. Conduit cannot read this switch from the PC; check it on the phone. Installs made over USB are not restricted.',
    fix: notifOk ? const [] : const ['On the phone, open Settings > Apps > Conduit.', 'Tap ⋮ (top right) > Allow restricted settings and confirm with your PIN.', 'Go back and turn on Notification access.'],
  );

  // USB debugging: known only while the cable is in.
  final usbRoute = online && session?.route == ConnectionRoute.usb;
  final unauthorized = session?.lastError == FailureCode.adbUnauthorized;
  final debugging = SetupStep(
    id: 'usbDebugging',
    icon: 'build',
    title: 'USB debugging',
    state: usbRoute ? SetupState.ok : (unauthorized ? SetupState.missing : SetupState.unknown),
    status: usbRoute
        ? 'Allowed. The phone is connected over USB.'
        : (unauthorized ? 'The phone has not allowed this PC yet.' : 'Conduit can tell only while the phone is plugged in. Mirroring and first-time setup need it.'),
    fix: usbRoute
        ? const []
        : const [
            'On the phone, open Settings > About phone and tap Build number seven times to turn on Developer options.',
            'Open Settings > System > Developer options (some phones: Settings > Additional settings) and turn on USB debugging.',
            'Plug the phone in, unlock it and tap Allow on "Allow USB debugging?". Tick "Always allow from this computer".',
          ],
  );

  // Battery optimisation: the contract cannot read it.
  const battery = SetupStep(
    id: 'battery',
    icon: 'battery_alert',
    title: 'Battery optimisation',
    state: SetupState.unknown,
    status: 'Conduit cannot read this from the PC. Some phones stop background apps to save battery, which drops the connection.',
    fix: ['On the phone, open Settings > Apps > Conduit > Battery.', 'Choose Unrestricted (on some phones: "Allow background activity" or "Don\'t optimise").'],
  );

  return [app, notif, files, restricted, debugging, battery];
}

const _companionFix = ['Install the Conduit app on the phone (the APK that comes with Conduit for Windows).', 'Open it once and leave it running.'];

class PhoneSetupChecklist extends StatefulWidget {
  const PhoneSetupChecklist({super.key});

  @override
  State<PhoneSetupChecklist> createState() => _PhoneSetupChecklistState();
}

class _PhoneSetupChecklistState extends State<PhoneSetupChecklist> {
  late final ConduitEnv _env = context.envRead;
  StreamSubscription<UsbPresence>? _usbSub;
  UsbPresence? _usb;
  DiagnosticsReport? _report;
  bool _checking = false;

  @override
  void initState() {
    super.initState();
    _usbSub = _env.api.usbPresence.listen((u) {
      if (mounted) setState(() => _usb = u);
    });
    unawaited(_recheck(quiet: true));
  }

  @override
  void dispose() {
    _usbSub?.cancel();
    super.dispose();
  }

  /// Re-reads everything live through the contract.
  Future<void> _recheck({bool quiet = false}) async {
    if (_checking) return;
    setState(() => _checking = true);
    try {
      final r = await _env.api.runDiagnostics();
      if (mounted) setState(() => _report = r);
    } on ConduitFailure catch (f) {
      if (!quiet) _env.messages.failure(f);
    }
    await _env.session.refresh();
    if (_env.online) await Future.wait([_env.alerts.refresh(), _env.apps.refresh()]);
    if (!mounted) return;
    setState(() => _checking = false);
    if (!quiet) _env.messages.success('Checked again');
  }

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final p = context.palette;
    return ListenableBuilder(
      listenable: Listenable.merge([env.session, env.alerts, env.apps]),
      builder: (context, _) {
        final steps = setupSteps(session: env.currentSession, alerts: env.alerts.value, apps: env.apps.value, usb: _usb, report: _report, problems: env.problems);
        final done = steps.where((s) => s.state == SetupState.ok).length;
        return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 8, 4, 8),
            child: Row(children: [
              Expanded(child: Semantics(header: true, child: Text('Phone setup', style: PixelType.labelLarge.copyWith(color: p.primary)))),
              Text('$done of ${steps.length} confirmed', style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
              const SizedBox(width: 12),
              PixelPillButton(_checking ? 'Checking…' : 'Check again', icon: 'refresh', height: 32, enabled: !_checking, onPressed: _recheck),
            ]),
          ),
          PixelSegmentedGroup(children: [
            for (var i = 0; i < steps.length; i++) PixelGroupRow(position: SegmentPosition.of(i, steps.length), child: _StepRow(steps[i])),
          ]),
        ]);
      },
    );
  }
}

class _StepRow extends StatelessWidget {
  const _StepRow(this.step);

  final SetupStep step;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final (chip, tone, icon) = switch (step.state) {
      SetupState.ok => ('Done', ChipTone.positive, 'check_circle'),
      SetupState.missing => ('Needs you', ChipTone.error, 'warning'),
      SetupState.unknown => ('Unknown', ChipTone.neutral, null),
    };
    return MergeSemantics(
      child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
        PixelCircularBadge(step.icon, highlighted: step.state == SetupState.ok),
        const SizedBox(width: 14),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(step.title, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
            const SizedBox(height: 2),
            Text(step.status, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
            if (step.fix.isNotEmpty) ...[
              const SizedBox(height: 8),
              for (var i = 0; i < step.fix.length; i++)
                Padding(
                  padding: const EdgeInsets.only(bottom: 3),
                  child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
                    SizedBox(width: 18, child: Text('${i + 1}.', style: PixelType.labelMedium.copyWith(color: p.primary))),
                    Expanded(child: Text(step.fix[i], style: PixelType.labelMedium.copyWith(color: p.onSurface))),
                  ]),
                ),
            ],
          ]),
        ),
        const SizedBox(width: 12),
        PixelStatusChip(chip, tone: tone, icon: icon),
      ]),
    );
  }
}
