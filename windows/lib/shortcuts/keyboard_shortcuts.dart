// Port of Helpers/KeyboardShortcuts.swift: scopes, every bindable action with its default, key combos
// as Windows virtual-key codes plus RegisterHotKey modifier bits, display strings ("Ctrl+Alt+B", or
// "⌃⌥B"-style glyphs on macOS dev builds) and validation / conflict rules. Pure: no I/O, no
// dart:io (the style comes from `defaultTargetPlatform`, and every display call takes an explicit
// style for tests).
//
// Windows default mapping (Mac -> Windows), and why:
//
// | Action(s)                         | Mac        | Windows          | Note                                    |
// |-----------------------------------|------------|------------------|-----------------------------------------|
// | Go to Home ... Go to Settings     | ⌘1 ... ⌘6  | Ctrl+1 ... Ctrl+6 | ⌘ -> Ctrl (in-app, Conduit focused)    |
// | Open Settings                     | ⌘,         | Ctrl+,           | VS Code / Windows Terminal convention   |
// | Focus Search                      | ⌘F         | Ctrl+F           |                                         |
// | Refresh Current View              | ⌘R         | Ctrl+R           | (F5 is free for users who prefer it)    |
// | Toggle Mirror                     | ⌘M         | Ctrl+M           |                                         |
// | Mirror: Back / Home / Recents     | ⌃⌥B/H/R    | Ctrl+Alt+B/H/R   | see "⌃⌥ -> Ctrl+Alt" below              |
// | Mirror: Stop Mirroring            | ⌃⌥Q        | Ctrl+Alt+F4      | not Q: AltGr+Q types @ (German), see below |
// | PC: Snap Left / Right, Monocle    | ⌃⌥← → ↑    | Ctrl+Alt+Left/Right/Up |                                   |
// | PC: Layout 1 ... 5                | ⌃⌥1 ... 5  | Ctrl+Alt+1 ... 5 |                                         |
// | PC: Focus Next / Previous Window  | ⌃⌥J / K    | Ctrl+Alt+J / K   |                                         |
// | PC: Close Focused Window          | ⌃⌥W        | Ctrl+Alt+W       |                                         |
// | PC: Toggle App Drawer             | ⌃⌥Space    | Ctrl+Alt+Space   |                                         |
// | everything else                   | unassigned | unassigned       |                                         |
//
// ⌃⌥ -> Ctrl+Alt (not Win+Alt): Windows owns most Win+Alt and Ctrl+Win combinations (Win+Alt+B
// HDR, Win+Alt+R / G Game Bar recording, Win+Alt+K mic mute, Win+Alt+1..9 taskbar jump lists,
// Win+Alt+Up/Down snap, Ctrl+Win+Left/Right virtual desktops, Ctrl+Win+O/Q/S/C accessibility),
// so RegisterHotKey would refuse or shadow them. Ctrl+Alt is free in the shell and in scrcpy
// (whose own shortcuts use Alt or Win as MOD), which is exactly why the Mac picked ⌃⌥.
// Caveat: AltGr is Ctrl+Alt on Windows, so on layouts that type characters with AltGr the printable
// Ctrl+Alt defaults take those characters while the Mirror / PC Mode window is in front. Stop
// Mirroring (the one destructive default) therefore uses F4 (Alt+F4 closes windows), which AltGr
// never types. Remaining collisions: Ctrl+Alt+1..5 (French AltGr+2..5 = ~ # { [, Spanish AltGr+1..4
// = | @ # ~, German AltGr+2/3 = ² ³), Ctrl+Alt+B/W/K (Czech / Hungarian AltGr+B = {, W = |, K = &).
// Users on those layouts can rebind them in Settings.
//
// On macOS dev builds the bits map to the Mac keys (Ctrl -> ⌘, Alt -> ⌥, Shift -> ⇧, Win -> ⌃), so
// Ctrl+1 reads ⌘1 and Ctrl+Alt+B reads ⌥⌘B there. System scopes register nothing off Windows.

import 'package:flutter/foundation.dart' show defaultTargetPlatform, immutable, TargetPlatform;
import 'package:flutter/services.dart' show LogicalKeyboardKey, PhysicalKeyboardKey;

// MARK: - Style

/// How combos are written: Windows ("Ctrl+Shift+M") or macOS glyphs ("⇧⌘M") on dev builds.
enum KeyStyle {
  windows,
  mac;

  static KeyStyle get current => defaultTargetPlatform == TargetPlatform.macOS ? mac : windows;
}

// MARK: - Modifiers

/// RegisterHotKey `MOD_*` bits: 1 Alt, 2 Ctrl, 4 Shift, 8 Win. Other bits are dropped.
@immutable
class ShortcutModifiers {
  const ShortcutModifiers._(this.bits);

  factory ShortcutModifiers(int bits) => ShortcutModifiers._(bits & 0xF);

  final int bits;

  static const none = ShortcutModifiers._(0);
  static const alt = ShortcutModifiers._(0x1);
  static const ctrl = ShortcutModifiers._(0x2);
  static const shift = ShortcutModifiers._(0x4);
  static const win = ShortcutModifiers._(0x8);

  /// Ctrl+Alt, the Mirror Mode / PC Mode base (the Mac's ⌃⌥).
  static const ctrlAlt = ShortcutModifiers._(0x3);

  ShortcutModifiers operator |(ShortcutModifiers other) => ShortcutModifiers._(bits | other.bits);

  bool contains(ShortcutModifiers m) => bits & m.bits == m.bits;
  bool get isEmpty => bits == 0;

