// Pieces the Files and Apps pages share: phone path rules (the jail and the protected roots, mirrored from the
// core so the UI can disable what the core refuses anyway), name checks, file kinds and icons, short dates, a
// pill text field, a progress bar and the dialogs (confirm, name entry). Names and paths are user data: they
// are rendered only, never printed or logged.

import 'dart:convert' show utf8;

import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:material_ui/material_ui.dart' show showDialog, Dialog, TextField, InputDecoration, InputBorder;

import '../../bridge/conduit_api.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/surfaces.dart';

// ---- paths -------------------------------------------------------------------------------------------------

/// The core refuses to rename or delete these (ConduitApi.deletePath); the UI disables the actions first.
const protectedPhonePaths = {'/', '/sdcard', '/storage', '/storage/emulated/0'};

/// `/sdcard//DCIM/` -> `/sdcard/DCIM`. Does not resolve `..` (the core does, and refuses escapes).
String normalizePhonePath(String path) {
  final parts = path.split('/').where((s) => s.isNotEmpty && s != '.');
  return '/${parts.join('/')}';
}

bool isProtectedPath(String path) => protectedPhonePaths.contains(normalizePhonePath(path));

String parentOf(String path) {
  final p = normalizePhonePath(path);
  final i = p.lastIndexOf('/');
  return i <= 0 ? '/' : p.substring(0, i);
}

String joinPath(String dir, String name) => normalizePhonePath('$dir/$name');

/// Last segment of a phone (`/`) or PC (`\`) path: the only part of a path the transfer list shows.
String baseName(String path) => path.split(RegExp(r'[\\/]')).where((s) => s.isNotEmpty).lastOrNull ?? '';

/// Why [name] cannot be a phone file or folder name, or null when it can.
String? nameProblem(String name) {
  final n = name.trim();
  if (n.isEmpty) return 'Enter a name.';
  if (n.contains('/') || n.contains('\u0000')) return 'A name cannot contain /.';
  if (n == '.' || n == '..') return 'Pick another name.';
  if (utf8.encode(n).length > 255) return 'That name is too long.';
  return null;
}

/// Why [path] cannot be the incoming folder (it must sit inside /sdcard), or null when it can.
String? incomingFolderProblem(String path) {
  final p = path.trim();
  if (p.isEmpty) return 'Enter a folder on the phone, such as /sdcard/Download/Conduit.';
  if (p.contains('\\') || p.contains('\u0000')) return 'Use / between folders, as on the phone.';
  final segs = p.split('/');
  if (segs.any((s) => s == '..' || s == '.')) return 'The folder cannot contain . or .. parts.';
  final n = normalizePhonePath(p);
  if (!p.startsWith('/') || !n.startsWith('/sdcard/')) return 'The folder must be inside /sdcard, such as /sdcard/Download/Conduit.';
  if (p.length > 1024) return 'That path is too long.';
  return null;
}

// ---- kinds -------------------------------------------------------------------------------------------------

enum FileKind { folder, image, video, audio, document, other }

const _ext = {
  'jpg': FileKind.image, 'jpeg': FileKind.image, 'png': FileKind.image, 'gif': FileKind.image, 'webp': FileKind.image, 'heic': FileKind.image, 'heif': FileKind.image, 'bmp': FileKind.image, //
  'mp4': FileKind.video, 'mkv': FileKind.video, 'mov': FileKind.video, 'webm': FileKind.video, '3gp': FileKind.video, 'm4v': FileKind.video,
  'mp3': FileKind.audio, 'm4a': FileKind.audio, 'aac': FileKind.audio, 'wav': FileKind.audio, 'ogg': FileKind.audio, 'opus': FileKind.audio, 'flac': FileKind.audio,
  'pdf': FileKind.document, 'txt': FileKind.document, 'csv': FileKind.document, 'doc': FileKind.document, 'docx': FileKind.document, 'xls': FileKind.document,
  'xlsx': FileKind.document, 'ppt': FileKind.document, 'pptx': FileKind.document, 'odt': FileKind.document, 'ods': FileKind.document, 'md': FileKind.document, 'rtf': FileKind.document,
};

