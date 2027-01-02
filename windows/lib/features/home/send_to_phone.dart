// Home: Send to phone. One field for text or a link: an http(s) link goes with sendUriToPhone and opens on the
// phone, anything else goes as text with sendTextToPhone. Recent sends live in memory only, per environment,
// and are gone when the app closes; nothing here is logged or written to disk.

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../core/conduit_env.dart';
import '../../design/look.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/surfaces.dart';

/// The largest text the contract accepts (sendTextToPhone refuses more).
const maxSendLength = 1 << 20;

enum DraftKind { empty, text, link, badLink, tooLong }

class Draft {
  const Draft(this.kind, {this.uri, this.text = ''});

  final DraftKind kind;

  /// Set for [DraftKind.link].
  final Uri? uri;
  final String text;
}

final _scheme = RegExp(r'^[a-zA-Z][a-zA-Z0-9+.\-]*:');

/// Text or link: no spaces and a scheme or a leading www. makes it a link; only http and https links are valid.
Draft classifyDraft(String raw) {
  final t = raw.trim();
  if (t.isEmpty) return const Draft(DraftKind.empty);
  if (t.length > maxSendLength) return Draft(DraftKind.tooLong, text: t);
  final oneWord = !t.contains(RegExp(r'\s'));
  if (oneWord && t.toLowerCase().startsWith('www.')) {
    final u = Uri.tryParse('https://$t');
    return u != null && u.host.contains('.') ? Draft(DraftKind.link, uri: u, text: t) : Draft(DraftKind.badLink, text: t);
  }
  if (oneWord && _scheme.hasMatch(t) && !RegExp(r'^\d').hasMatch(t)) {
    final u = Uri.tryParse(t);
    final web = u != null && (u.scheme == 'http' || u.scheme == 'https') && u.host.isNotEmpty;
    return web ? Draft(DraftKind.link, uri: u, text: t) : Draft(DraftKind.badLink, text: t);
  }
  return Draft(DraftKind.text, text: t);
}

class SentItem {
  const SentItem({required this.link, required this.label});

  final bool link;

  /// A short, in-memory label of what was sent.
  final String label;
}

// Memory only: keyed by the environment, collected with it.
final _recent = Expando<List<SentItem>>('recentSends');

List<SentItem> recentSends(ConduitEnv env) => _recent[env] ??= <SentItem>[];

class SendToPhoneComposer extends StatefulWidget {
  const SendToPhoneComposer({super.key});

  @override
  State<SendToPhoneComposer> createState() => _SendToPhoneComposerState();
}

class _SendToPhoneComposerState extends State<SendToPhoneComposer> {
  final _text = TextEditingController();
  final _focus = FocusNode(debugLabel: 'sendToPhone');
  bool _sending = false;

  @override
  void dispose() {
    _text.dispose();
    _focus.dispose();
    super.dispose();
  }

  Future<void> _send({bool asText = false}) async {
    final d = classifyDraft(_text.text);
    final link = d.kind == DraftKind.link && !asText;
    if (_sending || d.kind == DraftKind.empty || d.kind == DraftKind.tooLong || (d.kind == DraftKind.badLink && !asText)) return;
    final env = context.envRead;
    setState(() => _sending = true);
    final ok = await env.messages.run(() => link ? env.api.sendUriToPhone(d.uri!) : env.api.sendTextToPhone(d.text), done: link ? 'Link sent to phone' : 'Text sent to phone');
    if (!mounted) return;
    setState(() {
      _sending = false;
      if (ok) {
        final label = link ? d.uri!.host : (d.text.length > 48 ? '${d.text.substring(0, 48)}…' : d.text);
        recentSends(env)
          ..insert(0, SentItem(link: link, label: label.replaceAll(RegExp(r'\s+'), ' ')))
          ..length = recentSends(env).length.clamp(0, 5);
        _text.clear();
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final env = context.env;
    return ListenableBuilder(
      listenable: _text,
      builder: (context, _) {
        final d = classifyDraft(_text.text);
        final (String? note, bool noteError) = switch (d.kind) {
          DraftKind.empty => ('Type a message or paste a link. Links open on the phone; text lands on its clipboard.', false),
          DraftKind.text => (null, false),
          DraftKind.link => ('Opens ${d.uri!.host} on the phone.', false),
          DraftKind.badLink => ('Only http and https links can open on the phone. Send it as text instead.', true),
          DraftKind.tooLong => ('That is too long to send (over 1 MB of text).', true),
        };
        final recent = recentSends(env);
        return Container(
          key: const ValueKey('home.send'),
          padding: const EdgeInsets.all(20),
          decoration: surfaceDecoration(context, base: p.surfaceContainerHigh, radius: 28),
          child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
            Container(
              constraints: const BoxConstraints(minHeight: 44),
              padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 11),
              decoration: ShapeDecoration(
                color: p.surfaceContainerLow,
                shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(22), side: BorderSide(color: noteError ? p.error : p.outlineVariant.withValues(alpha: 0.6))),
              ),
              child: Stack(children: [
                if (_text.text.isEmpty) IgnorePointer(child: Text('Text or https://…', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant))),
                Semantics(
                  label: 'Text or link to send to the phone',
                  textField: true,
                  child: CallbackShortcuts(
                    bindings: {const SingleActivator(LogicalKeyboardKey.enter, control: true): () => _send()},
                    child: EditableText(
                      controller: _text,
                      focusNode: _focus,
                      style: PixelType.bodyMedium.copyWith(color: p.onSurface),
                      cursorColor: p.primary,
                      backgroundCursorColor: p.outline,
                      selectionColor: p.primaryContainer.withValues(alpha: 0.5),
                      minLines: 1,
                      maxLines: 4,
                      keyboardType: TextInputType.multiline,
                      onSubmitted: (_) => _send(),
                    ),
                  ),
                ),
              ]),
            ),
            if (note != null) ...[
              const SizedBox(height: 8),
              Text(note, style: PixelType.labelMedium.copyWith(color: noteError ? p.error : p.onSurfaceVariant)),
            ],
            const SizedBox(height: 12),
            Row(children: [
              PixelPillButton(
                d.kind == DraftKind.link ? 'Send link' : (d.kind == DraftKind.badLink ? 'Send as text' : 'Send text'),
                icon: d.kind == DraftKind.link ? 'link' : 'send',
                role: PillRole.primary,
                enabled: !_sending && (d.kind == DraftKind.text || d.kind == DraftKind.link || d.kind == DraftKind.badLink),
                onPressed: () => _send(asText: d.kind == DraftKind.badLink),
              ),
              if (d.kind == DraftKind.link) ...[
                const SizedBox(width: 10),
                PixelPillButton('Send as text', icon: 'content_paste', enabled: !_sending, onPressed: () => _send(asText: true)),
              ],
              const Spacer(),
              Text('Ctrl+Enter', style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
            ]),
            if (recent.isNotEmpty) ...[
              const SizedBox(height: 16),
              Text('Sent this session', style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
              const SizedBox(height: 6),
              for (final r in recent)
                Padding(
                  padding: const EdgeInsets.symmetric(vertical: 3),
                  child: Row(children: [
                    PixelIcon(r.link ? 'link' : 'description', size: 16, color: p.onSurfaceVariant),
                    const SizedBox(width: 8),
                    Expanded(child: Text(r.label, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelMedium.copyWith(color: p.onSurface))),
                    const SizedBox(width: 8),
                    PixelStatusChip(r.link ? 'Link' : 'Text', padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2)),
                  ]),
                ),
            ],
          ]),
        );
      },
    );
  }
}
