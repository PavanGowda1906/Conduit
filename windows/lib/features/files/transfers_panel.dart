// Transfers: every download and upload with progress, cancel, retry (for ones started in this window) and
// clear history. Shows basenames only, never full PC or phone paths.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../core/failure_copy.dart';
import '../../core/session_copy.dart';
import '../../design/look.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import 'files_common.dart';

String transferName(TransferInfo t) {
  final n = t.localName ?? baseName(t.remotePath ?? '');
  return baseName(n).isEmpty ? (t.direction == TransferDirection.download ? 'Download' : 'Upload') : baseName(n);
}

String transferStatus(TransferInfo t) {
  final total = t.bytesTotal;
  final pct = total == null || total <= 0 ? null : (t.bytesDone * 100 ~/ total);
  return switch (t.state) {
    TransferState.queued => 'Waiting',
    TransferState.running => total == null ? '${formatBytes(t.bytesDone)} so far' : '${formatBytes(t.bytesDone)} of ${formatBytes(total)} · $pct%',
    TransferState.paused => 'Paused · ${pct ?? 0}%',
    TransferState.done => '${t.direction == TransferDirection.download ? 'Saved' : 'Sent'} · ${formatBytes(total ?? t.bytesDone)}',
    TransferState.failed => 'Failed: ${failureTitle(t.error ?? FailureCode.internal)}',
    TransferState.cancelled => 'Cancelled',
  };
}

class TransfersPanel extends StatelessWidget {
  const TransfersPanel({super.key, required this.onClose, required this.canRetry, required this.onRetry});

  final VoidCallback onClose;
  final bool Function(String id) canRetry;
  final ValueChanged<String> onRetry;

  @override
  Widget build(BuildContext context) {
    final env = context.envRead;
    final p = context.palette;
    return Container(
      padding: const EdgeInsets.fromLTRB(16, 14, 12, 12),
      decoration: surfaceDecoration(context, base: p.surfaceContainer, radius: 24),
      child: ListenableBuilder(
        listenable: env.transfers,
        builder: (context, _) {
          final all = [...?env.transfers.value]..sort((a, b) => b.startedAt.compareTo(a.startedAt) != 0 ? b.startedAt.compareTo(a.startedAt) : b.id.compareTo(a.id));
          final active = all.where((t) => t.isActive).toList();
          final finished = all.where((t) => !t.isActive).toList();
          return Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Semantics(
                      header: true,
                      child: Text('Transfers', style: PixelType.titleMedium.copyWith(color: p.onSurface)),
                    ),
                  ),
                  PixelPillButton(
                    'Clear',
                    icon: 'clear_all',
                    role: PillRole.surface,
                    height: 30,
                    enabled: finished.isNotEmpty,
                    onPressed: () => env.messages.run(env.api.clearTransferHistory, done: 'Finished transfers cleared'),
                  ),
                  const SizedBox(width: 6),
                  PixelIconCircle('close', size: 30, iconSize: 16, tooltip: 'Close transfers', onPressed: onClose),
                ],
              ),
              const SizedBox(height: 10),
              if (env.transfers.error != null && all.isEmpty)
                Text(failureTitle(env.transfers.error!.code), style: PixelType.bodyMedium.copyWith(color: p.error))
              else if (all.isEmpty)
                Padding(
                  padding: const EdgeInsets.symmetric(vertical: 24),
                  child: Text(
                    'Nothing yet. Downloads and uploads show up here.',
                    textAlign: TextAlign.center,
                    style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant),
                  ),
                )
              else
                Expanded(
                  child: ListView(
                    children: [
                      for (final t in [...active, ...finished]) _TransferRow(t: t, canRetry: canRetry(t.id), onRetry: () => onRetry(t.id)),
                    ],
                  ),
                ),
            ],
          );
        },
      ),
    );
  }
}

class _TransferRow extends StatelessWidget {
  const _TransferRow({required this.t, required this.canRetry, required this.onRetry});

  final TransferInfo t;
  final bool canRetry;
  final VoidCallback onRetry;

  @override
  Widget build(BuildContext context) {
    final env = context.envRead;
    final p = context.palette;
    final name = transferName(t);
    final failed = t.state == TransferState.failed;
    final total = t.bytesTotal;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: Row(
        children: [
          Expanded(
            child: Semantics(
              container: true,
              excludeSemantics: true,
              label: '$name, ${t.direction == TransferDirection.download ? 'download' : 'upload'}, ${transferStatus(t)}',
              child: Row(
                children: [
                  PixelIcon(t.direction == TransferDirection.download ? 'download' : 'upload_file', size: 20, color: failed ? p.error : p.primary),
                  const SizedBox(width: 10),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: PixelType.labelLarge.copyWith(color: p.onSurface),
                        ),
                        const SizedBox(height: 2),
                        Text(
                          transferStatus(t),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: PixelType.labelMedium.copyWith(color: failed ? p.error : p.onSurfaceVariant),
                        ),
                        if (t.isActive) ...[const SizedBox(height: 6), ProgressLine(value: total == null || total <= 0 ? null : t.bytesDone / total)],
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
          const SizedBox(width: 6),
          // Own semantics nodes, so each button is reachable on its own (Narrator, tests).
          if (t.isActive)
            Semantics(
              container: true,
              child: PixelIconCircle('close', size: 30, iconSize: 16, tooltip: 'Cancel $name', onPressed: () => env.messages.run(() => env.api.cancelTransfer(t.id), done: 'Transfer cancelled')),
            )
          else if (failed && canRetry)
            Semantics(container: true, child: PixelIconCircle('refresh', size: 30, iconSize: 16, tooltip: 'Retry $name', onPressed: onRetry)),
        ],
      ),
    );
  }
}
