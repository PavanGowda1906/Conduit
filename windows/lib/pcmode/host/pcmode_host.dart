// The PC Mode host process (`conduit_windows --pcmode-host`): one frameless, always-on-top window
// that shows the taskbar strip and, above it, the open popover, a context menu and the taskbar
// toast. Ports of TaskbarPanel / TaskbarPopoverPanel / TaskbarToastPanel (PcModeTaskbarPanels.swift).
//
// Flutter desktop has one window per process, so the window is the bounding box of everything
// shown: the strip alone while nothing is open, growing upwards for a popover. A click in its
// transparent part, Esc, or the window losing focus (a click in scrcpy or another app) closes the
// popover, like the Mac's outside-click monitors. The window is placed in physical pixels with the
// Rust `windowSetRect`. stdout is the protocol: nothing else may be printed here.

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:material_ui/material_ui.dart' show MaterialApp, Material, MaterialType;
import 'package:window_manager/window_manager.dart';

import '../../src/rust/api/window.dart' as rw;
import '../../src/rust/frb_generated.dart';
import '../pc_mode_taskbar_core.dart';
import 'pcmode_protocol.dart';
import 'pcmode_style.dart';
import 'popover_views.dart';
import 'taskbar_view.dart';
import '../../app/frames.dart';

Future<void> runPcModeHost() async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  await windowManager.ensureInitialized();
  await windowManager.waitUntilReadyToShow(
    const WindowOptions(
      size: Size(960, PcStyle.taskbarHeight),
      titleBarStyle: TitleBarStyle.hidden,
      skipTaskbar: true,
      alwaysOnTop: true,
      backgroundColor: Color(0x00000000),
      windowButtonVisibility: false,
    ),
    () async {
      await windowManager.setAsFrameless();
      // Linux: the runner makes helper windows undecorated (no shadow); the plugin has no setHasShadow.
      if (!Platform.isLinux) await windowManager.setHasShadow(false);
      await windowManager.setResizable(false);
    },
  );
  runApp(const _HostApp());
}

/// Overlay rectangles of one frame, in logical px relative to the strip's top-left corner.
class HostLayout {
  const HostLayout({required this.strip, this.popover, this.menu, this.toast});
  final Rect strip;
  final Rect? popover;
  final Rect? menu;
  final Rect? toast;

  Rect get bounds {
    var b = strip;
    for (final r in [popover, menu, toast]) {
      if (r != null) b = b.expandToInclude(r);
    }
    return b;
  }

  /// The window in physical pixels for a strip at `stripPx` and `scale`.
  ScreenRect windowRect(ScreenRect stripPx, double scale) {
    final b = bounds;
    final left = stripPx.x + (b.left * scale).floor();
    final top = stripPx.y + (b.top * scale).floor();
    final right = stripPx.x + (b.right * scale).ceil();
    final bottom = stripPx.y + (b.bottom * scale).ceil();
    return ScreenRect(left, top, right - left, bottom - top);
  }
}

/// Where a popover of `size` goes: over its anchor (or `trailingInset` from the strip's right end),
/// `PcStyle.popoverGap` above the strip, kept inside the work area (`work`, strip-relative).
Rect placePopover({required Size size, required Rect strip, required Rect work, double? anchorX, double? trailingInset, Rect? centredIn}) {
  const margin = 8.0;
  double x, y;
  if (centredIn != null) {
    x = centredIn.center.dx - size.width / 2;
    y = centredIn.center.dy - size.height / 2;
    y = math.min(y, strip.top - PcStyle.popoverGap - size.height);
  } else {
    x = trailingInset != null ? strip.right - trailingInset - size.width : (anchorX ?? strip.center.dx) - size.width / 2;
    y = strip.top - PcStyle.popoverGap - size.height;
  }
  x = x.clamp(work.left + margin, math.max(work.left + margin, work.right - size.width - margin));
  y = math.max(y, work.top);
  return Rect.fromLTWH(x.roundToDouble(), y.roundToDouble(), size.width, size.height);
}

class _HostApp extends StatefulWidget {
  const _HostApp();
  @override
  State<_HostApp> createState() => _HostAppState();
}

