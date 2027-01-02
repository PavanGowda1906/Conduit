// The Ctrl+K command palette: one search field over sections, Settings sections and actions. Keyboard only:
// type to filter, Up/Down (or Tab) to move, Enter to run, Esc to close. Narrator hears the field, the number of
// results and each row with its group and shortcut. Recent commands are kept in memory for this run only.

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:material_ui/material_ui.dart' show TextField, InputDecoration, InputBorder;

import '../../core/conduit_env.dart';
import '../../core/failure_copy.dart';
import '../../design/look.dart';
import '../../shell/conduit_shell.dart';
import '../../theme/palette.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/tactile.dart';
import 'commands.dart';

/// Sets [hooks].openSearch so Ctrl+K and the `search` hotkey open the palette. Mount it below [ShellNav]
/// (inside the shell), around any part of the shell's tree.
class CommandPaletteHost extends StatefulWidget {
  const CommandPaletteHost({super.key, required this.hooks, required this.child});

  final ShellHooks hooks;
  final Widget child;

  @override
  State<CommandPaletteHost> createState() => _CommandPaletteHostState();
}

class _CommandPaletteHostState extends State<CommandPaletteHost> {
  VoidCallback? _previous;

  void _open() => CommandPalette.show(context, hooks: widget.hooks);

  @override
  void initState() {
    super.initState();
    _previous = widget.hooks.openSearch;
    widget.hooks.openSearch = _open;
  }

  @override
  void dispose() {
    if (widget.hooks.openSearch == _open) widget.hooks.openSearch = _previous;
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.child;
}

class CommandPalette extends StatefulWidget {
  const CommandPalette({super.key, required this.nav, this.hooks});

  final ShellNav nav;
  final ShellHooks? hooks;

  /// Ids of the last commands run (newest first), this run only.
  static final List<String> recent = [];
  static Route<void>? _route;

  static bool get isOpen => _route?.isActive ?? false;

  /// Opens the palette over the window. [context] must be below [ShellNav]. A second call while open does nothing.
  static Future<void> show(BuildContext context, {ShellHooks? hooks}) async {
    if (isOpen) return;
    final nav = context.getInheritedWidgetOfExactType<ShellNav>();
    assert(nav != null, 'CommandPalette.show needs a context below ShellNav');
    if (nav == null) return;
    final reduce = context.look.reduceMotion;
    final route = _route = RawDialogRoute<void>(
      barrierDismissible: true,
      barrierLabel: 'Close search',
      barrierColor: const Color(0x52000000),
      transitionDuration: Duration(milliseconds: reduce ? 90 : 160),
      pageBuilder: (_, _, _) => CommandPalette(nav: nav, hooks: hooks),
      transitionBuilder: (_, anim, _, child) {
        final curved = CurvedAnimation(parent: anim, curve: Curves.easeOutCubic);
        return FadeTransition(
          opacity: curved,
          child: reduce ? child : ScaleTransition(scale: Tween(begin: 0.97, end: 1.0).animate(curved), alignment: Alignment.topCenter, child: child),
        );
      },
    );
    await Navigator.of(context, rootNavigator: true).push(route);
  }

  @override
  State<CommandPalette> createState() => CommandPaletteState();
}

class CommandPaletteState extends State<CommandPalette> {
  final query = TextEditingController();
  late final FocusNode _field = FocusNode(debugLabel: 'Command search', onKeyEvent: _onKey);
  final _selectedKey = GlobalKey();
  int selected = 0;

  @override
  void dispose() {
    query.dispose();
    _field.dispose();
    super.dispose();
  }

  List<(CommandGroup, List<PaletteCommand>)> _groups(ConduitEnv env) =>
      searchCommands(paletteCommands(env, widget.nav, widget.hooks), query.text, recent: CommandPalette.recent);

  List<PaletteCommand> get _flat => [for (final (_, list) in _groups(context.envRead)) ...list];

