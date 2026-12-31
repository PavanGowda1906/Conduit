// Mirror tab: the scrcpy screen mirror (presets, options, record, start/stop, honest scrcpy status), wireless
// mirroring status with the arm button, and the encrypted ADB bridge toggle.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../core/failure_copy.dart';
import '../../shell/conduit_shell.dart';
import '../../shell/page.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/surfaces.dart';
import '../settings/settings_page.dart';
import '../settings/settings_widgets.dart';
import 'mirror_widgets.dart';

class MirrorTab extends StatefulWidget {
  const MirrorTab({super.key});

  @override
  State<MirrorTab> createState() => _MirrorTabState();
}

class _MirrorTabState extends State<MirrorTab> {
  ScrcpyStatus? _scrcpy;
  ConduitFailure? _scrcpyError;
  AdbBridgeInfo? _bridge;
  bool _record = false;
  bool _busy = false;
  String? _saved;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    final api = context.envRead.api;
    try {
      final s = await api.scrcpyStatus();
      if (mounted) setState(() { _scrcpy = s; _scrcpyError = null; });
    } on ConduitFailure catch (f) {
      if (mounted) setState(() => _scrcpyError = f);
    }
    await _loadBridge();
  }

  Future<void> _loadBridge() async {
    try {
      final b = await context.envRead.api.adbBridgeInfo();
      if (mounted) setState(() => _bridge = b);
    } on ConduitFailure {
      if (mounted) setState(() => _bridge = const AdbBridgeInfo(supported: false, running: false));
    }
  }

  Future<void> _guard(Future<void> Function() f) async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      await f();
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _start() => _guard(() async {
        final env = context.envRead;
        final phone = activePhoneId(env);
        if (phone == null) return env.messages.failure(const ConduitFailure.notPaired());
        final s = env.currentSettings.mirror;
        final engine = env.capabilities.nativeMirrorAvailable ? s.engine : MirrorEngine.scrcpy;
        setState(() => _saved = null);
        await env.messages.run(() => env.api.startMirror(MirrorRequest(phoneId: phone, options: copyOptions(s.options, engine: engine), record: _record)));
      });

  Future<void> _stopRecording(MirrorState m) => _guard(() async {
        final env = context.envRead;
        await env.messages.run(() async {
          final path = await env.api.stopRecording(m.sessionId!);
          if (!mounted) return;
          setState(() => _saved = path);
          if (path == null) {
            env.messages.success('There was no recording to save');
          } else {
            env.messages.success(savedCopy(path));
          }
        });
      });

  Future<void> _stop(MirrorState m) => _guard(() async {
        final env = context.envRead;
        // Finalise a running recording first so the MP4 plays, then close the session.
        if (m.recording && m.sessionId != null) {
          final ok = await env.messages.run(() async {
            final path = await env.api.stopRecording(m.sessionId!);
            if (mounted) setState(() => _saved = path);
          });
          if (!ok) return;
        }
        await env.messages.run(env.api.stopMirror, done: _saved != null ? savedCopy(_saved!) : 'Mirroring stopped');
      });

  Future<void> _arm(WirelessScrcpyState state) async {
    final env = context.envRead;
    try {
      await env.api.armWirelessAdb();
      env.messages.success('Turning on wireless mirroring…');
    } on ConduitFailure catch (f) {
      if (state == WirelessScrcpyState.needsCable && (f.code == FailureCode.unsupported || f.code == FailureCode.permissionDenied)) {
        env.messages.show(
          const AppMessage('Plug the phone in with a USB cable first', tone: MessageTone.error, hint: 'Wireless mirroring is turned on once over USB. After that it works over Wi-Fi.'),
          duration: const Duration(seconds: 6),
        );
      } else {
        env.messages.failure(f);
      }
    }
  }

  Future<void> _setBridge(bool on) async {
    final env = context.envRead;
    await env.messages.run(() => env.api.setAdbBridgeEnabled(on), done: on ? 'ADB bridge is on' : 'ADB bridge is off');
    await _loadBridge();
  }

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: Listenable.merge([env.mirror, env.settings, env.wirelessScrcpy, env.session]),
      builder: (context, _) => TwoColumns(left: [_mirrorGroup(env)], right: [_wirelessGroup(env), _bridgeGroup()]),
    );
  }

  /// Why scrcpy cannot start, or null when it can.
  String? get _scrcpyProblem {
    final s = _scrcpy;
    if (_scrcpyError != null) return '${failureTitle(_scrcpyError!.code)}. ${failureHint(_scrcpyError!.code)}';
    if (s == null) return null;
    if (!s.available || !s.pathValid) return 'scrcpy is missing from this install. Reinstall Conduit; it brings its own copy.';
    if (!s.bundledHashOk) return 'The bundled scrcpy does not match its checksum, so Conduit will not run it. Reinstall Conduit.';
    return null;
  }

  Widget _scrcpyLine() {
    final s = _scrcpy;
    final problem = _scrcpyProblem;
    if (problem != null) return NoteText(problem, icon: 'error', error: true);
    if (s == null) return const NoteText('Checking the bundled scrcpy…', icon: 'shield');
    return NoteText('scrcpy ${s.version ?? ''} · bundled copy verified'.replaceAll('  ', ' '), icon: 'shield');
  }

  Widget _mirrorGroup(ConduitEnv env) {
    final m = env.mirror.value;
    if (m == null) return env.mirror.error != null ? FailureState(failure: env.mirror.error!, onRetry: env.mirror.refresh) : const LoadingState(label: 'Reading the mirror state…');
    final o = env.currentSettings.mirror.options;
    final live = isLive(m.phase);
    final preset = MirrorPreset.of(o);
    final problem = _scrcpyProblem;
    final screen = SettingsGroup(title: 'Screen', rows: [
      StatusHeader(
        icon: 'screen_share',
        title: 'Mirror the phone screen',
        subtitle: 'Opens in its own window on this PC. Click and type there to use the phone.',
        status: m.recording ? 'Recording' : phaseLabel(m.phase),
        tone: m.recording ? ChipTone.error : phaseTone(m.phase),
        highlighted: m.phase == MirrorPhase.running,
      ),
      _scrcpyLine(),
      if (live) ...[
        NoteText(
          m.phase == MirrorPhase.starting
              ? 'Starting scrcpy. The window appears in a moment.'
              : 'The phone screen is in the window${m.windowTitle == null ? '' : ' named “${m.windowTitle}”'}. Clicks and keys reach the phone only while that window is open. Close it or press Stop to end.',
          icon: 'open_in_new',
        ),
        if (m.options != null) NoteText('This session: ${presetSummary(m.options!)}', icon: 'tune'),
        if (m.recording)
          SettingsInfoRow(
            title: 'Recording${m.recordElapsed == null ? '' : ' · ${formatElapsed(m.recordElapsed!)}'}',
            subtitle: 'Saved as an MP4 on this PC when you stop the recording.',
            trailing: pill('Stop recording', icon: 'stop_circle', onPressed: _busy || m.sessionId == null ? null : () => _stopRecording(m)),
          ),
      ] else
        SettingsSwitchRow(
          title: 'Record while mirroring',
          subtitle: 'scrcpy records from the moment the window opens. Saved as an MP4 on this PC.',
          value: _record,
          onChanged: (v) => setState(() => _record = v),
        ),
      if (m.phase == MirrorPhase.error && m.lastError != null) FailureLine(m.lastError!),
      if (_saved != null) NoteText(savedCopy(_saved!), icon: 'check_circle'),
      ActionRow(note: !live && problem != null ? 'Start is off until scrcpy is fixed.' : null, [
        if (live)
          pill('Stop mirroring', icon: 'stop_circle', role: PillRole.destructive, onPressed: _busy || m.phase == MirrorPhase.stopping ? null : () => _stop(m))
        else
          pill(_record ? 'Start and record' : 'Start mirroring', icon: _record ? 'fiber_manual_record' : 'play_arrow', role: PillRole.primary, onPressed: _busy || problem != null || _scrcpy == null ? null : _start),
      ]),
    ]);
    if (live) return screen;
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      screen,
      const SizedBox(height: 16),
      SettingsGroup(title: 'Options', footer: 'Saved as the default for every session. Size, bitrate and frame rate are in Settings > Mirror & Camera.', rows: [
        SettingsChoiceRow<MirrorPreset>(
          title: 'Quality',
          subtitle: preset == MirrorPreset.custom ? 'Custom: ${presetSummary(o)}. Change it in Settings.' : presetSummary(o),
          options: MirrorPreset.values,
          selected: preset,
          label: (p) => p.label,
          onSelect: (p) => p == MirrorPreset.custom
              ? ShellNav.of(context).openSettings(SettingsSectionId.mirror)
              : saveOptions(context, copyOptions(o, maxSize: p.maxSize, bitrate: p.bitrate, maxFps: p.maxFps)),
        ),
        ...rotationAndToggleRows(context, o),
      ]),
    ]);
  }

  Widget _wirelessGroup(ConduitEnv env) {
    final w = env.wirelessScrcpy.value ?? const WirelessScrcpyStatus(state: WirelessScrcpyState.probing);
    final enabled = env.currentSettings.connection.wirelessScrcpyEnabled ?? true;
    final (status, tone, text) = switch (w.state) {
      WirelessScrcpyState.ready => ('Ready', ChipTone.positive, 'Mirroring works over Wi-Fi without a cable.'),
      WirelessScrcpyState.probing => ('Checking…', ChipTone.neutral, 'Checking whether the phone can mirror over Wi-Fi.'),
      WirelessScrcpyState.needsCable => (
          'Needs the cable once',
          ChipTone.neutral,
          'Plug the phone in with a USB cable once. Conduit then turns on wireless debugging through the encrypted tunnel, and mirroring works over Wi-Fi after that.'
        ),
      WirelessScrcpyState.failed => ('Did not work', ChipTone.error, 'Wireless mirroring could not be turned on. Unlock the phone, check that USB debugging is allowed, and try again.'),
      WirelessScrcpyState.unavailable => (
          'Not available',
          ChipTone.neutral,
          w.detailCode == 'phoneOffline' ? 'Connect the phone first.' : 'This phone cannot mirror over Wi-Fi. Mirroring over the USB cable still works.'
        ),
    };
    final armable = enabled && (w.state == WirelessScrcpyState.needsCable || w.state == WirelessScrcpyState.failed);
    return SettingsGroup(
      title: 'Wireless',
      footer: 'Uses the phone\'s adb port 5555, which other tools such as Shizuku share. Conduit reaches it only through the encrypted tunnel and leaves it as it is.',
      rows: [
        StatusHeader(icon: 'wifi', title: 'Wireless mirroring', status: enabled ? status : 'Off', tone: enabled ? tone : ChipTone.neutral),
        NoteText(enabled ? text : 'Turned off in Settings > Mirror & Camera. Mirroring uses the USB cable only.'),
        if (armable)
          ActionRow([pill(w.state == WirelessScrcpyState.failed ? 'Try again' : 'Turn on wireless mirroring', icon: 'wifi', onPressed: () => _arm(w.state))]),
      ],
    );
  }

  Widget _bridgeGroup() {
    final b = _bridge;
    return SettingsGroup(
      title: 'ADB bridge',
      footer: 'Off by default. It listens on 127.0.0.1 only, so nothing else on your network can reach it.',
      rows: [
        StatusHeader(icon: 'lan', title: 'Encrypted ADB bridge', status: b == null ? null : (b.running ? 'On' : 'Off'), tone: b?.running == true ? ChipTone.positive : ChipTone.neutral),
        SettingsSwitchRow(
          title: 'Let adb tools on this PC reach the phone',
          subtitle: 'Through the encrypted tunnel, on USB or Wi-Fi.',
          value: b?.running ?? false,
          enabled: b?.supported ?? false,
          disabledReason: b == null ? 'Checking…' : 'This phone or Conduit version does not have the bridge. Update the Conduit app on the phone.',
          onChanged: _setBridge,
        ),
        if (b != null && b.running && b.localPort != null) SettingsInfoRow(title: 'Address', subtitle: 'adb connect 127.0.0.1:${b.localPort}'),
      ],
    );
  }
}
