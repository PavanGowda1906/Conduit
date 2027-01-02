// The Windows workspace: custom title bar over the real Win32 frame, the selected section, the floating pill
// (Home, Files, Apps, Alerts, Mirror & Camera, Activity, then Settings), the connection status pill and the
// message line. Keyboard: Ctrl+1..6 sections, Ctrl+, Settings, Ctrl+K search (B7), Tab through everything.
// Shell events from the host (tray, hotkeys, jump list, second launch, conduit:// links) navigate here.

import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../bridge/conduit_api.dart';
import '../core/conduit_env.dart';
import '../core/failure_copy.dart';
import '../core/session_copy.dart';
import '../design/look.dart';
import '../features/activity/activity_page.dart';
import '../features/alerts/alerts_page.dart';
import '../features/alerts/overlay_presenter.dart';
import '../features/apps/apps_page.dart';
import '../features/files/files_page.dart';
import '../features/home/home_page.dart';
import '../features/mirror/mirror_page.dart';
import '../features/phones/usb_offer_listener.dart';
import '../features/search/command_palette.dart';
import '../features/settings/sections/shortcuts_section.dart';
import '../features/settings/settings_page.dart';
import '../theme/motion.dart';
import '../theme/pixel_icon.dart';
import '../theme/pixel_theme.dart';
import '../theme/typography.dart';
import '../ui/pixel/tactile.dart';
import 'sections.dart';
import 'window_controls.dart';

/// Lets any page switch sections or open a settings section.
class ShellNav extends InheritedWidget {
  const ShellNav({super.key, required this.go, required this.openSettings, required super.child});

  final ValueChanged<ShellSection> go;
  final ValueChanged<SettingsSectionId> openSettings;

  static ShellNav of(BuildContext context) => context.getInheritedWidgetOfExactType<ShellNav>()!;

  @override
  bool updateShouldNotify(ShellNav oldWidget) => false;
}

/// Hooks later prompts fill in (search palette B7, Send to phone B2/B8). Kept here so the shell stays the
/// single place that reacts to host events.
class ShellHooks {
  ShellHooks({this.openSearch, this.sendToPhone, this.startMirror});

  VoidCallback? openSearch;
  VoidCallback? sendToPhone;
  VoidCallback? startMirror;
}

class ConduitShell extends StatefulWidget {
  const ConduitShell({super.key, this.controls = const NoWindowControls(), this.initial = ShellSection.home, this.hooks, this.copyOtp, this.otpCopy = true});

  final WindowControls controls;
  final ShellSection initial;
  final ShellHooks? hooks;

  /// Copies an alert's one-time code; defaults to the host's private clipboard (api.copyAlertOtp).
  final OtpCopier? copyOtp;

  /// False leaves "Copy code" out (tests of the no-private-clipboard state).
  final bool otpCopy;

  @override
  State<ConduitShell> createState() => ConduitShellState();
}

class ConduitShellState extends State<ConduitShell> {
  late ShellSection section = widget.initial;
  int _direction = 1;
  final _settingsKey = GlobalKey<SettingsPageState>();
  StreamSubscription<ShellEvent>? _events;
  late final ShellHooks hooks = widget.hooks ?? ShellHooks();
  late final ConduitEnv _env;

  @override
  void initState() {
    super.initState();
    final env = _env = context.envRead;
    _events = env.api.shellEvents.listen(handleShellEvent);
    env.session.addListener(_configureShell);
    env.settings.addListener(_configureShell);
    _configureShell();
  }

  @override
  void dispose() {
    final env = _env;
    env.session.removeListener(_configureShell);
    env.settings.removeListener(_configureShell);
    _events?.cancel();
    super.dispose();
  }

  void go(ShellSection s) {
    if (s == section) return;
    setState(() {
      _direction = s.index > section.index ? 1 : -1;
      section = s;
    });
  }

  void openSettings(SettingsSectionId id) {
    go(ShellSection.settings);
    WidgetsBinding.instance.addPostFrameCallback((_) => _settingsKey.currentState?.open(id));
  }

  void _show() => unawaited(widget.controls.show());

  /// Tray menu, hotkeys, jump list tasks, a second launch and conduit:// links all land here. The window may be hidden.
  void handleShellEvent(ShellEvent e) {
    switch (e) {
      case TrayCommandEvent(:final commandId) || JumpListEvent(taskId: final commandId) || HotkeyEvent(actionId: final commandId):
        _runCommand(commandId);
      case DeepLinkEvent(:final uri):
        // Untrusted: only known routes, never files or programs.
        if (uri.scheme == 'conduit' && uri.host == 'open' && uri.pathSegments.length == 1) {
          final s = ShellSection.byId(uri.pathSegments.single);
          if (s != null) {
            go(s);
            _show();
          }
        }
      case SecondInstanceEvent(:final args):
        _show();
        for (final a in args) {
          if (a.startsWith('--open=')) {
            final s = ShellSection.byId(a.substring(7));
            if (s != null) go(s);
          }
        }
      case TrayClickedEvent(:final button):
        if (button == TrayButton.left) _show();
    }
  }

