// Alerts: the phone's notifications (ongoing pinned, Today, Earlier, then a collapsed Silent section), the call
// card, Focus and listener honesty, and one-time codes. Alert text lives in memory only: it is drawn here and
// never printed, logged or saved.

import 'dart:async';

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../core/session_copy.dart';
import '../../shell/page.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/surfaces.dart';
import '../../ui/pixel/tactile.dart';
import 'call_card.dart';
import 'overlay_presenter.dart';

String focusLabel(FocusMode m) => switch (m) {
      FocusMode.quietHours => 'Quiet hours',
      FocusMode.presentation => 'Presenting',
      FocusMode.fullScreenApp => 'A full-screen app',
      FocusMode.locked => 'The PC is locked',
      FocusMode.normal || FocusMode.unknown => 'Off',
    };

class AlertsPage extends StatefulWidget {
  const AlertsPage({super.key});

  /// "Now" for Today / Earlier and "5 min ago". Tests set it to the fake's clock.
  @visibleForTesting
  static DateTime Function() clock = DateTime.now;

  @override
  State<AlertsPage> createState() => _AlertsPageState();
}

class _AlertsPageState extends State<AlertsPage> {
  bool _showSilent = false;

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final presenter = AlertOverlayScope.maybeOf(context);
    return ListenableBuilder(
      listenable: Listenable.merge([env.alerts, env.call, env.session, env.focus, env.settings]),
      builder: (context, _) => _build(context, env, presenter),
    );
  }

  Widget _build(BuildContext context, ConduitEnv env, AlertOverlayPresenter? presenter) {
    final p = context.palette;
    final snap = env.alerts.value;
    final online = env.online;
    final call = env.call.value;
    final items = snap?.items ?? const <AlertItem>[];
    final dismissable = items.where((a) => !a.isOngoing).length;
    final fresh = items.where((a) => !a.isOngoing && !a.isStale && !a.isSilent && a.kind != AlertKind.silent).length;

    final ongoing = [for (final a in items) if (a.isOngoing) a];
    final silent = [for (final a in items) if (!a.isOngoing && (a.isSilent || a.kind == AlertKind.silent)) a];
    final now = AlertsPage.clock();
    bool today(AlertItem a) {
      final l = a.when.toLocal(), n = now.toLocal();
      return l.year == n.year && l.month == n.month && l.day == n.day;
    }

    final rest = [for (final a in items) if (!ongoing.contains(a) && !silent.contains(a)) a];
    final todays = rest.where(today).toList(), earlier = rest.where((a) => !today(a)).toList();

    Widget group(String title, List<AlertItem> list) => Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          SectionTitle(title),
          PixelSegmentedGroup(children: [
            for (var i = 0; i < list.length; i++)
              PixelGroupRow(
                key: ValueKey(list[i].id),
                position: SegmentPosition.of(i, list.length),
                padding: const EdgeInsets.fromLTRB(18, 16, 18, 16),
                child: AlertRow(item: list[i], now: now, live: online),
              ),
          ]),
        ]);

    final focus = env.focus.value?.mode ?? FocusMode.normal;
    final behavior = env.currentSettings.alerts.focusModeBehavior;
    final queued = presenter?.queuedCount ?? 0;
    final focusOn = focus != FocusMode.normal && focus != FocusMode.unknown;

    final children = <Widget>[
      if (call != null && call.phase != CallPhase.idle) CallCard(call: call),
      if (snap != null && !snap.listenerHealthy)
        const PixelBanner(
          tone: BannerTone.error,
          message: 'Your phone is not sending notifications to Conduit. On the phone, open Settings > Notifications > '
              'Device & app notifications (Notification access) and allow Conduit. On Android 15 and 16, first allow '
              'restricted settings in Conduit\'s App info.',
        ),
      if (!online && items.isNotEmpty) const PixelBanner(tone: BannerTone.stale, message: 'Not live: the phone is not connected. These are the last alerts it sent.'),
      if (focusOn)
        PixelBanner(
          message: switch (behavior) {
            FocusBehavior.queue => 'Focus is on (${focusLabel(focus)}). Pop-ups wait until it ends; alerts still arrive here.'
                '${queued > 0 ? ' $queued waiting.' : ''}',
            FocusBehavior.suppress => 'Focus is on (${focusLabel(focus)}). Pop-ups are off until it ends; alerts still arrive here.',
            FocusBehavior.deliver => 'Focus is on (${focusLabel(focus)}). Alerts still pop up, as set in Settings > Alerts.',
          },
          action: queued > 0 ? 'Show now' : null,
          onAction: presenter?.showQueued,
        )
      else if (queued > 0)
        PixelBanner(message: '$queued ${queued == 1 ? 'alert' : 'alerts'} arrived while Focus was on. They are in the list below.', action: 'Show', onAction: presenter?.showQueued),
    ];

    if (snap == null && env.alerts.error != null) {
      children.add(FailureState(failure: env.alerts.error!, onRetry: env.alerts.refresh));
    } else if (snap == null) {
      children.add(const LoadingState(label: 'Reading alerts…'));
    } else if (items.isEmpty && !online) {
      children.add(const OfflineState(what: "your phone's alerts"));
    } else if (items.isEmpty) {
      children.add(PixelEmptyState(
        icon: 'notifications_off',
        title: 'No alerts',
        message: snap.quietCount > 0 ? '${snap.quietCount} arrived quietly during quiet hours and were cleared on the phone.' : 'New notifications from your phone show up here.',
      ));
    } else {
      children.add(Opacity(
        opacity: online ? 1 : 0.6,
        child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          if (ongoing.isNotEmpty) group('Ongoing', ongoing),
          if (todays.isNotEmpty) ...[if (ongoing.isNotEmpty) const SizedBox(height: 16), group('Today', todays)],
          if (earlier.isNotEmpty) ...[const SizedBox(height: 16), group('Earlier', earlier)],
          if (silent.isNotEmpty || snap.quietCount > 0) ...[
            const SizedBox(height: 16),
            PixelTactile(
              onTap: silent.isEmpty ? null : () => setState(() => _showSilent = !_showSilent),
              semanticLabel: _showSilent ? 'Hide silent alerts' : 'Show silent alerts',
              focusShape: FocusShape.rounded,
              focusRadius: 8,
              builder: (context, _, _) => Padding(
                padding: const EdgeInsets.only(left: 4, bottom: 8),
                child: Row(children: [
                  Text('Silent', style: PixelType.titleMedium.copyWith(color: p.onSurface)),
                  const SizedBox(width: 8),
                  _Count('${silent.length}'),
                  if (silent.isNotEmpty) ...[const SizedBox(width: 6), PixelIcon(_showSilent ? 'expand_less' : 'expand_more', size: 18, color: p.onSurfaceVariant)],
                  const SizedBox(width: 12),
                  if (snap.quietCount > 0)
                    Flexible(
                      child: Text('${snap.quietCount} came in quietly during quiet hours: no pop-up, still listed.',
                          maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
                    ),
                ]),
              ),
            ),
            if (_showSilent && silent.isNotEmpty)
              PixelSegmentedGroup(children: [
                for (var i = 0; i < silent.length; i++)
                  PixelGroupRow(key: ValueKey(silent[i].id), position: SegmentPosition.of(i, silent.length), padding: const EdgeInsets.fromLTRB(18, 16, 18, 16), child: AlertRow(item: silent[i], now: now, live: online)),
              ]),
          ],
        ]),
      ));
    }
    children.add(Padding(
      padding: const EdgeInsets.only(left: 4),
      child: Text('Send test alert asks the phone to post a sample alert, so you can check this list and the pop-up.',
          style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
    ));

    final subtitle = !online
        ? 'Not live: ${sessionCopy(env.currentSession, paired: env.phones.value?.phones.isNotEmpty ?? false).title.toLowerCase()}.'
        : fresh == 0
            ? 'Live from your phone. Nothing new.'
            : 'Live from your phone. $fresh new.';
    return ConduitPage(
      title: 'Alerts',
      subtitle: subtitle,
      actions: [
        PixelPillButton('Send test alert', icon: 'notifications_active', role: PillRole.surface, enabled: online,
            onPressed: () => env.messages.run(env.api.sendTestAlert, done: 'Test alert sent. It shows up here in a moment.')),
        PixelPillButton('Dismiss all', icon: 'clear_all', role: dismissable > 0 ? PillRole.primary : PillRole.tonal, enabled: online && dismissable > 0,
            onPressed: () => env.messages.run(env.api.dismissAllAlerts, done: 'Dismissed on the phone')),
      ],
      children: children,
    );
  }
}

