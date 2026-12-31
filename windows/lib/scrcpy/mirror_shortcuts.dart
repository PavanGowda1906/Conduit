// Mirror Mode hotkeys (port of ShortcutCoordinator.performMirror) and the camera recording action.
// Keys go to the phone as `adb -s <serial> shell input -d <display> keyevent <code>` (argument
// array, digits only); a Flex Display mirror gets them on its own virtual display.
//
// Not wired yet (the Mac's PhoneQuickActions): Toggle Phone Screen Off and Screenshot to
// Clipboard (needs image clipboard support), so `mirror.screenOff` / `mirror.screenshot` /
// `action.screenshot` stay no-ops. scrcpy's own window shortcuts (Alt+O screen off) still work.

import 'dart:async';

import 'package:flutter/foundation.dart';

import '../shortcuts/keyboard_shortcuts.dart';
import '../shortcuts/shortcut_dispatcher.dart';
import 'adb_runner.dart';
import 'camera_recording_controller.dart';
import 'session_manager.dart';
import 'wireless_scrcpy_helpers.dart';

/// Android `KeyEvent` codes sent with `input keyevent`.
enum PhoneKey {
  home(3),
  back(4),
  volumeUp(24),
  volumeDown(25),
  appSwitch(187);

  const PhoneKey(this.code);
  final int code;
}

/// `-s <serial> shell input -d <display> keyevent <code>`; serial: USB or the bridge only.
List<String> phoneKeyArgs(String serial, PhoneKey key, {int display = 0}) {
  if (!WirelessScrcpy.isUsbSerial(serial) && !WirelessScrcpy.isBridgeSerial(serial)) throw ArgumentError('invalid adb serial');
  if (display < 0 || display > 0x7fffffff) throw ArgumentError('invalid display id');
  return ['-s', serial, 'shell', 'input', '-d', '$display', 'keyevent', '${key.code}'];
}

/// Registers the Mirror Mode actions and Toggle Camera Recording, and keeps the Mirror Mode scope
/// bound to the running mirror's scrcpy pid. Returns a callback that undoes it.
VoidCallback registerMirrorShortcuts({
  required ShortcutDispatcher shortcuts,
  required ScrcpySessionManager scrcpy,
  required CameraRecordingController recorder,
  required AdbRun adb,
}) {
  void key(PhoneKey k, {bool onMirrorDisplay = true}) {
    final serial = scrcpy.serialOf(ScrcpySessionKey.screen);
    if (serial == null || !scrcpy.isRunning(ScrcpySessionKey.screen)) return;
    final display = onMirrorDisplay ? (scrcpy.virtualDisplay(ScrcpySessionKey.screen)?.displayId ?? 0) : 0;
    unawaited(adb(phoneKeyArgs(serial, k, display: display), timeout: const Duration(seconds: 5)));
  }

  final offs = <VoidCallback>[
    shortcuts.register(ShortcutAction.mirrorBack, () => key(PhoneKey.back)),
    shortcuts.register(ShortcutAction.mirrorHome, () => key(PhoneKey.home)),
    shortcuts.register(ShortcutAction.mirrorRecents, () => key(PhoneKey.appSwitch)),
    shortcuts.register(ShortcutAction.mirrorVolumeUp, () => key(PhoneKey.volumeUp, onMirrorDisplay: false)),
    shortcuts.register(ShortcutAction.mirrorVolumeDown, () => key(PhoneKey.volumeDown, onMirrorDisplay: false)),
    // Runtime rotation exists only in the patched macOS client; elsewhere this is a no-op.
    shortcuts.register(ShortcutAction.mirrorRotate, () => scrcpy.rotateDisplay(ScrcpySessionKey.screen, 1)),
    shortcuts.register(ShortcutAction.mirrorStop, () => scrcpy.stop(ScrcpySessionKey.screen)),
    shortcuts.register(ShortcutAction.toggleCameraRecording, () {
      if (recorder.canToggle) recorder.toggle();
    }),
  ];

  int? lastPid;
  void syncPid() {
    final pid = scrcpy.pid(ScrcpySessionKey.screen);
    if (pid == lastPid) return;
    lastPid = pid;
    shortcuts.setScopeForegroundPids(ShortcutScope.mirrorMode, pid == null ? const {} : {pid});
  }

  scrcpy.addListener(syncPid);
  return () {
    scrcpy.removeListener(syncPid);
    for (final off in offs) {
      off();
    }
    shortcuts.setScopeForegroundPids(ShortcutScope.mirrorMode, const {});
  };
}
