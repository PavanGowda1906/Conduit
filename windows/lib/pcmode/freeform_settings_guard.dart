// Port of FreeformSettingsGuard.swift: applies the global settings a PC Mode session needs
// (`FreeformSettingsPlan.targets`: freeform windows on, forced desktop decorations off) and puts the
// phone's own values back afterwards. Never permanent.
//
// Before the first write, the original values are journaled per phone (`ro.serialno`) in a small
// JSON file that is written synchronously, so a crash right after a `settings put` can still be
// undone. The journal is replayed when PC Mode stops, after an unexpected exit, at quit, and on
// the next start after a crash. Settings that already have the needed value are never written and
// never journaled. Quick Settings' Screen Off is journaled the same way (`displayPoweredOff`), so
// the phone's display always comes back on.

import 'dart:async';
import 'dart:io';

import 'pc_mode_core.dart';
import 'phone_shell.dart';
import 'phone_shell_command.dart';

class FreeformGuardError implements Exception {
  const FreeformGuardError(this.message);

  static const unexpectedValue = FreeformGuardError('The phone reported an unexpected window setting; PC Mode left it alone');
  static const notApplied = FreeformGuardError('The phone did not apply the PC Mode window settings');
  static const unknownPhone = FreeformGuardError('Could not identify the phone');

  final String message;
  @override
  String toString() => message;
}

/// Where the journal lives. `save(null)` removes it.
abstract interface class JournalStore {
  String? load();
  void save(String? data);
}

/// `<appDataDir>/pcmode-settings-journal.json`, written and flushed synchronously.
class FileJournalStore implements JournalStore {
  FileJournalStore(this.directory);

  /// Resolved lazily (the Rust bridge's `appDataDir()`); empty means "no storage".
  final String Function() directory;

  static const fileName = 'pcmode-settings-journal.json';

  File? get _file {
    final dir = directory();
    if (dir.isEmpty) return null;
    return File('$dir${Platform.pathSeparator}$fileName');
  }

  @override
  String? load() {
    try {
      final f = _file;
      if (f == null || !f.existsSync()) return null;
      return f.readAsStringSync();
    } catch (_) {
      return null;
    }
  }

  @override
  void save(String? data) {
    final f = _file;
    if (f == null) return;
    try {
      if (data == null) {
        if (f.existsSync()) f.deleteSync();
        return;
      }
      f.parent.createSync(recursive: true);
      final tmp = File('${f.path}.tmp');
      tmp.writeAsStringSync(data, flush: true);
      tmp.renameSync(f.path);
    } catch (_) {
      // Best effort: without storage the session still runs; the restore at stop still happens.
    }
  }
}

class MemoryJournalStore implements JournalStore {
  String? data;
  final List<String?> writes = [];
  @override
  String? load() => data;
  @override
  void save(String? d) {
    data = d;
    writes.add(d);
  }
}

class FreeformSettingsGuard {
  FreeformSettingsGuard(this.shell, this.store);

  final PhoneShell shell;
  final JournalStore store;

  /// The legacy prefs key name, kept for reference with the Mac (`conduit.pcMode.settingsJournal`).
  static const journalKey = 'conduit.pcMode.settingsJournal';

  /// A journal from an earlier session is waiting to be replayed.
  bool get hasPendingRestore => _load().isNotEmpty;

  Future<void> prepare(String serial) async {
    final serialNo = await _phoneSerialNo(serial);
    final changes = <(GlobalSetting, int)>[];
    final originals = <GlobalSetting, SettingValue>{};
    for (final t in FreeformSettingsPlan.targets) {
      final current = await _read(t.setting, serial);
      if (!FreeformSettingsPlan.needsChange(current, t.value)) continue;
      changes.add((t.setting, t.value));
      originals[t.setting] = current;
    }
    if (changes.isEmpty) return;
    // Written before the first change, so a crash right after a write can still be undone.
    _update((list) => FreeformSettingsPlan.adding(FreeformSettingsJournal(phoneSerialNo: serialNo, originals: originals), list));
    for (final (setting, target) in changes) {
      await shell.run(serial, PhoneShellCommand.putGlobal(setting, target));
      if (await _read(setting, serial) != SettingValue.int(target)) throw FreeformGuardError.notApplied;
    }
  }

