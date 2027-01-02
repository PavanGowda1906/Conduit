import 'dart:convert';

import 'package:conduit_windows/bridge/models.dart';
import 'package:conduit_windows/bridge/settings_json.dart';
import 'package:flutter_test/flutter_test.dart';

AppSettings _again(AppSettings s) => settingsFromJson(jsonDecode(jsonEncode(settingsToJson(s))));

void main() {
  test('defaults and a fully changed set survive storage', () {
    expect(_again(const AppSettings()), const AppSettings());
    const all = AppSettings(
      activePhoneId: 'p1',
      onboardingDone: true,
      connection: ConnectionSettings(
        transportMode: TransportMode.wifiOnly,
        useNetworkCable: true,
        cableInterfaceIndex: 7,
        wirelessScrcpyEnabled: true,
        hideSensitiveApps: false,
        notificationRules: {'com.example.a': AlertRule.hide, 'com.example.b': AlertRule.quiet},
      ),
      alerts: AlertSettings(
        overlayEnabled: false,
        overlayPosition: OverlayPosition.bottomRight,
        overlayTimeout: Duration(seconds: 9),
        focusModeBehavior: FocusBehavior.suppress,
        callOverlayEnabled: false,
        genericSystemToast: true,
        otpActions: false,
      ),
      clipboard: ClipboardSettings(syncEnabled: false),
      files: FileSettings(incomingFolder: '/sdcard/X', confirmDelete: false),
      mirror: MirrorSettings(
        keepAwake: false,
        engine: MirrorEngine.native,
        options: MirrorOptions(maxSize: 1, bitrate: 2, maxFps: 3, rotation: MirrorRotation.rot90, screenOff: true, stayAwake: false, showTouches: true, engine: MirrorEngine.native),
      ),
      shell: ShellSettings(startMinimized: true, startOnLogin: true, closeToTray: false, mediaControls: true, jumpList: false, taskbarBadge: false, hotkeys: [HotkeyBinding(actionId: 'mirror', chord: 'Ctrl+Alt+M', enabled: false)]),
      appearance: AppearanceSettings(look: AppLook.liquidGlass, themeId: 'monet:sage', reduceMotion: true, compact: true, colorMode: ColorMode.light, glassTint: 1),
      advanced: AdvancedSettings(vaultLockEnabled: true, bleProximityLock: true, proximityGraceSeconds: 5),
    );
    expect(_again(all), all);
  });

  test('damaged or unknown values fall back one by one', () {
    for (final junk in [null, 3, 'x', <Object?>[], <String, Object?>{}]) {
      expect(settingsFromJson(junk), const AppSettings());
    }
    final s = settingsFromJson({
      'onboardingDone': 'yes',
      'connection': {'transportMode': 'carrierPigeon', 'hideSensitiveApps': null, 'useNetworkCable': true, 'notificationRules': {'a.b': 'nope', 'c.d': 'hide'}},
      'alerts': 7,
      'shell': {'hotkeys': [1, {'actionId': 'a'}, {'actionId': 'a', 'chord': 'Ctrl+K'}]},
      'appearance': {'glassTint': 9},
    });
    expect(s.onboardingDone, isFalse);
    expect(s.connection.transportMode, TransportMode.auto);
    expect(s.connection.hideSensitiveApps, isTrue, reason: 'privacy default');
    expect(s.connection.useNetworkCable, isTrue);
    expect(s.connection.notificationRules, {'c.d': AlertRule.hide});
    expect(s.shell.hotkeys, [const HotkeyBinding(actionId: 'a', chord: 'Ctrl+K')]);
    expect(s.appearance.glassTint, 1);
  });
}
