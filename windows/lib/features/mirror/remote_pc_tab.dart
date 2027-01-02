// Remote PC tab: the phone sees and controls this PC. It never starts without the consent card, which is shown
// again for every session; audio is off by default; the page-wide banner (RemotePcBanner) stops it in one click.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../shell/page.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/surfaces.dart';
import '../settings/settings_widgets.dart';
import 'mirror_widgets.dart';

/// Consent for this session only. Lives on the page, so switching tabs keeps it, and is cleared when a session ends.
class RemoteConsent extends ChangeNotifier {
  bool asking = false;
  bool given = false;
  int monitor = 0;
  bool audio = false;

  void set({bool? asking, bool? given, int? monitor, bool? audio}) {
    this.asking = asking ?? this.asking;
    this.given = given ?? this.given;
    this.monitor = monitor ?? this.monitor;
    this.audio = audio ?? this.audio;
    notifyListeners();
  }

  void reset() => set(asking: false, given: false, audio: false);
}

class RemotePcTab extends StatelessWidget {
  const RemotePcTab({super.key, required this.consent});

  final RemoteConsent consent;

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: Listenable.merge([env.remotePc, consent]),
      builder: (context, _) {
        final r = env.remotePc.value;
        if (r == null) return env.remotePc.error != null ? FailureState(failure: env.remotePc.error!, onRetry: env.remotePc.refresh) : const LoadingState(label: 'Reading Remote PC…');
        final phoneAsks = r.phase == MirrorPhase.starting && !r.active && !consent.given;
        return TwoColumns(left: [
          if (consent.asking || phoneAsks) _ConsentCard(consent: consent, state: r, phoneAsks: phoneAsks) else _group(context, env, r),
        ], right: [
          _limits(),
        ]);
      },
    );
  }

  Widget _group(BuildContext context, ConduitEnv env, RemotePcState r) {
    final monitors = r.monitorCount < 1 ? 1 : r.monitorCount;
    final live = r.active || r.phase == MirrorPhase.running || r.phase == MirrorPhase.starting;
    return SettingsGroup(title: 'Remote PC', rows: [
      StatusHeader(
        icon: 'mouse',
        title: 'Control this PC from the phone',
        subtitle: 'The phone sees one monitor and can move the mouse and type.',
        status: r.active ? 'On' : phaseLabel(r.phase),
        tone: r.active ? ChipTone.error : phaseTone(r.phase),
        highlighted: r.active,
      ),
      if (live) ...[
        NoteText(r.active ? 'Your phone can see monitor ${(r.selectedMonitor ?? 0) + 1}${r.capturingInput ? ' and control this PC' : ''}.' : 'Waiting for the phone to connect…', icon: 'info'),
      ] else ...[
        if (monitors > 1)
          SettingsChoiceRow<int>(
            title: 'Monitor to share',
            options: [for (var i = 0; i < monitors; i++) i],
            selected: consent.monitor.clamp(0, monitors - 1),
            label: (i) => i == 0 ? 'Monitor 1 (main)' : 'Monitor ${i + 1}',
            onSelect: (i) => consent.set(monitor: i),
          )
        else
          const SettingsInfoRow(title: 'Monitor to share', subtitle: 'The main monitor.'),
        if (env.capabilities.remotePcAudioAvailable)
          SettingsSwitchRow(title: 'Send this PC\'s sound', subtitle: 'Off unless you turn it on, every session.', value: consent.audio, onChanged: (v) => consent.set(audio: v)),
      ],
      if (r.lastError != null) FailureLine(r.lastError!),
      ActionRow([
        if (live)
          pill('Stop Remote PC', icon: 'stop_circle', role: PillRole.destructive, onPressed: () => stopRemotePc(env, consent))
        else
          pill('Start Remote PC…', icon: 'mouse', role: PillRole.primary, onPressed: () => consent.set(asking: true)),
      ]),
    ]);
  }

  Widget _limits() => const SettingsGroup(title: 'Good to know', rows: [
        NoteText('Windows does not let any app control admin prompts (UAC) or windows that run as administrator. The phone sees them but cannot click them; answer those on this PC.', icon: 'shield'),
        NoteText('Remote PC stops when you press Stop, close Conduit, lock this PC or the phone disconnects. It never starts by itself.', icon: 'info'),
      ]);
}

Future<void> stopRemotePc(ConduitEnv env, RemoteConsent consent) async {
  consent.reset();
  await env.messages.run(env.api.stopRemotePc, done: 'Remote PC stopped');
}

class _ConsentCard extends StatelessWidget {
  const _ConsentCard({required this.consent, required this.state, required this.phoneAsks});

  final RemoteConsent consent;
  final RemotePcState state;
  final bool phoneAsks;

