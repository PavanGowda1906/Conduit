// Port of UI/KeyboardShortcutsSection.swift: Settings > Keyboard Shortcuts. Every bindable action by
// scope, with search, in-place recording (Esc cancels, Delete / Backspace clears, a click elsewhere
// or leaving the window cancels), clear and per-row reset, conflict warnings with one-click
// Reassign, refused system hotkeys, and Reset to Defaults. Key events are never logged or stored.

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:material_ui/material_ui.dart' show showDialog, Dialog, Material, MaterialType, TextField, InputDecoration, InputBorder;

import '../../../app/env.dart';
import '../../../shortcuts/keyboard_shortcuts.dart';
import '../../../shortcuts/shortcut_dispatcher.dart';
import '../../../shortcuts/shortcut_store.dart';
import '../../../theme/motion.dart';
import '../../../theme/palette.dart';
import '../../../theme/pixel_icon.dart';
import '../../../theme/pixel_theme.dart';
import '../../../theme/typography.dart';
import '../../pixel/buttons.dart';
import '../../pixel/surfaces.dart';
import '../../pixel/tactile.dart';

/// A recorded combo another action already uses, waiting for Reassign or Cancel.
class _PendingReassign {
  const _PendingReassign(this.action, this.combo, this.others);

  final ShortcutAction action;
  final KeyCombo combo;
  final List<ShortcutAction> others;
}

class KeyboardShortcutsSection extends StatefulWidget {
  const KeyboardShortcutsSection({super.key, this.dispatcher});

  /// Tests inject one; the app uses `AppEnv.shortcuts`.
  final ShortcutDispatcher? dispatcher;

  @override
  State<KeyboardShortcutsSection> createState() => _KeyboardShortcutsSectionState();
}

class _KeyboardShortcutsSectionState extends State<KeyboardShortcutsSection> with WidgetsBindingObserver {
  late final ShortcutDispatcher _shortcuts;
  final _query = TextEditingController();
  final _searchFocus = FocusNode(debugLabel: 'shortcut search');
  final _recorderFocus = FocusNode(debugLabel: 'shortcut recorder');
  VoidCallback? _unregisterFocusSearch;

  ShortcutAction? _recording;

  /// Modifiers held right now, shown live in the pill.
  ShortcutModifiers _held = ShortcutModifiers.none;
  _PendingReassign? _pending;
  final Map<ShortcutAction, String> _rowErrors = {};

  ShortcutStore get _store => _shortcuts.store;

  @override
  void initState() {
    super.initState();
    _shortcuts = widget.dispatcher ?? AppEnv.read(context).shortcuts;
    WidgetsBinding.instance.addObserver(this);
    _query.addListener(() => setState(() {}));
    _recorderFocus.addListener(() {
      if (!_recorderFocus.hasFocus) _cancelRecording();
    });
    _unregisterFocusSearch = _shortcuts.register(ShortcutAction.focusSearch, _searchFocus.requestFocus);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _unregisterFocusSearch?.call();
    if (_recording != null) _shortcuts.setPaused(false);
    _recording = null;
    _query.dispose();
    _searchFocus.dispose();
    _recorderFocus.dispose();
    super.dispose();
  }