  /// Ctrl, Alt or Win: what turns a typing key into a shortcut. Shift alone does not.
  bool get hasChordModifier => bits & 0xB != 0;

  /// From the keyboard state. On macOS dev builds ⌘ is Ctrl and ⌃ is Win (see the header).
  static ShortcutModifiers fromPressed({
    required bool control,
    required bool alt,
    required bool shift,
    required bool meta,
    KeyStyle? style,
  }) {
    final mac = (style ?? KeyStyle.current) == KeyStyle.mac;
    var b = 0;
    if (mac ? meta : control) b |= 0x2;
    if (alt) b |= 0x1;
    if (shift) b |= 0x4;
    if (mac ? control : meta) b |= 0x8;
    return ShortcutModifiers._(b);
  }

  /// Windows: "Win+Ctrl+Alt+Shift" order (Microsoft's docs order). Mac: menu order `⌃⌥⇧⌘`.
  List<String> names(KeyStyle style) {
    if (style == KeyStyle.mac) {
      return [if (contains(win)) '⌃', if (contains(alt)) '⌥', if (contains(shift)) '⇧', if (contains(ctrl)) '⌘'];
    }
    return [if (contains(win)) 'Win', if (contains(ctrl)) 'Ctrl', if (contains(alt)) 'Alt', if (contains(shift)) 'Shift'];
  }

  /// "Ctrl+Alt+" or "⌥⌘": the live prefix while recording.
  String prefix(KeyStyle style) {
    final n = names(style);
    if (n.isEmpty) return '';
    return style == KeyStyle.mac ? n.join() : '${n.join('+')}+';
  }

  @override
  bool operator ==(Object other) => other is ShortcutModifiers && other.bits == bits;

  @override
  int get hashCode => bits.hashCode;

  @override
  String toString() => 'ShortcutModifiers(${names(KeyStyle.windows).join('+')})';
}

// MARK: - Key combo

/// One key plus modifiers. `vk` is the Windows virtual-key code (layout-aware for letters, like
/// RegisterHotKey's).
@immutable
class KeyCombo {
  const KeyCombo(this.vk, [this.modifiers = ShortcutModifiers.none]);

  final int vk;
  final ShortcutModifiers modifiers;

  String get keyName => VirtualKey.name(vk);

  bool get isFunctionKey => VirtualKey.isFunctionKey(vk);

  /// "Ctrl+Shift+M" on Windows, "⇧⌘M" on macOS dev builds.
  String get displayString => display(KeyStyle.current);

  String display(KeyStyle style) {
    if (style == KeyStyle.mac) return modifiers.prefix(style) + VirtualKey.name(vk, style: style);
    return [...modifiers.names(style), VirtualKey.name(vk)].join('+');
  }

  Map<String, Object> toJson() => {'keyCode': vk, 'modifiers': modifiers.bits};

  /// Rejects anything but int fields and key codes outside 1...254, so damaged prefs never register junk.
  static KeyCombo? fromJson(Object? json) {
    if (json is! Map) return null;
    final code = json['keyCode'], mods = json['modifiers'];
    if (code is! int || mods is! int || code < 1 || code > VirtualKey.maxKeyCode) return null;
    return KeyCombo(code, ShortcutModifiers(mods));
  }

  @override
  bool operator ==(Object other) => other is KeyCombo && other.vk == vk && other.modifiers == modifiers;

  @override
  int get hashCode => Object.hash(vk, modifiers);

  @override
  String toString() => 'KeyCombo(${display(KeyStyle.windows)})';
}

/// Windows virtual-key codes (`VK_*`), their display names and the Flutter key mapping.
abstract final class VirtualKey {
  static const maxKeyCode = 0xFE;

  static const backspace = 0x08, tab = 0x09, enter = 0x0D, escape = 0x1B, space = 0x20;
  static const pageUp = 0x21, pageDown = 0x22, end = 0x23, home = 0x24;
  static const left = 0x25, up = 0x26, right = 0x27, down = 0x28;
  static const insert = 0x2D, delete = 0x2E;
  static const comma = 0xBC;

  /// 'A' ... 'Z' are 0x41 ... 0x5A.
  static int letter(String c) => c.toUpperCase().codeUnitAt(0);

  /// `0` ... `9` are 0x30 ... 0x39.
  static int digit(int d) => 0x30 + d;

  /// F1 ... F24 are 0x70 ... 0x87.
  static int f(int n) => 0x6F + n;

  static bool isFunctionKey(int vk) => vk >= 0x70 && vk <= 0x87;

  /// Shift, Ctrl, Alt (either side), Win, Caps Lock, Num Lock: never a shortcut's key.
  static bool isModifierKey(int vk) =>
      const {0x10, 0x11, 0x12, 0x14, 0x5B, 0x5C, 0x90, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5}.contains(vk);

  /// Keys Conduit can name and bind (letters, digits, punctuation, navigation, F-keys, keypad, media).
  static bool isSupported(int vk) => _special.containsKey(vk) || _isLetterOrDigit(vk) || isFunctionKey(vk);

  static bool _isLetterOrDigit(int vk) => (vk >= 0x30 && vk <= 0x39) || (vk >= 0x41 && vk <= 0x5A);

