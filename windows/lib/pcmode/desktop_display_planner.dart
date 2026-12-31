// Port of Helpers/DesktopDisplayPlanner.swift for Windows: the PC Mode virtual display and where
// its scrcpy window and taskbar strip go on this PC. Everything is in physical pixels with a
// top-left origin (Win32 / `listMonitors()` coordinates). The Mac planned in points; here one
// Android pixel per physical pixel is "pixel exact", and the density uses the monitor's scale the
// way the Mac used its backing scale, so the same screen gives the same display size and dpi.

import 'dart:math' as math;

import '../scrcpy/pc_mode_settings.dart';
import '../scrcpy/scrcpy_config.dart' show ScrcpyWindowFrame;
import 'pc_mode_taskbar_core.dart';

/// One monitor: its work area (without the Windows taskbar) and its scale (1.0 = 96 dpi).
class DesktopScreenGeometry {
  const DesktopScreenGeometry({required this.frame, required this.workArea, required this.scale});

  final ScreenRect frame;
  final ScreenRect workArea;
  final double scale;
}

/// The PC Mode virtual display and where its window and taskbar strip go.
class DesktopDisplayPlan {
  const DesktopDisplayPlan({
    required this.width,
    required this.height,
    required this.dpi,
    required this.isPixelExact,
    required this.window,
    required this.borderless,
    required this.taskbar,
    required this.scale,
  });

  /// Android virtual display size and density.
  final int width;
  final int height;
  final int dpi;

  /// One Android pixel per physical pixel (false when scaled to fit or capped by the encoder).
  final bool isPixelExact;

  /// scrcpy's content rect, physical pixels.
  final ScreenRect window;
  final bool borderless;

  /// Strip under the window kept free for the PC Mode taskbar, physical pixels.
  final ScreenRect taskbar;

  /// The monitor's scale, for the taskbar host's logical layout.
  final double scale;

  /// `--window-x/-y/-width/-height`. SDL3 (scrcpy 5) is per-monitor DPI aware on Windows and
  /// takes window coordinates in pixels, so the physical rect is passed through unchanged. The
  /// controller also enforces the final rect with `windowSetRect` once the window exists.
  ScrcpyWindowFrame get scrcpyWindowFrame => ScrcpyWindowFrame(x: window.x, y: window.y, width: window.width, height: window.height);

  @override
  bool operator ==(Object other) =>
      other is DesktopDisplayPlan &&
      other.width == width &&
      other.height == height &&
      other.dpi == dpi &&
      other.isPixelExact == isPixelExact &&
      other.window == window &&
      other.borderless == borderless &&
      other.taskbar == taskbar;
  @override
  int get hashCode => Object.hash(width, height, dpi, isPixelExact, window, borderless, taskbar);
}

abstract final class DesktopDisplayPlanner {
  /// Logical px; multiplied by the monitor scale.
  static const taskbarHeight = 48.0;

  /// Title bar (plus top frame) of a `windowed` scrcpy window on Windows 11, logical px.
  static const titleBarHeight = 32.0;

  /// The encoder rejected 3456x2234 but took 3024x1964 and 3840x2160 (G6), so both sides are
  /// rounded down to a multiple of 16.
  static const alignment = 16;

  /// Largest size verified with H.265 on the V2437.
  static const encoderLimit = (width: 3840, height: 2160);
  static const minSide = 320;
  static const baseDpi = 160.0;

  /// Null when the screen is too small for a usable display.
  static DesktopDisplayPlan? plan({
    PcModeResolution resolution = const PcModeResolution.matchScreen(),
    DesktopDensity density = DesktopDensity.standard,
    DesktopWindowStyle style = DesktopWindowStyle.fullScreen,
    required DesktopScreenGeometry screen,
    ({int width, int height}) limit = encoderLimit,
  }) {
    final work = screen.workArea;
    final scale = math.max(screen.scale, 1.0);
    final taskbarPx = (taskbarHeight * scale).round();
    final titlePx = style == DesktopWindowStyle.windowed ? (titleBarHeight * scale).round() : 0;
    final availW = work.width;
    final availH = work.height - taskbarPx - titlePx;
    if (availW < minSide / 2 * scale || availH < minSide / 2 * scale) return null;

    int pxW, pxH;
    int? dpi;
    var mustFill = false;
    if (resolution.isMatchScreen) {
      pxW = availW;
      pxH = availH;
      if (pxW > limit.width || pxH > limit.height) {
        final f = math.min(limit.width / pxW, limit.height / pxH);
        pxW = (pxW * f).toInt();
        pxH = (pxH * f).toInt();
        mustFill = true;
      }
      pxW -= pxW % alignment;
      pxH -= pxH % alignment;
    } else {
      final w = resolution.width!, h = resolution.height!, d = resolution.dpi!;
      if (w < 320 || w > 7680 || h < 320 || h > 7680 || d < 72 || d > 640) return null;
      pxW = w;
      pxH = h;
      dpi = d;
      mustFill = style == DesktopWindowStyle.fullScreen;
    }
    if (pxW < minSide || pxH < minSide) return null;

    // Window size in physical px: pixel-exact when it fits, otherwise the largest same-aspect fit.
    double winW, winH;
    if (pxW <= availW && pxH <= availH && !mustFill) {
      winW = pxW.toDouble();
      winH = pxH.toDouble();
    } else {
      final s = math.min(availW / pxW, availH / pxH);
      winW = (pxW * s).floorToDouble();
      winH = (pxH * s).floorToDouble();
    }
    final ww = winW.floor(), wh = winH.floor();
    // Android pixels per logical px (the Mac's pixels per point).
    final pixelsPerPoint = pxW * scale / ww;
    final exact = (pixelsPerPoint - scale).abs() < 0.02;
    final x = work.x + (availW - ww) ~/ 2;
    final stripTop = work.bottom - taskbarPx;
    final y = stripTop - wh;
    final finalDpi = dpi ?? (baseDpi * pixelsPerPoint * density.factor).round().clamp(72, 640);
    final fullScreen = style == DesktopWindowStyle.fullScreen;
    return DesktopDisplayPlan(
      width: pxW,
      height: pxH,
      dpi: finalDpi,
      isPixelExact: exact,
      window: ScreenRect(x, y, ww, wh),
      borderless: fullScreen,
      taskbar: fullScreen ? ScreenRect(work.x, stripTop, work.width, taskbarPx) : ScreenRect(x, stripTop, ww, taskbarPx),
      scale: scale,
    );
  }
}
