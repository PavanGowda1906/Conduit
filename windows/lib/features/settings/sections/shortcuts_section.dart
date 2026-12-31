// Settings > Keyboard shortcuts: the global hotkeys the host registers (AppSettings.shell.hotkeys, sent with
// configureShell). Record a chord, see conflicts between actions, refuse chords Windows keeps for itself,
// and show honestly which chords the host could not register (ShellInfo.failedHotkeys).
//
// Defaults use Ctrl+Alt+Shift: these chords work in every app while Conduit runs, and Ctrl+Alt alone is AltGr
// on many keyboard layouts (AltGr+M types µ in German, AltGr+2..5 types ~ # { [ in French), which a global
// hotkey would swallow everywhere.

import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../../bridge/conduit_api.dart';
import '../../../core/conduit_env.dart';
import '../../../shell/sections.dart';
import '../../../shortcuts/keyboard_shortcuts.dart';
import '../../../theme/pixel_icon.dart';
import '../../../theme/pixel_theme.dart';
import '../../../theme/typography.dart';
import '../../../ui/pixel/buttons.dart';
import '../../../ui/pixel/controls.dart';
import '../../../ui/pixel/tactile.dart';
import '../settings_widgets.dart';

/// One action the host can bind to a global hotkey. Ids are the ShellEvent HotkeyEvent ids.
class HotkeyAction {
  const HotkeyAction(this.id, this.title, this.icon, this.defaultChord);

  final String id;
  final String title;
  final String icon;
  final String defaultChord;
}

final List<HotkeyAction> hotkeyActions = List.unmodifiable([
  const HotkeyAction('open.home', 'Open Conduit', 'hub', 'Ctrl+Alt+Shift+C'),
  const HotkeyAction('mirror.start', 'Mirror phone', 'screen_share', 'Ctrl+Alt+Shift+M'),
  const HotkeyAction('sendToPhone', 'Send to phone', 'send', 'Ctrl+Alt+Shift+P'),
  const HotkeyAction('search', 'Search Conduit', 'search', 'Ctrl+Alt+Shift+K'),
  for (final s in ShellSection.values)
    if (s != ShellSection.home) HotkeyAction('open.${s.id}', 'Open ${s.label}', s.icon, 'Ctrl+Alt+Shift+${s.shortcutNumber ?? ','}'),
]);

HotkeyAction? hotkeyActionById(String id) {
  for (final a in hotkeyActions) {
    if (a.id == id) return a;
  }
  return null;
}

List<HotkeyBinding> get defaultHotkeys => [for (final a in hotkeyActions) HotkeyBinding(actionId: a.id, chord: a.defaultChord)];

/// The bindings in force: the saved one for each known action, else its default; unknown saved ids are kept.
/// An empty list (never edited) means the defaults. The shell should send this list with configureShell.
List<HotkeyBinding> effectiveHotkeys(List<HotkeyBinding> saved) {
  final byId = {for (final b in saved) b.actionId: b};
  return [
    for (final a in hotkeyActions) byId[a.id] ?? HotkeyBinding(actionId: a.id, chord: a.defaultChord),
    for (final b in saved)
      if (hotkeyActionById(b.actionId) == null) b,
  ];
}

const _modifierNames = {
  'ctrl': ShortcutModifiers.ctrl, 'control': ShortcutModifiers.ctrl, 'ctl': ShortcutModifiers.ctrl, //
  'alt': ShortcutModifiers.alt, 'option': ShortcutModifiers.alt, 'altgr': ShortcutModifiers.ctrlAlt,
  'shift': ShortcutModifiers.shift,
  'win': ShortcutModifiers.win, 'windows': ShortcutModifiers.win, 'meta': ShortcutModifiers.win, 'super': ShortcutModifiers.win, 'cmd': ShortcutModifiers.win,
};

final Map<String, int> _keyNames = () {
  final m = <String, int>{};
  for (var vk = 1; vk <= VirtualKey.maxKeyCode; vk++) {
    if (VirtualKey.isSupported(vk)) m[VirtualKey.name(vk).toLowerCase()] = vk;
  }
  return m
    ..addAll({
      'escape': VirtualKey.escape, 'del': VirtualKey.delete, 'return': VirtualKey.enter, 'ins': VirtualKey.insert, //
      'pageup': VirtualKey.pageUp, 'pagedown': VirtualKey.pageDown, 'comma': VirtualKey.comma, 'spacebar': VirtualKey.space,
      'arrowleft': VirtualKey.left, 'arrowright': VirtualKey.right, 'arrowup': VirtualKey.up, 'arrowdown': VirtualKey.down,
    });
}();