  static const Map<int, String> _special = {
    0x08: 'Backspace', 0x09: 'Tab', 0x0D: 'Enter', 0x13: 'Pause', 0x1B: 'Esc', 0x20: 'Space',
    0x21: 'PgUp', 0x22: 'PgDn', 0x23: 'End', 0x24: 'Home', 0x25: 'Left', 0x26: 'Up', 0x27: 'Right',
    0x28: 'Down', 0x2C: 'PrtScn', 0x2D: 'Insert', 0x2E: 'Delete', 0x5D: 'Menu',
    0x60: 'Num 0', 0x61: 'Num 1', 0x62: 'Num 2', 0x63: 'Num 3', 0x64: 'Num 4', 0x65: 'Num 5',
    0x66: 'Num 6', 0x67: 'Num 7', 0x68: 'Num 8', 0x69: 'Num 9', 0x6A: 'Num *', 0x6B: 'Num +',
    0x6D: 'Num -', 0x6E: 'Num .', 0x6F: 'Num /', 0x91: 'ScrLk',
    0xAD: 'Mute', 0xAE: 'Volume Down', 0xAF: 'Volume Up', 0xB0: 'Next Track', 0xB1: 'Previous Track',
    0xB2: 'Stop Media', 0xB3: 'Play/Pause',
    0xBA: ';', 0xBB: '=', 0xBC: ',', 0xBD: '-', 0xBE: '.', 0xBF: '/', 0xC0: '`',
    0xDB: '[', 0xDC: r'\', 0xDD: ']', 0xDE: "'",
  };

  static const Map<int, String> _macGlyphs = {
    0x08: '⌫', 0x09: '⇥', 0x0D: '↩', 0x1B: '⎋', 0x2E: '⌦', 0x21: '⇞', 0x22: '⇟', 0x23: '↘', 0x24: '↖',
    0x25: '←', 0x26: '↑', 0x27: '→', 0x28: '↓',
  };

  static String name(int vk, {KeyStyle style = KeyStyle.windows}) {
    if (style == KeyStyle.mac) {
      final g = _macGlyphs[vk];
      if (g != null) return g;
    }
    if (_isLetterOrDigit(vk)) return String.fromCharCode(vk);
    if (isFunctionKey(vk)) return 'F${vk - 0x6F}';
    final s = _special[vk];
    if (s != null) return s;
    return 'Key ${vk.toRadixString(16).toUpperCase().padLeft(2, '0')}';
  }

  /// The VK for a Flutter key event: the logical key first (layout-aware letters, like Windows
  /// VKs), else the physical position (digits on AZERTY, punctuation). null for unknown keys.
  static int? fromKeys(LogicalKeyboardKey logical, PhysicalKeyboardKey physical) {
    final id = logical.keyId;
    if (id >= 0x61 && id <= 0x7A) return id - 0x20; // a-z
    if (id >= 0x30 && id <= 0x39) return id; // 0-9
    final l = _logical[logical];
    if (l != null) return l;
    return _physical[physical];
  }

  static final Map<LogicalKeyboardKey, int> _logical = {
    LogicalKeyboardKey.backspace: 0x08, LogicalKeyboardKey.tab: 0x09, LogicalKeyboardKey.enter: 0x0D,
    LogicalKeyboardKey.numpadEnter: 0x0D, LogicalKeyboardKey.pause: 0x13, LogicalKeyboardKey.escape: 0x1B,
    LogicalKeyboardKey.space: 0x20, LogicalKeyboardKey.pageUp: 0x21, LogicalKeyboardKey.pageDown: 0x22,
    LogicalKeyboardKey.end: 0x23, LogicalKeyboardKey.home: 0x24, LogicalKeyboardKey.arrowLeft: 0x25,
    LogicalKeyboardKey.arrowUp: 0x26, LogicalKeyboardKey.arrowRight: 0x27, LogicalKeyboardKey.arrowDown: 0x28,
    LogicalKeyboardKey.printScreen: 0x2C, LogicalKeyboardKey.insert: 0x2D, LogicalKeyboardKey.delete: 0x2E,
    LogicalKeyboardKey.contextMenu: 0x5D,
    LogicalKeyboardKey.numpad0: 0x60, LogicalKeyboardKey.numpad1: 0x61, LogicalKeyboardKey.numpad2: 0x62,
    LogicalKeyboardKey.numpad3: 0x63, LogicalKeyboardKey.numpad4: 0x64, LogicalKeyboardKey.numpad5: 0x65,
    LogicalKeyboardKey.numpad6: 0x66, LogicalKeyboardKey.numpad7: 0x67, LogicalKeyboardKey.numpad8: 0x68,
    LogicalKeyboardKey.numpad9: 0x69, LogicalKeyboardKey.numpadMultiply: 0x6A, LogicalKeyboardKey.numpadAdd: 0x6B,
    LogicalKeyboardKey.numpadSubtract: 0x6D, LogicalKeyboardKey.numpadDecimal: 0x6E,
    LogicalKeyboardKey.numpadDivide: 0x6F,
    LogicalKeyboardKey.f1: 0x70, LogicalKeyboardKey.f2: 0x71, LogicalKeyboardKey.f3: 0x72, LogicalKeyboardKey.f4: 0x73,
    LogicalKeyboardKey.f5: 0x74, LogicalKeyboardKey.f6: 0x75, LogicalKeyboardKey.f7: 0x76, LogicalKeyboardKey.f8: 0x77,
    LogicalKeyboardKey.f9: 0x78, LogicalKeyboardKey.f10: 0x79, LogicalKeyboardKey.f11: 0x7A, LogicalKeyboardKey.f12: 0x7B,
    LogicalKeyboardKey.f13: 0x7C, LogicalKeyboardKey.f14: 0x7D, LogicalKeyboardKey.f15: 0x7E, LogicalKeyboardKey.f16: 0x7F,
    LogicalKeyboardKey.f17: 0x80, LogicalKeyboardKey.f18: 0x81, LogicalKeyboardKey.f19: 0x82, LogicalKeyboardKey.f20: 0x83,
    LogicalKeyboardKey.f21: 0x84, LogicalKeyboardKey.f22: 0x85, LogicalKeyboardKey.f23: 0x86, LogicalKeyboardKey.f24: 0x87,
    LogicalKeyboardKey.scrollLock: 0x91,
    LogicalKeyboardKey.audioVolumeMute: 0xAD, LogicalKeyboardKey.audioVolumeDown: 0xAE,
    LogicalKeyboardKey.audioVolumeUp: 0xAF, LogicalKeyboardKey.mediaTrackNext: 0xB0,
    LogicalKeyboardKey.mediaTrackPrevious: 0xB1, LogicalKeyboardKey.mediaStop: 0xB2,
    LogicalKeyboardKey.mediaPlayPause: 0xB3,
    LogicalKeyboardKey.semicolon: 0xBA, LogicalKeyboardKey.equal: 0xBB, LogicalKeyboardKey.comma: 0xBC,
    LogicalKeyboardKey.minus: 0xBD, LogicalKeyboardKey.period: 0xBE, LogicalKeyboardKey.slash: 0xBF,
    LogicalKeyboardKey.backquote: 0xC0, LogicalKeyboardKey.bracketLeft: 0xDB, LogicalKeyboardKey.backslash: 0xDC,
    LogicalKeyboardKey.bracketRight: 0xDD, LogicalKeyboardKey.quote: 0xDE,
    // Modifier keys, so the recorder can tell "only a modifier" apart from an unknown key.
    LogicalKeyboardKey.shiftLeft: 0xA0, LogicalKeyboardKey.shiftRight: 0xA1, LogicalKeyboardKey.controlLeft: 0xA2,
    LogicalKeyboardKey.controlRight: 0xA3, LogicalKeyboardKey.altLeft: 0xA4, LogicalKeyboardKey.altRight: 0xA5,
    LogicalKeyboardKey.metaLeft: 0x5B, LogicalKeyboardKey.metaRight: 0x5C, LogicalKeyboardKey.capsLock: 0x14,
    LogicalKeyboardKey.numLock: 0x90,
  };

  /// US positions for keys whose logical value is a layout character Conduit doesn't map.
  static final Map<PhysicalKeyboardKey, int> _physical = {
    PhysicalKeyboardKey.digit1: 0x31, PhysicalKeyboardKey.digit2: 0x32, PhysicalKeyboardKey.digit3: 0x33,
    PhysicalKeyboardKey.digit4: 0x34, PhysicalKeyboardKey.digit5: 0x35, PhysicalKeyboardKey.digit6: 0x36,
    PhysicalKeyboardKey.digit7: 0x37, PhysicalKeyboardKey.digit8: 0x38, PhysicalKeyboardKey.digit9: 0x39,
    PhysicalKeyboardKey.digit0: 0x30,
    PhysicalKeyboardKey.keyA: 0x41, PhysicalKeyboardKey.keyB: 0x42, PhysicalKeyboardKey.keyC: 0x43,
    PhysicalKeyboardKey.keyD: 0x44, PhysicalKeyboardKey.keyE: 0x45, PhysicalKeyboardKey.keyF: 0x46,
    PhysicalKeyboardKey.keyG: 0x47, PhysicalKeyboardKey.keyH: 0x48, PhysicalKeyboardKey.keyI: 0x49,
    PhysicalKeyboardKey.keyJ: 0x4A, PhysicalKeyboardKey.keyK: 0x4B, PhysicalKeyboardKey.keyL: 0x4C,
    PhysicalKeyboardKey.keyM: 0x4D, PhysicalKeyboardKey.keyN: 0x4E, PhysicalKeyboardKey.keyO: 0x4F,
    PhysicalKeyboardKey.keyP: 0x50, PhysicalKeyboardKey.keyQ: 0x51, PhysicalKeyboardKey.keyR: 0x52,
    PhysicalKeyboardKey.keyS: 0x53, PhysicalKeyboardKey.keyT: 0x54, PhysicalKeyboardKey.keyU: 0x55,
    PhysicalKeyboardKey.keyV: 0x56, PhysicalKeyboardKey.keyW: 0x57, PhysicalKeyboardKey.keyX: 0x58,
    PhysicalKeyboardKey.keyY: 0x59, PhysicalKeyboardKey.keyZ: 0x5A,
    PhysicalKeyboardKey.semicolon: 0xBA, PhysicalKeyboardKey.equal: 0xBB, PhysicalKeyboardKey.comma: 0xBC,
    PhysicalKeyboardKey.minus: 0xBD, PhysicalKeyboardKey.period: 0xBE, PhysicalKeyboardKey.slash: 0xBF,
    PhysicalKeyboardKey.backquote: 0xC0, PhysicalKeyboardKey.bracketLeft: 0xDB, PhysicalKeyboardKey.backslash: 0xDC,
    PhysicalKeyboardKey.bracketRight: 0xDD, PhysicalKeyboardKey.quote: 0xDE,
    PhysicalKeyboardKey.intlBackslash: 0xE2,
  };
}

