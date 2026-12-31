// Settings > About & Diagnostics: versions (app, contract, core, scrcpy), this PC, the diagnostics checks with
// their fix hints, Problems from the core, and "Copy diagnostics" (the host's sanitized text: no serials, content,
// tokens or user paths; never logged).

import 'dart:async';

import 'package:flutter/services.dart' show Clipboard, ClipboardData;
import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../../bridge/conduit_api.dart';
import '../../../core/conduit_env.dart';
import '../../../shell/page.dart';
import '../../../theme/pixel_theme.dart';
import '../../../theme/typography.dart';
import '../../../ui/pixel/buttons.dart';
import '../../../ui/pixel/surfaces.dart';
import '../settings_widgets.dart';

class AboutSection extends StatefulWidget {
  const AboutSection({super.key});

  @override
  State<AboutSection> createState() => _AboutSectionState();
}

class _AboutSectionState extends State<AboutSection> {
  late final ConduitEnv _env = context.envRead;
  AppInfo? _info;
  DiagnosticsReport? _report;
  ConduitFailure? _failure;
  bool _running = false;

  @override
  void initState() {
    super.initState();
    _info = _env.appInfo;
    unawaited(_loadInfo());
    unawaited(_run());
  }

  Future<void> _loadInfo() async {
    try {
      final i = await _env.api.appInfo();
      if (mounted) setState(() => _info = i);
    } on ConduitFailure {
      // Keep what the env read at start.
    }
  }

  Future<void> _run() async {
    setState(() {
      _running = true;
      _failure = null;
    });
    try {
      final r = await _env.api.runDiagnostics();
      if (mounted) setState(() => _report = r);
    } on ConduitFailure catch (f) {
      if (mounted) setState(() => _failure = f);
    }
    if (mounted) setState(() => _running = false);
  }

  Future<void> _copy() async {
    try {
      final text = await _env.api.diagnosticsText();
      await Clipboard.setData(ClipboardData(text: text));
      _env.messages.success('Diagnostics copied');
    } on ConduitFailure catch (f) {
      _env.messages.failure(f);
    }
  }

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final i = _info;
    final caps = env.capabilities;
    final windows = '${caps.isWindows11 ? 'Windows 11' : 'Windows 10'}, build ${caps.windowsBuild}';
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      SettingsGroup(title: 'Versions', rows: [
        SettingsInfoRow(title: 'Conduit', subtitle: i == null ? 'Reading…' : '${i.appVersion} (build ${i.buildNumber})'),
        SettingsInfoRow(
          title: 'Bridge contract',
          subtitle: i == null ? 'Reading…' : 'v${i.conduitApiVersion}${i.conduitApiVersion == conduitApiVersion ? '' : ' (this app expects v$conduitApiVersion)'}',
        ),
        SettingsInfoRow(title: 'Core', subtitle: i?.coreVersion ?? 'Not reported'),
        SettingsInfoRow(title: 'scrcpy', subtitle: i == null ? 'Reading…' : (i.scrcpyVersion ?? 'Not found. Mirroring needs it; reinstall Conduit.')),
        SettingsInfoRow(
          title: 'This PC',
          subtitle: caps.supportLevel == SupportLevel.bestEffort ? '$windows. Best effort: some features need Windows 11.' : windows,
        ),
      ]),
      const SizedBox(height: 16),
      _diagnostics(context),
      if (env.problems.isNotEmpty) ...[
        const SizedBox(height: 16),
        SettingsGroup(title: 'Problems', rows: [
          for (final pr in env.problems)
            SettingsInfoRow(
              title: pr.message,
              subtitle: pr.count > 1 ? 'Seen ${pr.count} times' : null,
              trailing: PixelStatusChip(switch (pr.severity) { ProblemSeverity.info => 'Info', ProblemSeverity.warn => 'Warning', ProblemSeverity.error => 'Error' },
                  tone: pr.severity == ProblemSeverity.error ? ChipTone.error : ChipTone.neutral),
            ),
        ]),
      ],
    ]);
  }

  Widget _diagnostics(BuildContext context) {
    final p = context.palette;
    final f = _failure;
    final r = _report;
    final header = Padding(
      padding: const EdgeInsets.fromLTRB(16, 8, 4, 8),
      child: Row(children: [
        Expanded(child: Semantics(header: true, child: Text('Diagnostics', style: PixelType.labelLarge.copyWith(color: p.primary)))),
        PixelPillButton(_running ? 'Running…' : 'Run again', icon: 'refresh', height: 32, enabled: !_running, onPressed: _run),
        const SizedBox(width: 8),
        PixelPillButton('Copy diagnostics', icon: 'content_copy', height: 32, onPressed: _copy),
      ]),
    );
    final Widget body;
    if (f != null && f.code == FailureCode.notSupported) {
      body = const PixelBanner(message: 'Diagnostics are not available on this build yet.');
    } else if (f != null) {
      body = FailureState(failure: f, onRetry: _run);
    } else if (r == null) {
      body = const LoadingState(label: 'Running diagnostics…');
    } else if (r.checks.isEmpty) {
      body = const PixelBanner(message: 'No checks reported yet.');
    } else {
      body = PixelSegmentedGroup(children: [
        for (var i = 0; i < r.checks.length; i++) PixelGroupRow(position: SegmentPosition.of(i, r.checks.length), child: _CheckRow(r.checks[i])),
      ]);
    }
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      header,
      body,
      Padding(
        padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
        child: Text('Copied text has versions and check results only: no phone serials, content, keys or folder names.', style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
      ),
    ]);
  }
}

class _CheckRow extends StatelessWidget {
  const _CheckRow(this.check);

  final DiagnosticCheck check;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final (label, tone, icon) = switch (check.status) {
      CheckStatus.ok => ('OK', ChipTone.positive, 'check_circle'),
      CheckStatus.warn => ('Warning', ChipTone.neutral, 'warning'),
      CheckStatus.fail => ('Failed', ChipTone.error, 'error'),
      CheckStatus.skipped => ('Skipped', ChipTone.neutral, null),
    };
    return MergeSemantics(
      child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(check.label, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
            if (check.safeDetail != null) ...[const SizedBox(height: 2), Text(check.safeDetail!, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant))],
            if (check.fixHint != null && check.status != CheckStatus.ok) ...[
              const SizedBox(height: 4),
              Text('Fix: ${check.fixHint}', style: PixelType.labelMedium.copyWith(color: check.status == CheckStatus.fail ? p.error : p.onSurface)),
            ],
          ]),
        ),
        const SizedBox(width: 12),
        PixelStatusChip(label, tone: tone, icon: icon),
      ]),
    );
  }
}
