// Files sheets: New Folder / Rename (FilesView.newFolderSheet), the Delete confirmation and
// Transfer History (FilesView.transferHistorySheet). Names are rendered only; never logged.

import 'dart:io' show Platform, Process;

import 'package:flutter/widgets.dart';
import 'package:material_ui/material_ui.dart' show showDialog, Dialog, TextField, InputDecoration, InputBorder;

import '../../../app/env.dart';
import '../../../app/files_store.dart';
import '../../../app/windows_safety.dart';
import '../../../src/rust/api/files.dart' as rf;
import '../../../theme/pixel_icon.dart';
import '../../../theme/pixel_theme.dart';
import '../../../theme/typography.dart';
import '../../pixel/buttons.dart';
import '../../pixel/surfaces.dart';
import '../home_screen.dart' show clockLabel;
import 'files_common.dart';

/// New Folder (title "New Folder", "Folder name", Create) or Rename; returns the entered name.
Future<String?> showNameSheet(
  BuildContext context, {
  required String title,
  required String hint,
  required String confirm,
  String? confirmIcon,
  String initial = '',
}) {
  final env = AppEnv.read(context);
  return showDialog<String>(
    context: context,
    builder: (ctx) => AppEnvScope(
      env: env,
      child: _NameSheet(title: title, hint: hint, confirm: confirm, confirmIcon: confirmIcon, initial: initial),
    ),
  );
}

class _NameSheet extends StatefulWidget {
  const _NameSheet({required this.title, required this.hint, required this.confirm, required this.confirmIcon, required this.initial});

  final String title;
  final String hint;
  final String confirm;
  final String? confirmIcon;
  final String initial;

  @override
  State<_NameSheet> createState() => _NameSheetState();
}

class _NameSheetState extends State<_NameSheet> {
  late final _name = TextEditingController(text: widget.initial)..selection = TextSelection(baseOffset: 0, extentOffset: _stemLength(widget.initial));

  /// Selects the name without its extension, like Finder/Explorer rename.
  static int _stemLength(String name) {
    final dot = name.lastIndexOf('.');
    return dot > 0 ? dot : name.length;
  }

  bool get _valid => _name.text.trim().isNotEmpty;

  void _submit() {
    if (_valid) Navigator.of(context).pop(_name.text);
  }

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Dialog(
      backgroundColor: p.surface,
      shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(28)),
      child: SizedBox(
        width: 340,
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(widget.title, style: PixelType.titleLarge.copyWith(color: p.onSurface)),
              const SizedBox(height: 18),
              Container(
                height: 40,
                padding: const EdgeInsets.symmetric(horizontal: 14),
                alignment: Alignment.centerLeft,
                decoration: ShapeDecoration(color: p.surfaceContainerHigh, shape: const StadiumBorder()),
                child: TextField(
                  controller: _name,
                  autofocus: true,
                  style: PixelType.bodyMedium.copyWith(color: p.onSurface),
                  decoration: InputDecoration(
                    isCollapsed: true,
                    border: InputBorder.none,
                    hintText: widget.hint,
                    hintStyle: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant),
                  ),
                  onChanged: (_) => setState(() {}),
                  onSubmitted: (_) => _submit(),
                ),
              ),
              const SizedBox(height: 18),
              Row(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  PixelPillButton('Cancel', role: PillRole.tonal, height: 36, onPressed: () => Navigator.of(context).pop()),
                  const SizedBox(width: 8),
                  PixelPillButton(widget.confirm, icon: widget.confirmIcon, role: PillRole.primary, height: 36, enabled: _valid, onPressed: _submit),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// The Mac "Delete" alert: `Delete "name"? This cannot be undone.`
Future<bool> confirmDelete(BuildContext context, rf.PhoneFile item) async {
  final p = context.palette;
  final ok = await showDialog<bool>(
    context: context,
    builder: (ctx) => Dialog(
      backgroundColor: p.surfaceContainerHigh,
      shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(28)),
      child: SizedBox(
        width: 400,
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text('Delete', style: PixelType.titleLarge.copyWith(color: p.onSurface)),
              const SizedBox(height: 8),
              Text('Delete "${item.name}"? This cannot be undone.', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
              const SizedBox(height: 20),
              Row(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  PixelPillButton('Cancel', role: PillRole.tonal, onPressed: () => Navigator.of(ctx).pop(false)),
                  const SizedBox(width: 10),
                  PixelPillButton('Delete', icon: 'delete', role: PillRole.destructive, onPressed: () => Navigator.of(ctx).pop(true)),
                ],
              ),
            ],
          ),
        ),
      ),
    ),
  );
  return ok == true;
}