// MARK: - Scopes

/// Where a shortcut is live. App scopes are handled in-app while the Conduit window has keyboard
/// focus; Mirror Mode and PC Mode are system hotkeys (RegisterHotKey) registered only while their
/// scrcpy window (or, for PC Mode, its taskbar and popovers) is in the foreground.
enum ShortcutScope {
  appNavigation('App Navigation', 'While Conduit is the active app'),
  appActions('Actions & Toggles', 'While Conduit is the active app'),
  mirrorMode('Mirror Mode', 'Only while the Mirror window is in front'),
  pcMode('PC Mode', 'Only while the PC Mode window, taskbar or its popovers are in front');

  const ShortcutScope(this.title, this.subtitle);

  final String title;
  final String subtitle;

  /// Registered as system hotkeys, which take the key before the foreground app (scrcpy) sees it.
  bool get usesSystemHotkeys => this == mirrorMode || this == pcMode;

  /// Whether a key pressed in one scope can also reach the other. Both app scopes share the
  /// workspace window; PC Mode hotkeys stay registered while one of its panels (part of Conduit)
  /// is in front, so they shadow the app shortcuts then. The Mirror window is another process.
  bool overlaps(ShortcutScope other) {
    if (this == other) return true;
    const app = {appNavigation, appActions};
    if (app.contains(this) && app.contains(other)) return true;
    if (this == pcMode && app.contains(other)) return true;
    if (other == pcMode && app.contains(this)) return true;
    return false;
  }
}