  KeyEventResult _onKey(FocusNode _, KeyEvent e) {
    if (e is KeyUpEvent) return KeyEventResult.ignored;
    final k = e.logicalKey, shift = HardwareKeyboard.instance.isShiftPressed;
    if (k == LogicalKeyboardKey.escape) {
      Navigator.of(context).pop();
    } else if (k == LogicalKeyboardKey.arrowDown || (k == LogicalKeyboardKey.tab && !shift)) {
      _move(1);
    } else if (k == LogicalKeyboardKey.arrowUp || (k == LogicalKeyboardKey.tab && shift)) {
      _move(-1);
    } else if (k == LogicalKeyboardKey.pageDown || k == LogicalKeyboardKey.pageUp) {
      _move(k == LogicalKeyboardKey.pageDown ? 6 : -6, clamp: true);
    } else if (k == LogicalKeyboardKey.enter || k == LogicalKeyboardKey.numpadEnter) {
      final flat = _flat;
      if (flat.isNotEmpty) run(flat[selected.clamp(0, flat.length - 1)]);
    } else {
      return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  void _move(int by, {bool clamp = false}) {
    final n = _flat.length;
    if (n == 0) return;
    setState(() => selected = clamp ? (selected + by).clamp(0, n - 1) : (selected + by) % n);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      final c = _selectedKey.currentContext;
      if (c != null) Scrollable.ensureVisible(c, alignmentPolicy: by > 0 ? ScrollPositionAlignmentPolicy.keepVisibleAtEnd : ScrollPositionAlignmentPolicy.keepVisibleAtStart);
    });
  }

  /// Closes the palette, then runs [c] (navigation happens on the shell, not under the dialog).
  Future<void> run(PaletteCommand c) async {
    if (!c.enabled) {
      context.envRead.messages.show(AppMessage(c.disabledReason!));
      return;
    }
    CommandPalette.recent
      ..remove(c.id)
      ..insert(0, c.id);
    if (CommandPalette.recent.length > 5) CommandPalette.recent.removeLast();
    Navigator.of(context).pop();
    await c.run();
  }

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final p = context.palette;
    final look = context.look;
    final groups = _groups(env);
    final count = groups.fold<int>(0, (n, g) => n + g.$2.length);
    if (selected >= count) selected = count == 0 ? 0 : count - 1;
    var i = 0;
    final rows = <Widget>[];
    for (final (g, list) in groups) {
      rows.add(Padding(
        padding: const EdgeInsets.fromLTRB(18, 12, 18, 6),
        child: Semantics(header: true, child: Text(g.label, style: PixelType.labelMedium.copyWith(color: p.primary))),
      ));
      for (final c in list) {
        final index = i++;
        rows.add(_ResultRow(
          key: index == selected ? _selectedKey : null,
          command: c,
          group: g,
          selected: index == selected,
          onTap: () => run(c),
          onHover: () => setState(() => selected = index),
        ));
      }
    }
    final edge = (p.isDark ? const Color(0xFFFFFFFF) : const Color(0xFF000000)).withValues(alpha: look.glass ? 0.16 : 0.06);
    return Align(
      alignment: const Alignment(0, -0.62),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 24),
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 640, maxHeight: 520),
          child: Semantics(
            scopesRoute: true,
            namesRoute: true,
            explicitChildNodes: true,
            label: 'Search Conduit',
            child: Container(
              decoration: ShapeDecoration(
                // Floats over any page, so glass keeps a high fill like the pill.
                color: look.glass ? p.surfaceContainerHigh.withValues(alpha: look.glassOpacity.clamp(0.9, 1.0)) : p.surfaceContainerHigh,
                shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(28), side: BorderSide(color: edge)),
                shadows: [BoxShadow(color: Color.fromRGBO(0, 0, 0, p.isDark ? 0.45 : 0.18), blurRadius: 40, offset: const Offset(0, 16))],
              ),
              child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
                Padding(
                  padding: const EdgeInsets.fromLTRB(20, 14, 14, 14),
                  child: Row(children: [
                    PixelIcon('search', size: 22, color: p.primary),
                    const SizedBox(width: 12),
                    Expanded(
                      child: TextField(
                        controller: query,
                        focusNode: _field,
                        autofocus: true,
                        style: PixelType.titleMedium.copyWith(color: p.onSurface, fontWeight: FontWeight.w500),
                        cursorColor: p.primary,
                        decoration: InputDecoration(
                          isCollapsed: true,
                          border: InputBorder.none,
                          hintText: 'Search sections, settings and actions',
                          hintStyle: PixelType.titleMedium.copyWith(color: p.onSurfaceVariant, fontWeight: FontWeight.w500),
                          semanticCounterText: '',
                        ),
                        onChanged: (_) => setState(() => selected = 0),
                      ),
                    ),
                    _KeyCap('Esc', p: p),
                  ]),
                ),
                Container(height: 1, color: p.outlineVariant.withValues(alpha: 0.6)),
                Semantics(
                  liveRegion: true,
                  label: count == 0 ? 'No results' : '$count results',
                  child: const SizedBox.shrink(),
                ),
                if (count == 0)
                  Padding(
                    padding: const EdgeInsets.all(28),
                    child: Text('Nothing matches “${query.text}”.', textAlign: TextAlign.center, style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
                  )
                else
                  Flexible(child: ListView(shrinkWrap: true, padding: const EdgeInsets.only(bottom: 8), children: rows)),
                Container(
                  padding: const EdgeInsets.fromLTRB(20, 10, 20, 12),
                  decoration: BoxDecoration(border: Border(top: BorderSide(color: p.outlineVariant.withValues(alpha: 0.6)))),
                  child: ExcludeSemantics(
                    child: Row(children: [
                      _KeyCap('Up', p: p), const SizedBox(width: 4), _KeyCap('Down', p: p),
                      _hint(p, 'to move'),
                      _KeyCap('Enter', p: p),
                      _hint(p, 'to run'),
                      _KeyCap('Esc', p: p),
                      _hint(p, 'to close'),
                    ]),
                  ),
                ),
              ]),
            ),
          ),
        ),
      ),
    );
  }

  Widget _hint(PixelPalette p, String t) => Padding(
        padding: const EdgeInsets.only(left: 6, right: 16),
        child: Text(t, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
      );
}

