// Small pieces shared by the Files screen and its sheets: Privacy Blur, popup menus, spinners,
// mime icons, date labels and the adaptive media-grid maths (FilesView.swift helpers).

import 'dart:ui' show ImageFilter;

import 'package:flutter/widgets.dart';
import 'package:material_ui/material_ui.dart' show CircularProgressIndicator, PopupMenuDivider, PopupMenuEntry, PopupMenuItem, showMenu;

import '../../../theme/motion.dart';
import '../../../theme/pixel_theme.dart';
import '../../../theme/typography.dart';
import '../../pixel/surfaces.dart';
import '../home_screen.dart' show clockLabel;

/// SwiftUI `.blur(radius:)` animated on defaultEffects (Privacy Blur cross-fade).
class PrivacyBlur extends StatelessWidget {
  const PrivacyBlur({super.key, required this.active, required this.radius, required this.child});

  final bool active;
  final double radius;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final spring = PixelMotion.defaultEffects;
    return TweenAnimationBuilder<double>(
      tween: Tween(end: active ? radius : 0),
      duration: spring.duration,
      curve: spring.curve,
      child: child,
      builder: (context, sigma, child) => ImageFiltered(
        enabled: sigma > 0.05,
        imageFilter: ImageFilter.blur(sigmaX: sigma, sigmaY: sigma),
        child: child,
      ),
    );
  }
}

/// Native-size spinner (`ProgressView`, regular or `.controlSize(.small)`).
class FilesSpinner extends StatelessWidget {
  const FilesSpinner({super.key, this.small = false, this.color});

  final bool small;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    final s = small ? 14.0 : 28.0;
    return SizedBox(
      width: s,
      height: s,
      child: CircularProgressIndicator(strokeWidth: small ? 2 : 3, color: color ?? context.palette.onSurfaceVariant),
    );
  }
}

/// "Loading folder…" / "Loading media…" placeholder.
class FilesLoading extends StatelessWidget {
  const FilesLoading(this.label, {super.key});

  final String label;

  @override
  Widget build(BuildContext context) {
    return Center(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          const FilesSpinner(),
          const SizedBox(height: 12),
          Text(label, style: PixelType.bodyMedium.copyWith(color: context.palette.onSurfaceVariant)),
        ],
      ),
    );
  }
}

/// One entry of a Files context menu; `null` in a list is a divider.
class FilesMenuItem {
  const FilesMenuItem(this.label, this.onSelected, {this.enabled = true, this.destructive = false});

  final String label;
  final VoidCallback onSelected;
  final bool enabled;
  final bool destructive;
}

/// Shows a Pixel-styled popup menu anchored below [anchor]'s render box.
Future<void> showFilesMenuBelow(BuildContext anchor, List<FilesMenuItem?> items) {
  final box = anchor.findRenderObject() as RenderBox?;
  final overlay = Overlay.of(anchor).context.findRenderObject() as RenderBox?;
  if (box == null || overlay == null) return Future.value();
  final topLeft = box.localToGlobal(Offset(0, box.size.height + 4), ancestor: overlay);
  final bottomRight = box.localToGlobal(box.size.bottomRight(const Offset(0, 4)), ancestor: overlay);
  final rect = RelativeRect.fromRect(Rect.fromPoints(topLeft, bottomRight), Offset.zero & overlay.size);
  return _showFilesMenu(anchor, rect, items);
}

/// Shows a Pixel-styled popup menu at a global pointer position (right-click).
Future<void> showFilesMenuAt(BuildContext context, Offset globalPosition, List<FilesMenuItem?> items) {
  final overlay = Overlay.of(context).context.findRenderObject() as RenderBox?;
  if (overlay == null) return Future.value();
  final local = overlay.globalToLocal(globalPosition);
  final rect = RelativeRect.fromRect(Rect.fromLTWH(local.dx, local.dy, 0, 0), Offset.zero & overlay.size);
  return _showFilesMenu(context, rect, items);
}

Future<void> _showFilesMenu(BuildContext context, RelativeRect position, List<FilesMenuItem?> items) async {
  final p = context.palette;
  final entries = <PopupMenuEntry<int>>[
    for (var i = 0; i < items.length; i++)
      if (items[i] == null)
        PopupMenuDivider(height: 9, color: p.outlineVariant.withValues(alpha: 0.6))
      else
        PopupMenuItem<int>(
          value: i,
          enabled: items[i]!.enabled,
          height: 34,
          padding: const EdgeInsets.symmetric(horizontal: 14),
          child: Text(
            items[i]!.label,
            style: PixelType.labelLarge.copyWith(color: (items[i]!.destructive ? p.error : p.onSurface).withValues(alpha: items[i]!.enabled ? 1 : 0.45)),
          ),
        ),
  ];
  final picked = await showMenu<int>(
    context: context,
    position: position,
    items: entries,
    color: p.surfaceContainerHigh,
    elevation: 6,
    shape: squircle(16),
    menuPadding: const EdgeInsets.symmetric(vertical: 6),
    constraints: const BoxConstraints(minWidth: 168),
  );
  if (picked != null) items[picked]?.onSelected();
}

/// FilesView.fileIconName(for:).
String fileIconName(String mime) {
  if (mime.startsWith('image/')) return 'photo';
  if (mime.startsWith('video/')) return 'movie';
  if (mime.startsWith('audio/')) return 'audiotrack';
  if (mime.startsWith('text/')) return 'description';
  if (mime.contains('pdf')) return 'picture_as_pdf';
  if (mime.contains('zip') || mime.contains('compressed')) return 'folder_zip';
  return 'description';
}

const _months = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

/// `DateFormatter` dateStyle .medium + timeStyle .short (en-US): "Dec 6, 2026 at 3:41 PM".
String mediumDateTime(DateTime t) => '${_months[t.month - 1]} ${t.day}, ${t.year} at ${clockLabel(t)}';

/// Last path component of a phone (`/`) or PC (`/` or `\`) path.
String lastPathComponent(String path) {
  final parts = path.split(RegExp(r'[\\/]')).where((s) => s.isNotEmpty);
  return parts.isEmpty ? path : parts.last;
}

/// `GridItem(.adaptive(minimum: 152, maximum: 200), spacing: 14)`: as many columns of at least
/// [min] as fit, each widened up to [max]; returns (columns, column width).
(int, double) adaptiveColumns(double width, {double min = 152, double max = 200, double spacing = 14}) {
  if (!width.isFinite || width <= 0) return (1, min);
  final n = ((width + spacing) / (min + spacing)).floor().clamp(1, 1 << 20);
  final w = (width - spacing * (n - 1)) / n;
  return (n, w > max ? max : w);
}