// MARK: - Actions

/// The PC Mode tiling layouts in switcher order (the Mac's `TileLayout.allCases` short labels).
const pcLayoutLabels = ['50/50', '60/40', 'Master+Stack', '2×2', 'Monocle'];

/// Every bindable action. `id`s are the persisted ids (the Mac's raw values): never rename one.
enum ShortcutAction {
  // App Navigation
  showHome('nav.home', ShortcutScope.appNavigation, 'Go to Home', 'home', ['tab']),
  showFiles('nav.files', ShortcutScope.appNavigation, 'Go to Files', 'folder', ['storage', 'tab']),
  showApps('nav.apps', ShortcutScope.appNavigation, 'Go to Apps', 'apps', ['tab']),
  showAlerts('nav.alerts', ShortcutScope.appNavigation, 'Go to Alerts', 'notifications', ['notifications', 'tab']),
  showMirror('nav.mirror', ShortcutScope.appNavigation, 'Go to Mirror & Camera', 'photo_camera', ['tab']),
  showSettings('nav.settings', ShortcutScope.appNavigation, 'Go to Settings', 'settings', ['tab']),
  openSettings('nav.preferences', ShortcutScope.appNavigation, 'Open Settings', 'tune', ['preferences']),
  focusSearch('nav.search', ShortcutScope.appNavigation, 'Focus Search', 'search'),
  toggleWorkspace('nav.workspace', ShortcutScope.appNavigation, 'Show / Hide Workspace', 'laptop_mac', ['window', 'open']),
  refreshView('nav.refresh', ShortcutScope.appNavigation, 'Refresh Current View', 'refresh'),

  // Actions & Toggles
  toggleMirror('action.mirror', ShortcutScope.appActions, 'Toggle Mirror', 'screen_share', ['scrcpy', 'screen']),
  toggleCamera('action.camera', ShortcutScope.appActions, 'Toggle Phone Camera', 'videocam'),
  toggleCameraRecording('action.cameraRecording', ShortcutScope.appActions, 'Toggle Camera Recording',
      'fiber_manual_record', ['record', 'video', 'capture', 'webcam']),
  togglePcMode('action.pcMode', ShortcutScope.appActions, 'Toggle PC Mode', 'desktop_windows'),
  toggleClipboardSync('action.clipboardSync', ShortcutScope.appActions, 'Toggle Clipboard Sync', 'content_paste',
      ['copy', 'paste']),
  toggleMount('action.mount', ShortcutScope.appActions, 'Mount / Unmount in Explorer', 'folder_shared',
      ['explorer', 'finder', 'webdav', 'storage']),
  takeScreenshot('action.screenshot', ShortcutScope.appActions, 'Take Phone Screenshot', 'screenshot'),
  togglePhoneScreenOff('action.screenOff', ShortcutScope.appActions, 'Toggle Phone Screen Off', 'mobile_off'),
  toggleWifi('action.qs.wifi', ShortcutScope.appActions, 'Toggle Phone Wi-Fi', 'wifi', ['quick settings']),
  toggleMobileData('action.qs.mobileData', ShortcutScope.appActions, 'Toggle Mobile Data', 'signal_cellular_alt',
      ['quick settings']),
  toggleBluetooth('action.qs.bluetooth', ShortcutScope.appActions, 'Toggle Bluetooth', 'bluetooth', ['quick settings']),
  toggleDoNotDisturb('action.qs.dnd', ShortcutScope.appActions, 'Toggle Do Not Disturb', 'do_not_disturb_on',
      ['dnd', 'quick settings']),
  cycleRinger('action.qs.ringer', ShortcutScope.appActions, 'Cycle Ringer (Ring, Vibrate, Mute)', 'ring_volume',
      ['quick settings']),
  toggleLocation('action.qs.location', ShortcutScope.appActions, 'Toggle Location', 'location_on', ['quick settings']),

  // Mirror Mode
  mirrorBack('mirror.back', ShortcutScope.mirrorMode, 'Back', 'arrow_back'),
  mirrorHome('mirror.home', ShortcutScope.mirrorMode, 'Home', 'circle'),
  mirrorRecents('mirror.recents', ShortcutScope.mirrorMode, 'Recents', 'filter_none', ['app switch', 'recent apps']),
  mirrorVolumeUp('mirror.volumeUp', ShortcutScope.mirrorMode, 'Volume Up', 'volume_up'),
  mirrorVolumeDown('mirror.volumeDown', ShortcutScope.mirrorMode, 'Volume Down', 'volume_down'),
  mirrorScreenOff('mirror.screenOff', ShortcutScope.mirrorMode, 'Toggle Phone Screen Off', 'mobile_off'),
  mirrorScreenshot('mirror.screenshot', ShortcutScope.mirrorMode, 'Screenshot to Clipboard', 'screenshot'),
  mirrorRotate('mirror.rotate', ShortcutScope.mirrorMode, 'Rotate Mirror View', 'screen_rotation', ['orientation']),
  mirrorStop('mirror.stop', ShortcutScope.mirrorMode, 'Stop Mirroring', 'stop_circle'),

