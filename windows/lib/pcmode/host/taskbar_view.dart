// Port of UI/PcMode/TaskbarView.swift: the 48 px PC Mode taskbar (Stitch dark monochrome). App
// Drawer button and Android nav pill on the left; pinned and running apps, overflow menu, divider
// and tiling switcher in the centre; the system tray zone on the right. Renders only
// `PcModeHostState`; clicks become actions. Nothing clips: apps that do not fit move into the
// overflow menu.

import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import '../../theme/pixel_icon.dart';
import '../pc_mode_taskbar_core.dart';
import '../pc_mode_tray_core.dart';
import '../tile_engine.dart';
import 'pcmode_protocol.dart';
import 'pcmode_style.dart';

/// Sends an action to the app.
typedef PcAction = void Function(String name, [Map<String, Object?> args]);

/// One context / overflow menu row; null is a divider.
class PcMenuItem {
  const PcMenuItem(this.title, {this.action, this.args = const {}, this.enabled = true});
  final String title;
  final String? action;
  final Map<String, Object?> args;
  final bool enabled;
}

/// Opens a host-local menu at a global position.
typedef PcMenuOpener = void Function(Offset global, List<PcMenuItem?> items);

/// The on-disk app icon cache the app shares with the host (`<appDataDir>/AppIcons/<device>`).
abstract final class PcIcons {
  static String? dir;
  static final Map<String, ImageProvider?> _cache = {};

  static ImageProvider? of(String package) {
    final d = dir;
    if (d == null || package.isEmpty) return null;
    return _cache.putIfAbsent('$d|$package', () {
      final f = File('$d${Platform.pathSeparator}$package.png');
      return f.existsSync() ? FileImage(f) : null;
    });
  }

  /// Drops misses so icons fetched since then appear.
  static void refresh() => _cache.removeWhere((_, v) => v == null);
}

/// An app's launcher icon, or a generic glyph while it has none.
class PcAppIcon extends StatelessWidget {
  const PcAppIcon(this.package, {super.key, this.size = 22});
  final String package;
  final double size;

  @override
  Widget build(BuildContext context) {
    final img = PcIcons.of(package);
    if (img == null) {
      return SizedBox.square(dimension: size, child: Center(child: PixelIcon('apps', size: size * 0.82, color: PcStyle.onSurfaceVariant)));
    }
    return Image(image: img, width: size, height: size, filterQuality: FilterQuality.medium, errorBuilder: (_, _, _) => SizedBox.square(dimension: size));
  }
}

/// Keys of the controls popovers anchor to.
class TaskbarAnchors {
  final drawer = GlobalKey(debugLabel: 'drawer');
  final overview = GlobalKey(debugLabel: 'overview');
  final notifications = GlobalKey(debugLabel: 'notifications');
  final quickSettings = GlobalKey(debugLabel: 'quickSettings');
  final leftZone = GlobalKey(debugLabel: 'left');
  final rightZone = GlobalKey(debugLabel: 'right');
}

abstract final class TaskbarMetrics {
  static const button = 32.0;
  static const appWidth = 36.0;
  static const appHeight = 32.0;
  static const appSpacing = PcStyle.spaceXS;
  static const navButton = 28.0;
  static const layoutButton = Size(28, 24);
  static const zoneGap = PcStyle.spaceMD;
  static const overflow = 32.0 + PcStyle.spaceSM;
  static const centerFixed = PcStyle.spaceSM + 1 + PcStyle.spaceSM + (2 * PcStyle.spaceXS + 5 * 28 + 4 * PcStyle.spaceXS);
  static const leftZoneEstimate = button + PcStyle.spaceSM + (2 * PcStyle.spaceXS + 3 * navButton);
}

class TaskbarView extends StatefulWidget {
  const TaskbarView({super.key, required this.state, required this.onAction, required this.onMenu, required this.anchors});

  final PcModeHostState state;
  final PcAction onAction;
  final PcMenuOpener onMenu;
  final TaskbarAnchors anchors;

  @override
  State<TaskbarView> createState() => _TaskbarViewState();
}

class _TaskbarViewState extends State<TaskbarView> {
  double _leftWidth = TaskbarMetrics.leftZoneEstimate;
  double _rightWidth = 320;

