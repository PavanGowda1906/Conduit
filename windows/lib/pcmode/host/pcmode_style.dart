// Port of UI/PcMode/PcModeStyle.swift: Stitch's dark monochrome PC Mode tokens. Active circles
// and pills are crisp white (#F4F4F6) with near-black (#111113) glyphs. Surfaces are flat fills.

import 'package:flutter/widgets.dart';

import '../../theme/motion.dart';
import '../tile_engine.dart';

abstract final class PcStyle {
  static const surface = Color(0xFF0C0C0E);
  static const surfaceTaskbar = Color(0xFF141417);
  static const container = Color(0xFF18181B);
  static const containerHigh = Color(0xFF242428);
  static const containerHover = Color(0xFF2E2E34);
  static const containerPressed = Color(0xFF28282D);
  static const outline = Color(0xFF2F2F35);
  static const outlineTaskbar = Color(0xFF2A2A30);
  static const onSurface = Color(0xFFF4F4F6);
  static const onSurfaceVariant = Color(0xFF9A9AA3);
  static const active = Color(0xFFF4F4F6);
  static const onActive = Color(0xFF111113);

  static const spaceXS = 4.0;
  static const spaceSM = 8.0;
  static const spaceTile = 10.0;
  static const spaceMD = 12.0;
  static const spaceLG = 16.0;
  static const spaceXL = 24.0;
  static const taskbarHeight = 48.0;

  static const radiusSM = 8.0;
  static const radiusMD = 12.0;
  static const radiusLG = 16.0;
  static const radiusXL = 24.0;

  /// Popovers float this far above the taskbar strip.
  static const popoverGap = 10.0;

  static TextStyle _font(double size, int weight, {bool tabular = false}) => TextStyle(
        fontFamily: 'PlusJakartaSans',
        fontSize: size,
        fontWeight: FontWeight.values[(weight ~/ 100 - 1).clamp(0, 8)],
        fontVariations: [FontVariation('wght', weight.toDouble())],
        fontFeatures: tabular ? const [FontFeature.tabularFigures()] : null,
        color: onSurface,
        decoration: TextDecoration.none,
        leadingDistribution: TextLeadingDistribution.even,
      );

  static final titleMd = _font(15, 600);
  static final titleSm = _font(13, 600);
  static final bodyMd = _font(13, 400);
  static final labelMd = _font(12, 500);
  static final labelSm = _font(11, 500);
  static final monoSm = _font(11, 500, tabular: true);
  static final labelMdTabular = _font(12, 500, tabular: true);
  static final labelSmTabular = _font(11, 500, tabular: true);

  static Duration get fast => PixelMotion.reduceMotion ? Duration.zero : const Duration(milliseconds: 120);
  static Duration get normal => PixelMotion.reduceMotion ? Duration.zero : const Duration(milliseconds: 220);
}

/// Flat tonal button: hover adds a #2E2E34 fill, press a darker one. Never scales. `resting` is
/// the idle fill (clear by default, #F4F4F6 for active controls).
class PcFlatButton extends StatefulWidget {
  const PcFlatButton({
    super.key,
    required this.child,
    this.onPressed,
    this.onSecondary,
    this.resting = const Color(0x00000000),
    this.showsHover = true,
    this.radius,
    this.tooltip,
    this.enabled = true,
  });

  final Widget child;
  final VoidCallback? onPressed;

  /// Right-click, with the global pointer position.
  final void Function(Offset global)? onSecondary;
  final Color resting;
  final bool showsHover;

  /// Null is a capsule.
  final double? radius;
  final String? tooltip;
  final bool enabled;

  @override
  State<PcFlatButton> createState() => _PcFlatButtonState();
}

class _PcFlatButtonState extends State<PcFlatButton> {
  bool _hover = false;
  bool _down = false;

  @override
  Widget build(BuildContext context) {
    final fill = !widget.showsHover || !widget.enabled
        ? widget.resting
        : _down
            ? PcStyle.containerPressed
            : (_hover ? PcStyle.containerHover : widget.resting);
    Widget body = AnimatedContainer(
      duration: PcStyle.fast,
      decoration: BoxDecoration(color: fill, borderRadius: BorderRadius.circular(widget.radius ?? 999)),
      child: widget.child,
    );
    body = MouseRegion(
      cursor: widget.enabled && widget.onPressed != null ? SystemMouseCursors.click : MouseCursor.defer,
      onEnter: (_) => setState(() => _hover = true),
      onExit: (_) => setState(() {
        _hover = false;
        _down = false;
      }),
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTapDown: widget.enabled ? (_) => setState(() => _down = true) : null,
        onTapCancel: () => setState(() => _down = false),
        onTapUp: (_) => setState(() => _down = false),
        onTap: widget.enabled ? widget.onPressed : null,
        onSecondaryTapUp: widget.onSecondary == null ? null : (d) => widget.onSecondary!(d.globalPosition),
        child: Opacity(opacity: widget.enabled ? 1 : 0.5, child: body),
      ),
    );
    final tip = widget.tooltip;
    if (tip == null) return body;
    return Semantics(label: tip, button: true, child: PcTooltip(message: tip, child: body));
  }
}

/// A small dark tooltip shown after hovering ~600 ms (inside the host window, above the control).
class PcTooltip extends StatefulWidget {
  const PcTooltip({super.key, required this.message, required this.child});
  final String message;
  final Widget child;

  @override
  State<PcTooltip> createState() => _PcTooltipState();
}

class _PcTooltipState extends State<PcTooltip> {
  final _link = LayerLink();
  OverlayEntry? _entry;
  bool _inside = false;

