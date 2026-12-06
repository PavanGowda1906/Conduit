// Port of WorkspaceView.swift: section content + floating nav, tab transition, Ctrl/Cmd+1..6.

import 'dart:io' show Platform;

import 'package:flutter/widgets.dart';
import 'package:window_manager/window_manager.dart';

import '../../app/env.dart';
import '../../shortcuts/keyboard_shortcuts.dart';
import '../../theme/motion.dart';
import '../../theme/pixel_theme.dart';
import '../screens/alerts_screen.dart';
import '../screens/apps_screen.dart';
import '../screens/files_screen.dart';
import '../screens/home_screen.dart';
import '../screens/mirror_screen.dart';
import '../screens/settings_screen.dart';
import 'nav_pill.dart';

/// Lets screens switch sections (e.g. Home "See all" -> Alerts).
class WorkspaceNav extends InheritedWidget {
  const WorkspaceNav({super.key, required this.select, required super.child});

  final ValueChanged<Section> select;

  static ValueChanged<Section> of(BuildContext context) =>
      context.getInheritedWidgetOfExactType<WorkspaceNav>()!.select;

  @override
  bool updateShouldNotify(WorkspaceNav oldWidget) => false;
}

class Workspace extends StatefulWidget {
  const Workspace({super.key, this.onStatusPillTap});

  final VoidCallback? onStatusPillTap;

  @override
  State<Workspace> createState() => _WorkspaceState();
}

class _WorkspaceState extends State<Workspace> {
  Section _selection = Section.home;
  int _direction = 1;

  final List<VoidCallback> _unregisterShortcuts = [];

  static ShortcutAction _navAction(Section s) => switch (s) {
    Section.home => ShortcutAction.showHome,
    Section.files => ShortcutAction.showFiles,
    Section.apps => ShortcutAction.showApps,
    Section.alerts => ShortcutAction.showAlerts,
    Section.mirror => ShortcutAction.showMirror,
    Section.settings => ShortcutAction.showSettings,
  };

  /// Go to <section> (Ctrl+1..6 by default; Cmd on macOS) and Open Settings, from the shortcut store.
  @override
  void initState() {
    super.initState();
    final shortcuts = AppEnv.read(context).shortcuts;
    for (final s in Section.values) {
      _unregisterShortcuts.add(shortcuts.register(_navAction(s), () => _select(s)));
    }
    _unregisterShortcuts.add(shortcuts.register(ShortcutAction.openSettings, () => _select(Section.settings)));
  }

  @override
  void dispose() {
    for (final off in _unregisterShortcuts) {
      off();
    }
    super.dispose();
  }

  String _shortcut(Section s) =>
      AppEnv.read(context).shortcuts.store.combo(_navAction(s))?.displayString ?? 'no shortcut';

  void _select(Section s) {
    if (s == _selection) return;
    setState(() {
      _direction = s.index > _selection.index ? 1 : -1;
      _selection = s;
    });
  }

  Widget _content(Section s) => switch (s) {
    Section.home => const HomeScreen(),
    Section.files => const FilesScreen(),
    Section.apps => const AppsScreen(),
    Section.alerts => const AlertsScreen(),
    Section.mirror => const MirrorScreen(),
    Section.settings => const SettingsScreen(),
  };

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final p = context.palette;
    final spring = PixelMotion.slowSpatial;
    return WorkspaceNav(
      select: _select,
      child: Focus(
        autofocus: true,
        child: ColoredBox(
          color: p.surface,
          child: Stack(
            children: [
              Positioned.fill(
                child: AnimatedSwitcher(
                  duration: spring.duration,
                  switchInCurve: spring.curve,
                  switchOutCurve: Curves.easeOut,
                  transitionBuilder: (child, anim) {
                    final incoming = child.key == ValueKey(_selection);
                    if (PixelMotion.reduceMotion) {
                      return FadeTransition(opacity: anim, child: child);
                    }
                    if (incoming) {
                      return FadeTransition(
                        opacity: anim,
                        child: AnimatedBuilder(
                          animation: anim,
                          builder: (c, w) => Transform.translate(
                            offset: Offset(
                              10.0 * _direction * (1 - anim.value),
                              0,
                            ),
                            child: w,
                          ),
                          child: child,
                        ),
                      );
                    }
                    return FadeTransition(
                      opacity: anim,
                      child: ScaleTransition(
                        scale: Tween(begin: 0.985, end: 1.0).animate(anim),
                        child: child,
                      ),
                    );
                  },
                  child: KeyedSubtree(
                    key: ValueKey(_selection),
                    child: _content(_selection),
                  ),
                ),
              ),
              // Drag area for the hidden title bar (content sits under it, like the Mac window).
              const Positioned(
                left: 0,
                right: 0,
                top: 0,
                height: 28,
                child: DragToMoveArea(child: SizedBox.expand()),
              ),
              if (Platform.isWindows || Platform.isLinux)
                const Positioned(top: 0, right: 0, child: _WindowsCaption()),
              Positioned(
                left: 0,
                right: 0,
                bottom: 18,
                child: Center(
                  // Scales down in very narrow windows instead of overflowing (min window is 960).
                  child: FittedBox(
                    fit: BoxFit.scaleDown,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        NavCapsule(
                          selection: _selection,
                          alertCount: env.notifications.alerting.length,
                          onSelect: _select,
                          shortcutLabel: _shortcut,
                        ),
                        const SizedBox(width: 10),
                        CompanionStatusPill(
                          onTap:
                              widget.onStatusPillTap ??
                              env.tunnel.toggleConnection,
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Minimize / maximize / close for the hidden Windows title bar.
class _WindowsCaption extends StatelessWidget {
  const _WindowsCaption();

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return SizedBox(
      width: 138,
      height: 32,
      child: WindowCaption(
        brightness: p.isDark ? Brightness.dark : Brightness.light,
        backgroundColor: const Color(0x00000000),
      ),
    );
  }
}
