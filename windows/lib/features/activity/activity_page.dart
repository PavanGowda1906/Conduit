// Activity: one timeline of transfers (env.transfers), problems from the core (env.problems, newest first, with
// severity, count and since) and what Conduit did in this window (ActivityLog: action results, connection
// changes, clipboard syncs, state words only). Filters, Clear, an honest empty state. File names are basenames.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../core/failure_copy.dart';
import '../../core/session_copy.dart';
import '../../shell/page.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/controls.dart';
import '../../ui/pixel/surfaces.dart';
import 'activity_log.dart';

enum ActivityFilter {
  all('All'),
  transfers('Transfers'),
  problems('Problems'),
  actions('Actions');

  const ActivityFilter(this.label);

  final String label;
}

/// The last path segment of a phone (POSIX) or Windows path.
String basenameOf(String path) {
  final parts = path.split(RegExp(r'[\\/]')).where((s) => s.isNotEmpty);
  return parts.isEmpty ? path : parts.last;
}

class ActivityPage extends StatefulWidget {
  const ActivityPage({super.key});

  @override
  State<ActivityPage> createState() => _ActivityPageState();
}

class _Entry {
  const _Entry(this.at, this.filter, this.row);

  final DateTime at;
  final ActivityFilter filter;
  final Widget row;
}

class _ActivityPageState extends State<ActivityPage> {
  ActivityFilter _filter = ActivityFilter.all;

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final log = ActivityLog.of(env);
    return ListenableBuilder(
      listenable: Listenable.merge([env.transfers, env.session, log]),
      builder: (context, _) {
        final now = ActivityLog.clock();
        final transfers = env.transfers.value ?? const <TransferInfo>[];
        final problems = log.problems;
        final entries = <_Entry>[
          for (final t in transfers) _Entry(t.finishedAt ?? t.startedAt, ActivityFilter.transfers, _TransferRow(t, now: now)),
          for (final p in problems) _Entry(p.since, ActivityFilter.problems, _ProblemRow(p, now: now)),
          for (final a in log.actions) _Entry(a.at, ActivityFilter.actions, _ActionRow(a, now: now)),
        ]..sort((a, b) => b.at.compareTo(a.at));
        int count(ActivityFilter f) => f == ActivityFilter.all ? entries.length : entries.where((e) => e.filter == f).length;
        final shown = [for (final e in entries) if (_filter == ActivityFilter.all || e.filter == _filter) e];
        final canClear = log.actions.isNotEmpty || problems.isNotEmpty || transfers.any((t) => !t.isActive);
        return ConduitPage(
          title: 'Activity',
          subtitle: 'Transfers, problems and what Conduit did. Kept in this window only; never saved or sent.',
          actions: [PixelPillButton('Clear', icon: 'clear_all', enabled: canClear, onPressed: log.clear)],
          children: [
            Wrap(spacing: 8, runSpacing: 8, children: [
              for (final f in ActivityFilter.values)
                PixelFilterChip(f.label, selected: f == _filter, badge: '${count(f)}', onTap: () => setState(() => _filter = f)),
            ]),
            if (!env.online && _filter != ActivityFilter.problems && _filter != ActivityFilter.actions)
              const PixelBanner(message: 'Transfers show here while the phone is connected.', tone: BannerTone.stale),
            if (env.transfers.error != null && env.online) FailureState(failure: env.transfers.error!, onRetry: env.transfers.refresh),
            if (shown.isEmpty)
              PixelEmptyState(
                icon: 'history',
                title: _filter == ActivityFilter.all ? 'Nothing yet' : 'No ${_filter.label.toLowerCase()}',
                message: 'Transfers, problems and the results of what you do show up here as they happen.',
              )
            else
              PixelSegmentedGroup(children: [
                for (var i = 0; i < shown.length; i++) PixelGroupRow(position: SegmentPosition.of(i, shown.length), child: shown[i].row),
              ]),
          ],
        );
      },
    );
  }
}

/// Icon, two lines of text, an optional trailing widget and the time.
class _Row extends StatelessWidget {
  const _Row({required this.icon, required this.iconColor, required this.title, required this.subtitle, required this.when, this.extra, this.trailing});

  final String icon;
  final Color iconColor;
  final String title;
  final String subtitle;
  final String when;
  final Widget? extra;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return MergeSemantics(
      child: Row(children: [
        PixelCircularBadge(icon, iconColor: iconColor, color: p.surfaceContainer),
        const SizedBox(width: 14),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(title, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
            const SizedBox(height: 2),
            Text(subtitle, maxLines: 2, overflow: TextOverflow.ellipsis, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
            if (extra != null) ...[const SizedBox(height: 8), extra!],
          ]),
        ),
        if (trailing != null) ...[const SizedBox(width: 12), trailing!],
        const SizedBox(width: 12),
        SizedBox(width: 84, child: Text(when, textAlign: TextAlign.end, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant))),
      ]),
    );
  }
}