FileKind kindOf(VfsEntry e) {
  if (e.isDirectory) return FileKind.folder;
  final m = e.mime ?? '';
  if (m.startsWith('image/')) return FileKind.image;
  if (m.startsWith('video/')) return FileKind.video;
  if (m.startsWith('audio/')) return FileKind.audio;
  if (m.startsWith('text/') || m.contains('pdf') || m.contains('document') || m.contains('sheet') || m.contains('presentation')) return FileKind.document;
  final dot = e.name.lastIndexOf('.');
  return dot <= 0 ? FileKind.other : (_ext[e.name.substring(dot + 1).toLowerCase()] ?? FileKind.other);
}

String iconFor(VfsEntry e) => switch (kindOf(e)) {
  FileKind.folder => 'folder',
  FileKind.image => 'photo',
  FileKind.video => 'movie',
  FileKind.audio => 'audiotrack',
  FileKind.document => (e.mime ?? e.name).toLowerCase().contains('pdf') ? 'picture_as_pdf' : 'description',
  FileKind.other => (e.mime ?? '').contains('zip') ? 'folder_zip' : 'description',
};

String kindLabel(VfsEntry e) => switch (kindOf(e)) {
  FileKind.folder => 'Folder',
  FileKind.image => 'Picture',
  FileKind.video => 'Video',
  FileKind.audio => 'Audio',
  FileKind.document => 'Document',
  FileKind.other => 'File',
};

const _months = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

/// "Dec 30, 2026" in local time.
String shortDate(DateTime t) {
  final l = t.toLocal();
  return '${_months[l.month - 1]} ${l.day}, ${l.year}';
}

/// "Dec 30, 2026, 14:05" in local time.
String dateTime(DateTime t) {
  final l = t.toLocal();
  return '${shortDate(l)}, ${l.hour.toString().padLeft(2, '0')}:${l.minute.toString().padLeft(2, '0')}';
}

// ---- widgets -----------------------------------------------------------------------------------------------

/// A stadium text field (search, names, folders).
class PillTextField extends StatelessWidget {
  const PillTextField({super.key, required this.controller, required this.hint, this.icon, this.onChanged, this.onSubmitted, this.autofocus = false, this.height = 40, this.onClear, this.color});

  final TextEditingController controller;
  final String hint;
  final String? icon;
  final ValueChanged<String>? onChanged;
  final ValueChanged<String>? onSubmitted;
  final bool autofocus;
  final double height;

  /// Shows a clear button while there is text.
  final VoidCallback? onClear;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Container(
      height: height,
      padding: const EdgeInsets.symmetric(horizontal: 14),
      decoration: ShapeDecoration(color: color ?? p.surfaceContainerHigh, shape: const StadiumBorder()),
      child: Row(
        children: [
          if (icon != null) ...[PixelIcon(icon!, size: 18, color: p.onSurfaceVariant), const SizedBox(width: 8)],
          Expanded(
            child: TextField(
              controller: controller,
              autofocus: autofocus,
              style: PixelType.bodyMedium.copyWith(color: p.onSurface),
              cursorColor: p.primary,
              decoration: InputDecoration(
                isCollapsed: true,
                border: InputBorder.none,
                hintText: hint,
                hintStyle: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant),
              ),
              onChanged: onChanged,
              onSubmitted: onSubmitted,
            ),
          ),
          if (onClear != null)
            ListenableBuilder(
              listenable: controller,
              builder: (context, _) => controller.text.isEmpty
                  ? const SizedBox.shrink()
                  : PixelIconCircle(
                      'close',
                      size: 26,
                      iconSize: 15,
                      color: const Color(0x00000000),
                      hoverColor: p.surfaceContainerHighest,
                      iconColor: p.onSurfaceVariant,
                      tooltip: 'Clear search',
                      onPressed: onClear,
                    ),
            ),
        ],
      ),
    );
  }
}

/// A thin determinate bar; [value] null draws an empty track (queued).
class ProgressLine extends StatelessWidget {
  const ProgressLine({super.key, required this.value, this.color});

  final double? value;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Container(
      height: 6,
      decoration: ShapeDecoration(color: p.surfaceContainerHighest, shape: const StadiumBorder()),
      alignment: Alignment.centerLeft,
      child: FractionallySizedBox(
        widthFactor: (value ?? 0).clamp(0.0, 1.0),
        child: Container(
          decoration: ShapeDecoration(color: color ?? p.primary, shape: const StadiumBorder()),
        ),
      ),
    );
  }
}