  // PC Mode: the original twelve first, in their old order.
  pcSnapLeft('pc.snapLeft', ShortcutScope.pcMode, 'Snap Window Left', 'chevron_left'),
  pcSnapRight('pc.snapRight', ShortcutScope.pcMode, 'Snap Window Right', 'chevron_right'),
  pcMonocle('pc.monocle', ShortcutScope.pcMode, 'Monocle (Focused Window)', 'open_in_full'),
  pcLayout1('pc.layout1', ShortcutScope.pcMode, '', 'auto_awesome_mosaic', ['tile', 'tiling']),
  pcLayout2('pc.layout2', ShortcutScope.pcMode, '', 'auto_awesome_mosaic', ['tile', 'tiling']),
  pcLayout3('pc.layout3', ShortcutScope.pcMode, '', 'auto_awesome_mosaic', ['tile', 'tiling']),
  pcLayout4('pc.layout4', ShortcutScope.pcMode, '', 'auto_awesome_mosaic', ['tile', 'tiling']),
  pcLayout5('pc.layout5', ShortcutScope.pcMode, '', 'auto_awesome_mosaic', ['tile', 'tiling']),
  pcFocusNext('pc.focusNext', ShortcutScope.pcMode, 'Focus Next Window', 'swap_vert'),
  pcFocusPrevious('pc.focusPrevious', ShortcutScope.pcMode, 'Focus Previous Window', 'swap_vert'),
  pcCloseWindow('pc.closeWindow', ShortcutScope.pcMode, 'Close Focused Window', 'close'),
  pcToggleAppDrawer('pc.appDrawer', ShortcutScope.pcMode, 'Toggle App Drawer', 'apps'),
  pcMinimizeWindow('pc.minimize', ShortcutScope.pcMode, 'Minimize Focused Window', 'minimize'),
  pcBack('pc.back', ShortcutScope.pcMode, 'Back', 'arrow_back'),
  pcHome('pc.home', ShortcutScope.pcMode, 'Home (Show Desktop)', 'home'),
  pcOverview('pc.overview', ShortcutScope.pcMode, 'Overview', 'filter_none', ['app switch', 'recent apps']),
  pcQuickSettings('pc.quickSettings', ShortcutScope.pcMode, 'Quick Settings', 'tune'),
  pcNotifications('pc.notifications', ShortcutScope.pcMode, 'Notifications', 'notifications'),
  pcScreenshot('pc.screenshot', ShortcutScope.pcMode, 'Screenshot to Clipboard', 'screenshot_monitor'),
  pcScreenOff('pc.screenOff', ShortcutScope.pcMode, 'Toggle Phone Screen Off', 'mobile_off'),
  pcStop('pc.stop', ShortcutScope.pcMode, 'Stop PC Mode', 'stop_circle');

  const ShortcutAction(this.id, this.scope, this._title, this.icon, [this.searchKeywords = const []]);

  /// Persisted id (`nav.home`, `mirror.back`...).
  final String id;
  final ShortcutScope scope;
  final String _title;

  /// Material Symbols name.
  final String icon;

  /// Extra words the Settings search matches besides the title and scope.
  final List<String> searchKeywords;

  String get title {
    final i = pcLayoutIndex;
    return i == null ? _title : 'Layout: ${pcLayoutLabels[i]}';
  }

  static const _layouts = [pcLayout1, pcLayout2, pcLayout3, pcLayout4, pcLayout5];

  /// 0...4 for `pcLayout1` ... `pcLayout5` (the switcher's order, [pcLayoutLabels]).
  int? get pcLayoutIndex {
    final i = _layouts.indexOf(this);
    return i < 0 ? null : i;
  }

  static ShortcutAction? pcLayout(int index) => index >= 0 && index < _layouts.length ? _layouts[index] : null;

  static ShortcutAction? fromId(String id) {
    for (final a in values) {
      if (a.id == id) return a;
    }
    return null;
  }

  static List<ShortcutAction> inScope(ShortcutScope scope) => values.where((a) => a.scope == scope).toList();

  /// RegisterHotKey id: the action's position, from 1. Stable within one build.
  int get hotkeyId => index + 1;

  static ShortcutAction? fromHotkeyId(int id) => id >= 1 && id <= values.length ? values[id - 1] : null;

  /// Case-insensitive match of every whitespace-separated term against the title, scope and
  /// keywords, plus the current shortcut's display string ("ctrl+m").
  bool matches(String query, KeyCombo? combo, {KeyStyle? style}) {
    final terms = query.toLowerCase().split(RegExp(r'\s+')).where((t) => t.isNotEmpty).toList();
    if (terms.isEmpty) return true;
    final haystack = '${[title, scope.title, ...searchKeywords].join(' ').toLowerCase()} '
        '${combo?.display(style ?? KeyStyle.current).toLowerCase() ?? 'unassigned'}';
    return terms.every(haystack.contains);
  }
}

// MARK: - Defaults

abstract final class ShortcutDefaults {
  static const _ctrl = ShortcutModifiers.ctrl;
  static const _ctrlAlt = ShortcutModifiers.ctrlAlt;

