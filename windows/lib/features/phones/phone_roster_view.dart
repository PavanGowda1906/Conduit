// Paired phones: which one is in use, when each was last seen, and switch / rename / forget (forget confirms).

import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:flutter/services.dart' show LengthLimitingTextInputFormatter;
import 'package:material_ui/material_ui.dart' show Dialog, InputBorder, InputDecoration, TextField, showDialog;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../core/failure_copy.dart';
import '../../core/session_copy.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/surfaces.dart';
import 'phones_common.dart';

class PhoneRosterView extends StatelessWidget {
  const PhoneRosterView({super.key});

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: Listenable.merge([env.phones, env.session]),
      builder: (context, _) {
        final roster = env.phones.value;
        final phones = roster?.phones ?? const <PairedPhone>[];
        final p = context.palette;
        return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 8, 16, 8),
            child: Semantics(header: true, child: Text('Paired phones', style: PixelType.labelLarge.copyWith(color: p.primary))),
          ),
          PixelSegmentedGroup(children: [
            for (var i = 0; i < phones.length; i++)
              PixelGroupRow(position: SegmentPosition.of(i, phones.length), child: _PhoneRow(phone: phones[i], active: phones[i].id == roster?.activePhoneId)),
          ]),
          if (phones.length > 1)
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
              child: Text('One phone is in use at a time. Switching disconnects the current phone, then connects the other one.', style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
            ),
        ]);
      },
    );
  }
}

class _PhoneRow extends StatelessWidget {
  const _PhoneRow({required this.phone, required this.active});

  final PairedPhone phone;
  final bool active;

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final p = context.palette;
    final session = env.currentSession;
    final details = [phone.model, if (phone.androidVersion != null) 'Android ${phone.androidVersion}'].whereType<String>().join(' · ');
    String status;
    if (active && session != null && session.phoneId == phone.id) {
      status = sessionCopy(session).title;
    } else if (phone.lastSeen != null) {
      status = 'Last seen ${timeAgo(phone.lastSeen!, hostClock())}';
    } else {
      status = 'Not seen yet';
    }
    return MergeSemantics(
      child: Row(children: [
        PixelCircularBadge('smartphone', highlighted: active),
        const SizedBox(width: 14),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Row(children: [
              Flexible(child: Text(phone.label, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelLarge.copyWith(color: p.onSurface))),
              if (active) ...[const SizedBox(width: 8), const PixelStatusChip('In use', tone: ChipTone.positive, padding: EdgeInsets.symmetric(horizontal: 8, vertical: 2))],
            ]),
            const SizedBox(height: 2),
            Text([if (details.isNotEmpty) details, status].join(' · '), style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
          ]),
        ),
        const SizedBox(width: 12),
        if (!active) ...[
          PixelPillButton('Use this phone', icon: 'sync_alt', height: 32, onPressed: () => env.messages.run(() => env.api.setActivePhone(phone.id), done: 'Switching to ${phone.label}…')),
          const SizedBox(width: 8),
        ],
        PixelIconCircle('edit', size: 32, iconSize: 17, tooltip: 'Rename ${phone.label}', onPressed: () => renamePhoneDialog(context, phone)),
        const SizedBox(width: 6),
        PixelIconCircle('delete', size: 32, iconSize: 17, tooltip: 'Forget ${phone.label}', onPressed: () => forgetPhoneFlow(context, phone)),
      ]),
    );
  }
}

/// Rename: a dialog with the current name; empty is refused before the call, the host checks the rest.
Future<void> renamePhoneDialog(BuildContext context, PairedPhone phone) =>
    showDialog<void>(context: context, builder: (_) => _RenameDialog(phone: phone));

class _RenameDialog extends StatefulWidget {
  const _RenameDialog({required this.phone});

  final PairedPhone phone;

  @override
  State<_RenameDialog> createState() => _RenameDialogState();
}

class _RenameDialogState extends State<_RenameDialog> {
  late final _ctl = TextEditingController(text: widget.phone.label);
  String? _error;
  bool _busy = false;