class _TransferRow extends StatelessWidget {
  const _TransferRow(this.t, {required this.now});

  final TransferInfo t;
  final DateTime now;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final env = context.envRead;
    final up = t.direction == TransferDirection.upload;
    final name = t.localName ?? (t.remotePath == null ? (up ? 'File to the phone' : 'File from the phone') : basenameOf(t.remotePath!));
    final total = t.bytesTotal;
    final fraction = total == null || total <= 0 ? null : (t.bytesDone / total).clamp(0.0, 1.0);
    final size = total == null ? formatBytes(t.bytesDone) : '${formatBytes(t.bytesDone)} of ${formatBytes(total)}';
    final subtitle = switch (t.state) {
      TransferState.queued => '${up ? 'Upload' : 'Download'} waiting · ${formatBytes(total)}',
      TransferState.running => '${up ? 'Sending to the phone' : 'Downloading'} · ${fraction == null ? '' : '${(fraction * 100).round()}% · '}$size',
      TransferState.paused => 'Paused · $size',
      TransferState.done => '${up ? 'Sent to the phone' : 'Downloaded'} · ${formatBytes(total ?? t.bytesDone)}',
      TransferState.failed => '${up ? 'Upload' : 'Download'} failed · ${failureTitle(t.error ?? FailureCode.internal)}',
      TransferState.cancelled => '${up ? 'Upload' : 'Download'} cancelled',
    };
    final color = switch (t.state) {
      TransferState.failed => p.error,
      TransferState.done => p.primary,
      _ => p.onSurfaceVariant,
    };
    return _Row(
      icon: up ? 'cloud_upload' : 'download',
      iconColor: color,
      title: name,
      subtitle: subtitle,
      when: t.isActive ? (t.state == TransferState.queued ? 'Queued' : 'Now') : timeAgo(t.finishedAt ?? t.startedAt, now),
      extra: t.state == TransferState.running || t.state == TransferState.paused ? _Progress(fraction ?? 0) : null,
      trailing: t.isActive
          ? PixelPillButton('Cancel', height: 30, role: PillRole.surface, onPressed: () => env.messages.run(() => env.api.cancelTransfer(t.id), done: 'Transfer cancelled'))
          : null,
    );
  }
}

class _Progress extends StatelessWidget {
  const _Progress(this.value);

  final double value;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Semantics(
      value: '${(value * 100).round()}%',
      child: Container(
        height: 4,
        decoration: ShapeDecoration(color: p.surfaceContainerHighest, shape: const StadiumBorder()),
        alignment: Alignment.centerLeft,
        child: FractionallySizedBox(
          widthFactor: value,
          child: Container(decoration: ShapeDecoration(color: p.primary, shape: const StadiumBorder())),
        ),
      ),
    );
  }
}

class _ProblemRow extends StatelessWidget {
  const _ProblemRow(this.problem, {required this.now});

  final Problem problem;
  final DateTime now;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final (label, icon, color, tone) = switch (problem.severity) {
      ProblemSeverity.error => ('Error', 'error', p.error, ChipTone.error),
      ProblemSeverity.warn => ('Warning', 'warning', p.error, ChipTone.error),
      ProblemSeverity.info => ('Info', 'info', p.primary, ChipTone.neutral),
    };
    final times = problem.count > 1 ? ' · ${problem.count} times' : '';
    return _Row(
      icon: icon,
      iconColor: color,
      title: problem.message,
      subtitle: 'Since ${timeAgo(problem.since, now)}$times',
      when: timeAgo(problem.since, now),
      trailing: PixelStatusChip(label, tone: tone),
    );
  }
}

class _ActionRow extends StatelessWidget {
  const _ActionRow(this.a, {required this.now});

  final ActivityAction a;
  final DateTime now;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final color = switch (a.tone) {
      MessageTone.success => p.primary,
      MessageTone.error || MessageTone.warning => p.error,
      MessageTone.info => p.onSurfaceVariant,
    };
    return _Row(
      icon: a.icon,
      iconColor: color,
      title: a.text,
      subtitle: a.hint == null || a.hint!.isEmpty ? 'Conduit' : a.hint!,
      when: timeAgo(a.at, now),
    );
  }
}