  void _measure() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      final l = (widget.anchors.leftZone.currentContext?.findRenderObject() as RenderBox?)?.size.width;
      final r = (widget.anchors.rightZone.currentContext?.findRenderObject() as RenderBox?)?.size.width;
      if ((l != null && l != _leftWidth) || (r != null && r != _rightWidth)) {
        setState(() {
          _leftWidth = l ?? _leftWidth;
          _rightWidth = r ?? _rightWidth;
        });
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    _measure();
    final s = widget.state;
    return LayoutBuilder(builder: (context, c) {
      final available = c.maxWidth - 2 * PcStyle.spaceLG - _leftWidth - _rightWidth - 2 * TaskbarMetrics.zoneGap - TaskbarMetrics.centerFixed - 4;
      final visible = TaskbarFit.visibleCount(
        count: s.items.length,
        available: available,
        itemWidth: TaskbarMetrics.appWidth,
        spacing: TaskbarMetrics.appSpacing,
        overflowWidth: TaskbarMetrics.overflow,
      );
      return Container(
        height: PcStyle.taskbarHeight,
        decoration: BoxDecoration(
          color: PcStyle.surfaceTaskbar.withValues(alpha: 0.97),
          border: const Border(top: BorderSide(color: PcStyle.outlineTaskbar)),
        ),
        padding: const EdgeInsets.symmetric(horizontal: PcStyle.spaceLG),
        child: Row(children: [
          KeyedSubtree(key: widget.anchors.leftZone, child: _leftZone(s)),
          // Centred between the zones; on a frame where the zones were not measured yet the centre is
          // clipped instead of overflowing (the next frame moves extra apps into the overflow menu).
          Expanded(
            child: ClipRect(
              child: OverflowBox(
                maxWidth: double.infinity,
                child: Padding(padding: const EdgeInsets.symmetric(horizontal: TaskbarMetrics.zoneGap), child: _centerZone(s, visible)),
              ),
            ),
          ),
          KeyedSubtree(key: widget.anchors.rightZone, child: TaskbarTrayZone(state: s, onAction: widget.onAction, anchors: widget.anchors)),
        ]),
      );
    });
  }

  Widget _leftZone(PcModeHostState s) {
    final drawerOpen = s.popover == HostPopover.drawer;
    return Row(mainAxisSize: MainAxisSize.min, children: [
      KeyedSubtree(
        key: widget.anchors.drawer,
        child: PcFlatButton(
          resting: drawerOpen ? PcStyle.active : PcStyle.containerHigh,
          showsHover: !drawerOpen,
          tooltip: s.drawerHelp,
          onPressed: () => widget.onAction('toggleDrawer'),
          child: SizedBox.square(
            dimension: TaskbarMetrics.button,
            child: Center(child: PcGlyphView(PcGlyph.drawer, size: 14, color: drawerOpen ? PcStyle.onActive : PcStyle.onSurface)),
          ),
        ),
      ),
      const SizedBox(width: PcStyle.spaceSM),
      Container(
        height: TaskbarMetrics.button,
        padding: const EdgeInsets.symmetric(horizontal: PcStyle.spaceXS),
        decoration: const ShapeDecoration(color: PcStyle.containerHigh, shape: StadiumBorder()),
        child: Row(mainAxisSize: MainAxisSize.min, children: [
          KeyedSubtree(
            key: widget.anchors.overview,
            child: _NavButton(title: 'Overview', glyph: PcGlyph.overview, isActive: s.popover == HostPopover.overview, onPressed: () => widget.onAction('toggleOverview')),
          ),
          _NavButton(title: 'Home', glyph: PcGlyph.home, isActive: false, onPressed: () => widget.onAction('showDesktop')),
          _NavButton(title: 'Back', glyph: PcGlyph.back, isActive: false, onPressed: () => widget.onAction('back')),
        ]),
      ),
    ]);
  }