/// Parses "ctrl + alt + m", "Alt+Control+M" or "Win+Shift+F5". null when there is no key, two keys, or an unknown name.
KeyCombo? parseChord(String raw) {
  var text = raw.trim();
  if (text.isEmpty) return null;
  // A trailing "+" is the plus key ("Ctrl++").
  final plusKey = text.endsWith('++');
  if (plusKey) text = text.substring(0, text.length - 2);
  var mods = ShortcutModifiers.none;
  int? key = plusKey ? 0xBB : null;
  for (final part in text.split('+').map((s) => s.trim().toLowerCase()).where((s) => s.isNotEmpty)) {
    final m = _modifierNames[part];
    if (m != null) {
      mods = mods | m;
      continue;
    }
    final vk = _keyNames[part] ?? _keyNames[part.replaceAll(' ', '')];
    if (vk == null || key != null) return null;
    key = vk;
  }
  return key == null ? null : KeyCombo(key, mods);
}

/// The contract's form of [raw] ("Ctrl+Alt+M": Win, Ctrl, Alt, Shift, then the key), or null when invalid.
String? normalizeChord(String raw) => parseChord(raw)?.display(KeyStyle.windows);

/// The chord of a key press while recording, or null for a lone modifier or an unknown key.
KeyCombo? chordFromKeyEvent(KeyEvent e, {HardwareKeyboard? keyboard}) {
  final vk = VirtualKey.fromKeys(e.logicalKey, e.physicalKey);
  if (vk == null || VirtualKey.isModifierKey(vk)) return null;
  final k = keyboard ?? HardwareKeyboard.instance;
  return KeyCombo(vk, ShortcutModifiers.fromPressed(control: k.isControlPressed, alt: k.isAltPressed, shift: k.isShiftPressed, meta: k.isMetaPressed, style: KeyStyle.windows));
}

/// Whether a chord can be a global hotkey: an [error] refuses it, a [warning] keeps it but says why it may fail.
({String? error, String? warning}) checkChord(KeyCombo c) {
  final name = c.display(KeyStyle.windows);
  final v = ShortcutConflictChecker.validate(c, ShortcutScope.appNavigation);
  if (v == null) {
    final m = c.modifiers;
    final single = m == ShortcutModifiers.ctrl || m == ShortcutModifiers.alt || m == (ShortcutModifiers.ctrl | ShortcutModifiers.shift) || m == (ShortcutModifiers.alt | ShortcutModifiers.shift);
    if (single && !c.isFunctionKey) return (error: null, warning: 'Other apps use $name too. Conduit takes it in every app while it runs.');
    return (error: null, warning: null);
  }
  if (v.kind != ShortcutValidationKind.reserved) return (error: v.messageFor(KeyStyle.windows), warning: null);
  if (ShortcutConflictChecker.systemReserved.containsKey(c)) return (error: 'Windows keeps $name for ${v.owner}. Pick another.', warning: null);
  if (ShortcutConflictChecker.appReserved.containsKey(c)) return (error: '$name is ${v.owner} in every app. Pick another.', warning: null);
  // Win+key: Windows owns most of them; the host tries, and says so if it cannot register it.
  return (error: null, warning: 'Windows usually uses $name for ${v.owner}, so it may not work.');
}

/// Enabled actions sharing a chord, mapped to the other actions using it.
Map<String, List<String>> hotkeyConflicts(List<HotkeyBinding> bindings) {
  final byChord = <String, List<String>>{};
  for (final b in bindings) {
    if (b.enabled) byChord.putIfAbsent(normalizeChord(b.chord) ?? b.chord, () => []).add(b.actionId);
  }
  return {
    for (final ids in byChord.values)
      if (ids.length > 1)
        for (final id in ids) id: ids.where((o) => o != id).toList(),
  };
}

String _titleOf(String id) => hotkeyActionById(id)?.title ?? id;