// ---- dialogs -----------------------------------------------------------------------------------------------

/// A Pixel dialog: title, body and a row of buttons. Opaque in both looks so the text always reads.
Future<T?> showPixelDialog<T>(BuildContext context, {required String title, required Widget Function(BuildContext) body, required List<Widget> Function(BuildContext) actions, double width = 420}) {
  return showDialog<T>(
    context: context,
    builder: (ctx) {
      final p = ctx.palette;
      return Dialog(
        backgroundColor: p.surfaceContainerHigh,
        shape: squircle(28),
        child: SizedBox(
          width: width,
          child: Padding(
            padding: const EdgeInsets.all(24),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Semantics(
                  header: true,
                  child: Text(title, style: PixelType.titleLarge.copyWith(color: p.onSurface)),
                ),
                const SizedBox(height: 12),
                body(ctx),
                const SizedBox(height: 20),
                Row(
                  mainAxisAlignment: MainAxisAlignment.end,
                  children: [
                    for (final (i, a) in actions(ctx).indexed) ...[if (i > 0) const SizedBox(width: 8), a],
                  ],
                ),
              ],
            ),
          ),
        ),
      );
    },
  );
}

/// Asks before a destructive action. True only when the user pressed [action].
Future<bool> confirmAction(BuildContext context, {required String title, required String message, required String action, String icon = 'delete', bool destructive = true}) async {
  final ok = await showPixelDialog<bool>(
    context,
    title: title,
    body: (ctx) => Text(message, style: PixelType.bodyMedium.copyWith(color: ctx.palette.onSurfaceVariant)),
    actions: (ctx) => [
      PixelPillButton('Cancel', onPressed: () => Navigator.of(ctx).pop(false)),
      PixelPillButton(action, icon: icon, role: destructive ? PillRole.destructive : PillRole.primary, onPressed: () => Navigator.of(ctx).pop(true)),
    ],
  );
  return ok == true;
}

/// New folder / Rename: returns the trimmed name, or null when cancelled. [check] explains a bad name.
Future<String?> askName(BuildContext context, {required String title, required String action, String initial = '', String? Function(String) check = nameProblem}) {
  return showDialog<String>(
    context: context,
    builder: (_) => _NameDialog(title: title, action: action, initial: initial, check: check),
  );
}

class _NameDialog extends StatefulWidget {
  const _NameDialog({required this.title, required this.action, required this.initial, required this.check});

  final String title;
  final String action;
  final String initial;
  final String? Function(String) check;

  @override
  State<_NameDialog> createState() => _NameDialogState();
}

class _NameDialogState extends State<_NameDialog> {
  late final _name = TextEditingController(text: widget.initial)
    ..selection = TextSelection(baseOffset: 0, extentOffset: widget.initial.lastIndexOf('.') > 0 ? widget.initial.lastIndexOf('.') : widget.initial.length);
  bool _touched = false;

  String? get _problem => widget.check(_name.text);

  void _submit() {
    setState(() => _touched = true);
    if (_problem == null) Navigator.of(context).pop(_name.text.trim());
  }

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final problem = _touched || _name.text.isNotEmpty ? _problem : null;
    return Dialog(
      backgroundColor: p.surfaceContainerHigh,
      shape: squircle(28),
      child: SizedBox(
        width: 380,
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Semantics(
                header: true,
                child: Text(widget.title, style: PixelType.titleLarge.copyWith(color: p.onSurface)),
              ),
              const SizedBox(height: 16),
              PillTextField(controller: _name, hint: 'Name', autofocus: true, color: p.surfaceContainerLow, onChanged: (_) => setState(() {}), onSubmitted: (_) => _submit()),
              if (problem != null) ...[
                const SizedBox(height: 8),
                Semantics(
                  liveRegion: true,
                  child: Text(problem, style: PixelType.labelMedium.copyWith(color: p.error)),
                ),
              ],
              const SizedBox(height: 20),
              Row(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  PixelPillButton('Cancel', onPressed: () => Navigator.of(context).pop()),
                  const SizedBox(width: 8),
                  PixelPillButton(widget.action, role: PillRole.primary, enabled: _problem == null, onPressed: _submit),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}