  @override
  void dispose() {
    _ctl.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    final env = context.envRead;
    final name = _ctl.text.trim();
    if (name.isEmpty) return setState(() => _error = 'Enter a name.');
    setState(() => _busy = true);
    final ok = await env.messages.run(() => env.api.renamePhone(widget.phone.id, name), done: 'Renamed to $name');
    if (!mounted) return;
    if (ok) return Navigator.of(context).pop();
    setState(() => _busy = false);
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Dialog(
      backgroundColor: p.surfaceContainerHigh,
      shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(28)),
      child: SizedBox(
        width: 420,
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
            Semantics(header: true, child: Text('Rename phone', style: PixelType.titleLarge.copyWith(color: p.onSurface))),
            const SizedBox(height: 8),
            Text('The name shows in Conduit on this PC only.', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
            const SizedBox(height: 16),
            Container(
              height: 44,
              padding: const EdgeInsets.symmetric(horizontal: 16),
              alignment: Alignment.centerLeft,
              decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: StadiumBorder(side: BorderSide(color: _error != null ? p.error : p.outlineVariant))),
              child: Semantics(
                label: 'Phone name',
                textField: true,
                child: TextField(
                  key: const Key('rename-field'),
                  controller: _ctl,
                  autofocus: true,
                  inputFormatters: [LengthLimitingTextInputFormatter(64)],
                  style: PixelType.bodyMedium.copyWith(color: p.onSurface),
                  cursorColor: p.primary,
                  decoration: const InputDecoration(isCollapsed: true, border: InputBorder.none),
                  onChanged: (_) => setState(() => _error = null),
                  onSubmitted: (_) => _save(),
                ),
              ),
            ),
            if (_error != null) ...[const SizedBox(height: 6), Text(_error!, style: PixelType.labelMedium.copyWith(color: p.error))],
            const SizedBox(height: 20),
            Wrap(alignment: WrapAlignment.end, spacing: 8, children: [
              PixelPillButton('Cancel', role: PillRole.surface, onPressed: () => Navigator.of(context).pop()),
              PixelPillButton('Save', role: PillRole.primary, enabled: !_busy, onPressed: _save),
            ]),
          ]),
        ),
      ),
    );
  }
}

/// Forget: confirm first (the pairing key is deleted and cannot be brought back). With the Windows Hello vault
/// lock on, Windows Hello confirms before the call; a refusal changes nothing.
Future<void> forgetPhoneFlow(BuildContext context, PairedPhone phone) async {
  final env = context.envRead;
  final roster = env.phones.value;
  final others = (roster?.phones ?? const <PairedPhone>[]).where((p) => p.id != phone.id).toList()
    ..sort((a, b) => (b.lastSeen ?? DateTime(0)).compareTo(a.lastSeen ?? DateTime(0)));
  final active = roster?.activePhoneId == phone.id;
  final next = active ? (others.isEmpty ? 'No phone will be in use until you pair one again.' : 'Conduit disconnects it and switches to ${others.first.label}.') : null;
  final confirmed = await showPhonesDialog<bool>(
    context,
    title: 'Forget ${phone.label}?',
    message: 'Conduit deletes this phone\'s pairing key from this PC. To use it again you have to pair it again.${next == null ? '' : ' $next'}',
    actions: (ctx) => [
      PixelPillButton('Cancel', role: PillRole.surface, onPressed: () => Navigator.of(ctx).pop(false)),
      PixelPillButton('Forget', icon: 'delete', role: PillRole.destructive, onPressed: () => Navigator.of(ctx).pop(true)),
    ],
  );
  if (confirmed != true) return;
  if (!await _helloAllows(env, 'Forget ${phone.label}')) return;
  await env.messages.run(() => env.api.forgetPhone(phone.id), done: 'Forgot ${phone.label}');
}

Future<bool> _helloAllows(ConduitEnv env, String reason) async {
  VaultStatus status;
  try {
    status = await env.api.vaultStatus();
  } on ConduitFailure {
    return true; // No vault on this build: nothing to verify.
  }
  if (!status.lockEnabled) return true;
  try {
    if (await env.api.verifyHello(reason)) return true;
    env.messages.show(const AppMessage('Windows Hello did not confirm. Nothing changed.', tone: MessageTone.warning));
  } on ConduitFailure catch (f) {
    env.messages.failure(f);
  }
  return false;
}