  void _show() {
    _inside = true;
    Future<void>.delayed(const Duration(milliseconds: 600), () {
      if (!mounted || !_inside || _entry != null) return;
      final overlay = Overlay.maybeOf(context);
      if (overlay == null) return;
      _entry = OverlayEntry(
        builder: (_) => Positioned(
          left: 0,
          top: 0,
          child: CompositedTransformFollower(
            link: _link,
            targetAnchor: Alignment.topCenter,
            followerAnchor: Alignment.bottomCenter,
            offset: const Offset(0, -6),
            child: IgnorePointer(
              child: Container(
                constraints: const BoxConstraints(maxWidth: 320),
                padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
                decoration: BoxDecoration(color: PcStyle.containerHigh, borderRadius: BorderRadius.circular(6), border: Border.all(color: PcStyle.outline)),
                child: Text(widget.message, style: PcStyle.labelSm),
              ),
            ),
          ),
        ),
      );
      overlay.insert(_entry!);
    });
  }

  void _hide() {
    _inside = false;
    _entry?.remove();
    _entry = null;
  }

  @override
  void dispose() {
    _hide();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => CompositedTransformTarget(
        link: _link,
        child: MouseRegion(onEnter: (_) => _show(), onExit: (_) => _hide(), child: widget.child),
      );
}

// MARK: Stitch glyphs

/// Draws an SVG-style path given in a `viewBox` coordinate space, scaled into the paint size.
abstract class _ViewBoxPainter extends CustomPainter {
  _ViewBoxPainter(this.color, this.viewBox, {this.stroke, this.fill = false});
  final Color color;
  final Size viewBox;
  final double? stroke;
  final bool fill;

  void build(Path p);

  @override
  void paint(Canvas canvas, Size size) {
    final s = (size.width / viewBox.width) < (size.height / viewBox.height) ? size.width / viewBox.width : size.height / viewBox.height;
    canvas.translate((size.width - viewBox.width * s) / 2, (size.height - viewBox.height * s) / 2);
    canvas.scale(s);
    final path = Path();
    build(path);
    final paint = Paint()
      ..color = color
      ..isAntiAlias = true
      ..style = fill ? PaintingStyle.fill : PaintingStyle.stroke
      ..strokeWidth = (stroke ?? 1.6) / s
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round;
    canvas.drawPath(path, paint);
  }

  @override
  bool shouldRepaint(covariant _ViewBoxPainter old) => old.color != color;
}

enum PcGlyph { overview, home, back, drawer }

class _GlyphPainter extends _ViewBoxPainter {
  _GlyphPainter(this.glyph, Color color)
      : super(color, glyph == PcGlyph.drawer ? const Size(14, 14) : const Size(12, 12), fill: glyph == PcGlyph.drawer, stroke: 1.6);
  final PcGlyph glyph;

  @override
  void build(Path p) {
    switch (glyph) {
      case PcGlyph.overview:
        p.addRRect(RRect.fromRectAndRadius(const Rect.fromLTWH(2, 2, 8, 8), const Radius.circular(2)));
      case PcGlyph.home:
        p.addOval(const Rect.fromLTWH(2, 2, 8, 8));
      case PcGlyph.back:
        p
          ..moveTo(8, 2)
          ..lineTo(3.5, 6)
          ..lineTo(8, 10);
      case PcGlyph.drawer:
        for (final x in [2.5, 7.0, 11.5]) {
          for (final y in [2.5, 7.0, 11.5]) {
            p.addOval(Rect.fromCircle(center: Offset(x, y), radius: 1.2));
          }
        }
    }
  }

  @override
  bool shouldRepaint(covariant _GlyphPainter old) => old.color != color || old.glyph != glyph;
}

class _LayoutPainter extends _ViewBoxPainter {
  _LayoutPainter(this.layout, Color color) : super(color, const Size(14, 12), stroke: 1.4);
  final TileLayout layout;

  @override
  void build(Path p) {
    final rects = switch (layout) {
      TileLayout.split50 => [(const Rect.fromLTWH(1, 1, 5, 10), 1.0), (const Rect.fromLTWH(8, 1, 5, 10), 1.0)],
      TileLayout.split60 => [(const Rect.fromLTWH(1, 1, 7, 10), 1.0), (const Rect.fromLTWH(10, 1, 3, 10), 1.0)],
      TileLayout.masterStack => [(const Rect.fromLTWH(1, 1, 6, 10), 1.0), (const Rect.fromLTWH(9, 1, 4, 4), 1.0), (const Rect.fromLTWH(9, 7, 4, 4), 1.0)],
      TileLayout.grid2x2 => [
          (const Rect.fromLTWH(1, 1, 5, 4), 1.0),
          (const Rect.fromLTWH(8, 1, 5, 4), 1.0),
          (const Rect.fromLTWH(1, 7, 5, 4), 1.0),
          (const Rect.fromLTWH(8, 7, 5, 4), 1.0),
        ],
      TileLayout.monocle => [(const Rect.fromLTWH(1, 1, 12, 10), 1.5)],
    };
    for (final (r, radius) in rects) {
      p.addRRect(RRect.fromRectAndRadius(r, Radius.circular(radius)));
    }
  }

  @override
  bool shouldRepaint(covariant _LayoutPainter old) => old.color != color || old.layout != layout;
}

class PcGlyphView extends StatelessWidget {
  const PcGlyphView(this.glyph, {super.key, required this.color, this.size = 12});
  final PcGlyph glyph;
  final Color color;
  final double size;
  @override
  Widget build(BuildContext context) => CustomPaint(size: Size.square(size), painter: _GlyphPainter(glyph, color));
}

class PcLayoutGlyph extends StatelessWidget {
  const PcLayoutGlyph(this.layout, {super.key, required this.color});
  final TileLayout layout;
  final Color color;
  @override
  Widget build(BuildContext context) => CustomPaint(size: const Size(14, 12), painter: _LayoutPainter(layout, color));
}
