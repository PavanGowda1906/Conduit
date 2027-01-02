// Ports PcModeCoreTests (phase, journal, settings, planner) to the Windows port. Planner cases
// keep the Mac's screens, converted to physical pixels (points x scale) with a top-left origin.

import 'dart:convert';

import 'package:conduit_windows/pcmode/desktop_display_planner.dart';
import 'package:conduit_windows/pcmode/pc_mode_core.dart';
import 'package:conduit_windows/pcmode/pc_mode_taskbar_core.dart';
import 'package:conduit_windows/pcmode/phone_shell_command.dart';
import 'package:conduit_windows/scrcpy/pc_mode_settings.dart';
import 'package:conduit_windows/scrcpy/scrcpy_output.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  const display = VirtualDisplayInfo(width: 2928, height: 1744, dpi: 320, displayId: 42);

  group('PcModePhase', () {
    test('normal lifecycle', () {
      PcModePhase p = PcModePhase.idle;
      p = p.handling(PcModeEvent.start);
      expect(p, PcModePhase.preparing);
      p = p.handling(PcModeEvent.prepared);
      expect(p, PcModePhase.launching);
      p = p.handling(PcModeEvent.displayReadyWith(display));
      expect(p, const PcModeRunning(display));
      expect(p.display, display);
      p = p.handling(PcModeEvent.stop);
      expect(p, PcModePhase.stopping);
      p = p.handling(PcModeEvent.ended);
      expect(p, PcModePhase.idle);
      expect(p.isActive, isFalse);
    });

    test('stop during preparation wins over late events', () {
      var p = PcModePhase.preparing.handling(PcModeEvent.stop);
      expect(p, PcModePhase.stopping);
      p = p.handling(PcModeEvent.prepared);
      expect(p, PcModePhase.stopping);
      p = p.handling(PcModeEvent.displayReadyWith(display));
      expect(p, PcModePhase.stopping);
      expect(p.handling(PcModeEvent.ended), PcModePhase.idle);
    });

    test('ignores events that do not apply', () {
      expect(PcModePhase.idle.handling(PcModeEvent.stop), PcModePhase.idle);
      expect(PcModePhase.idle.handling(PcModeEvent.displayReadyWith(display)), PcModePhase.idle);
      expect(const PcModeRunning(display).handling(PcModeEvent.start), const PcModeRunning(display));
      expect(const PcModeRunning(display).handling(PcModeEvent.failed), const PcModeRunning(display));
      expect(PcModePhase.launching.handling(PcModeEvent.failed), PcModePhase.idle);
      expect(const PcModeRunning(display).handling(PcModeEvent.ended), PcModePhase.idle);
    });
  });

  group('FreeformSettingsPlan', () {
    const s1 = 'TESTSERIAL00001', s2 = 'R58N123ABC';
    const freeform = GlobalSetting.enableFreeformSupport, forced = GlobalSetting.forceDesktopModeOnExternalDisplays;

    test('parses settings values strictly', () {
      expect(SettingValue.parse('null\n'), SettingValue.unset);
      expect(SettingValue.parse('0'), const SettingValue.int(0));
      expect(SettingValue.parse(' 1\r\n'), const SettingValue.int(1));
      for (final bad in ['', '-1', '1 0', 'true', 'Exception', '١', '1234567890', '0x1', '+1']) {
        expect(SettingValue.parse(bad), isNull, reason: bad);
      }
      expect(FreeformSettingsPlan.needsChange(SettingValue.unset, 1), isTrue);
      expect(FreeformSettingsPlan.needsChange(const SettingValue.int(1), 0), isTrue);
      expect(FreeformSettingsPlan.needsChange(const SettingValue.int(0), 0), isFalse);
    });

    test('targets freeform on and forced desktop off', () {
      expect({for (final t in FreeformSettingsPlan.targets) t.setting: t.value}, {freeform: 1, forced: 0});
    });

    test('journals round trip and keep the oldest record', () {
      const first = FreeformSettingsJournal(phoneSerialNo: s1, originals: {forced: SettingValue.int(1)});
      const later = FreeformSettingsJournal(phoneSerialNo: s1, originals: {forced: SettingValue.int(0), freeform: SettingValue.unset});
      const other = FreeformSettingsJournal(phoneSerialNo: s2, originals: {freeform: SettingValue.int(0)});
      final list = FreeformSettingsPlan.adding(other, FreeformSettingsPlan.adding(later, [first]));
      expect(list.length, 2);
      expect(list[0].originals, {forced: const SettingValue.int(1), freeform: SettingValue.unset});
      expect(list[1], other);
      expect(FreeformSettingsPlan.decodeJournals(FreeformSettingsPlan.encodeJournals(list)), list);
      expect(FreeformSettingsPlan.decodeJournals('garbage'), isEmpty);
      expect(FreeformSettingsPlan.decodeJournals(null), isEmpty);
      final bad = FreeformSettingsPlan.encodeJournals([const FreeformSettingsJournal(phoneSerialNo: 'a b;c', originals: {freeform: SettingValue.unset})]);
      expect(FreeformSettingsPlan.decodeJournals(bad), isEmpty);
    });

    test('journals drop unknown settings and read the first format', () {
      const tampered = '[{"phoneSerialNo":"R58N123ABC","originals":{"adb_enabled":{"int":{"_0":0}},"enable_freeform_support":{"unset":{}}}}]';
      expect(FreeformSettingsPlan.decodeJournals(tampered), [const FreeformSettingsJournal(phoneSerialNo: s2, originals: {freeform: SettingValue.unset})]);
      const legacy = '[{"phoneSerialNo":"R58N123ABC","enableFreeformSupport":{"int":{"_0":0}}}]';
      expect(FreeformSettingsPlan.decodeJournals(legacy), [const FreeformSettingsJournal(phoneSerialNo: s2, originals: {freeform: SettingValue.int(0)})]);
    });

    test('screen off flag round trips and old journals decode without it', () {
      const journal = FreeformSettingsJournal(phoneSerialNo: s1, originals: {freeform: SettingValue.int(0)}, displayPoweredOff: true);
      final data = FreeformSettingsPlan.encodeJournals([journal]);
      expect(FreeformSettingsPlan.decodeJournals(data), [journal]);
      const old = '[{"phoneSerialNo":"R58N123ABC","originals":{"enable_freeform_support":{"unset":{}}}}]';
      expect(FreeformSettingsPlan.decodeJournals(old).first.displayPoweredOff, isFalse);
      const odd = '[{"phoneSerialNo":"R58N123ABC","originals":{"enable_freeform_support":{"unset":{}}},"displayPoweredOff":"yes"}]';
      expect(FreeformSettingsPlan.decodeJournals(odd).first.displayPoweredOff, isFalse);
    });

    test('a flag-only journal survives decoding', () {
      const flagOnly = FreeformSettingsJournal(phoneSerialNo: s2, originals: {}, displayPoweredOff: true);
      const empty = FreeformSettingsJournal(phoneSerialNo: s1, originals: {});
      expect(flagOnly.isEmpty, isFalse);
      expect(empty.isEmpty, isTrue);
      expect(FreeformSettingsPlan.decodeJournals(FreeformSettingsPlan.encodeJournals([flagOnly, empty])), [flagOnly]);
      expect(FreeformSettingsPlan.decodeJournals('[{"phoneSerialNo":"R58N123ABC","originals":{},"displayPoweredOff":true}]'), [flagOnly]);
    });

    test('marking and clearing the screen off flag', () {
      const other = FreeformSettingsJournal(phoneSerialNo: s2, originals: {freeform: SettingValue.int(0)});
      var list = FreeformSettingsPlan.markingDisplayPoweredOff(s1, [other]);
      expect(list, [other, const FreeformSettingsJournal(phoneSerialNo: s1, originals: {}, displayPoweredOff: true)]);
      expect(FreeformSettingsPlan.markingDisplayPoweredOff(s1, list), list);
      list = FreeformSettingsPlan.adding(const FreeformSettingsJournal(phoneSerialNo: s1, originals: {forced: SettingValue.int(1)}), list);
      expect(list[1], const FreeformSettingsJournal(phoneSerialNo: s1, originals: {forced: SettingValue.int(1)}, displayPoweredOff: true));
      expect(FreeformSettingsPlan.clearingDisplayPoweredOff(s1, list),
          [other, const FreeformSettingsJournal(phoneSerialNo: s1, originals: {forced: SettingValue.int(1)})]);
      expect(FreeformSettingsPlan.removingOriginals(s1, list), [other, const FreeformSettingsJournal(phoneSerialNo: s1, originals: {}, displayPoweredOff: true)]);
      expect(FreeformSettingsPlan.clearingDisplayPoweredOff('NOPE', list), list);
    });

    test('clearing the last thing removes the journal', () {
      const other = FreeformSettingsJournal(phoneSerialNo: s2, originals: {freeform: SettingValue.int(0)});
      final flagOnly = FreeformSettingsPlan.markingDisplayPoweredOff(s1, [other]);
      expect(FreeformSettingsPlan.clearingDisplayPoweredOff(s1, flagOnly), [other]);
      final settingsOnly = [const FreeformSettingsJournal(phoneSerialNo: s1, originals: {freeform: SettingValue.unset}), other];
      expect(FreeformSettingsPlan.removingOriginals(s1, settingsOnly), [other]);
      final both = FreeformSettingsPlan.markingDisplayPoweredOff(s1, settingsOnly);
      expect(FreeformSettingsPlan.clearingDisplayPoweredOff(s1, FreeformSettingsPlan.removingOriginals(s1, both)), [other]);
    });

    test('the journal is the Mac JSON shape', () {
      final json = jsonDecode(FreeformSettingsPlan.encodeJournals([const FreeformSettingsJournal(phoneSerialNo: s1, originals: {freeform: SettingValue.int(0)})]));
      expect(json, [
        {'phoneSerialNo': s1, 'originals': {'enable_freeform_support': {'int': {'_0': 0}}}, 'displayPoweredOff': false},
      ]);
    });
  });

  group('PcModeSettings (shared model)', () {
    test('round trips and defaults missing fields', () {
      const s = PcModeSettings(resolution: PcModeResolution.fixed(2560, 1440, 200), density: DesktopDensity.compact, style: DesktopWindowStyle.windowed, screenId: '3', audioEnabled: false);
      final back = PcModeSettings.fromJson(jsonDecode(jsonEncode(s.toJson())));
      expect(back.resolution, s.resolution);
      expect(back.density, s.density);
      expect(back.style, s.style);
      expect(back.audioEnabled, isFalse);
      final bad = PcModeSettings.fromJson(jsonDecode('{"fixedWidth":10,"fixedHeight":1080,"fixedDpi":160,"density":"huge","style":"windowed"}'));
      expect(bad.resolution.isMatchScreen, isTrue);
      expect(bad.density, DesktopDensity.standard);
      expect(bad.style, DesktopWindowStyle.windowed);
      expect(PcModeRightClick.fromRaw('back').mouseBind, 'bhsn:++++');
      expect(PcModeRightClick.fromRaw('junk'), PcModeRightClick.contextMenu);
    });
  });

  group('DesktopDisplayPlanner', () {
    // 13" MacBook Air: 1470x956 pt at 2x, 33 pt menu bar: a 2940x1846 px work area.
    const air = DesktopScreenGeometry(frame: ScreenRect(0, 0, 2940, 1912), workArea: ScreenRect(0, 66, 2940, 1846), scale: 2);

    test('2x laptop is pixel exact at 240 dpi', () {
      final p = DesktopDisplayPlanner.plan(screen: air)!;
      expect((p.width, p.height), (2928, 1744));
      expect(p.dpi, 240);
      expect(p.isPixelExact, isTrue);
      expect(p.borderless, isTrue);
      expect(p.window, const ScreenRect(6, 66 + 1846 - 96 - 1744, 2928, 1744));
      expect(p.taskbar, const ScreenRect(0, 66 + 1846 - 96, 2940, 96));
      expect(p.window.bottom, p.taskbar.y);
      expect(p.scrcpyWindowFrame.width, 2928);
    });

    test('density changes only the dpi', () {
      final compact = DesktopDisplayPlanner.plan(density: DesktopDensity.compact, screen: air)!;
      final large = DesktopDisplayPlanner.plan(density: DesktopDensity.large, screen: air)!;
      expect((compact.dpi, large.dpi), (208, 288));
      expect((compact.width, large.width), (2928, 2928));
    });

    test('1x monitor right of the primary', () {
      const ext = DesktopScreenGeometry(frame: ScreenRect(2940, 0, 1440, 900), workArea: ScreenRect(2940, 0, 1440, 875), scale: 1);
      final p = DesktopDisplayPlanner.plan(screen: ext)!;
      expect((p.width, p.height), (1440, 816));
      expect(p.dpi, 120);
      expect(p.isPixelExact, isTrue);
      expect(p.window, const ScreenRect(2940, 875 - 48 - 816, 1440, 816));
      expect(p.taskbar, const ScreenRect(2940, 827, 1440, 48));
    });

    test('monitor with a negative origin', () {
      const left = DesktopScreenGeometry(frame: ScreenRect(-1920, 200, 1920, 1080), workArea: ScreenRect(-1920, 200, 1920, 1040), scale: 1);
      final p = DesktopDisplayPlanner.plan(screen: left)!;
      expect((p.width, p.height), (1920, 992));
      expect(p.window.x, -1920);
      expect(p.taskbar.y, 200 + 1040 - 48);
    });

    test('150% scaling on a 1080p laptop', () {
      const laptop = DesktopScreenGeometry(frame: ScreenRect(0, 0, 1920, 1080), workArea: ScreenRect(0, 0, 1920, 1032), scale: 1.5);
      final p = DesktopDisplayPlanner.plan(screen: laptop)!;
      expect(p.taskbar.height, 72);
      expect((p.width, p.height), (1920, 960));
      expect(p.dpi, 180);
      expect(p.isPixelExact, isTrue);
      // Matches the Mirror card's preview, which works in logical px.
      final preview = PcModeSettings.matchScreenPlan(visibleWidth: 1920 / 1.5, visibleHeight: 1032 / 1.5, scale: 1.5)!;
      expect((preview.width, preview.height, preview.dpi), (p.width, p.height, p.dpi));
    });

    test('large screens are capped at the encoder limit', () {
      const xdr = DesktopScreenGeometry(frame: ScreenRect(0, 0, 6016, 3384), workArea: ScreenRect(0, 50, 6016, 3334), scale: 2);
      final p = DesktopDisplayPlanner.plan(screen: xdr)!;
      expect(p.width <= 3840 && p.height <= 2160, isTrue);
      expect(p.width % 16 == 0 && p.height % 16 == 0, isTrue);
      expect(p.isPixelExact, isFalse);
      expect(p.window.width, 6016);
      expect(p.window.height <= 3334 - 96, isTrue);
      expect(p.dpi, (160 * 0.75 * p.width / 3008).round());
    });

    test('windowed style leaves room for the title bar', () {
      final p = DesktopDisplayPlanner.plan(style: DesktopWindowStyle.windowed, screen: air)!;
      expect(p.borderless, isFalse);
      expect(p.height, 1680);
      expect(p.window.y - 64 >= air.workArea.y, isTrue);
      expect(p.taskbar.width, p.window.width);
      expect(p.taskbar.x, p.window.x);
    });

    test('fixed presets keep their size and dpi', () {
      final fill = DesktopDisplayPlanner.plan(resolution: const PcModeResolution.fixed(1920, 1080, 160), screen: air)!;
      expect((fill.width, fill.height, fill.dpi), (1920, 1080, 160));
      expect(fill.window.width, 2940);
      expect(fill.isPixelExact, isFalse);
      final windowed = DesktopDisplayPlanner.plan(resolution: const PcModeResolution.fixed(1920, 1080, 160), style: DesktopWindowStyle.windowed, screen: air)!;
      expect((windowed.window.width, windowed.window.height), (1920, 1080));
      expect(windowed.isPixelExact, isTrue);
    });

    test('rejects tiny screens and invalid presets', () {
      const tiny = DesktopScreenGeometry(frame: ScreenRect(0, 0, 200, 150), workArea: ScreenRect(0, 0, 200, 150), scale: 1);
      expect(DesktopDisplayPlanner.plan(screen: tiny), isNull);
      expect(DesktopDisplayPlanner.plan(resolution: const PcModeResolution.fixed(10, 1080, 160), screen: air), isNull);
    });
  });
}
