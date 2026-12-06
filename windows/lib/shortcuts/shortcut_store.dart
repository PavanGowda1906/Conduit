// Port of Helpers/ShortcutStore.swift: shipped defaults plus the user's overrides, persisted under
// the Mac's key `conduit.shortcuts.v1` with the same JSON shape
// `{"version":1,"bindings":{"action.mirror":{"keyCode":77,"modifiers":2},"mirror.back":{"unassigned":true}}}`
// (keyCode is a Windows virtual-key code and modifiers are RegisterHotKey bits here, not Carbon's).

import 'dart:convert';

import 'package:flutter/foundation.dart';

import '../app/settings_store.dart';
import 'keyboard_shortcuts.dart';

/// Where the store keeps its one value. Production: [SettingsStorePersistence]; tests: in memory.
abstract interface class ShortcutPersistence {
  Object? read(String key);

  /// null removes the key.
  void write(String key, Object? value);
}

/// The app's prefs file (the Mac's UserDefaults), through [SettingsStore.value] / [SettingsStore.setValue].
class SettingsStorePersistence implements ShortcutPersistence {
  SettingsStorePersistence(this.settings);

  final SettingsStore settings;

  @override
  Object? read(String key) => settings.value<Object?>(key, null);

  @override
  void write(String key, Object? value) => settings.setValue(key, value);
}

class MemoryShortcutPersistence implements ShortcutPersistence {
  final Map<String, Object?> values = {};

  @override
  Object? read(String key) => values[key];

  @override
  void write(String key, Object? value) {
    if (value == null) {
      values.remove(key);
    } else {
      values[key] = value;
    }
  }
}

enum ShortcutAssignmentKind { saved, unchanged, invalid, conflict }

/// Result of [ShortcutStore.assign].
@immutable
class ShortcutAssignment {
  const ShortcutAssignment._(this.kind, [this.error, this.conflicts = const []]);

  static const saved = ShortcutAssignment._(ShortcutAssignmentKind.saved);

  /// The action already had that combo.
  static const unchanged = ShortcutAssignment._(ShortcutAssignmentKind.unchanged);

  factory ShortcutAssignment.invalid(ShortcutValidationError error) =>
      ShortcutAssignment._(ShortcutAssignmentKind.invalid, error);

  /// Not saved: other actions in an overlapping scope use the combo. `reassign` takes it over.
  factory ShortcutAssignment.conflict(List<ShortcutAction> others) =>
      ShortcutAssignment._(ShortcutAssignmentKind.conflict, null, List.unmodifiable(others));

  final ShortcutAssignmentKind kind;
  final ShortcutValidationError? error;
  final List<ShortcutAction> conflicts;

  @override
  bool operator ==(Object other) =>
      other is ShortcutAssignment && other.kind == kind && other.error == error && listEquals(other.conflicts, conflicts);

  @override
  int get hashCode => Object.hash(kind, error, Object.hashAll(conflicts));

  @override
  String toString() => 'ShortcutAssignment(${kind.name}${error != null ? ' $error' : ''}'
      '${conflicts.isNotEmpty ? ' ${conflicts.map((a) => a.id).join(',')}' : ''})';
}

/// Keyboard shortcut bindings: shipped defaults ([ShortcutDefaults]) plus the user's overrides.
///
/// Only overrides are persisted, including explicit unassignments, so a default added in a later
/// version reaches existing users unless they changed that action. Entries for action ids this
/// build does not know are kept as they are and written back. Listeners hear every change once the
/// new bindings are readable.
class ShortcutStore extends ChangeNotifier {
  ShortcutStore(this._persistence, {this.key = defaultsKey}) {
    _load();
  }

  static const defaultsKey = 'conduit.shortcuts.v1';

  final ShortcutPersistence _persistence;
  final String key;

  /// The user's choices: a combo, or null for "explicitly unassigned".
  Map<ShortcutAction, KeyCombo?> _overrides = {};
  Map<String, Object> _unknownEntries = {};

  Map<ShortcutAction, KeyCombo?> get overrides => Map.unmodifiable(_overrides);

  // MARK: Reading

  /// The live binding: the override, else the default. null is unassigned.
  KeyCombo? combo(ShortcutAction action) =>
      _overrides.containsKey(action) ? _overrides[action] : ShortcutDefaults.combo(action);