  Widget _centerZone(PcModeHostState s, int visible) {
    final shown = s.items.take(visible).toList();
    final overflow = s.items.skip(visible).toList();
    final layout = TileLayout.fromName(s.layout);
    return Row(mainAxisSize: MainAxisSize.min, children: [
      if (shown.isNotEmpty)
        Row(mainAxisSize: MainAxisSize.min, children: [
          for (var i = 0; i < shown.length; i++) ...[
            if (i > 0) const SizedBox(width: TaskbarMetrics.appSpacing),
            _AppButton(entry: shown[i], pinnedFull: s.pinnedFull, onAction: widget.onAction, onMenu: widget.onMenu),
          ],
        ]),
      if (overflow.isNotEmpty) ...[
        const SizedBox(width: PcStyle.spaceSM),
        Builder(builder: (ctx) {
          return PcFlatButton(
            resting: PcStyle.containerHigh,
            tooltip: overflow.length == 1 ? '1 more app' : '${overflow.length} more apps',
            onPressed: () {
              final box = ctx.findRenderObject() as RenderBox?;
              final at = box == null ? Offset.zero : box.localToGlobal(Offset(0, 0));
              widget.onMenu(at, [
                for (final e in overflow) PcMenuItem(e.isRunning ? '${e.label} ●' : e.label, action: 'activate', args: {'package': e.package}),
              ]);
            },
            child: SizedBox.square(dimension: TaskbarMetrics.button, child: Center(child: Text('…', style: PcStyle.titleSm))),
          );
        }),
      ],
      const SizedBox(width: PcStyle.spaceSM),
      Container(width: 1, height: 20, color: PcStyle.outline),
      const SizedBox(width: PcStyle.spaceSM),
      Container(
        height: TaskbarMetrics.button,
        padding: const EdgeInsets.all(PcStyle.spaceXS),
        decoration: const ShapeDecoration(color: PcStyle.containerHigh, shape: StadiumBorder()),
        child: Row(mainAxisSize: MainAxisSize.min, children: [
          for (final l in TileLayout.values) ...[
            if (l != TileLayout.split50) const SizedBox(width: PcStyle.spaceXS),
            PcFlatButton(
              resting: layout == l ? PcStyle.active : const Color(0x00000000),
              showsHover: layout != l,
              tooltip: layout == l ? '${l.title} (click again for Floating)' : l.title,
              onPressed: () => widget.onAction('selectLayout', {'layout': l.name}),
              child: SizedBox(
                width: TaskbarMetrics.layoutButton.width,
                height: TaskbarMetrics.layoutButton.height,
                child: Center(child: PcLayoutGlyph(l, color: layout == l ? PcStyle.onActive : PcStyle.onSurfaceVariant)),
              ),
            ),
          ],
        ]),
      ),
    ]);
  }
}

class _NavButton extends StatefulWidget {
  const _NavButton({required this.title, required this.glyph, required this.isActive, required this.onPressed});
  final String title;
  final PcGlyph glyph;
  final bool isActive;
  final VoidCallback onPressed;

  @override
  State<_NavButton> createState() => _NavButtonState();
}

class _NavButtonState extends State<_NavButton> {
  bool _hover = false;

  @override
  Widget build(BuildContext context) {
    final color = widget.isActive ? PcStyle.onActive : (_hover ? PcStyle.onSurface : PcStyle.onSurfaceVariant);
    return MouseRegion(
      onEnter: (_) => setState(() => _hover = true),
      onExit: (_) => setState(() => _hover = false),
      child: PcFlatButton(
        resting: widget.isActive ? PcStyle.active : const Color(0x00000000),
        showsHover: !widget.isActive,
        tooltip: widget.title,
        onPressed: widget.onPressed,
        child: SizedBox.square(dimension: TaskbarMetrics.navButton, child: Center(child: PcGlyphView(widget.glyph, color: color))),
      ),
    );
  }
}

/// A pinned or running app. Click focuses (or opens a pinned app), Alt-click closes its top
/// window, right-click offers window actions. The focused app gets the focus pill.
class _AppButton extends StatelessWidget {
  const _AppButton({required this.entry, required this.pinnedFull, required this.onAction, required this.onMenu});
  final HostAppEntry entry;
  final bool pinnedFull;
  final PcAction onAction;
  final PcMenuOpener onMenu;

