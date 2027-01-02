// Port of Helpers/PcModeCore.swift: pure PC Mode state. Lifecycle phases, the reversible
// phone-settings journal and the right-click option. No I/O; `PcModeController` and
// `FreeformSettingsGuard` drive them. The user's display options (resolution, density, style,
// screen, audio) are `PcModeSettings` in lib/scrcpy/pc_mode_settings.dart; Move Apps to Phone and
// Right-Click live in SettingsStore.

import 'dart:convert';

import '../scrcpy/scrcpy_output.dart' show VirtualDisplayInfo;
import 'phone_shell_command.dart';
import 'phone_tasks.dart';

/// PC Mode lifecycle. `handling` ignores events that do not apply to the current phase.
sealed class PcModePhase {
  const PcModePhase();

  static const idle = PcModeIdle();

  /// Making sure the phone allows freeform windows, before scrcpy starts.
  static const preparing = PcModePreparing();

  /// scrcpy is starting; waiting for its virtual display id.
  static const launching = PcModeLaunching();
  static const stopping = PcModeStopping();

  PcModePhase handling(PcModeEvent event) {
    final self = this;
    switch ((self, event)) {
      case (PcModeIdle(), PcModeEvent.start):
        return preparing;
      case (PcModePreparing(), PcModeEvent.prepared):
        return launching;
      case (PcModeLaunching(), PcModeEvent.displayReady):
        final d = event.display;
        return d == null ? self : PcModeRunning(d);
      case (PcModePreparing() || PcModeLaunching() || PcModeRunning(), PcModeEvent.stop):
        return stopping;
      case (PcModePreparing() || PcModeLaunching(), PcModeEvent.failed):
        return idle;
      case (_, PcModeEvent.ended):
        return idle;
      default:
        return self;
    }
  }

  bool get isActive => this is! PcModeIdle;

  VirtualDisplayInfo? get display => switch (this) {
        PcModeRunning(:final info) => info,
        _ => null,
      };
}

final class PcModeIdle extends PcModePhase {
  const PcModeIdle();
  @override
  bool operator ==(Object other) => other is PcModeIdle;
  @override
  int get hashCode => 0;
}

final class PcModePreparing extends PcModePhase {
  const PcModePreparing();
  @override
  bool operator ==(Object other) => other is PcModePreparing;
  @override
  int get hashCode => 1;
}

final class PcModeLaunching extends PcModePhase {
  const PcModeLaunching();
  @override
  bool operator ==(Object other) => other is PcModeLaunching;
  @override
  int get hashCode => 2;
}

final class PcModeRunning extends PcModePhase {
  const PcModeRunning(this.info);
  final VirtualDisplayInfo info;
  @override
  bool operator ==(Object other) => other is PcModeRunning && other.info == info;
  @override
  int get hashCode => info.hashCode;
}

final class PcModeStopping extends PcModePhase {
  const PcModeStopping();
  @override
  bool operator ==(Object other) => other is PcModeStopping;
  @override
  int get hashCode => 4;
}

class PcModeEvent {
  const PcModeEvent._(this.kind, [this.display]);

  final String kind;

  /// Only for `displayReady`.
  final VirtualDisplayInfo? display;

  static const start = PcModeEvent._('start');
  static const prepared = PcModeEvent._('prepared');
  static PcModeEvent displayReadyWith(VirtualDisplayInfo d) => PcModeEvent._('displayReady', d);
  static const stop = PcModeEvent._('stop');

  /// The launch failed before the display came up.
  static const failed = PcModeEvent._('failed');

  /// scrcpy is gone and the phone settings were handed back.
  static const ended = PcModeEvent._('ended');

  /// Matches any `displayReady` event in a switch pattern.
  static const displayReady = PcModeEvent._('displayReady');

  @override
  bool operator ==(Object other) => other is PcModeEvent && other.kind == kind;
  @override
  int get hashCode => kind.hashCode;
}

/// A global setting's value as `settings get` prints it.
class SettingValue {
  const SettingValue._(this.value);

  static const unset = SettingValue._(null);
  const SettingValue.int(int this.value);

  /// Null is unset.
  final int? value;

  bool get isUnset => value == null;

  /// `null` is unset, digits are a value; anything else is refused (nothing gets written).
  static SettingValue? parse(String output) {
    final s = output.trim();
    if (s == 'null') return unset;
    if (s.isEmpty || s.length > 9 || !RegExp(r'^[0-9]+$').hasMatch(s)) return null;
    return SettingValue.int(int.parse(s));
  }