  /// Shipped bindings (mapping table in the file header). Actions missing here start unassigned.
  static final Map<ShortcutAction, KeyCombo> combos = Map.unmodifiable(<ShortcutAction, KeyCombo>{
    // Ctrl+1 ... Ctrl+6 follow the navigation pill's order.
    ShortcutAction.showHome: KeyCombo(VirtualKey.digit(1), _ctrl),
    ShortcutAction.showFiles: KeyCombo(VirtualKey.digit(2), _ctrl),
    ShortcutAction.showApps: KeyCombo(VirtualKey.digit(3), _ctrl),
    ShortcutAction.showAlerts: KeyCombo(VirtualKey.digit(4), _ctrl),
    ShortcutAction.showMirror: KeyCombo(VirtualKey.digit(5), _ctrl),
    ShortcutAction.showSettings: KeyCombo(VirtualKey.digit(6), _ctrl),
    ShortcutAction.openSettings: const KeyCombo(VirtualKey.comma, _ctrl),
    ShortcutAction.focusSearch: KeyCombo(VirtualKey.letter('F'), _ctrl),
    ShortcutAction.refreshView: KeyCombo(VirtualKey.letter('R'), _ctrl),
    ShortcutAction.toggleMirror: KeyCombo(VirtualKey.letter('M'), _ctrl),
    // Mirror Mode: Ctrl+Alt letters that scrcpy's own Alt / Win shortcuts and the shell leave free.
    ShortcutAction.mirrorBack: KeyCombo(VirtualKey.letter('B'), _ctrlAlt),
    ShortcutAction.mirrorHome: KeyCombo(VirtualKey.letter('H'), _ctrlAlt),
    ShortcutAction.mirrorRecents: KeyCombo(VirtualKey.letter('R'), _ctrlAlt),
    ShortcutAction.mirrorStop: KeyCombo(VirtualKey.f(4), _ctrlAlt),
    // PC Mode: the original twelve.
    ShortcutAction.pcSnapLeft: const KeyCombo(VirtualKey.left, _ctrlAlt),
    ShortcutAction.pcSnapRight: const KeyCombo(VirtualKey.right, _ctrlAlt),
    ShortcutAction.pcMonocle: const KeyCombo(VirtualKey.up, _ctrlAlt),
    ShortcutAction.pcLayout1: KeyCombo(VirtualKey.digit(1), _ctrlAlt),
    ShortcutAction.pcLayout2: KeyCombo(VirtualKey.digit(2), _ctrlAlt),
    ShortcutAction.pcLayout3: KeyCombo(VirtualKey.digit(3), _ctrlAlt),
    ShortcutAction.pcLayout4: KeyCombo(VirtualKey.digit(4), _ctrlAlt),
    ShortcutAction.pcLayout5: KeyCombo(VirtualKey.digit(5), _ctrlAlt),
    ShortcutAction.pcFocusNext: KeyCombo(VirtualKey.letter('J'), _ctrlAlt),
    ShortcutAction.pcFocusPrevious: KeyCombo(VirtualKey.letter('K'), _ctrlAlt),
    ShortcutAction.pcCloseWindow: KeyCombo(VirtualKey.letter('W'), _ctrlAlt),
    ShortcutAction.pcToggleAppDrawer: const KeyCombo(VirtualKey.space, _ctrlAlt),
  });

  static KeyCombo? combo(ShortcutAction action) => combos[action];
}

// MARK: - Validation and conflicts

enum ShortcutValidationKind {
  /// Only a modifier key was pressed.
  modifierOnly,

  /// A typing or navigation key without Ctrl, Alt or Win (F-keys are fine on their own).
  needsModifier,

  /// A key Conduit can't name or register.
  unsupportedKey,

  /// Windows or Conduit's own keys already own the combination.
  reserved,
}

@immutable
class ShortcutValidationError {
  const ShortcutValidationError(this.kind, [this.owner]);

  static const modifierOnly = ShortcutValidationError(ShortcutValidationKind.modifierOnly);
  static const needsModifier = ShortcutValidationError(ShortcutValidationKind.needsModifier);
  static const unsupportedKey = ShortcutValidationError(ShortcutValidationKind.unsupportedKey);

  factory ShortcutValidationError.reserved(String owner) =>
      ShortcutValidationError(ShortcutValidationKind.reserved, owner);

  final ShortcutValidationKind kind;
  final String? owner;

  String get message => messageFor(KeyStyle.current);

  String messageFor(KeyStyle style) => switch (kind) {
        ShortcutValidationKind.modifierOnly => 'Press a key together with the modifiers',
        ShortcutValidationKind.needsModifier => style == KeyStyle.mac
            ? 'Add ⌘, ⌃ or ⌥ to this key (F-keys work on their own)'
            : 'Add Ctrl, Alt or Win to this key (F-keys work on their own)',
        ShortcutValidationKind.unsupportedKey => "Conduit can't use this key; pick another",
        ShortcutValidationKind.reserved => 'Reserved for $owner',
      };

  @override
  bool operator ==(Object other) => other is ShortcutValidationError && other.kind == kind && other.owner == owner;

  @override
  int get hashCode => Object.hash(kind, owner);

  @override
  String toString() => 'ShortcutValidationError(${kind.name}${owner == null ? '' : ': $owner'})';
}

abstract final class ShortcutConflictChecker {
  static const _alt = ShortcutModifiers.alt, _ctrl = ShortcutModifiers.ctrl, _shift = ShortcutModifiers.shift;
  static const _win = ShortcutModifiers.win;