  Future<void> _allow(BuildContext context) async {
    final env = context.envRead;
    final monitors = state.monitorCount < 1 ? 1 : state.monitorCount;
    consent.set(given: true, asking: false);
    final ok = await env.messages.run(() => env.api.startRemotePc(RemotePcRequest(
          phoneId: activePhoneId(env),
          monitorIndex: consent.monitor.clamp(0, monitors - 1),
          audio: consent.audio,
          requireConsent: true,
        )));
    if (!ok) consent.reset();
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final env = context.env;
    final monitors = state.monitorCount < 1 ? 1 : state.monitorCount;
    final m = consent.monitor.clamp(0, monitors - 1) + 1;
    Widget point(String icon, String text) => Padding(
          padding: const EdgeInsets.only(top: 10),
          child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
            PixelIcon(icon, size: 18, color: p.primary),
            const SizedBox(width: 10),
            Expanded(child: Text(text, style: PixelType.bodyMedium.copyWith(color: p.onSurface))),
          ]),
        );
    return Semantics(
      container: true,
      label: 'Remote PC consent',
      child: PixelCard(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Row(children: [
            PixelCircularBadge('mouse', highlighted: true, color: p.primaryContainer, iconColor: p.onPrimaryContainer),
            const SizedBox(width: 14),
            Expanded(
              child: Semantics(
                header: true,
                child: Text(phoneAsks ? 'Your phone asks to control this PC' : 'Let your phone control this PC?', style: PixelType.titleLarge.copyWith(color: p.onSurface)),
              ),
            ),
          ]),
          const SizedBox(height: 6),
          Text('Only for this session. Conduit asks again next time.', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
          point('visibility', 'The phone sees everything on monitor $m, including notifications and open documents.'),
          point('keyboard', 'The phone can move the mouse, click and type on this PC.'),
          point(consent.audio ? 'volume_up' : 'volume_off', consent.audio ? 'This PC\'s sound goes to the phone.' : 'Sound stays on this PC.'),
          point('shield', 'Admin prompts (UAC) and windows run as administrator cannot be controlled from the phone.'),
          point('stop_circle', 'A red bar stays at the top of Conduit while it is on. One click stops it.'),
          if (monitors > 1) ...[
            const SizedBox(height: 14),
            SettingsGroup(rows: [
              SettingsChoiceRow<int>(
                title: 'Monitor to share',
                options: [for (var i = 0; i < monitors; i++) i],
                selected: m - 1,
                label: (i) => i == 0 ? 'Monitor 1 (main)' : 'Monitor ${i + 1}',
                onSelect: (i) => consent.set(monitor: i),
              ),
              if (env.capabilities.remotePcAudioAvailable)
                SettingsSwitchRow(title: 'Send this PC\'s sound', value: consent.audio, onChanged: (v) => consent.set(audio: v)),
            ]),
          ],
          const SizedBox(height: 16),
          Wrap(spacing: 8, runSpacing: 8, children: [
            PixelPillButton('Allow and start', icon: 'check', role: PillRole.primary, onPressed: () => _allow(context)),
            PixelPillButton(phoneAsks ? 'Decline' : 'Cancel', icon: 'close', onPressed: phoneAsks ? () => stopRemotePc(env, consent) : () => consent.set(asking: false)),
          ]),
        ]),
      ),
    );
  }
}

/// The unmistakable "Remote PC is on" bar with its one-click Stop, at the top of the page on every tab.
class RemotePcBanner extends StatelessWidget {
  const RemotePcBanner({super.key, required this.state, required this.consent});

  final RemotePcState state;
  final RemoteConsent consent;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final env = context.env;
    return Semantics(
      liveRegion: true,
      container: true,
      label: 'Remote PC is on',
      child: Container(
        padding: const EdgeInsets.fromLTRB(18, 12, 12, 12),
        decoration: ShapeDecoration(color: p.errorContainer, shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(20), side: BorderSide(color: p.error, width: 2))),
        child: Row(children: [
          PixelIcon('mouse', size: 22, filled: true, color: p.onErrorContainer),
          const SizedBox(width: 12),
          Expanded(
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text('Remote PC is on', style: PixelType.titleMedium.copyWith(color: p.onErrorContainer)),
              Text(
                'Your phone can see monitor ${(state.selectedMonitor ?? 0) + 1}${state.capturingInput ? ' and use the mouse and keyboard' : ''}.',
                style: PixelType.bodyMedium.copyWith(color: p.onErrorContainer),
              ),
            ]),
          ),
          PixelPillButton('Stop Remote PC', icon: 'stop_circle', role: PillRole.surface, onPressed: () => stopRemotePc(env, consent)),
        ]),
      ),
    );
  }
}