  /// The Mac's Codable shape: `{"unset":{}}` or `{"int":{"_0":1}}`.
  Map<String, Object> toJson() => value == null ? {'unset': <String, Object>{}} : {'int': {'_0': value!}};

  static SettingValue? fromJson(Object? j) {
    if (j is! Map) return null;
    if (j.containsKey('unset') && j['unset'] is Map) return unset;
    final i = j['int'];
    if (i is Map && i['_0'] is int) return SettingValue.int(i['_0'] as int);
    return null;
  }

  @override
  bool operator ==(Object other) => other is SettingValue && other.value == value;
  @override
  int get hashCode => value.hashCode;
  @override
  String toString() => value == null ? 'unset' : '$value';
}

/// The phone's global settings before PC Mode changed them, so they can be put back after PC Mode
/// ends, or on the next launch after a crash.
class FreeformSettingsJournal {
  const FreeformSettingsJournal({required this.phoneSerialNo, required this.originals, this.displayPoweredOff = false});

  /// `ro.serialno`, so a journal is only ever replayed on the phone it came from.
  final String phoneSerialNo;

  /// Original value of each setting PC Mode changed.
  final Map<GlobalSetting, SettingValue> originals;

  /// Quick Settings' Screen Off turned the phone's own display off (`cmd display power-off 0`); it
  /// must be powered back on (`power-reset 0`) even if Conduit crashes.
  final bool displayPoweredOff;

  /// Nothing left to undo on that phone.
  bool get isEmpty => originals.isEmpty && !displayPoweredOff;

  FreeformSettingsJournal copyWith({Map<GlobalSetting, SettingValue>? originals, bool? displayPoweredOff}) => FreeformSettingsJournal(
        phoneSerialNo: phoneSerialNo,
        originals: originals ?? this.originals,
        displayPoweredOff: displayPoweredOff ?? this.displayPoweredOff,
      );

  Map<String, Object> toJson() => {
        'phoneSerialNo': phoneSerialNo,
        'originals': {for (final e in originals.entries) e.key.raw: e.value.toJson()},
        'displayPoweredOff': displayPoweredOff,
      };

  /// Only settings Conduit knows are kept, so a tampered journal cannot name other settings.
  static FreeformSettingsJournal? fromJson(Object? j) {
    if (j is! Map) return null;
    final serial = j['phoneSerialNo'];
    if (serial is! String) return null;
    final out = <GlobalSetting, SettingValue>{};
    final raw = j['originals'];
    if (raw is Map) {
      for (final e in raw.entries) {
        final setting = e.key is String ? GlobalSetting.fromRaw(e.key as String) : null;
        final value = SettingValue.fromJson(e.value);
        if (setting != null && value != null) out[setting] = value;
      }
    }
    // Written by the first version, which journaled only the freeform switch.
    final legacy = SettingValue.fromJson(j['enableFreeformSupport']);
    if (legacy != null && !out.containsKey(GlobalSetting.enableFreeformSupport)) out[GlobalSetting.enableFreeformSupport] = legacy;
    final flag = j['displayPoweredOff'];
    return FreeformSettingsJournal(phoneSerialNo: serial, originals: out, displayPoweredOff: flag is bool && flag);
  }

  @override
  bool operator ==(Object other) =>
      other is FreeformSettingsJournal &&
      other.phoneSerialNo == phoneSerialNo &&
      other.displayPoweredOff == displayPoweredOff &&
      other.originals.length == originals.length &&
      originals.entries.every((e) => other.originals[e.key] == e.value);
  @override
  int get hashCode => Object.hash(phoneSerialNo, displayPoweredOff, Object.hashAllUnordered(originals.entries.map((e) => Object.hash(e.key, e.value))));
  @override
  String toString() => 'Journal($phoneSerialNo, $originals, off=$displayPoweredOff)';
}

abstract final class FreeformSettingsPlan {
  /// What PC Mode needs while it runs: freeform windows on, and no forced desktop decorations
  /// (which put vivo's crash-looping launcher on the PC Mode display).
  static const targets = [
    (setting: GlobalSetting.enableFreeformSupport, value: 1),
    (setting: GlobalSetting.forceDesktopModeOnExternalDisplays, value: 0),
  ];

  static bool needsChange(SettingValue current, int target) => current != SettingValue.int(target);

  /// `ro.serialno`: `[A-Za-z0-9._-]`, 1 to 64 characters.
  static bool isValidSerialNo(String s) => s.isNotEmpty && s.length <= 64 && RegExp(r'^[A-Za-z0-9._-]+$').hasMatch(s);