class _HostAppState extends State<_HostApp> with WindowListener {
  PcModeHostState _state = const PcModeHostState();
  PcModeHostGeometry? _geometry;
  final _anchors = TaskbarAnchors();
  final _popoverKey = GlobalKey();
  final _toastKey = GlobalKey();
  final _focus = FocusNode();
  double? _measuredPopoverHeight;
  HostPopover? _measuredFor;
  ({Offset at, List<PcMenuItem?> items})? _menu;
  String? _toast;
  Size? _toastSize;
  Timer? _toastTimer;
  int? _ownHwnd;
  bool _styled = false;
  ScreenRect? _lastRect;
  bool _visible = false;
  bool _focused = false;
  Rect _windowBounds = Rect.zero;

  @override
  void initState() {
    super.initState();
    windowManager.addListener(this);
    stdin.transform(utf8.decoder).transform(const LineSplitter()).listen(_onLine, onDone: () => exit(0));
    _send({'type': 'ready', 'pid': pid});
  }

  @override
  void dispose() {
    windowManager.removeListener(this);
    super.dispose();
  }

  void _send(Map<String, Object?> m) => stdout.write(encodeHostLine(m));

  void _action(String name, [Map<String, Object?> args = const {}]) {
    _send({'type': 'action', 'name': name, ...args});
  }

  void _onLine(String line) {
    final m = decodeHostLine(line);
    if (m == null) return;
    switch (m['type']) {
      case 'state':
        final s = m['state'];
        if (s is! Map) return;
        final next = PcModeHostState.fromJson(s);
        if (next.popover != _state.popover) {
          _measuredPopoverHeight = null;
          _measuredFor = null;
          _menu = null;
        }
        setState(() => _state = next);
        PcIcons.refresh();
        _layoutWindow(focusPopover: next.popover != null && next.popover != _stateBeforeFocus);
        _stateBeforeFocus = next.popover;
      case 'geometry':
        final g = m['geometry'];
        if (g is! Map) return;
        setState(() => _geometry = PcModeHostGeometry.fromJson(g));
        _layoutWindow();
      case 'toast':
        _toastTimer?.cancel();
        setState(() {
          _toast = m['message'] as String?;
          _toastSize = null;
        });
        _toastTimer = Timer(const Duration(milliseconds: 4500), () {
          if (!mounted) return;
          setState(() => _toast = null);
          _layoutWindow();
        });
        _layoutWindow();
      case 'focus':
        final h = m['hwnd'];
        if (h is int) {
          try {
            rw.windowFocus(hwnd: h);
          } catch (_) {}
        }
      case 'iconDir':
        PcIcons.dir = m['path'] as String?;
        PcIcons.refresh();
        setState(() {});
      case 'quit':
        exit(0);
    }
  }

  HostPopover? _stateBeforeFocus;

  // MARK: Layout