class _KeyCap extends StatelessWidget {
  const _KeyCap(this.label, {required this.p});

  final String label;
  final PixelPalette p;

  @override
  Widget build(BuildContext context) => Container(
        padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
        decoration: ShapeDecoration(color: p.surfaceContainerHighest, shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(8), side: BorderSide(color: p.outlineVariant))),
        child: Text(label, style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
      );
}

class _ResultRow extends StatelessWidget {
  const _ResultRow({super.key, required this.command, required this.group, required this.selected, required this.onTap, required this.onHover});

  final PaletteCommand command;
  final CommandGroup group;
  final bool selected;
  final VoidCallback onTap;
  final VoidCallback onHover;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final c = command;
    final fg = selected ? p.onSecondaryContainer : p.onSurface;
    final label = [c.title, group.label, if (c.shortcut != null) c.shortcut!, if (!c.enabled) c.disabledReason!].join(', ');
    return MouseRegion(
      onEnter: (_) => onHover(),
      child: Semantics(
        selected: selected,
        child: PixelTactile(
          onTap: onTap,
          semanticLabel: label,
          pressedScale: 1,
          focusShape: FocusShape.rounded,
          focusRadius: 16,
          builder: (context, _, _) => Container(
            height: 50,
            margin: const EdgeInsets.symmetric(horizontal: 8),
            padding: const EdgeInsets.symmetric(horizontal: 12),
            decoration: ShapeDecoration(color: selected ? p.secondaryContainer : const Color(0x00000000), shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(16))),
            child: Row(children: [
              PixelIcon(c.icon, size: 20, filled: selected, color: selected ? p.onSecondaryContainer : p.onSurfaceVariant),
              const SizedBox(width: 14),
              Expanded(
                child: Column(mainAxisAlignment: MainAxisAlignment.center, crossAxisAlignment: CrossAxisAlignment.start, children: [
                  Text(c.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelLarge.copyWith(color: c.enabled ? fg : fg.withValues(alpha: 0.6))),
                  if (!c.enabled) Text(c.disabledReason!, maxLines: 1, style: PixelType.labelSmall.copyWith(color: selected ? p.onSecondaryContainer : p.onSurfaceVariant)),
                ]),
              ),
              if (c.shortcut != null) _KeyCap(c.shortcut!, p: p),
              if (selected) ...[const SizedBox(width: 8), PixelIcon('chevron_right', size: 18, color: p.onSecondaryContainer)],
            ]),
          ),
        ),
      ),
    );
  }
}