class ShortcutsSection extends StatefulWidget {
  const ShortcutsSection({super.key});

  @override
  State<ShortcutsSection> createState() => ShortcutsSectionState();
}

class ShortcutsSectionState extends State<ShortcutsSection> {
  ShellInfo? info;
  String? recording;

  /// A refused or warned chord for one action: (actionId, message, isError).
  (String, String, bool)? notice;

  /// A recorded chord another action already uses, waiting for "Use here" or "Cancel".
  (String, String, String)? pendingConflict; // (actionId, chord, otherActionId)
  late final ConduitEnv _env;
  List<HotkeyBinding>? _lastSaved;
  Timer? _recheck;

  @override
  void initState() {
    super.initState();
    _env = context.envRead;
    _lastSaved = _env.currentSettings.shell.hotkeys;
    _env.settings.addListener(_onSettings);
    _readInfo();
  }

  @override
  void dispose() {
    _env.settings.removeListener(_onSettings);
    _recheck?.cancel();
    super.dispose();
  }

  // The shell sends configureShell when settings change (its listener runs before this one); ask the host
  // what it registered after this frame, and once more a moment later for a host that registers slowly.
  void _onSettings() {
    final now = _env.currentSettings.shell.hotkeys;
    if (now == _lastSaved) return;
    _lastSaved = now;
    WidgetsBinding.instance.addPostFrameCallback((_) => _readInfo());
    WidgetsBinding.instance.scheduleFrame();
    _recheck?.cancel();
    _recheck = Timer(const Duration(milliseconds: 600), _readInfo);
  }

  Future<void> _readInfo() async {
    if (!mounted) return;
    try {
      final i = await _env.api.shellInfo();
      if (mounted) setState(() => info = i);
    } on ConduitFailure {
      if (mounted) setState(() => info = null);
    }
  }

  List<HotkeyBinding> get bindings => effectiveHotkeys(_env.currentSettings.shell.hotkeys);

  Future<void> _save(List<HotkeyBinding> next, {String? done}) async {
    await _env.messages.run(() => _env.updateSettings(SettingsPatch(shell: ShellSettingsPatch(hotkeys: next))), done: done);
  }

  List<HotkeyBinding> _with(List<HotkeyBinding> list, String id, {String? chord, bool? enabled}) => [
        for (final b in list) b.actionId == id ? HotkeyBinding(actionId: id, chord: chord ?? b.chord, enabled: enabled ?? b.enabled) : b,
      ];

  /// Applies a recorded chord to [id]: refuses invalid or reserved chords, asks about conflicts, saves the rest.
  Future<void> assign(String id, KeyCombo combo) async {
    final chord = combo.display(KeyStyle.windows);
    final check = checkChord(combo);
    setState(() {
      recording = null;
      pendingConflict = null;
      notice = null;
    });
    if (check.error != null) return setState(() => notice = (id, check.error!, true));
    final current = bindings;
    final other = current.where((b) => b.actionId != id && b.enabled && normalizeChord(b.chord) == chord).firstOrNull;
    if (other != null) return setState(() => pendingConflict = (id, chord, other.actionId));
    if (check.warning != null) setState(() => notice = (id, check.warning!, false));
    await _save(_with(current, id, chord: chord, enabled: true), done: '${_titleOf(id)}: $chord');
  }

  Future<void> _useAnyway() async {
    final (id, chord, other) = pendingConflict!;
    setState(() => pendingConflict = null);
    await _save(_with(_with(bindings, other, enabled: false), id, chord: chord, enabled: true), done: '$chord moved to ${_titleOf(id)}; ${_titleOf(other)} is off');
  }

