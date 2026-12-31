// Home: confirm cards for what the phone hands to this PC (D10). Nothing opens or saves before Accept; the
// requests and previews live in this widget's memory only and are never logged or persisted.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../core/session_copy.dart';
import '../../design/look.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';

String handoffWhat(HandoffRequest h) => switch (h.kind) {
      HandoffKind.url => 'A link from the phone',
      HandoffKind.file => 'A file from the phone',
      HandoffKind.text => 'Text from the phone',
      HandoffKind.share => 'Shared from the phone',
    };

String shareWhat(IncomingShare s) => switch (s.kind) {
      ShareKind.text => 'Text from the phone',
      ShareKind.url => 'A link from the phone',
      ShareKind.image => 'An image from the phone',
      ShareKind.file => 'A file from the phone',
    };

class HandoffCard extends StatelessWidget {
  const HandoffCard({super.key, required this.request, required this.onDecided});

  final HandoffRequest request;
  final VoidCallback onDecided;

  @override
  Widget build(BuildContext context) {
    final h = request;
    final host = h.url == null ? null : Uri.tryParse(h.url!)?.host;
    final subject = [h.title, if (host != null && host.isNotEmpty) host].whereType<String>().where((s) => s.isNotEmpty).join(' · ');
    return _ConfirmCard(
      icon: h.kind == HandoffKind.url ? 'open_in_new' : 'smartphone',
      question: 'Open on this PC?',
      what: handoffWhat(h),
      subject: subject.isEmpty ? null : subject,
      note: h.localPath != null ? 'Kept in a temporary folder for this session only; it is gone when Conduit closes.' : null,
      accept: 'Open',
      onAnswer: (yes) async {
        final env = context.envRead;
        final ok = await env.messages.run(() => env.api.respondToHandoff(h.id, yes ? HandoffDecision.accept : HandoffDecision.dismiss), done: yes ? 'Opening on this PC' : null);
        if (ok) onDecided();
      },
    );
  }
}

class ShareCard extends StatelessWidget {
  const ShareCard({super.key, required this.share, required this.onDecided});

  final IncomingShare share;
  final VoidCallback onDecided;

  @override
  Widget build(BuildContext context) {
    final s = share;
    final preview = s.preview?.replaceAll(RegExp(r'\s+'), ' ');
    final subject = [
      if (preview != null && preview.isNotEmpty) preview.length > 80 ? '${preview.substring(0, 80)}…' : preview,
      if (s.size != null) formatBytes(s.size),
    ].join(' · ');
    return _ConfirmCard(
      icon: s.kind == ShareKind.image ? 'photo' : 'download',
      question: 'Save on this PC?',
      what: shareWhat(s),
      subject: subject.isEmpty ? null : subject,
      accept: 'Save',
      onAnswer: (yes) async {
        final env = context.envRead;
        final ok = await env.messages.run(() => env.api.respondToShare(s.id, yes ? ShareDecision.accept : ShareDecision.dismiss), done: yes ? 'Saved' : null);
        if (ok) onDecided();
      },
    );
  }
}

class _ConfirmCard extends StatelessWidget {
  const _ConfirmCard({required this.icon, required this.question, required this.what, this.subject, this.note, required this.accept, required this.onAnswer});

  final String icon;
  final String question;
  final String what;
  final String? subject;
  final String? note;
  final String accept;
  final ValueChanged<bool> onAnswer;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Semantics(
      container: true,
      liveRegion: true,
      child: Container(
        padding: const EdgeInsets.all(18),
        decoration: surfaceDecoration(context, base: p.secondaryContainer, radius: 24),
        child: Row(children: [
          Container(
            width: 44,
            height: 44,
            decoration: BoxDecoration(shape: BoxShape.circle, color: p.surfaceContainerLow),
            child: Center(child: PixelIcon(icon, size: 22, color: p.primary)),
          ),
          const SizedBox(width: 14),
          Expanded(
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text(question, style: PixelType.titleMedium.copyWith(color: p.onSecondaryContainer)),
              Text(what, style: PixelType.labelMedium.copyWith(color: p.onSecondaryContainer)),
              if (subject != null) Text(subject!, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.bodyMedium.copyWith(color: p.onSecondaryContainer)),
              if (note != null) Text(note!, style: PixelType.labelSmall.copyWith(color: p.onSecondaryContainer.withValues(alpha: 0.8))),
            ]),
          ),
          const SizedBox(width: 12),
          PixelPillButton('Dismiss', role: PillRole.surface, onPressed: () => onAnswer(false)),
          const SizedBox(width: 8),
          PixelPillButton(accept, icon: 'check', role: PillRole.primary, onPressed: () => onAnswer(true)),
        ]),
      ),
    );
  }
}