  /// Owned by Windows in every app; RegisterHotKey refuses most of them anyway. Every other
  /// Win+key (Win alone or with Shift) is reserved too, see [validate].
  static final Map<KeyCombo, String> systemReserved = {
    const KeyCombo(VirtualKey.tab, _alt): 'the Windows app switcher',
    KeyCombo(VirtualKey.tab, _alt | _shift): 'the Windows app switcher',
    KeyCombo(VirtualKey.tab, _ctrl | _alt): 'the Windows app switcher',
    const KeyCombo(VirtualKey.escape, _alt): 'Windows window switching',
    const KeyCombo(VirtualKey.space, _alt): 'the window menu',
    KeyCombo(VirtualKey.f(4), _alt): 'Close Window',
    const KeyCombo(VirtualKey.escape, _ctrl): 'the Start menu',
    KeyCombo(VirtualKey.escape, _ctrl | _shift): 'Task Manager',
    KeyCombo(VirtualKey.delete, _ctrl | _alt): 'Windows Security',
    KeyCombo(VirtualKey.left, _ctrl | _win): 'switching virtual desktops',
    KeyCombo(VirtualKey.right, _ctrl | _win): 'switching virtual desktops',
    KeyCombo(VirtualKey.letter('D'), _ctrl | _win): 'a new virtual desktop',
    KeyCombo(VirtualKey.f(4), _ctrl | _win): 'closing virtual desktops',
    KeyCombo(VirtualKey.letter('B'), _win | _alt): 'HDR (Windows)',
    KeyCombo(VirtualKey.letter('R'), _win | _alt): 'Game Bar recording',
    KeyCombo(VirtualKey.letter('G'), _win | _alt): 'Game Bar recording',
  };

  /// Names for the best-known Win+key shortcuts (all Win+key and Win+Shift+key are reserved).
  static final Map<int, String> _winKeys = {
    VirtualKey.letter('L'): 'Lock Screen',
    VirtualKey.letter('D'): 'Show Desktop',
    VirtualKey.letter('E'): 'File Explorer',
    VirtualKey.letter('R'): 'the Run dialog',
    VirtualKey.letter('S'): 'Windows Search',
    VirtualKey.letter('V'): 'Clipboard History',
    VirtualKey.letter('I'): 'Windows Settings',
    VirtualKey.tab: 'Task View',
    VirtualKey.space: 'switching the input language',
    0xBE: 'the emoji panel',
    VirtualKey.left: 'Windows Snap',
    VirtualKey.right: 'Windows Snap',
    VirtualKey.up: 'Windows Snap',
    VirtualKey.down: 'Windows Snap',
    0x2C: 'Windows screenshots',
  };

  /// Conduit's own keys while its window is focused (text editing, Apps search).
  static final Map<KeyCombo, String> appReserved = {
    KeyCombo(VirtualKey.letter('Z'), _ctrl): 'Undo',
    KeyCombo(VirtualKey.letter('Y'), _ctrl): 'Redo',
    KeyCombo(VirtualKey.letter('Z'), _ctrl | _shift): 'Redo',
    KeyCombo(VirtualKey.letter('X'), _ctrl): 'Cut',
    KeyCombo(VirtualKey.letter('C'), _ctrl): 'Copy',
    KeyCombo(VirtualKey.letter('V'), _ctrl): 'Paste',
    KeyCombo(VirtualKey.letter('A'), _ctrl): 'Select All',
    KeyCombo(VirtualKey.letter('K'), _ctrl): 'Apps search',
  };

  /// null when `combo` may be bound in `scope`.
  static ShortcutValidationError? validate(KeyCombo combo, ShortcutScope scope) {
    if (VirtualKey.isModifierKey(combo.vk)) return ShortcutValidationError.modifierOnly;
    if (!VirtualKey.isSupported(combo.vk)) return ShortcutValidationError.unsupportedKey;
    if (!combo.isFunctionKey && !combo.modifiers.hasChordModifier) return ShortcutValidationError.needsModifier;
    final owner = systemReserved[combo];
    if (owner != null) return ShortcutValidationError.reserved(owner);
    final m = combo.modifiers;
    if (m == _win || m == (_win | _shift)) {
      return ShortcutValidationError.reserved(_winKeys[combo.vk] ?? 'Windows (Win+key shortcuts)');
    }
    if (!scope.usesSystemHotkeys) {
      final app = appReserved[combo];
      if (app != null) return ShortcutValidationError.reserved(app);
    }
    return null;
  }

  /// Actions other than `action` bound to `combo` in a scope that overlaps `action`'s, in
  /// `ShortcutAction.values` order.
  static List<ShortcutAction> conflicts(ShortcutAction action, KeyCombo combo, Map<ShortcutAction, KeyCombo> bindings) =>
      ShortcutAction.values
          .where((other) => other != action && bindings[other] == combo && other.scope.overlaps(action.scope))
          .toList();

  /// Every bound action that shares its combo with another in an overlapping scope, mapped to the
  /// actions it collides with.
  static Map<ShortcutAction, List<ShortcutAction>> allConflicts(Map<ShortcutAction, KeyCombo> bindings) {
    final byCombo = <KeyCombo, List<ShortcutAction>>{};
    for (final a in ShortcutAction.values) {
      final c = bindings[a];
      if (c != null) byCombo.putIfAbsent(c, () => []).add(a);
    }
    final out = <ShortcutAction, List<ShortcutAction>>{};
    for (final actions in byCombo.values) {
      if (actions.length < 2) continue;
      for (final a in actions) {
        final others = actions.where((o) => o != a && o.scope.overlaps(a.scope)).toList();
        if (others.isNotEmpty) out[a] = others;
      }
    }
    return out;
  }
}