  Future<void> resetToDefaults() async {
    setState(() {
      notice = null;
      pendingConflict = null;
      recording = null;
    });
    await _save(defaultHotkeys, done: 'Shortcuts reset to the defaults');
  }

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: env.settings,
      builder: (context, _) {
        final list = bindings;
        final conflicts = hotkeyConflicts(list);
        final failed = info?.failedHotkeys.toSet() ?? const <String>{};
        return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          SettingsGroup(
            title: 'Global shortcuts',
            footer: 'These work in every app while Conduit runs. Choose a shortcut and press the new keys; Esc cancels.',
            rows: [
              for (final b in list)
                if (hotkeyActionById(b.actionId) case final a?)
                  _HotkeyRow(
                    action: a,
                    binding: b,
                    recording: recording == a.id,
                    failed: b.enabled && failed.contains(a.id),
                    conflictsWith: conflicts[a.id]?.map(_titleOf).toList(),
                    notice: notice?.$1 == a.id ? (notice!.$2, notice!.$3) : null,
                    pending: pendingConflict?.$1 == a.id ? (pendingConflict!.$2, _titleOf(pendingConflict!.$3)) : null,
                    onRecord: () => setState(() {
                      recording = a.id;
                      notice = null;
                      pendingConflict = null;
                    }),
                    onRecorded: (c) => assign(a.id, c),
                    onCancel: () => setState(() => recording = null),
                    onUseAnyway: _useAnyway,
                    onKeepOld: () => setState(() => pendingConflict = null),
                    onEnabled: (v) => _save(_with(list, a.id, enabled: v)),
                  ),
            ],
          ),
          const SizedBox(height: 12),
          Align(
            alignment: AlignmentDirectional.centerStart,
            child: PixelPillButton('Reset to defaults', icon: 'restart_alt', onPressed: resetToDefaults),
          ),
          const SizedBox(height: 16),
          SettingsGroup(
            title: 'Inside Conduit',
            footer: 'These only work while the Conduit window is in front, and never while you type in a text field.',
            rows: [
              SettingsInfoRow(title: 'Go to a section', subtitle: 'Home, Files, Apps, Alerts, Mirror & Camera, Activity', trailing: const _Chord('Ctrl+1 … 6')),
              const SettingsInfoRow(title: 'Open Settings', trailing: _Chord('Ctrl+,')),
              const SettingsInfoRow(title: 'Search Conduit', trailing: _Chord('Ctrl+K')),
            ],
          ),
        ]);
      },
    );
  }
}

class _Chord extends StatelessWidget {
  const _Chord(this.chord, {this.color, this.text});

  final String chord;
  final Color? color;
  final Color? text;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 7),
      decoration: ShapeDecoration(color: color ?? p.surfaceContainerHighest, shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(10), side: BorderSide(color: p.outlineVariant))),
      child: Text(chord, style: PixelType.numeric(13, weight: 600).copyWith(color: text ?? p.onSurface)),
    );
  }
}

class _HotkeyRow extends StatelessWidget {
  const _HotkeyRow({
    required this.action,
    required this.binding,
    required this.recording,
    required this.failed,
    required this.conflictsWith,
    required this.notice,
    required this.pending,
    required this.onRecord,
    required this.onRecorded,
    required this.onCancel,
    required this.onUseAnyway,
    required this.onKeepOld,
    required this.onEnabled,
  });