  /// Puts back the journaled values for the phone on `serial`, powering its display back on first
  /// when Screen Off left it off. True when nothing is left to undo for that phone.
  Future<bool> restore(String serial) async {
    String serialNo;
    try {
      serialNo = await _phoneSerialNo(serial);
    } catch (_) {
      return false;
    }
    final journal = _load().where((j) => j.phoneSerialNo == serialNo).firstOrNull;
    if (journal == null) return true;
    var displayOn = true;
    if (journal.displayPoweredOff) {
      try {
        await powerOnDisplay(serial);
        _update((list) => FreeformSettingsPlan.clearingDisplayPoweredOff(serialNo, list));
      } catch (_) {
        // The flag stays, so the next restore tries again; the settings are still put back.
        displayOn = false;
      }
    }
    if (journal.originals.isEmpty) return displayOn;
    try {
      for (final e in journal.originals.entries) {
        await shell.run(serial, _writeCommand(e.key, e.value));
        if (await _read(e.key, serial) != e.value) return false;
      }
    } catch (_) {
      return false;
    }
    _update((list) => FreeformSettingsPlan.removingOriginals(serialNo, list));
    return displayOn;
  }

  /// App quit: [restore] bounded to `limit` (the Mac blocked for up to about five seconds).
  Future<void> restoreForExit(String serial, {Duration limit = const Duration(seconds: 5)}) async {
    if (!hasPendingRestore) return;
    await restore(serial).timeout(limit, onTimeout: () => false);
  }

  // MARK: Screen Off

  /// Journals that the phone's display is about to be powered off. Call it before sending
  /// `cmd display power-off 0`, so a crash right after still gets the display back on.
  Future<void> markDisplayPoweredOff(String serial) async {
    final serialNo = await _phoneSerialNo(serial);
    _update((list) => FreeformSettingsPlan.markingDisplayPoweredOff(serialNo, list));
  }

  /// The display is on again; forgets the flag (and the journal when nothing else is pending).
  Future<void> clearDisplayPoweredOff(String serial) async {
    final serialNo = await _phoneSerialNo(serial);
    _update((list) => FreeformSettingsPlan.clearingDisplayPoweredOff(serialNo, list));
  }

  /// `cmd display power-reset 0`; phones before Android 16 only know `power-on 0` (G9).
  Future<void> powerOnDisplay(String serial) async {
    try {
      await shell.run(serial, PhoneShellCommand.displayPowerReset);
    } on PhoneShellError catch (e) {
      if (e.kind != 'failed') rethrow;
      await shell.run(serial, PhoneShellCommand.displayPowerOnLegacy);
    }
  }

  // MARK: Helpers

  static List<String> _writeCommand(GlobalSetting setting, SettingValue value) =>
      value.isUnset ? PhoneShellCommand.deleteGlobal(setting) : PhoneShellCommand.putGlobal(setting, value.value!);

  Future<SettingValue> _read(GlobalSetting setting, String serial) async {
    final out = await shell.run(serial, PhoneShellCommand.getGlobal(setting));
    final v = SettingValue.parse(out);
    if (v == null) throw FreeformGuardError.unexpectedValue;
    return v;
  }

  Future<String> _phoneSerialNo(String serial) async {
    final out = await shell.run(serial, PhoneShellCommand.serialNumber);
    final v = out.trim();
    if (!FreeformSettingsPlan.isValidSerialNo(v)) throw FreeformGuardError.unknownPhone;
    return v;
  }

  List<FreeformSettingsJournal> _load() => FreeformSettingsPlan.decodeJournals(store.load());

  /// Load, change and save with no await in between, so a write made while another call was
  /// waiting on the phone is never overwritten with a stale list.
  void _update(List<FreeformSettingsJournal> Function(List<FreeformSettingsJournal>) change) {
    final list = change(_load());
    store.save(list.isEmpty ? null : FreeformSettingsPlan.encodeJournals(list));
  }
}