Future<void> showTransferHistory(BuildContext context) {
  final env = AppEnv.read(context);
  return showDialog<void>(
    context: context,
    builder: (ctx) => AppEnvScope(env: env, child: const _TransferHistorySheet()),
  );
}

/// Opens the PC file manager with the downloaded file selected (argument arrays only).
Future<void> revealOnPc(String localPath) async {
  try {
    if (Platform.isWindows) {
      await Process.run(explorerExe, ['/select,', localPath]);
    } else if (Platform.isMacOS) {
      await Process.run('open', ['-R', localPath]);
    } else if (Platform.isLinux) {
      final i = localPath.lastIndexOf('/');
      await Process.run('xdg-open', [i > 0 ? localPath.substring(0, i) : '/']);
    }
  } catch (_) {
    // Best-effort; the file manager may be unavailable.
  }
}

class _TransferHistorySheet extends StatefulWidget {
  const _TransferHistorySheet();

  @override
  State<_TransferHistorySheet> createState() => _TransferHistorySheetState();
}

class _TransferHistorySheetState extends State<_TransferHistorySheet> {
  List<rf.Transfer> _items = const [];

  @override
  void initState() {
    super.initState();
    _refresh(notify: false);
  }

  void _refresh({bool notify = true}) {
    final items = [...AppEnv.read(context).files.history()]..sort((a, b) => b.timestampMs.compareTo(a.timestampMs));
    if (notify) {
      setState(() => _items = items);
    } else {
      _items = items;
    }
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final blur = AppEnv.of(context).files.privacyBlur;
    return Dialog(
      backgroundColor: p.surface,
      shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(28)),
      clipBehavior: Clip.antiAlias,
      child: SizedBox(
        width: 540,
        height: 420,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: const EdgeInsets.all(20),
              child: Row(
                children: [
                  Text('Transfer History', style: PixelType.titleLarge.copyWith(color: p.onSurface)),
                  const Spacer(),
                  PixelPillButton('Refresh', icon: 'refresh', role: PillRole.tonal, height: 34, onPressed: _refresh),
                  const SizedBox(width: 8),
                  PixelPillButton('Done', role: PillRole.primary, height: 34, onPressed: () => Navigator.of(context).pop()),
                ],
              ),
            ),
            Expanded(
              child: _items.isEmpty
                  ? const PixelEmptyState(icon: 'sync_alt', title: 'No Transfers Yet', message: 'Uploads and downloads during this session appear here.')
                  : ListView.builder(
                      padding: const EdgeInsets.all(20),
                      itemCount: _items.length,
                      itemBuilder: (context, i) => Padding(
                        padding: EdgeInsets.only(top: i > 0 ? 2 : 0),
                        child: PixelGroupRow(
                          position: SegmentPosition.of(i, _items.length),
                          child: _TransferRow(item: _items[i], blur: blur),
                        ),
                      ),
                    ),
            ),
          ],
        ),
      ),
    );
  }
}

class _TransferRow extends StatelessWidget {
  const _TransferRow({required this.item, required this.blur});

  final rf.Transfer item;
  final bool blur;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final meta = PixelType.numeric(11, weight: 400).copyWith(color: p.onSurfaceVariant);
    final time = DateTime.fromMillisecondsSinceEpoch(item.timestampMs.toInt());
    final err = item.error;
    return Row(
      children: [
        PixelIcon(item.toPc ? 'arrow_downward' : 'arrow_upward', size: 18, color: p.primary),
        const SizedBox(width: 12),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              PrivacyBlur(
                active: blur,
                radius: 6,
                child: Text(
                  lastPathComponent(item.remotePath),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: PixelType.labelLarge.copyWith(color: p.onSurface),
                ),
              ),
              const SizedBox(height: 2),
              Row(
                children: [
                  Text(item.toPc ? 'To PC' : 'To Phone', style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
                  const SizedBox(width: 6),
                  Text('· ${formatBytes(item.bytes.toInt())}', style: meta),
                  const SizedBox(width: 6),
                  Text('· ${clockLabel(time)}', style: meta),
                  if (!item.succeeded && err != null) ...[
                    const SizedBox(width: 6),
                    Flexible(
                      child: Text(
                        '· $err',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: PixelType.labelSmall.copyWith(color: p.error),
                      ),
                    ),
                  ],
                ],
              ),
            ],
          ),
        ),
        const SizedBox(width: 12),
        if (item.succeeded && item.toPc)
          PixelPillButton('Show in folder', icon: 'folder_open', role: PillRole.surface, height: 30, onPressed: () => revealOnPc(item.localPath))
        else if (item.succeeded)
          PixelIcon('check_circle', size: 18, filled: true, color: p.primaryContainer)
        else
          PixelIcon('error', size: 18, filled: true, color: p.error),
      ],
    );
  }
}