  /// Leaving the window cancels recording.
  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state != AppLifecycleState.resumed) _cancelRecording();
  }

  // MARK: - Recording

  void _record(ShortcutAction action) {
    setState(() {
      _pending = null;
      _rowErrors.remove(action);
      _recording = action;
      _held = ShortcutModifiers.none;
    });
    _shortcuts.setPaused(true);
    _recorderFocus.requestFocus();
  }

  /// Ends recording (keeps any row error the caller sets afterwards).
  void _stopRecording() {
    if (_recording == null) return;
    setState(() {
      _recording = null;
      _held = ShortcutModifiers.none;
    });
    _shortcuts.setPaused(false);
    if (_recorderFocus.hasFocus) _recorderFocus.unfocus();
  }

  void _cancelRecording() {
    final action = _recording;
    if (action == null) return;
    _stopRecording();
    setState(() => _rowErrors.remove(action));
  }

  KeyEventResult _onRecorderKey(FocusNode node, KeyEvent event) {
    final action = _recording;
    if (action == null) return KeyEventResult.ignored;
    final kb = HardwareKeyboard.instance;
    final mods = ShortcutModifiers.fromPressed(
      control: kb.isControlPressed,
      alt: kb.isAltPressed,
      shift: kb.isShiftPressed,
      meta: kb.isMetaPressed,
    );
    if (mods != _held) setState(() => _held = mods);
    // Every key is swallowed while recording (Space / Enter / Tab must not reach the controls).
    if (event is! KeyDownEvent) return KeyEventResult.handled;
    final key = event.logicalKey;
    final vk = VirtualKey.fromKeys(key, event.physicalKey);
    if ((vk != null && VirtualKey.isModifierKey(vk)) || key == LogicalKeyboardKey.fn) return KeyEventResult.handled;
    if (mods.isEmpty && key == LogicalKeyboardKey.escape) {
      _cancelRecording();
    } else if (mods.isEmpty && (key == LogicalKeyboardKey.backspace || key == LogicalKeyboardKey.delete)) {
      _stopRecording();
      setState(() => _rowErrors.remove(action));
      _store.unassign(action);
    } else if (vk == null) {
      setState(() => _rowErrors[action] = ShortcutValidationError.unsupportedKey.message);
    } else {
      _onCombo(action, KeyCombo(vk, mods));
    }
    return KeyEventResult.handled;
  }

  void _onCombo(ShortcutAction action, KeyCombo combo) {
    final result = _store.assign(combo, action);
    switch (result.kind) {
      case ShortcutAssignmentKind.saved:
      case ShortcutAssignmentKind.unchanged:
        _stopRecording();
        setState(() => _rowErrors.remove(action));
      case ShortcutAssignmentKind.invalid:
        // Stays in recording mode for another try.
        setState(() => _rowErrors[action] = result.error!.message);
      case ShortcutAssignmentKind.conflict:
        _stopRecording();
        setState(() {
          _rowErrors.remove(action);
          _pending = _PendingReassign(action, combo, result.conflicts);
        });
    }
  }

  Future<void> _confirmResetAll() async {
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
            child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text('Reset all keyboard shortcuts?', style: PixelType.titleLarge.copyWith(color: p.onSurface)),
              const SizedBox(height: 8),
              Text("Every shortcut goes back to Conduit's default, and the ones you cleared are assigned again.",
                  style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
              const SizedBox(height: 20),
              Row(mainAxisAlignment: MainAxisAlignment.end, children: [
                PixelPillButton('Cancel', role: PillRole.tonal, onPressed: () => Navigator.of(ctx).pop(false)),
                const SizedBox(width: 10),
                PixelPillButton('Reset', icon: 'restart_alt', role: PillRole.destructive,
                    onPressed: () => Navigator.of(ctx).pop(true)),
              ]),
            ]),
          ),
        ),
      ),
    );
    if (ok != true || !mounted) return;
    _stopRecording();
    setState(() {
      _pending = null;
      _rowErrors.clear();
    });
    _store.resetAll();
  }

  // MARK: - Build

  static String _names(List<ShortcutAction> actions, {bool withScope = false}) =>
      actions.map((a) => withScope ? '${a.title} (${a.scope.title})' : a.title).join(', ');

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: _shortcuts,
      builder: (context, _) {
        final p = context.palette;
        final query = _query.text;
        final bindings = _store.bindings;
        final conflicts = ShortcutConflictChecker.allConflicts(bindings);
        final unavailable = _shortcuts.unavailable;
        final groups = [
          for (final scope in ShortcutScope.values)
            (scope, ShortcutAction.inScope(scope).where((a) => a.matches(query, bindings[a])).toList()),
        ];
        final children = <Widget>[
          Padding(
            padding: const EdgeInsets.only(left: 4),
            child: Row(children: [
              Text('KEYBOARD SHORTCUTS', style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
              const Spacer(),
              PixelPillButton('Reset to Defaults', icon: 'restart_alt', role: PillRole.tonal, height: 32,
                  enabled: _store.hasCustomizations, onPressed: _confirmResetAll),
            ]),
          ),
          _searchField(p),
          for (final (scope, actions) in groups)
            if (actions.isNotEmpty) ...[
              _scopeHeader(p, scope),
              PixelSegmentedGroup(children: [
                for (var i = 0; i < actions.length; i++)
                  _row(p, actions[i],
                      combo: bindings[actions[i]],
                      conflicts: conflicts[actions[i]] ?? const [],
                      unavailable: unavailable.contains(actions[i]),
                      position: SegmentPosition.of(i, actions.length)),
              ]),
            ],
          if (groups.every((g) => g.$2.isEmpty))
            PixelGroupRow(
              position: SegmentPosition.single,
              child: Row(children: [
                const PixelCircularBadge('search'),
                const SizedBox(width: 14),
                Expanded(
                  child: Text('No shortcuts match “$query”', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
                ),
              ]),
            ),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 4),
            child: Text(
              'Click a shortcut (or focus it and press Space) to record a new one. Esc cancels, Delete clears it. '
              'Mirror Mode and PC Mode shortcuts only work while their window is in front, so they can reuse keys '
              'other apps need.',
              style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant),
            ),
          ),
        ];
        return Focus(
          focusNode: _recorderFocus,
          onKeyEvent: _onRecorderKey,
          skipTraversal: true,
          child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
            for (var i = 0; i < children.length; i++) ...[if (i > 0) const SizedBox(height: 10), children[i]],
          ]),
        );
      },
    );
  }

  Widget _searchField(PixelPalette p) {
    return Container(
      height: 44,
      padding: const EdgeInsets.symmetric(horizontal: 16),
      decoration: ShapeDecoration(color: p.surfaceContainerHigh, shape: const StadiumBorder()),
      child: Row(children: [
        PixelIcon('search', size: 19, color: p.onSurfaceVariant),
        const SizedBox(width: 10),
        Expanded(
          child: Material(
            type: MaterialType.transparency,
            child: TextField(
              controller: _query,
              focusNode: _searchFocus,
              style: PixelType.bodyMedium.copyWith(color: p.onSurface),
              cursorColor: p.primary,
              decoration: InputDecoration(
                isCollapsed: true,
                border: InputBorder.none,
                hintText: 'Search shortcuts, actions or keys…',
                hintStyle: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant),
              ),
            ),
          ),
        ),
        if (_query.text.isNotEmpty) ...[
          const SizedBox(width: 10),
          PixelIconCircle(
            'close',
            size: 24,
            iconSize: 16,
            color: const Color(0x00000000),
            hoverColor: const Color(0x00000000),
            iconColor: p.onSurfaceVariant,
            tooltip: 'Clear search',
            onPressed: _query.clear,
          ),
        ],
      ]),
    );
  }

  Widget _scopeHeader(PixelPalette p, ShortcutScope scope) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(4, 8, 4, 0),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Text(scope.title, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
        const SizedBox(height: 2),
        Text(scope.subtitle, style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
      ]),
    );
  }

  // MARK: - Rows

  Widget _row(
    PixelPalette p,
    ShortcutAction action, {
    required KeyCombo? combo,
    required List<ShortcutAction> conflicts,
    required bool unavailable,
    required SegmentPosition position,
  }) {
    final isRecording = _recording == action;
    final pendingHere = _pending?.action == action ? _pending : null;
    final status = _statusLine(action, combo, conflicts, unavailable, isRecording);
    final trailing = <Widget>[
      if (conflicts.isNotEmpty && combo != null && pendingHere == null && !isRecording)
        PixelPillButton('Reassign', role: PillRole.surface, height: 30, onPressed: () => _store.reassign(combo, action)),
      if (_store.isCustomized(action) && !isRecording)
        _iconButton(p, 'restart_alt', 'Restore default (${ShortcutDefaults.combo(action)?.displayString ?? 'Unassigned'})', () {
          setState(() {
            _rowErrors.remove(action);
            if (_pending?.action == action) _pending = null;
          });
          _store.reset(action);
        }),
      if (combo != null && !isRecording)
        _iconButton(p, 'close', 'Clear shortcut', () {
          setState(() => _rowErrors.remove(action));
          _store.unassign(action);
        }),
      _shortcutPill(p, action, combo, isRecording, conflicts.isNotEmpty || unavailable),
    ];
    return PixelGroupRow(
      position: position,
      padding: const EdgeInsets.fromLTRB(16, 10, 14, 10),
      child: AnimatedSize(
        duration: PixelMotion.fastSpatial.duration,
        curve: PixelMotion.fastSpatial.curve,
        alignment: Alignment.topCenter,
        child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          Row(children: [
            PixelCircularBadge(action.icon, highlighted: combo != null),
            const SizedBox(width: 14),
            Expanded(
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Text(action.title, style: PixelType.titleMedium.copyWith(color: p.onSurface)),
                if (status != null) ...[
                  const SizedBox(height: 2),
                  Text(status.$1, style: PixelType.labelMedium.copyWith(color: status.$2 ? p.error : p.onSurfaceVariant)),
                ],
              ]),
            ),
            const SizedBox(width: 8),
            for (var i = 0; i < trailing.length; i++) ...[if (i > 0) const SizedBox(width: 14), trailing[i]],
          ]),
          if (pendingHere != null) ...[const SizedBox(height: 10), _reassignCard(p, pendingHere)],
        ]),
      ),
    );
  }

  /// (text, isWarning)
  (String, bool)? _statusLine(
      ShortcutAction action, KeyCombo? combo, List<ShortcutAction> conflicts, bool unavailable, bool isRecording) {
    final error = _rowErrors[action];
    if (error != null) return (error, true);
    if (isRecording) return ('Press the new shortcut · Esc cancels · Delete clears', false);
    if (conflicts.isNotEmpty && combo != null) return ('${combo.displayString} is also assigned to ${_names(conflicts)}', true);
    if (unavailable && combo != null) {
      return ('Windows or another app already uses ${combo.displayString}; pick another', true);
    }
    return null;
  }

  Widget _shortcutPill(PixelPalette p, ShortcutAction action, KeyCombo? combo, bool isRecording, bool isWarning) {
    final style = KeyStyle.current;
    final label = isRecording
        ? (_held.isEmpty ? 'Recording…' : '${_held.prefix(style)}…')
        : (combo?.displayString ?? 'Unassigned');
    final fg = isRecording
        ? p.onPrimaryContainer
        : combo == null
            ? p.onSurfaceVariant
            : (isWarning ? p.error : p.onSurface);
    final textStyle = combo == null && !isRecording ? PixelType.labelMedium : PixelType.numeric(13, weight: 600);
    Widget pill = PixelTactile(
      pressedScale: 0.96,
      semanticLabel: '${action.title} shortcut: ${combo?.displayString ?? 'Unassigned'}',
      onTap: () {
        if (isRecording) {
          _cancelRecording();
        } else {
          _record(action);
        }
      },
      builder: (context, hovered, _) => AnimatedFill(
        color: isRecording ? p.primaryContainer : p.surfaceContainerLow,
        shape: const StadiumBorder(),
        padding: const EdgeInsets.symmetric(horizontal: 14),
        child: ConstrainedBox(
          constraints: const BoxConstraints(minWidth: 112 - 28),
          child: SizedBox(
            height: 34,
            child: Row(mainAxisSize: MainAxisSize.min, mainAxisAlignment: MainAxisAlignment.center, children: [
              if (isRecording) ...[
                PixelIcon('keyboard', size: 15, filled: true, color: fg),
                const SizedBox(width: 6),
              ],
              Text(label, maxLines: 1, softWrap: false, style: textStyle.copyWith(color: fg)),
            ]),
          ),
        ),
      ),
    );
    if (isRecording) {
      // A click anywhere else ends recording.
      pill = TapRegion(onTapOutside: (_) => _cancelRecording(), child: pill);
    }
    return pill;
  }

  Widget _reassignCard(PixelPalette p, _PendingReassign pending) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
      decoration: ShapeDecoration(color: p.errorContainer, shape: squircle(18)),
      child: Row(children: [
        PixelIcon('warning', size: 18, filled: true, color: p.onErrorContainer),
        const SizedBox(width: 12),
        Expanded(
          child: Text(
            '${pending.combo.displayString} is already used by ${_names(pending.others, withScope: true)}.',
            style: PixelType.bodyMedium.copyWith(color: p.onErrorContainer),
          ),
        ),
        const SizedBox(width: 8),
        PixelPillButton('Cancel', role: PillRole.surface, height: 32, onPressed: () => setState(() => _pending = null)),
        const SizedBox(width: 12),
        PixelPillButton('Reassign', icon: 'swap_vert', role: PillRole.primary, height: 32, onPressed: () {
          _store.reassign(pending.combo, pending.action);
          setState(() => _pending = null);
        }),
      ]),
    );
  }

  Widget _iconButton(PixelPalette p, String icon, String help, VoidCallback onPressed) {
    return PixelIconCircle(
      icon,
      size: 30,
      iconSize: 16,
      weight: IconWeight.regular,
      color: p.surfaceContainerLow,
      hoverColor: p.surfaceContainerHighest,
      iconColor: p.onSurfaceVariant,
      tooltip: help,
      onPressed: onPressed,
    );
  }
}