  void _runCommand(String id) {
    if (id == 'quit') return unawaited(widget.controls.quit());
    // Everything else but these opens something.
    if (id != 'connect' && id != 'disconnect') _show();
    if (id.startsWith('open.')) {
      final s = ShellSection.byId(id.substring(5));
      if (s != null) return go(s);
    }
    switch (id) {
      case 'search':
        hooks.openSearch?.call();
      case 'sendToPhone':
        hooks.sendToPhone?.call();
      case 'mirror.start':
        go(ShellSection.mirror);
        hooks.startMirror?.call();
      case 'connect':
        context.envRead.messages.run(context.envRead.api.connect);
      case 'disconnect':
        context.envRead.messages.run(context.envRead.api.disconnect);
    }
  }

  /// Sends the tray menu, the icon state and the shell preferences to the host (A4 renders them).
  void _configureShell() {
    final env = _env;
    final s = env.currentSettings.shell;
    final copy = sessionCopy(env.currentSession, paired: env.phones.value?.phones.isNotEmpty ?? true);
    final icon = switch (copy.tone) {
      SessionTone.good => OverlayIconState.connected,
      SessionTone.working => OverlayIconState.searching,
      SessionTone.warning => OverlayIconState.problem,
      SessionTone.off => OverlayIconState.none,
    };
    final config = ShellConfig(
      // The user's chords, or the defaults when none were edited yet.
      hotkeys: effectiveHotkeys(s.hotkeys),
      trayMenu: const [
        TrayMenuItem(id: 'open.home', label: 'Open Conduit'),
        TrayMenuItem(id: 'mirror.start', label: 'Mirror phone'),
        TrayMenuItem(id: 'sendToPhone', label: 'Send to phone…'),
        TrayMenuItem(id: 'open.settings', label: 'Settings'),
        TrayMenuItem(id: 'quit', label: 'Quit Conduit'),
      ],
      startMinimized: s.startMinimized,
      startOnLogin: s.startOnLogin,
      closeToTray: s.closeToTray,
      jumpListTasks: const [
        JumpListTask(id: 'open.home', label: 'Open Conduit'),
        JumpListTask(id: 'mirror.start', label: 'Mirror phone'),
        JumpListTask(id: 'sendToPhone', label: 'Send file to phone'),
        JumpListTask(id: 'open.settings', label: 'Settings'),
      ],
      overlayIconState: icon,
      // State words only, never phone content.
      systrayTooltip: 'Conduit: ${copy.title}',
    );
    unawaited(env.api.configureShell(config).catchError((Object _) {}));
  }

  Widget _page(ShellSection s) => switch (s) {
    ShellSection.home => const HomePage(),
    ShellSection.files => const FilesPage(),
    ShellSection.apps => const AppsPage(),
    ShellSection.alerts => const AlertsPage(),
    ShellSection.mirror => const MirrorPage(),
    ShellSection.activity => const ActivityPage(),
    ShellSection.settings => SettingsPage(key: _settingsKey),
  };

  static const _digits = [
    LogicalKeyboardKey.digit1, LogicalKeyboardKey.digit2, LogicalKeyboardKey.digit3, //
    LogicalKeyboardKey.digit4, LogicalKeyboardKey.digit5, LogicalKeyboardKey.digit6,
  ];

  Map<ShortcutActivator, VoidCallback> get _bindings => {
    for (final s in ShellSection.pill) SingleActivator(_digits[s.shortcutNumber! - 1], control: true): () => go(s),
    const SingleActivator(LogicalKeyboardKey.comma, control: true): () => go(ShellSection.settings),
    const SingleActivator(LogicalKeyboardKey.keyK, control: true): () => hooks.openSearch?.call(),
  };

