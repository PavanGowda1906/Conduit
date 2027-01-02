// Explorer "Send to phone" (W-P3-01): files handed over by the shell arrive on incomingShellFiles and wait on a
// confirmation card (basenames only). Nothing uploads before Send; Don't send declines. While D15 reports
// notSupported the card says so plainly and that nothing was sent.
//
// Mount once over the shell, under the app's theme: `home: ShellFilesListener(hooks: hooks, child: ConduitShell(...))`.
// With [hooks], the tray / jump list "Send to phone…" command opens the Windows file picker and uploads the picks.

import 'dart:async';

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../core/failure_copy.dart';
import '../../design/look.dart';
import '../../shell/conduit_shell.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../activity/activity_log.dart';
import '../activity/activity_page.dart' show basenameOf;

const laterWindowsUpdate = 'Arrives in a later Windows update.';

class ShellFilesListener extends StatefulWidget {
  const ShellFilesListener({super.key, required this.child, this.hooks});

  final Widget child;

  /// When given (and its sendToPhone is free), "Send to phone…" from the tray or jump list picks files to upload.
  final ShellHooks? hooks;

  @override
  State<ShellFilesListener> createState() => ShellFilesListenerState();
}

enum _Phase { ask, sending, failed }

class _Pending {
  _Pending(this.files);

  final IncomingShellFiles files;
  _Phase phase = _Phase.ask;
  ConduitFailure? failure;
}

class ShellFilesListenerState extends State<ShellFilesListener> {
  ConduitEnv? _env;
  StreamSubscription<IncomingShellFiles>? _sub;
  final List<_Pending> _pending = [];

  /// Ids of the hand-overs waiting for an answer (tests).
  List<String> get pendingIds => [for (final p in _pending) p.files.id];

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_env != null) return;
    final env = _env = context.envRead;
    ActivityLog.of(env);
    _sub = env.api.incomingShellFiles.listen((f) {
      if (!mounted || f.paths.isEmpty) return;
      setState(() => _pending.add(_Pending(f)));
    });
    final hooks = widget.hooks;
    if (hooks != null && hooks.sendToPhone == null) hooks.sendToPhone = pickAndSend;
  }

  @override
  void dispose() {
    _sub?.cancel();
    if (widget.hooks?.sendToPhone == pickAndSend) widget.hooks!.sendToPhone = null;
    super.dispose();
  }

  /// "Send to phone…": the user picks files in the Windows dialog (that pick is the confirmation), then they upload.
  Future<void> pickAndSend() async {
    final env = _env!;
    if (!env.online) return env.messages.failure(const ConduitFailure(FailureCode.phoneOffline, ''));
    final paths = await env.api.pickFiles(const FileDialogRequest(title: 'Send to phone', multiSelect: true));
    if (paths.isEmpty) return;
    final folder = env.currentSettings.files.incomingFolder;
    await env.messages.run(() async {
      for (final p in paths) {
        await env.api.enqueueUpload(p, folder);
      }
    }, done: paths.length == 1 ? 'Sending ${basenameOf(paths.single)} to the phone' : 'Sending ${paths.length} files to the phone');
  }

  Future<void> _accept(_Pending p) async {
    final env = _env!;
    setState(() => p.phase = _Phase.sending);
    try {
      await env.api.respondToIncomingShellFiles(p.files.id, true);
      if (!mounted) return;
      setState(() => _pending.remove(p));
      final n = p.files.paths.length;
      env.messages.success(n == 1 ? 'Sending ${basenameOf(p.files.paths.single)} to the phone' : 'Sending $n files to the phone');
    } on ConduitFailure catch (f) {
      if (!mounted) return;
      setState(() {
        p.phase = _Phase.failed;
        p.failure = f;
      });
    }
  }

  Future<void> _decline(_Pending p) async {
    final env = _env!;
    setState(() => _pending.remove(p));
    try {
      await env.api.respondToIncomingShellFiles(p.files.id, false);
    } on ConduitFailure {
      // Declining sends nothing either way.
    }
    env.messages.show(const AppMessage('Nothing was sent'));
  }

  @override
  Widget build(BuildContext context) => Stack(alignment: Alignment.topLeft, children: [
        Positioned.fill(child: widget.child),
        if (_pending.isNotEmpty)
          Positioned(
            top: 56,
            right: 20,
            width: 400,
            child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
              for (final p in _pending.take(3))
                Padding(
                  padding: const EdgeInsets.only(bottom: 10),
                  child: ShellFilesCard(
                    key: ValueKey(p.files.id),
                    files: p.files,
                    sending: p.phase == _Phase.sending,
                    failure: p.failure,
                    onSend: () => _accept(p),
                    onDecline: () => _decline(p),
                    onClose: () => setState(() => _pending.remove(p)),
                  ),
                ),
            ]),
          ),
      ]);
}