  /// Every assigned action and its combo.
  Map<ShortcutAction, KeyCombo> get bindings {
    final out = <ShortcutAction, KeyCombo>{};
    for (final a in ShortcutAction.values) {
      final c = combo(a);
      if (c != null) out[a] = c;
    }
    return out;
  }

  Map<ShortcutAction, KeyCombo> bindingsIn(ShortcutScope scope) =>
      Map.fromEntries(bindings.entries.where((e) => e.key.scope == scope));

  bool isCustomized(ShortcutAction action) => _overrides.containsKey(action);

  bool get hasCustomizations => _overrides.isNotEmpty;

  // MARK: Changing

  /// Validates `combo` for the action's scope, then saves it unless another action in an
  /// overlapping scope already uses it.
  ShortcutAssignment assign(KeyCombo combo, ShortcutAction action) {
    final error = ShortcutConflictChecker.validate(combo, action.scope);
    if (error != null) return ShortcutAssignment.invalid(error);
    if (this.combo(action) == combo) return ShortcutAssignment.unchanged;
    final others = ShortcutConflictChecker.conflicts(action, combo, bindings);
    if (others.isNotEmpty) return ShortcutAssignment.conflict(others);
    _write({action: combo});
    return ShortcutAssignment.saved;
  }

  /// Gives `combo` to `action` and unassigns every action in an overlapping scope that had it.
  ShortcutAssignment reassign(KeyCombo combo, ShortcutAction action) {
    final error = ShortcutConflictChecker.validate(combo, action.scope);
    if (error != null) return ShortcutAssignment.invalid(error);
    final changes = <ShortcutAction, KeyCombo?>{action: combo};
    for (final other in ShortcutConflictChecker.conflicts(action, combo, bindings)) {
      changes[other] = null;
    }
    if (changes.length == 1 && this.combo(action) == combo) return ShortcutAssignment.unchanged;
    _write(changes);
    return ShortcutAssignment.saved;
  }

  void unassign(ShortcutAction action) {
    if (combo(action) == null) return;
    _write({action: null});
  }

  /// Back to the shipped default (which may itself be unassigned).
  void reset(ShortcutAction action) {
    if (!_overrides.containsKey(action)) return;
    _overrides = Map.of(_overrides)..remove(action);
    _persistAndNotify();
  }

  /// Every action back to its default. Entries for unknown action ids are dropped too.
  void resetAll() {
    if (_overrides.isEmpty && _unknownEntries.isEmpty) return;
    _overrides = {};
    _unknownEntries = {};
    _persistAndNotify();
  }

  /// Applies `changes` (null: unassign), storing only what differs from the defaults.
  void _write(Map<ShortcutAction, KeyCombo?> changes) {
    final next = Map.of(_overrides);
    changes.forEach((action, c) {
      if (c == ShortcutDefaults.combo(action)) {
        next.remove(action);
      } else {
        next[action] = c;
      }
    });
    if (mapEquals(next, _overrides)) return;
    _overrides = next;
    _persistAndNotify();
  }

  // MARK: Persistence

  void _load() {
    // Unreadable data counts as no overrides; it is only replaced on the next change.
    var raw = _persistence.read(key);
    if (raw is String) {
      try {
        raw = jsonDecode(raw);
      } catch (_) {
        return;
      }
    }
    if (raw is! Map) return;
    final entries = raw['bindings'];
    if (entries is! Map) return;
    final loaded = <ShortcutAction, KeyCombo?>{};
    entries.forEach((id, entry) {
      if (id is! String || entry is! Map) return;
      final action = ShortcutAction.fromId(id);
      if (action == null) {
        _unknownEntries[id] = Map<String, Object?>.from(entry);
        return;
      }
      if (entry['unassigned'] == true) {
        loaded[action] = null;
      } else {
        final c = KeyCombo.fromJson(entry);
        if (c != null) loaded[action] = c;
      }
    });
    _overrides = loaded;
  }

  void _persistAndNotify() {
    final entries = <String, Object>{..._unknownEntries};
    _overrides.forEach((action, c) {
      entries[action.id] = c == null ? <String, Object>{'unassigned': true} : c.toJson();
    });
    _persistence.write(key, entries.isEmpty ? null : <String, Object>{'version': 1, 'bindings': entries});
    notifyListeners();
  }
}