  HostLayout? _layout() {
    final g = _geometry;
    if (g == null) return null;
    final s = g.scale;
    final strip = Rect.fromLTWH(0, 0, g.strip.width / s, g.strip.height / s);
    Rect rel(ScreenRect r) => Rect.fromLTWH((r.x - g.strip.x) / s, (r.y - g.strip.y) / s, r.width / s, r.height / s);
    final work = rel(g.workArea);
    Rect? popover;
    final p = _state.popover;
    if (p != null) {
      final maxH = math.max(120.0, strip.top - PcStyle.popoverGap - work.top);
      final h = _measuredFor == p && _measuredPopoverHeight != null ? _measuredPopoverHeight! : maxH;
      switch (p) {
        case HostPopover.drawer:
          final d = _state.drawer;
          popover = placePopover(size: Size(d?.width ?? 960, d?.height ?? 640), strip: strip, work: work, centredIn: rel(g.desktopArea));
        case HostPopover.overview:
          popover = placePopover(size: Size(OverviewPopover.width, h), strip: strip, work: work, anchorX: _anchorX(_anchors.overview));
        case HostPopover.notifications:
          popover = placePopover(size: Size(NotificationsPopover.width, h), strip: strip, work: work, anchorX: _anchorX(_anchors.notifications));
        case HostPopover.quickSettings:
          popover = placePopover(size: Size(QuickSettingsPopover.width, h), strip: strip, work: work, trailingInset: PcStyle.spaceLG);
      }
    }
    Rect? menu;
    final mm = _menu;
    if (mm != null) {
      final rows = mm.items.where((i) => i != null).length, dividers = mm.items.length - rows;
      final size = Size(PcMenu.width, rows * 30.0 + dividers * 9.0 + 2 * PcStyle.spaceXS + 2);
      // Strip-relative click point; menus open above it (or above the strip).
      final at = mm.at + _windowBounds.topLeft;
      final bottom = math.min(at.dy, strip.top - 4);
      final x = at.dx.clamp(work.left + 8, math.max(work.left + 8, work.right - size.width - 8)).toDouble();
      menu = Rect.fromLTWH(x, math.max(work.top, bottom - size.height), size.width, size.height);
    }
    Rect? toast;
    if (_toast != null && p == null) {
      final sz = _toastSize ?? const Size(520, 56);
      toast = Rect.fromLTWH((strip.center.dx - sz.width / 2).roundToDouble(), strip.top - PcStyle.popoverGap - sz.height, sz.width, sz.height);
    }
    return HostLayout(strip: strip, popover: popover, menu: menu, toast: toast);
  }

  double? _anchorX(GlobalKey key) {
    final box = key.currentContext?.findRenderObject() as RenderBox?;
    final stripBox = _anchors.leftZone.currentContext?.findRenderObject() as RenderBox?;
    if (box == null || !box.hasSize || stripBox == null) return null;
    // Global (window) x, then strip-relative.
    return box.localToGlobal(box.size.center(Offset.zero)).dx + _windowBounds.left;
  }

  Future<void> _layoutWindow({bool focusPopover = false}) async {
    await laidOutFrame(windowVisible: _visible);
    if (!mounted) return;
    final g = _geometry;
    final layout = _layout();
    final show = g != null && layout != null && (g.visible || _state.popover != null);
    if (!show) {
      if (_visible) {
        _visible = false;
        await windowManager.hide();
      }
      return;
    }
    final bounds = layout.bounds;
    if (bounds != _windowBounds) setState(() => _windowBounds = bounds);
    final rect = layout.windowRect(g.strip, g.scale);
    if (rect != _lastRect) {
      _lastRect = rect;
      await _place(rect, g.scale);
    }
    if (!_visible) {
      _visible = true;
      await windowManager.show(inactive: true);
      if (!_styled) {
        // No taskbar button and no Alt+Tab entry (the Mac's panels); it can still take focus.
        _styled = true;
        try {
          rw.makePcmodeWindowToolWindow();
        } catch (_) {}
      }
    }
    if (focusPopover && !_focused) {
      // Popovers take the keyboard (search, reply, Esc); losing it closes them.
      await windowManager.focus();
      _focus.requestFocus();
    }
  }

  Future<void> _place(ScreenRect r, double scale) async {
    _ownHwnd ??= _findOwnWindow();
    final h = _ownHwnd;
    if (h != null) {
      try {
        if (rw.windowSetRect(hwnd: h, x: r.x, y: r.y, width: r.width, height: r.height, activate: false)) return;
      } catch (_) {}
    }
    // Non-Windows dev builds: window_manager in logical coordinates.
    await windowManager.setBounds(Rect.fromLTWH(r.x / scale, r.y / scale, r.width / scale, r.height / scale));
  }

  int? _findOwnWindow() {
    try {
      final list = rw.windowsOfProcesses(pids: [pid]);
      if (list.isEmpty) return null;
      list.sort((a, b) => (b.width * b.height).compareTo(a.width * a.height));
      return list.first.hwnd;
    } catch (_) {
      return null;
    }
  }

