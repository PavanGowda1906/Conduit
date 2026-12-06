// The adb layer against a fake runner: argument arrays always carry `-s <serial>`, refusals are
// detected, the settings journal is durable before the first `settings put`, restores put the
// phone's own values back, and Quick Settings never sends a Wi-Fi / Airplane change on (or
// possibly on) the phone's hotspot. No real adb is ever spawned.

import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:conduit_windows/pcmode/freeform_settings_guard.dart';
import 'package:conduit_windows/pcmode/pc_mode_core.dart';
import 'package:conduit_windows/pcmode/phone_quick_actions.dart';
import 'package:conduit_windows/pcmode/phone_shell.dart';
import 'package:conduit_windows/pcmode/phone_shell_command.dart';
import 'package:conduit_windows/pcmode/phone_system_controls.dart';
import 'package:conduit_windows/pcmode/phone_task_client.dart';
import 'package:conduit_windows/pcmode/phone_tasks.dart';
import 'package:flutter_test/flutter_test.dart';

const serial = 'TESTSERIAL00001';

/// Scripted adb: `reply` maps the shell command (args after `shell`, joined by spaces) to output.
class FakeAdb {
  final List<List<String>> calls = [];
  final List<String> log;
  final Map<String, String> globals;
  String serialNo = 'R58N123ABC';
  String systemRead = 'wifi_on=1\nmobile_data=1\nbluetooth_on=0\nairplane_mode_on=0\nmode_ringer=2\nzen_mode=0\nlocation=true';
  Uint8List? screencap;
  String sf = '';
  bool failPuts = false;
  Completer<void>? gate;

  FakeAdb({Map<String, String>? globals, List<String>? log})
      : globals = globals ?? {},
        log = log ?? [];

  AdbExecResult _ok(String s) => AdbExecResult(status: 0, stdout: Uint8List.fromList(utf8.encode(s)), stderr: Uint8List(0));

  Future<AdbExecResult?> call(List<String> args, {required Duration timeout, required int outputLimit}) async {
    calls.add(args);
    expect(args.take(2), ['-s', serial], reason: 'every device command passes -s');
    if (gate != null) await gate!.future;
    final rest = args.sublist(2);
    if (rest.first == 'exec-out') return AdbExecResult(status: 0, stdout: screencap ?? Uint8List(0), stderr: Uint8List(0));
    final cmd = rest.sublist(1).join(' ');
    log.add('adb:$cmd');
    if (cmd == 'getprop ro.serialno') return _ok('$serialNo\n');
    if (cmd.startsWith('settings get global ')) return _ok('${globals[cmd.split(' ').last] ?? 'null'}\n');
    if (cmd.startsWith('settings put global ')) {
      if (failPuts) return _ok('');
      final p = cmd.split(' ');
      globals[p[3]] = p[4];
      return _ok('');
    }
    if (cmd.startsWith('settings delete global ')) {
      globals.remove(cmd.split(' ').last);
      return _ok('Deleted 1 rows\n');
    }
    if (cmd == PhoneSystemCommand.read.single) return _ok(systemRead);
    if (cmd.startsWith('dumpsys SurfaceFlinger')) return _ok(sf);
    if (cmd.startsWith('cmd package resolve-activity')) return _ok('priority=0\n${cmd.split(' ').last}/.Main\n');
    if (cmd == 'cmd display power-reset 0') return _ok('Unknown command: power-reset\n');
    return _ok('');
  }
}