  List<PcMenuItem?> _menu() {
    final running = entry.isRunning;
    final p = {'package': entry.package};
    return [
      PcMenuItem(entry.isMinimized ? 'Restore' : 'Focus', action: 'activate', args: p, enabled: running),
      PcMenuItem('Minimize', action: 'toggleMinimize', args: p, enabled: running && !entry.isMinimized),
      PcMenuItem(entry.isMaximized ? 'Restore Size' : 'Maximize', action: 'toggleMaximize', args: p, enabled: running),
      null,
      PcMenuItem('Snap Left', action: 'snap', args: {...p, 'side': 'left'}, enabled: running),
      PcMenuItem('Snap Right', action: 'snap', args: {...p, 'side': 'right'}, enabled: running),
      PcMenuItem('Monocle', action: 'monocle', args: p, enabled: running),
      null,
      if (entry.isPinned)
        PcMenuItem('Unpin', action: 'togglePin', args: p)
      else if (pinnedFull)
        const PcMenuItem('Pinned apps full', enabled: false)
      else
        PcMenuItem('Pin', action: 'togglePin', args: p),
      null,
      PcMenuItem('Close', action: 'closeTop', args: p, enabled: running),
    ];
  }

  @override
  Widget build(BuildContext context) {
    final e = entry;
    return AnimatedContainer(
      duration: PcStyle.normal,
      decoration: e.isFocused
          ? ShapeDecoration(color: PcStyle.containerHigh, shape: const StadiumBorder(side: BorderSide(color: PcStyle.outline)))
          : const ShapeDecoration(shape: StadiumBorder()),
      child: PcFlatButton(
        showsHover: !e.isFocused,
        tooltip: e.isMinimized ? '${e.label} (minimized, click to restore)' : e.label,
        onPressed: () {
          final alt = HardwareKeyboard.instance.isAltPressed;
          unawaited(Future.microtask(() => onAction(alt ? 'closeTop' : 'activate', {'package': e.package})));
        },
        onSecondary: (g) => onMenu(g, _menu()),
        child: SizedBox(
          width: TaskbarMetrics.appWidth,
          height: TaskbarMetrics.appHeight,
          child: Stack(alignment: Alignment.center, children: [
            Opacity(opacity: e.isMinimized ? 0.45 : 1, child: PcAppIcon(e.package, size: 22)),
            if (e.isRunning)
              Positioned(
                bottom: 2,
                child: Container(
                  width: 4,
                  height: 4,
                  decoration: BoxDecoration(shape: BoxShape.circle, color: e.isFocused ? PcStyle.active : PcStyle.onSurfaceVariant),
                ),
              ),
          ]),
        ),
      ),
    );
  }
}

/// The system tray: notification bell with the unread badge, route + battery pill, stacked clock
/// and the Quick Settings button.
class TaskbarTrayZone extends StatelessWidget {
  const TaskbarTrayZone({super.key, required this.state, required this.onAction, required this.anchors});
  final PcModeHostState state;
  final PcAction onAction;
  final TaskbarAnchors anchors;

  @override
  Widget build(BuildContext context) {
    final s = state;
    final notifOpen = s.popover == HostPopover.notifications;
    final qsOpen = s.popover == HostPopover.quickSettings;
    final badge = PcModeTrayText.badge(s.unreadCount);
    return Row(mainAxisSize: MainAxisSize.min, children: [
      KeyedSubtree(
        key: anchors.notifications,
        child: Stack(clipBehavior: Clip.none, children: [
          PcFlatButton(
            resting: notifOpen ? PcStyle.active : PcStyle.containerHigh,
            showsHover: !notifOpen,
            tooltip: badge == null ? 'Notifications' : 'Notifications · $badge unread',
            onPressed: () => onAction('toggleNotifications'),
            child: SizedBox.square(
              dimension: TaskbarMetrics.button,
              child: Center(child: PixelIcon('notifications', size: 16, filled: notifOpen, color: notifOpen ? PcStyle.onActive : PcStyle.onSurface)),
            ),
          ),
          if (badge != null)
            Positioned(
              right: -2,
              top: -2,
              child: IgnorePointer(
                child: Container(
                  constraints: const BoxConstraints(minWidth: 16, minHeight: 16),
                  padding: const EdgeInsets.symmetric(horizontal: PcStyle.spaceXS),
                  decoration: const ShapeDecoration(color: PcStyle.active, shape: StadiumBorder()),
                  alignment: Alignment.center,
                  child: Text(badge, style: PcStyle.labelSmTabular.copyWith(color: PcStyle.onActive)),
                ),
              ),
            ),
        ]),
      ),
      if (s.routeText != null || s.batteryPercent != null) ...[const SizedBox(width: PcStyle.spaceSM), _statusPill(s)],
      const SizedBox(width: PcStyle.spaceSM),
      const _Clock(),
      const SizedBox(width: PcStyle.spaceSM),
      KeyedSubtree(
        key: anchors.quickSettings,
        child: PcFlatButton(
          resting: qsOpen ? PcStyle.active : PcStyle.containerHigh,
          showsHover: !qsOpen,
          tooltip: 'Quick Settings',
          onPressed: () => onAction('toggleQuickSettings'),
          child: SizedBox.square(dimension: TaskbarMetrics.button, child: Center(child: PixelIcon('tune', size: 16, color: qsOpen ? PcStyle.onActive : PcStyle.onSurface))),
        ),
      ),
    ]);
  }