  void _measure() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      var relayout = false;
      final p = _state.popover;
      if (p != null && p != HostPopover.drawer) {
        final box = _popoverKey.currentContext?.findRenderObject() as RenderBox?;
        if (box != null && box.hasSize) {
          final h = box.size.height.ceilToDouble();
          if (_measuredFor != p || _measuredPopoverHeight != h) {
            _measuredFor = p;
            _measuredPopoverHeight = h;
            relayout = true;
          }
        }
      }
      if (_toast != null) {
        final box = _toastKey.currentContext?.findRenderObject() as RenderBox?;
        if (box != null && box.hasSize && box.size != _toastSize) {
          _toastSize = Size(box.size.width.ceilToDouble(), box.size.height.ceilToDouble());
          relayout = true;
        }
      }
      if (relayout) {
        setState(() {});
        _layoutWindow();
      }
    });
  }

  // MARK: Dismissal

  void _dismiss() {
    if (_menu != null) {
      setState(() => _menu = null);
      _layoutWindow();
      return;
    }
    if (_state.popover != null) _send({'type': 'dismissed', 'which': _state.popover!.name});
  }

  @override
  void onWindowFocus() => _focused = true;

  @override
  void onWindowBlur() {
    _focused = false;
    if (_menu != null) setState(() => _menu = null);
    if (_state.popover != null) _send({'type': 'dismissed', 'which': _state.popover!.name});
  }

  void _openMenu(Offset global, List<PcMenuItem?> items) {
    setState(() => _menu = (at: global, items: items));
    _layoutWindow();
  }

  // MARK: Build

  @override
  Widget build(BuildContext context) {
    _measure();
    final layout = _layout();
    final b = _windowBounds;
    Widget positioned(Rect r, Widget child, {bool bottomAligned = false}) => Positioned(
          left: r.left - b.left,
          top: r.top - b.top,
          width: r.width,
          height: r.height,
          child: bottomAligned ? Align(alignment: Alignment.bottomCenter, child: child) : child,
        );
    final p = _state.popover;
    Widget? popover;
    if (p != null) {
      popover = switch (p) {
        HostPopover.overview => OverviewPopover(windows: _state.windows, onAction: _action, onMenu: _openMenu),
        HostPopover.drawer => _state.drawer == null ? null : AppDrawerPopover(drawer: _state.drawer!, onAction: _action, onMenu: _openMenu),
        HostPopover.notifications => NotificationsPopover(model: _state.notifications ?? const HostNotificationsState(), onAction: _action),
        HostPopover.quickSettings => _state.quickSettings == null ? null : QuickSettingsPopover(model: _state.quickSettings!, onAction: _action),
      };
    }
    return MaterialApp(
      debugShowCheckedModeBanner: false,
      color: const Color(0x00000000),
      home: Material(
        type: MaterialType.transparency,
        child: DefaultTextStyle(
          style: PcStyle.bodyMd,
          child: Focus(
            focusNode: _focus,
            autofocus: true,
            onKeyEvent: (node, e) {
              if (e is KeyDownEvent && e.logicalKey == LogicalKeyboardKey.escape) {
                _dismiss();
                return KeyEventResult.handled;
              }
              return KeyEventResult.ignored;
            },
            child: layout == null
                ? const SizedBox.shrink()
                : Stack(children: [
                    // Transparent area around the panels: a click there is an outside click.
                    Positioned.fill(child: GestureDetector(behavior: HitTestBehavior.opaque, onTap: _dismiss, onSecondaryTap: _dismiss)),
                    positioned(layout.strip, TaskbarView(state: _state, onAction: _action, onMenu: _openMenu, anchors: _anchors)),
                    if (layout.toast != null && _toast != null)
                      positioned(layout.toast!, IgnorePointer(child: KeyedSubtree(key: _toastKey, child: TaskbarToast(message: _toast!))), bottomAligned: true),
                    if (layout.popover != null && popover != null)
                      positioned(layout.popover!, KeyedSubtree(key: _popoverKey, child: popover), bottomAligned: p != HostPopover.drawer),
                    if (layout.menu != null && _menu != null)
                      positioned(
                        layout.menu!,
                        PcMenu(
                          items: _menu!.items,
                          onSelect: (item) {
                            setState(() => _menu = null);
                            _layoutWindow();
                            final a = item.action;
                            if (a != null) _action(a, item.args);
                          },
                        ),
                      ),
                  ]),
          ),
        ),
      ),
    );
  }
}