class _Count extends StatelessWidget {
  const _Count(this.text);

  final String text;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
      decoration: ShapeDecoration(color: p.surfaceContainerHigh, shape: const StadiumBorder()),
      child: Text(text, style: PixelType.numeric(12, weight: 600).copyWith(color: p.onSurfaceVariant)),
    );
  }
}

/// "482 913" for six digits, the code as is otherwise.
String groupCode(String code) => RegExp(r'^\d{6}$').hasMatch(code) ? '${code.substring(0, 3)} ${code.substring(3)}' : code;

/// One alert. Sensitive alerts show a placeholder, never content.
class AlertRow extends StatefulWidget {
  const AlertRow({super.key, required this.item, required this.now, this.live = true});

  final AlertItem item;
  final DateTime now;
  final bool live;

  @override
  State<AlertRow> createState() => _AlertRowState();
}

class _AlertRowState extends State<AlertRow> {
  bool _copied = false;
  Timer? _revert;

  @override
  void dispose() {
    _revert?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final env = context.envRead;
    final p = context.palette;
    final a = widget.item;
    final hidden = isHiddenAlert(a, env.currentSettings);
    final otp = hidden || !env.currentSettings.alerts.otpActions ? null : a.otp;
    final copier = AlertOverlayScope.maybeOf(context)?.copyOtp;
    final row = Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
      Container(
        width: 42,
        height: 42,
        decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: squircle(14)),
        child: Center(
          child: PixelIcon(hidden ? 'lock' : (otp != null ? 'security' : (a.kind == AlertKind.call ? 'call' : 'notifications_active')),
              size: 20, filled: true, color: otp != null ? p.primary : p.onSurfaceVariant),
        ),
      ),
      const SizedBox(width: 14),
      Expanded(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Row(children: [
            Flexible(child: Text(a.appLabel ?? a.packageName ?? 'Phone', maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.titleMedium.copyWith(color: p.onSurface))),
            if (a.isOngoing) ...[const SizedBox(width: 8), const PixelStatusChip('Ongoing', padding: EdgeInsets.symmetric(horizontal: 8, vertical: 3))],
            if (a.isStale) ...[const SizedBox(width: 8), const PixelStatusChip('No longer on the phone', padding: EdgeInsets.symmetric(horizontal: 8, vertical: 3))],
            const SizedBox(width: 8),
            Text('·', style: TextStyle(color: p.outline)),
            const SizedBox(width: 8),
            Text(timeAgo(a.when, widget.now), style: PixelType.numeric(11).copyWith(color: p.onSurfaceVariant)),
          ]),
          const SizedBox(height: 6),
          if (hidden) ...[
            Text('Hidden for privacy', style: PixelType.labelLarge.copyWith(color: p.onSurfaceVariant)),
            Text('Content from this app is not shown on the PC.', style: PixelType.bodyMedium.copyWith(color: p.outline)),
          ] else ...[
            if (a.title != null) Text(a.title!, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
            if (a.body != null) Text(a.body!, maxLines: 4, overflow: TextOverflow.ellipsis, style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
          ],
          if (otp != null || !a.isOngoing) const SizedBox(height: 10),
          Wrap(spacing: 8, runSpacing: 8, crossAxisAlignment: WrapCrossAlignment.center, children: [
            if (otp != null)
              PixelPillButton(
                _copied ? 'Copied' : 'Copy ${groupCode(otp)}',
                icon: _copied ? 'check' : 'content_copy',
                role: PillRole.primary,
                height: 32,
                enabled: copier != null,
                tooltip: copier == null ? null : 'Copies the code to this PC. Clipboard history and cloud sync never keep it.',
                onPressed: copier == null ? null : () => _copy(copier, otp),
              ),
            if (!a.isOngoing)
              PixelPillButton('Dismiss', icon: 'close', role: PillRole.surface, height: 32, enabled: widget.live,
                  onPressed: () => env.messages.run(() => env.api.dismissAlert(a.id), done: 'Dismissed on the phone')),
          ]),
          if (otp != null && copier == null) ...[
            const SizedBox(height: 6),
            Text('Copying a code needs the private clipboard (kept out of clipboard history), which this build does not have yet. Type the code from here.',
                style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
          ],
        ]),
      ),
    ]);
    return Opacity(opacity: a.isStale ? 0.6 : 1, child: row);
  }

  Future<void> _copy(OtpCopier copier, String code) async {
    final env = context.envRead;
    final ok = await env.messages.run(() => copier(widget.item.id, code));
    if (!ok || !mounted) return;
    setState(() => _copied = true);
    _revert?.cancel();
    _revert = Timer(const Duration(milliseconds: 1600), () {
      if (mounted) setState(() => _copied = false);
    });
  }
}