  static List<FreeformSettingsJournal> decodeJournals(String? data) {
    if (data == null) return const [];
    Object? decoded;
    try {
      decoded = jsonDecode(data);
    } catch (_) {
      return const [];
    }
    if (decoded is! List) return const [];
    final out = <FreeformSettingsJournal>[];
    for (final item in decoded) {
      final j = FreeformSettingsJournal.fromJson(item);
      if (j == null) return const [];
      // A journal holding only the Screen Off flag still has something to undo.
      if (isValidSerialNo(j.phoneSerialNo) && !j.isEmpty) out.add(j);
    }
    return out;
  }

  static String encodeJournals(List<FreeformSettingsJournal> list) => jsonEncode([for (final j in list) j.toJson()]);

  /// Adds `journal`'s originals for settings that phone has no record of yet: the oldest record
  /// holds the true original. A Screen Off flag already on record is kept.
  static List<FreeformSettingsJournal> adding(FreeformSettingsJournal journal, List<FreeformSettingsJournal> list) {
    final i = list.indexWhere((j) => j.phoneSerialNo == journal.phoneSerialNo);
    if (i < 0) return [...list, journal];
    final out = [...list];
    final merged = {...journal.originals, ...out[i].originals};
    out[i] = out[i].copyWith(originals: merged, displayPoweredOff: out[i].displayPoweredOff || journal.displayPoweredOff);
    return out;
  }

  /// Records that the phone's display was powered off, creating that phone's journal (with no
  /// originals) when it has none.
  static List<FreeformSettingsJournal> markingDisplayPoweredOff(String phoneSerialNo, List<FreeformSettingsJournal> list) =>
      adding(FreeformSettingsJournal(phoneSerialNo: phoneSerialNo, originals: const {}, displayPoweredOff: true), list);

  /// The phone's display is on again. A journal with nothing else to undo is removed.
  static List<FreeformSettingsJournal> clearingDisplayPoweredOff(String phoneSerialNo, List<FreeformSettingsJournal> list) =>
      _updating(phoneSerialNo, list, (j) => j.copyWith(displayPoweredOff: false));

  /// The phone's settings were put back. A journal with nothing else to undo is removed; a pending
  /// Screen Off flag keeps it.
  static List<FreeformSettingsJournal> removingOriginals(String phoneSerialNo, List<FreeformSettingsJournal> list) =>
      _updating(phoneSerialNo, list, (j) => j.copyWith(originals: const {}));

  static List<FreeformSettingsJournal> _updating(
      String serial, List<FreeformSettingsJournal> list, FreeformSettingsJournal Function(FreeformSettingsJournal) change) {
    final out = [for (final j in list) j.phoneSerialNo == serial ? change(j) : j];
    return out.where((j) => !(j.phoneSerialNo == serial && j.isEmpty)).toList();
  }
}

/// What the PC's right mouse button does on the PC Mode display (scrcpy `--mouse-bind`: four
/// primary bindings for the secondary, middle, 4th and 5th buttons, then four for Shift+click).
enum PcModeRightClick {
  /// Every button reaches Android, so right-click is BUTTON_SECONDARY and opens context menus in
  /// desktop-aware apps. Shift+click keeps Back / Home / Recents / Notifications.
  contextMenu('++++:bhsn', 'Context Menu'),

  /// Touch-first: right-click is Back, middle-click Home, 4th / 5th App Switch and Notifications.
  back('bhsn:++++', 'Back');

  const PcModeRightClick(this.mouseBind, this.title);
  final String mouseBind;
  final String title;

  /// SettingsStore's `conduit.pcMode.rightClick` value; unknown values are the default.
  static PcModeRightClick fromRaw(String? raw) => raw == 'back' ? back : contextMenu;
}

/// Port of HotkeyBindings.swift `WindowCycle`: the window after or before the focused one,
/// wrapping around. With no focused window `next` starts at the first window and `previous` at the
/// last. The cycle follows creation order (task id), not the z-order, so J and K undo each other.
abstract final class WindowCycle {
  static PhoneTask? next(List<PhoneTask> windows, int? focused) => _step(windows, focused, 1);
  static PhoneTask? previous(List<PhoneTask> windows, int? focused) => _step(windows, focused, -1);

  static PhoneTask? _step(List<PhoneTask> windows, int? focused, int delta) {
    final ordered = [...windows]..sort((a, b) => a.taskId.compareTo(b.taskId));
    if (ordered.isEmpty) return null;
    final index = focused == null ? -1 : ordered.indexWhere((w) => w.taskId == focused);
    if (index < 0) return delta > 0 ? ordered.first : ordered.last;
    final n = ordered.length;
    return ordered[((index + delta) % n + n) % n];
  }
}