  Widget _statusPill(PcModeHostState s) {
    final level = s.batteryPercent;
    return Container(
      height: TaskbarMetrics.button,
      padding: const EdgeInsets.symmetric(horizontal: PcStyle.spaceMD),
      decoration: const ShapeDecoration(color: PcStyle.containerHigh, shape: StadiumBorder()),
      child: Row(mainAxisSize: MainAxisSize.min, children: [
        if (s.routeText != null) ...[
          PixelIcon(s.routeIcon ?? 'link', size: 15, filled: true, color: PcStyle.onSurface),
          const SizedBox(width: PcStyle.spaceXS),
          Text(s.routeText!, maxLines: 1, style: PcStyle.monoSm),
        ],
        if (s.routeText != null && level != null) ...[
          const SizedBox(width: PcStyle.spaceMD),
          Container(width: 1, height: 14, color: PcStyle.outline),
          const SizedBox(width: PcStyle.spaceMD),
        ],
        if (level != null)
          PcTooltip(
            message: s.batteryCharging ? 'Phone battery $level%, charging' : 'Phone battery $level%',
            child: Row(mainAxisSize: MainAxisSize.min, children: [
              PixelIcon(PcModeTrayText.batteryIconName(percent: level, charging: s.batteryCharging), size: 15, filled: true, color: PcStyle.onSurface),
              const SizedBox(width: PcStyle.spaceXS),
              Text('$level%', style: PcStyle.monoSm),
            ]),
          ),
      ]),
    );
  }
}

/// Stitch's stacked clock: the time over `EEE, M/d`, refreshed every minute (24-hour time follows
/// nothing here: Windows' format is not readable without a plugin, so it shows h:mm AM/PM).
class _Clock extends StatefulWidget {
  const _Clock();
  @override
  State<_Clock> createState() => _ClockState();
}

class _ClockState extends State<_Clock> {
  Timer? _timer;
  DateTime _now = DateTime.now();

  @override
  void initState() {
    super.initState();
    _schedule();
  }

  void _schedule() {
    final now = DateTime.now();
    _timer = Timer(Duration(seconds: 60 - now.second), () {
      if (!mounted) return;
      setState(() => _now = DateTime.now());
      _schedule();
    });
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  static const _days = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];

  @override
  Widget build(BuildContext context) {
    final h = _now.hour % 12 == 0 ? 12 : _now.hour % 12;
    final time = '$h:${_now.minute.toString().padLeft(2, '0')} ${_now.hour < 12 ? 'AM' : 'PM'}';
    final date = '${_days[_now.weekday - 1]}, ${_now.month}/${_now.day}';
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: PcStyle.spaceXS),
      child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.end, children: [
        Text(time, maxLines: 1, style: PcStyle.labelMdTabular),
        const SizedBox(height: 2),
        Text(date, maxLines: 1, style: PcStyle.labelSmTabular.copyWith(color: PcStyle.onSurfaceVariant)),
      ]),
    );
  }
}