/// "Send 3 files to Demo Phone?" with the basenames, Send and Don't send. After a failure: why, and that nothing was sent.
class ShellFilesCard extends StatelessWidget {
  const ShellFilesCard({super.key, required this.files, required this.onSend, required this.onDecline, required this.onClose, this.sending = false, this.failure});

  final IncomingShellFiles files;
  final bool sending;
  final ConduitFailure? failure;
  final VoidCallback onSend;
  final VoidCallback onDecline;
  final VoidCallback onClose;

  static const _shown = 5;

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final p = context.palette;
    final n = files.paths.length;
    final phone = env.phones.value?.active?.label ?? 'the phone';
    final f = failure;
    final names = [for (final path in files.paths.take(_shown)) basenameOf(path)];
    final title = f != null ? 'Not sent' : (n == 1 ? 'Send ${names.single} to $phone?' : 'Send $n files to $phone?');
    final why = f == null
        ? null
        : (f.code == FailureCode.notSupported
            ? 'Sending from File Explorer is not available yet. $laterWindowsUpdate Nothing was sent.'
            // A folder among the files: the host says so in its own words.
            : f.code == FailureCode.invalidArgument
                ? '${f.message} Nothing was sent.'
                : '${failureTitle(f.code)}. ${failureHint(f.code)} Nothing was sent.');
    return Semantics(
      container: true,
      liveRegion: true,
      label: title,
      child: Container(
        padding: const EdgeInsets.all(18),
        decoration: surfaceDecoration(context, base: p.surfaceContainerHighest, radius: 24),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
          Row(children: [
            PixelIcon(f == null ? 'send' : 'error', size: 20, color: f == null ? p.primary : p.error),
            const SizedBox(width: 10),
            Expanded(child: Text(title, maxLines: 2, overflow: TextOverflow.ellipsis, style: PixelType.titleMedium.copyWith(color: p.onSurface))),
          ]),
          const SizedBox(height: 6),
          Text(
            why ?? 'From File Explorer, to ${env.currentSettings.files.incomingFolder} on the phone. Nothing is sent until you choose Send.',
            style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant),
          ),
          if (f == null && n > 1) ...[
            const SizedBox(height: 10),
            for (final name in names)
              Padding(
                padding: const EdgeInsets.only(bottom: 4),
                child: Row(children: [
                  PixelIcon('description', size: 16, color: p.onSurfaceVariant),
                  const SizedBox(width: 8),
                  Expanded(child: Text(name, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelLarge.copyWith(color: p.onSurface))),
                ]),
              ),
            if (n > _shown) Text('and ${n - _shown} more', style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
          ],
          const SizedBox(height: 14),
          Row(mainAxisAlignment: MainAxisAlignment.end, children: [
            if (f != null)
              PixelPillButton('Close', onPressed: onClose)
            else ...[
              if (!env.online) Expanded(child: Text('Connect the phone to send.', style: PixelType.labelMedium.copyWith(color: p.error))),
              PixelPillButton("Don't send", role: PillRole.surface, enabled: !sending, onPressed: onDecline),
              const SizedBox(width: 8),
              PixelPillButton(sending ? 'Sending…' : 'Send', icon: 'send', role: PillRole.primary, enabled: env.online && !sending, onPressed: onSend),
            ],
          ]),
        ]),
      ),
    );
  }
}