void main() {
  group('PhoneShell', () {
    test('refuses non-phone serials without spawning adb', () async {
      final adb = FakeAdb();
      final shell = PhoneShell(adb.call);
      for (final bad in ['10.0.0.5:5555', '127.0.0.1:5555', 'adb-XYZ._adb-tls-connect._tcp', 'a b', '']) {
        await expectLater(shell.run(bad, ['true']), throwsA(const PhoneShellError.invalidSerial()));
      }
      expect(adb.calls, isEmpty);
    });

    test('refusal lines and exit codes fail; listings can skip the check', () async {
      final shell = PhoneShell((args, {required timeout, required outputLimit}) async =>
          AdbExecResult(status: 0, stdout: Uint8List.fromList(utf8.encode('Error: bad\nok')), stderr: Uint8List(0)));
      await expectLater(shell.run(serial, ['x']), throwsA(const PhoneShellError.failed('Error: bad')));
      expect(await shell.run(serial, ['x'], checkRefusal: false), 'Error: bad\nok');
      final failing = PhoneShell((args, {required timeout, required outputLimit}) async => AdbExecResult(status: 1, stdout: Uint8List(0), stderr: Uint8List(0)));
      await expectLater(failing.run(serial, ['x']), throwsA(const PhoneShellError.failed('adb exited with status 1')));
      final missing = PhoneShell((args, {required timeout, required outputLimit}) async => null);
      await expectLater(missing.run(serial, ['x']), throwsA(const PhoneShellError.adbNotFound()));
    });
  });

  group('FreeformSettingsGuard', () {
    test('journals before the first write, then applies both targets', () async {
      final log = <String>[];
      final adb = FakeAdb(globals: {'enable_freeform_support': '0', 'force_desktop_mode_on_external_displays': '1'}, log: log);
      final store = _LoggingStore(log);
      final guard = FreeformSettingsGuard(PhoneShell(adb.call), store);
      await guard.prepare(serial);
      final firstPut = log.indexWhere((l) => l.startsWith('adb:settings put'));
      final save = log.indexWhere((l) => l.startsWith('save:'));
      expect(save, greaterThanOrEqualTo(0));
      expect(save, lessThan(firstPut), reason: 'the journal is on disk before the phone changes');
      expect(adb.globals, {'enable_freeform_support': '1', 'force_desktop_mode_on_external_displays': '0'});
      expect(FreeformSettingsPlan.decodeJournals(store.data), [
        const FreeformSettingsJournal(phoneSerialNo: 'R58N123ABC', originals: {
          GlobalSetting.enableFreeformSupport: SettingValue.int(0),
          GlobalSetting.forceDesktopModeOnExternalDisplays: SettingValue.int(1),
        }),
      ]);
      expect(guard.hasPendingRestore, isTrue);

      // Restore puts the phone's own values back and forgets the journal.
      expect(await guard.restore(serial), isTrue);
      expect(adb.globals, {'enable_freeform_support': '0', 'force_desktop_mode_on_external_displays': '1'});
      expect(store.data, isNull);
      expect(guard.hasPendingRestore, isFalse);
    });

    test('settings already right are never written or journaled', () async {
      final adb = FakeAdb(globals: {'enable_freeform_support': '1', 'force_desktop_mode_on_external_displays': '0'});
      final store = MemoryJournalStore();
      await FreeformSettingsGuard(PhoneShell(adb.call), store).prepare(serial);
      expect(store.writes, isEmpty);
      expect(adb.log.where((l) => l.contains('settings put')), isEmpty);
    });

    test('an unset original is deleted again, and a refused write keeps the journal', () async {
      final adb = FakeAdb(globals: {'force_desktop_mode_on_external_displays': '0'});
      final store = MemoryJournalStore();
      final guard = FreeformSettingsGuard(PhoneShell(adb.call), store);
      await guard.prepare(serial);
      expect(adb.globals['enable_freeform_support'], '1');
      await guard.restore(serial);
      expect(adb.globals.containsKey('enable_freeform_support'), isFalse);
      expect(adb.log.contains('adb:settings delete global enable_freeform_support'), isTrue);

      final stuck = FakeAdb(globals: {'force_desktop_mode_on_external_displays': '0'})..failPuts = true;
      final g2 = FreeformSettingsGuard(PhoneShell(stuck.call), MemoryJournalStore());
      await expectLater(g2.prepare(serial), throwsA(FreeformGuardError.notApplied));
      expect(g2.hasPendingRestore, isTrue);
    });

    test('a journal for another phone is left alone', () async {
      final store = MemoryJournalStore()
        ..data = FreeformSettingsPlan.encodeJournals([const FreeformSettingsJournal(phoneSerialNo: 'OTHERPHONE', originals: {GlobalSetting.enableFreeformSupport: SettingValue.int(0)})]);
      final adb = FakeAdb();
      expect(await FreeformSettingsGuard(PhoneShell(adb.call), store).restore(serial), isTrue);
      expect(adb.log.where((l) => l.contains('settings')), isEmpty);
      expect(store.data, isNotNull);
    });

    test('screen off is journaled and powered back on with the legacy fallback', () async {
      final adb = FakeAdb();
      final store = MemoryJournalStore();
      final guard = FreeformSettingsGuard(PhoneShell(adb.call), store);
      await guard.markDisplayPoweredOff(serial);
      expect(FreeformSettingsPlan.decodeJournals(store.data).single.displayPoweredOff, isTrue);
      expect(await guard.restore(serial), isTrue);
      expect(adb.log, containsAllInOrder(['adb:cmd display power-reset 0', 'adb:cmd display power-on 0']));
      expect(store.data, isNull);
    });
  });

  group('PhoneTaskClient', () {
    test('captures a virtual display through its SurfaceFlinger id and checks the PNG', () async {
      final adb = FakeAdb()
        ..sf = 'Display 11529215047526643762 (virtual, "scrcpy")\n   layerFilter={layerStack=91 toInternalDisplay=false }\n'
        ..screencap = Uint8List.fromList([...PngProbe.signature, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52, 0, 0, 7, 128, 0, 0, 4, 56, 8, 6, 0, 0, 0, 1, 2, 3, 4]);
      final client = PhoneTaskClient(PhoneShell(adb.call));
      expect(await client.capturePng(serial, 91, maxBytes: 1 << 20), isNotNull);
      expect(adb.calls.last, ['-s', serial, 'exec-out', 'screencap', '-d', '11529215047526643762', '-p']);
      expect(await client.capturePng(serial, 92, maxBytes: 1 << 20), isNull);
      adb.screencap = Uint8List.fromList(utf8.encode('not a png at all, just some text bytes'));
      expect(await client.capturePng(serial, null, maxBytes: 1 << 20), isNull);
    });

    test('resizes coalesce: a burst costs at most two round trips', () async {
      final adb = FakeAdb()..gate = Completer<void>();
      final client = PhoneTaskClient(PhoneShell(adb.call));
      final a = PixelRect.of(0, 0, 100, 100)!;
      final first = client.resize(serial, [(taskId: 1, bounds: a)]);
      final second = client.resize(serial, [(taskId: 2, bounds: a)]);
      final third = client.resize(serial, [(taskId: 3, bounds: a)]);
      adb.gate!.complete();
      await Future.wait([first, second, third]);
      final resizes = adb.log.where((l) => l.contains('task resize')).toList();
      expect(resizes, ['adb:cmd activity task resize 1 0 0 100 100', 'adb:cmd activity task resize 3 0 0 100 100']);
    });

    test('focus raises with the launcher intent and puts the bounds back', () async {
      final adb = FakeAdb();
      final client = PhoneTaskClient(PhoneShell(adb.call));
      final w = PhoneTask(taskId: 9, rootTaskId: 9, displayId: 91, component: 'com.a.b/com.a.b.Main', bounds: PixelRect.of(10, 20, 500, 600)!, isVisible: true, zOrder: 0);
      await client.focusWindow(serial, w, 91);
      expect(adb.log.last,
          'adb:cmd activity start-activity --display 91 -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n com.a.b/.Main ; cmd activity task resize 9 10 20 500 600');
    });
  });

  group('PhoneQuickActions', () {
    late FakeAdb adb;
    late List<String> toasts;
    PhoneQuickActions make({bool? hotspot, bool overWifi = false}) {
      adb = FakeAdb();
      toasts = [];
      return PhoneQuickActions(
        tasks: PhoneTaskClient(PhoneShell(adb.call)),
        serial: () => serial,
        toast: (icon, title, [detail = '']) => toasts.add(title),
        copyImage: (_) async => true,
        overWifi: () => overWifi,
        hotspot: () => hotspot,
      );
    }

    bool sentWifi() => adb.log.any((l) => l.contains('set-wifi-enabled'));
    bool sentAirplane() => adb.log.any((l) => l.contains('airplane-mode'));

    test('Wi-Fi is refused on the hotspot and when the hotspot is unknown', () async {
      for (final hs in [true, null]) {
        final q = make(hotspot: hs);
        q.toggleSystem(PhoneSystemToggle.wifi);
        await q.idle;
        expect(sentWifi(), isFalse, reason: 'hotspot=$hs');
        expect(toasts.single, isNot(contains(' off')));
      }
    });

    test('Airplane on is refused on the hotspot; off is allowed', () async {
      final q = make(hotspot: true);
      q.toggleSystem(PhoneSystemToggle.airplane);
      await q.idle;
      expect(sentAirplane(), isFalse);
      final q2 = make(hotspot: true);
      adb.systemRead = 'airplane_mode_on=1';
      q2.toggleSystem(PhoneSystemToggle.airplane);
      await q2.idle;
      expect(adb.log.any((l) => l.contains('airplane-mode disable')), isTrue);
    });

    test('off the hotspot Wi-Fi toggles, unless that cuts the Wi-Fi link', () async {
      final q = make(hotspot: false);
      q.toggleSystem(PhoneSystemToggle.wifi);
      await q.idle;
      expect(adb.log.any((l) => l.contains('set-wifi-enabled disabled')), isTrue);
      expect(toasts.single, 'Wi-Fi off');
      final q2 = make(hotspot: false, overWifi: true);
      q2.toggleSystem(PhoneSystemToggle.wifi);
      await q2.idle;
      expect(sentWifi(), isFalse);
      expect(toasts.single, 'Wi-Fi stays on');
    });

    test('other toggles and the ringer are never blocked by the hotspot rule', () async {
      final q = make(hotspot: null);
      q.toggleSystem(PhoneSystemToggle.bluetooth);
      q.cycleRinger();
      await q.idle;
      expect(adb.log.any((l) => l.contains('bluetooth_manager enable')), isTrue);
      expect(adb.log.any((l) => l.contains('set-ringer-mode VIBRATE')), isTrue);
      expect(toasts, ['Bluetooth on', 'Ringer: Vibrate']);
    });

    test('no phone: nothing is sent', () async {
      final q = PhoneQuickActions(
        tasks: PhoneTaskClient(PhoneShell(FakeAdb().call)),
        serial: () => null,
        toast: (icon, title, [detail = '']) => toasts.add(title),
        copyImage: (_) async => true,
        overWifi: () => false,
        hotspot: () => false,
      );
      toasts = [];
      q.sendKey(NavigationKey.back, 0);
      expect(toasts, ['Phone not reachable']);
    });
  });
}

class _LoggingStore extends MemoryJournalStore {
  _LoggingStore(this.log);
  final List<String> log;
  @override
  void save(String? d) {
    log.add('save:${d == null ? 'null' : 'data'}');
    super.save(d);
  }
}