  @override
  Widget build(BuildContext context) {
    final look = context.look;
    final reduce = look.reduceMotion || PixelMotion.reduceMotion;
    final spring = PixelMotion.slowSpatial;
    return ShellNav(
      go: go,
      openSettings: openSettings,
      // Ctrl+K opens the command palette (it fills hooks.openSearch).
      child: CommandPaletteHost(
        hooks: hooks,
        child: CallbackShortcuts(
          bindings: _bindings,
          child: FocusTraversalGroup(
            child: Focus(
              autofocus: true,
              child: LookBackdrop(
                // Zero-click USB pairing offers (never auto-accepted) show over everything below the backdrop.
                child: UsbOfferListener(
                  child: Column(
                    children: [
                      TitleBar(controls: widget.controls),
                      Expanded(
                        // Live alerts and calls become in-app overlays here (never Windows toasts with content).
                        child: AlertOverlayHost(
                          onOpenAlerts: () {
                            go(ShellSection.alerts);
                            _show();
                          },
                          copyOtp: widget.otpCopy ? (widget.copyOtp ?? (id, _) => _env.api.copyAlertOtp(id)) : null,
                          child: Stack(
                            children: [
                              Positioned.fill(
                                child: AnimatedSwitcher(
                                  duration: reduce ? const Duration(milliseconds: 120) : spring.duration,
                                  switchInCurve: spring.curve,
                                  transitionBuilder: (child, anim) {
                                    if (reduce) return FadeTransition(opacity: anim, child: child);
                                    final incoming = child.key == ValueKey(section);
                                    final dx = (incoming ? 0.04 : -0.04) * _direction;
                                    return FadeTransition(
                                      opacity: anim,
                                      child: SlideTransition(
                                        position: Tween(begin: Offset(dx, 0), end: Offset.zero).animate(anim),
                                        child: child,
                                      ),
                                    );
                                  },
                                  child: KeyedSubtree(key: ValueKey(section), child: _page(section)),
                                ),
                              ),
                              Positioned(
                                left: 0,
                                right: 0,
                                bottom: 20,
                                child: Center(
                                  child: NavPill(selected: section, onSelect: go),
                                ),
                              ),
                              const Positioned(left: 0, right: 0, bottom: 92, child: Center(child: MessageBar())),
                            ],
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Drag area, the app name, the connection status and the window buttons. The native frame keeps Aero Snap
/// and resize; double-click maximizes like any Windows caption.
class TitleBar extends StatelessWidget {
  const TitleBar({super.key, required this.controls});

  final WindowControls controls;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return SizedBox(
      height: 44,
      child: Row(
        children: [
          Expanded(
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onPanStart: (_) => controls.startDragging(),
              onDoubleTap: controls.toggleMaximize,
              child: Padding(
                padding: const EdgeInsets.only(left: 18),
                child: Row(
                  children: [
                    PixelIcon('hub', size: 18, color: p.primary),
                    const SizedBox(width: 10),
                    Text('Conduit', style: PixelType.labelLarge.copyWith(color: p.onSurface)),
                    const SizedBox(width: 16),
                    const StatusPill(),
                  ],
                ),
              ),
            ),
          ),
          _CaptionButton(icon: 'minimize', label: 'Minimize', onTap: controls.minimize),
          _CaptionButton(icon: 'crop_square', label: 'Maximize', onTap: controls.toggleMaximize),
          _CaptionButton(icon: 'close', label: 'Close', onTap: controls.close, danger: true),
        ],
      ),
    );
  }
}

class _CaptionButton extends StatelessWidget {
  const _CaptionButton({required this.icon, required this.label, required this.onTap, this.danger = false});

  final String icon;
  final String label;
  final VoidCallback onTap;
  final bool danger;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return PixelTactile(
      onTap: onTap,
      semanticLabel: label,
      tooltip: label,
      pressedScale: 1,
      focusShape: FocusShape.rounded,
      builder: (context, hovered, _) => Container(
        width: 46,
        height: 44,
        color: hovered ? (danger ? const Color(0xFFC42B1C) : p.surfaceContainerHigh) : const Color(0x00000000),
        child: Center(child: PixelIcon(icon, size: 16, color: hovered && danger ? const Color(0xFFFFFFFF) : p.onSurfaceVariant)),
      ),
    );
  }
}

/// The connection state in words, an icon and a colour (never colour alone).
class StatusPill extends StatelessWidget {
  const StatusPill({super.key});

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final p = context.palette;
    return ListenableBuilder(
      listenable: Listenable.merge([env.session, env.phones]),
      builder: (context, _) {
        final copy = sessionCopy(env.session.value, paired: env.phones.value?.phones.isNotEmpty ?? true);
        final color = switch (copy.tone) {
          SessionTone.good => p.primary,
          SessionTone.working => p.onSurfaceVariant,
          SessionTone.warning => p.error,
          SessionTone.off => p.outline,
        };
        return Semantics(
          liveRegion: true,
          label: 'Connection: ${copy.title}',
          excludeSemantics: true,
          child: Container(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
            decoration: surfaceDecoration(context, base: p.surfaceContainerHigh, radius: 14),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                PixelIcon(copy.icon, size: 14, color: color),
                const SizedBox(width: 6),
                Text(copy.title, style: PixelType.labelMedium.copyWith(color: p.onSurface)),
              ],
            ),
          ),
        );
      },
    );
  }
}

/// The floating pill: six sections, then Settings. Alerts carries the unread count.
class NavPill extends StatelessWidget {
  const NavPill({super.key, required this.selected, required this.onSelect});

  final ShellSection selected;
  final ValueChanged<ShellSection> onSelect;

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final p = context.palette;
    final glass = context.look.glass;
    return ListenableBuilder(
      listenable: env.alerts,
      builder: (context, _) {
        final unread = env.unreadAlerts;
        Widget item(ShellSection s) => _PillItem(section: s, selected: s == selected, badge: s == ShellSection.alerts ? unread : 0, onTap: () => onSelect(s));
        return Container(
          padding: const EdgeInsets.all(6),
          decoration: ShapeDecoration(
            // The pill floats over scrolling content, so even Clear glass keeps it readable.
            color: glass ? p.surfaceContainerHigh.withValues(alpha: context.look.glassOpacity.clamp(0.82, 1.0)) : p.surfaceContainerHigh,
            shape: StadiumBorder(
              side: BorderSide(color: p.outlineVariant.withValues(alpha: glass ? 0.5 : 0.28)),
            ),
            shadows: [BoxShadow(color: Color.fromRGBO(0, 0, 0, p.isDark ? 0.36 : 0.14), blurRadius: 16, offset: const Offset(0, 6))],
          ),
          child: Semantics(
            container: true,
            label: 'Sections',
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                for (final s in ShellSection.pill) item(s),
                Container(width: 1, height: 28, margin: const EdgeInsets.symmetric(horizontal: 6), color: p.outlineVariant),
                item(ShellSection.settings),
              ],
            ),
          ),
        );
      },
    );
  }
}

class _PillItem extends StatelessWidget {
  const _PillItem({required this.section, required this.selected, required this.badge, required this.onTap});

  final ShellSection section;
  final bool selected;
  final int badge;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final n = section.shortcutNumber;
    final label = badge > 0 ? '${section.label}, $badge unread' : section.label;
    return Semantics(
      selected: selected,
      button: true,
      child: PixelTactile(
        onTap: onTap,
        semanticLabel: label,
        tooltip: n == null ? '${section.label} (Ctrl+,)' : '${section.label} (Ctrl+$n)',
        builder: (context, hovered, _) => AnimatedContainer(
          duration: PixelMotion.fastSpatial.duration,
          curve: PixelMotion.fastSpatial.curve,
          height: 44,
          padding: EdgeInsets.symmetric(horizontal: selected ? 16 : 12),
          decoration: ShapeDecoration(
            color: selected ? p.secondaryContainer : (hovered ? p.surfaceContainerHighest : const Color(0x00000000)),
            shape: const StadiumBorder(),
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Stack(
                clipBehavior: Clip.none,
                children: [
                  PixelIcon(section.icon, size: 22, filled: selected, color: selected ? p.onSecondaryContainer : p.onSurfaceVariant),
                  if (badge > 0)
                    Positioned(
                      right: -8,
                      top: -6,
                      child: Container(
                        padding: const EdgeInsets.symmetric(horizontal: 5, vertical: 1),
                        decoration: ShapeDecoration(color: p.error, shape: const StadiumBorder()),
                        child: Text(badge > 99 ? '99+' : '$badge', style: PixelType.labelSmall.copyWith(color: p.surface, fontSize: 10)),
                      ),
                    ),
                ],
              ),
              if (selected) ...[const SizedBox(width: 8), Text(section.label, style: PixelType.labelLarge.copyWith(color: p.onSecondaryContainer))],
            ],
          ),
        ),
      ),
    );
  }
}

/// The result of the last action (never phone content), announced to Narrator.
class MessageBar extends StatelessWidget {
  const MessageBar({super.key});

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final p = context.palette;
    return ListenableBuilder(
      listenable: env.messages,
      builder: (context, _) {
        final m = env.messages.current;
        if (m == null) return const SizedBox.shrink();
        final (icon, color) = switch (m.tone) {
          MessageTone.success => ('check_circle', p.primary),
          MessageTone.error => ('error', p.error),
          MessageTone.warning => ('warning', p.error),
          MessageTone.info => ('info', p.onSurfaceVariant),
        };
        return Semantics(
          liveRegion: true,
          label: m.hint == null || m.hint!.isEmpty ? m.text : '${m.text}. ${m.hint}',
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 560),
            child: Container(
              padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
              decoration: surfaceDecoration(context, base: p.surfaceContainerHighest, radius: 18),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  PixelIcon(icon, size: 18, color: color),
                  const SizedBox(width: 10),
                  Flexible(
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(m.text, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
                        if (m.hint != null && m.hint!.isNotEmpty) Text(m.hint!, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
                      ],
                    ),
                  ),
                  const SizedBox(width: 8),
                  PixelTactile(
                    onTap: env.messages.clear,
                    semanticLabel: 'Dismiss',
                    builder: (context, _, _) => PixelIcon('close', size: 16, color: p.onSurfaceVariant),
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}