  final HotkeyAction action;
  final HotkeyBinding binding;
  final bool recording;
  final bool failed;
  final List<String>? conflictsWith;
  final (String, bool)? notice;
  final (String, String)? pending;
  final VoidCallback onRecord;
  final ValueChanged<KeyCombo> onRecorded;
  final VoidCallback onCancel;
  final VoidCallback onUseAnyway;
  final VoidCallback onKeepOld;
  final ValueChanged<bool> onEnabled;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final chord = normalizeChord(binding.chord) ?? binding.chord;
    final (String? line, bool bad) = failed
        ? ('Windows or another app is already using $chord. Choose another.', true)
        : conflictsWith != null
            ? ('Same keys as ${conflictsWith!.join(', ')}. Only one of them can work.', true)
            : notice ?? (binding.enabled ? (null, false) : ('Off', false));
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      Row(children: [
        PixelIcon(action.icon, size: 20, color: p.onSurfaceVariant),
        const SizedBox(width: 14),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(action.title, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
            if (line != null)
              Semantics(
                liveRegion: bad,
                child: Padding(
                  padding: const EdgeInsets.only(top: 2),
                  child: Row(children: [
                    if (bad) ...[PixelIcon('error', size: 14, filled: true, color: p.error), const SizedBox(width: 5)],
                    Flexible(child: Text(line, style: PixelType.labelMedium.copyWith(color: bad ? p.error : p.onSurfaceVariant))),
                  ]),
                ),
              ),
          ]),
        ),
        const SizedBox(width: 12),
        if (recording)
          _Recorder(onRecorded: onRecorded, onCancel: onCancel)
        else
          PixelTactile(
            onTap: onRecord,
            semanticLabel: '${action.title}: ${binding.enabled ? chord : 'off'}${failed ? ', not registered' : ''}. Change shortcut',
            tooltip: 'Change shortcut',
            focusShape: FocusShape.rounded,
            focusRadius: 10,
            builder: (context, hovered, _) => Opacity(
              opacity: binding.enabled ? 1 : 0.55,
              child: _Chord(chord, color: failed ? p.errorContainer : (hovered ? p.secondaryContainer : null), text: failed ? p.onErrorContainer : null),
            ),
          ),
        const SizedBox(width: 12),
        MergeSemantics(child: Semantics(label: '${action.title} shortcut', toggled: binding.enabled, child: PixelSwitch(value: binding.enabled, onChanged: onEnabled))),
      ]),
      if (pending case (final newChord, final other)?) ...[
        const SizedBox(height: 10),
        Container(
          padding: const EdgeInsets.fromLTRB(14, 8, 8, 8),
          decoration: ShapeDecoration(color: p.surfaceContainerHighest, shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(16))),
          child: Row(children: [
            PixelIcon('warning', size: 18, color: p.error),
            const SizedBox(width: 10),
            Expanded(child: Semantics(liveRegion: true, child: Text('$newChord is already used by $other.', style: PixelType.bodyMedium.copyWith(color: p.onSurface)))),
            PixelPillButton('Use here', role: PillRole.primary, height: 32, onPressed: onUseAnyway),
            const SizedBox(width: 6),
            PixelPillButton('Cancel', role: PillRole.surface, height: 32, onPressed: onKeepOld),
          ]),
        ),
      ],
    ]);
  }
}

/// Captures the next key combination. A lone modifier shows the live prefix; Esc cancels; losing focus cancels.
class _Recorder extends StatefulWidget {
  const _Recorder({required this.onRecorded, required this.onCancel});

  final ValueChanged<KeyCombo> onRecorded;
  final VoidCallback onCancel;

  @override
  State<_Recorder> createState() => _RecorderState();
}

class _RecorderState extends State<_Recorder> {
  String _prefix = '';
  bool _done = false;
  final _node = FocusNode(debugLabel: 'Shortcut recorder');

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => mounted ? _node.requestFocus() : null);
  }

  @override
  void dispose() {
    _node.dispose();
    super.dispose();
  }

  KeyEventResult _onKey(FocusNode _, KeyEvent e) {
    final k = HardwareKeyboard.instance;
    final mods = ShortcutModifiers.fromPressed(control: k.isControlPressed, alt: k.isAltPressed, shift: k.isShiftPressed, meta: k.isMetaPressed, style: KeyStyle.windows);
    if (e is KeyDownEvent && mods.isEmpty && e.logicalKey == LogicalKeyboardKey.escape) {
      _done = true;
      widget.onCancel();
      return KeyEventResult.handled;
    }
    if (e is KeyDownEvent && mods.isEmpty && e.logicalKey == LogicalKeyboardKey.tab) return KeyEventResult.ignored;
    final combo = e is KeyDownEvent ? chordFromKeyEvent(e) : null;
    if (combo != null) {
      _done = true;
      widget.onRecorded(combo);
    } else {
      setState(() => _prefix = mods.prefix(KeyStyle.windows));
    }
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Focus(
      focusNode: _node,
      onKeyEvent: _onKey,
      onFocusChange: (f) {
        if (!f && !_done) widget.onCancel();
      },
      child: Semantics(
        liveRegion: true,
        label: 'Recording. Press the new shortcut, or Escape to cancel',
        excludeSemantics: true,
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 7),
          decoration: ShapeDecoration(color: p.primaryContainer, shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(10), side: BorderSide(color: p.primary, width: 1.5))),
          child: Row(mainAxisSize: MainAxisSize.min, children: [
            PixelIcon('keyboard', size: 16, color: p.onPrimaryContainer),
            const SizedBox(width: 6),
            Text(_prefix.isEmpty ? 'Press keys…' : '$_prefix…', style: PixelType.numeric(13, weight: 600).copyWith(color: p.onPrimaryContainer)),
          ]),
        ),
      ),
    );
  }
}
