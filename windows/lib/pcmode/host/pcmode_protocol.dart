// Messages between the app and its PC Mode host process (`--pcmode-host`: the taskbar, its
// popovers and the taskbar toast, in one frameless always-on-top window). JSON lines over the
// child's stdin / stdout, in memory only: never written to disk or logged. The app owns every
// decision; the host renders `PcModeHostState` and reports clicks as `action` messages.
//
// Notification text only crosses the pipe while the notifications popover is open, and a redacted
// notification never carries its content here.

import 'dart:convert';

import '../pc_mode_taskbar_core.dart';

String encodeHostLine(Map<String, Object?> m) => '${jsonEncode(m)}\n';

Map<String, Object?>? decodeHostLine(String line) {
  try {
    final m = jsonDecode(line);
    return m is Map<String, Object?> ? m : null;
  } catch (_) {
    return null;
  }
}

/// Popovers above the taskbar.
enum HostPopover {
  overview,
  drawer,
  notifications,
  quickSettings;

  static HostPopover? fromName(Object? n) {
    for (final p in values) {
      if (p.name == n) return p;
    }
    return null;
  }
}

T _v<T>(Map m, String k, T fallback) {
  final v = m[k];
  return v is T ? v : fallback;
}

List<Map> _maps(Object? v) => v is List ? v.whereType<Map>().toList() : const [];

/// One taskbar app button.
class HostAppEntry {
  const HostAppEntry({
    required this.package,
    required this.label,
    this.isPinned = false,
    this.isRunning = false,
    this.isFocused = false,
    this.isMinimized = false,
    this.isMaximized = false,
  });

  final String package;
  final String label;
  final bool isPinned;
  final bool isRunning;
  final bool isFocused;
  final bool isMinimized;
  final bool isMaximized;

  Map<String, Object?> toJson() => {
        'p': package, 'l': label, 'pin': isPinned, 'run': isRunning, 'foc': isFocused, 'min': isMinimized, 'max': isMaximized, //
      };
  factory HostAppEntry.fromJson(Map j) => HostAppEntry(
        package: _v(j, 'p', ''),
        label: _v(j, 'l', ''),
        isPinned: _v(j, 'pin', false),
        isRunning: _v(j, 'run', false),
        isFocused: _v(j, 'foc', false),
        isMinimized: _v(j, 'min', false),
        isMaximized: _v(j, 'max', false),
      );
}

/// One Overview row.
class HostWindowEntry {
  const HostWindowEntry({
    required this.taskId,
    required this.package,
    required this.label,
    required this.width,
    required this.height,
    this.isFocused = false,
    this.isMinimized = false,
    this.isMaximized = false,
  });

  final int taskId;
  final String package;
  final String label;
  final int width;
  final int height;
  final bool isFocused;

  /// Hidden behind the desktop (minimized, or Home).
  final bool isMinimized;
  final bool isMaximized;

  String get subtitle {
    final size = '$width × $height';
    if (isMinimized) return 'Minimized · $size';
    if (isMaximized) return isFocused ? 'Focused · Maximized' : 'Maximized';
    return isFocused ? 'Focused · $size' : size;
  }

  Map<String, Object?> toJson() => {'id': taskId, 'p': package, 'l': label, 'w': width, 'h': height, 'foc': isFocused, 'min': isMinimized, 'max': isMaximized};
  factory HostWindowEntry.fromJson(Map j) => HostWindowEntry(
        taskId: _v(j, 'id', 0),
        package: _v(j, 'p', ''),
        label: _v(j, 'l', ''),
        width: _v(j, 'w', 0),
        height: _v(j, 'h', 0),
        isFocused: _v(j, 'foc', false),
        isMinimized: _v(j, 'min', false),
        isMaximized: _v(j, 'max', false),
      );
}

/// One App Drawer tile.
class HostDrawerApp {
  const HostDrawerApp({required this.package, required this.label, this.isSystem = false});
  final String package;
  final String label;
  final bool isSystem;

  Map<String, Object?> toJson() => {'p': package, 'l': label, 's': isSystem};
  factory HostDrawerApp.fromJson(Map j) => HostDrawerApp(package: _v(j, 'p', ''), label: _v(j, 'l', ''), isSystem: _v(j, 's', false));
}

class HostDrawerState {
  const HostDrawerState({
    this.apps = const [],
    this.pinned = const {},
    this.pinnedFull = false,
    this.installedCount = 0,
    this.isLoading = false,
    this.catalogError,
    this.shortcutLabel,
    this.shortcutNote,
    this.width = 960,
    this.height = 640,
    this.openCount = 0,
  });

  final List<HostDrawerApp> apps;
  final Set<String> pinned;
  final bool pinnedFull;
  final int installedCount;
  final bool isLoading;
  final String? catalogError;
  final String? shortcutLabel;
  final String? shortcutNote;

  /// Logical px.
  final double width;
  final double height;

  /// Bumped on every open, so the search field is cleared and focused again.
  final int openCount;

  Map<String, Object?> toJson() => {
        'apps': [for (final a in apps) a.toJson()],
        'pinned': pinned.toList(),
        'pinnedFull': pinnedFull,
        'installed': installedCount,
        'loading': isLoading,
        'error': catalogError,
        'key': shortcutLabel,
        'keyNote': shortcutNote,
        'w': width,
        'h': height,
        'open': openCount,
      };
  factory HostDrawerState.fromJson(Map j) => HostDrawerState(
        apps: [for (final a in _maps(j['apps'])) HostDrawerApp.fromJson(a)],
        pinned: (j['pinned'] is List ? (j['pinned'] as List).whereType<String>() : const <String>[]).toSet(),
        pinnedFull: _v(j, 'pinnedFull', false),
        installedCount: _v(j, 'installed', 0),
        isLoading: _v(j, 'loading', false),
        catalogError: j['error'] as String?,
        shortcutLabel: j['key'] as String?,
        shortcutNote: j['keyNote'] as String?,
        width: (_v<num>(j, 'w', 960)).toDouble(),
        height: (_v<num>(j, 'h', 640)).toDouble(),
        openCount: _v(j, 'open', 0),
      );
}

/// One notification card (memory only).
class HostCard {
  const HostCard({
    required this.key,
    required this.package,
    required this.appLabel,
    required this.title,
    required this.text,
    this.redacted = false,
    this.isOngoing = false,
    this.canReply = false,
    this.postTimeMs = 0,
  });

  static const redactedTitle = 'Hidden for privacy';
  static const redactedText = 'Content from this app is not shown on this PC.';

  final String key;
  final String package;
  final String appLabel;
  final String title;
  final String text;
  final bool redacted;
  final bool isOngoing;
  final bool canReply;
  final int postTimeMs;

  Map<String, Object?> toJson() => {
        'k': key, 'p': package, 'a': appLabel, 't': title, 'x': text, 'r': redacted, 'o': isOngoing, 'c': canReply, 'ms': postTimeMs, //
      };
  factory HostCard.fromJson(Map j) => HostCard(
        key: _v(j, 'k', ''),
        package: _v(j, 'p', ''),
        appLabel: _v(j, 'a', ''),
        title: _v(j, 't', ''),
        text: _v(j, 'x', ''),
        redacted: _v(j, 'r', false),
        isOngoing: _v(j, 'o', false),
        canReply: _v(j, 'c', false),
        postTimeMs: _v(j, 'ms', 0),
      );
}

class HostNotificationsState {
  const HostNotificationsState({this.cards = const [], this.listenerNote, this.busyKeys = const {}, this.errors = const {}, this.sentKeys = const {}});

  /// Newest first.
  final List<HostCard> cards;
  final String? listenerNote;
  final Set<String> busyKeys;

  /// Short, content-free errors per card.
  final Map<String, String> errors;

  /// Cards whose reply was sent (the host closes their reply field and drops the draft).
  final Set<String> sentKeys;

  Map<String, Object?> toJson() => {
        'cards': [for (final c in cards) c.toJson()],
        'note': listenerNote,
        'busy': busyKeys.toList(),
        'errors': errors,
        'sent': sentKeys.toList(),
      };
  factory HostNotificationsState.fromJson(Map j) => HostNotificationsState(
        cards: [for (final c in _maps(j['cards'])) HostCard.fromJson(c)],
        listenerNote: j['note'] as String?,
        busyKeys: (j['busy'] is List ? (j['busy'] as List).whereType<String>() : const <String>[]).toSet(),
        errors: j['errors'] is Map ? (j['errors'] as Map).map((k, v) => MapEntry('$k', '$v')) : const {},
        sentKeys: (j['sent'] is List ? (j['sent'] as List).whereType<String>() : const <String>[]).toSet(),
      );
}

/// Quick Settings, as `QuickSettingsModel` on the Mac. Tile values: true / false / null (unknown).
class HostQuickSettingsState {
  const HostQuickSettingsState({
    this.deviceModel = 'Phone',
    this.statusLine = '',
    this.nowPlaying,
    this.isConnected = false,
    this.routeIcon = 'link_off',
    this.routeText = 'Offline',
    this.displayLine,
    this.toggles = const {},
    this.pending = const {},
    this.ringer,
    this.ringerPending = false,
    this.systemLoaded = false,
    this.confirmation,
    this.clipboardSync = false,
    this.mount = 'unavailable',
    this.screenOff = false,
    this.autoTile = true,
    this.floatingAlerts = true,
    this.qrScannerLabel,
    this.screenshot = 'idle',
    this.volumeLevel,
    this.volumeMin = 0,
    this.volumeMax = 0,
    this.message,
  });

  final String deviceModel;
  final String statusLine;

  /// title, artist, playing, canPrev, canNext.
  final ({String title, String artist, bool isPlaying, bool canPrevious, bool canNext})? nowPlaying;
  final bool isConnected;
  final String routeIcon;
  final String routeText;
  final String? displayLine;

  /// PhoneSystemToggle name -> shown value (a pending request, else the phone's answer).
  final Map<String, bool?> toggles;

  /// Toggles whose change the phone has not confirmed yet.
  final Set<String> pending;

  /// PhoneRingerMode name.
  final String? ringer;
  final bool ringerPending;
  final bool systemLoaded;

  /// `wifiOff`, `airplaneOn`, `wifiOnHotspot`, or null.
  final String? confirmation;
  final bool clipboardSync;

  /// `unavailable`, `unmounted`, `busy`, `mounted`.
  final String mount;
  final bool screenOff;
  final bool autoTile;
  final bool floatingAlerts;

  /// The app the QR Scanner tile opens; null when none is listed.
  final String? qrScannerLabel;

  /// `idle`, `capturing`, `copied`.
  final String screenshot;
  final int? volumeLevel;
  final int volumeMin;
  final int volumeMax;
  final String? message;

  Map<String, Object?> toJson() => {
        'device': deviceModel,
        'status': statusLine,
        if (nowPlaying != null)
          'np': {'t': nowPlaying!.title, 'a': nowPlaying!.artist, 'p': nowPlaying!.isPlaying, 'prev': nowPlaying!.canPrevious, 'next': nowPlaying!.canNext},
        'connected': isConnected,
        'routeIcon': routeIcon,
        'routeText': routeText,
        'display': displayLine,
        'toggles': toggles,
        'pending': pending.toList(),
        'ringer': ringer,
        'ringerPending': ringerPending,
        'loaded': systemLoaded,
        'confirm': confirmation,
        'clip': clipboardSync,
        'mount': mount,
        'screenOff': screenOff,
        'autoTile': autoTile,
        'alerts': floatingAlerts,
        'qr': qrScannerLabel,
        'shot': screenshot,
        'vol': volumeLevel,
        'volMin': volumeMin,
        'volMax': volumeMax,
        'msg': message,
      };

  factory HostQuickSettingsState.fromJson(Map j) {
    final np = j['np'];
    return HostQuickSettingsState(
      deviceModel: _v(j, 'device', 'Phone'),
      statusLine: _v(j, 'status', ''),
      nowPlaying: np is Map
          ? (title: _v(np, 't', ''), artist: _v(np, 'a', ''), isPlaying: _v(np, 'p', false), canPrevious: _v(np, 'prev', false), canNext: _v(np, 'next', false))
          : null,
      isConnected: _v(j, 'connected', false),
      routeIcon: _v(j, 'routeIcon', 'link_off'),
      routeText: _v(j, 'routeText', 'Offline'),
      displayLine: j['display'] as String?,
      toggles: j['toggles'] is Map ? (j['toggles'] as Map).map((k, v) => MapEntry('$k', v is bool ? v : null)) : const {},
      pending: (j['pending'] is List ? (j['pending'] as List).whereType<String>() : const <String>[]).toSet(),
      ringer: j['ringer'] as String?,
      ringerPending: _v(j, 'ringerPending', false),
      systemLoaded: _v(j, 'loaded', false),
      confirmation: j['confirm'] as String?,
      clipboardSync: _v(j, 'clip', false),
      mount: _v(j, 'mount', 'unavailable'),
      screenOff: _v(j, 'screenOff', false),
      autoTile: _v(j, 'autoTile', true),
      floatingAlerts: _v(j, 'alerts', true),
      qrScannerLabel: j['qr'] as String?,
      screenshot: _v(j, 'shot', 'idle'),
      volumeLevel: j['vol'] as int?,
      volumeMin: _v(j, 'volMin', 0),
      volumeMax: _v(j, 'volMax', 0),
      message: j['msg'] as String?,
    );
  }
}

/// Everything the host renders.
class PcModeHostState {
  const PcModeHostState({
    this.items = const [],
    this.windows = const [],
    this.layout,
    this.pinnedFull = false,
    this.drawerHelp = 'App Drawer',
    this.unreadCount = 0,
    this.routeIcon,
    this.routeText,
    this.batteryPercent,
    this.batteryCharging = false,
    this.popover,
    this.drawer,
    this.notifications,
    this.quickSettings,
  });

  final List<HostAppEntry> items;
  final List<HostWindowEntry> windows;

  /// TileLayout name; null is Floating.
  final String? layout;
  final bool pinnedFull;
  final String drawerHelp;
  final int unreadCount;
  final String? routeIcon;
  final String? routeText;
  final int? batteryPercent;
  final bool batteryCharging;
  final HostPopover? popover;
  final HostDrawerState? drawer;
  final HostNotificationsState? notifications;
  final HostQuickSettingsState? quickSettings;

  Map<String, Object?> toJson() => {
        'items': [for (final i in items) i.toJson()],
        'windows': [for (final w in windows) w.toJson()],
        'layout': layout,
        'pinnedFull': pinnedFull,
        'drawerHelp': drawerHelp,
        'unread': unreadCount,
        'routeIcon': routeIcon,
        'routeText': routeText,
        'battery': batteryPercent,
        'charging': batteryCharging,
        'popover': popover?.name,
        if (drawer != null) 'drawer': drawer!.toJson(),
        if (notifications != null) 'notifications': notifications!.toJson(),
        if (quickSettings != null) 'qs': quickSettings!.toJson(),
      };

  factory PcModeHostState.fromJson(Map j) => PcModeHostState(
        items: [for (final i in _maps(j['items'])) HostAppEntry.fromJson(i)],
        windows: [for (final w in _maps(j['windows'])) HostWindowEntry.fromJson(w)],
        layout: j['layout'] as String?,
        pinnedFull: _v(j, 'pinnedFull', false),
        drawerHelp: _v(j, 'drawerHelp', 'App Drawer'),
        unreadCount: _v(j, 'unread', 0),
        routeIcon: j['routeIcon'] as String?,
        routeText: j['routeText'] as String?,
        batteryPercent: j['battery'] as int?,
        batteryCharging: _v(j, 'charging', false),
        popover: HostPopover.fromName(j['popover']),
        drawer: j['drawer'] is Map ? HostDrawerState.fromJson(j['drawer'] as Map) : null,
        notifications: j['notifications'] is Map ? HostNotificationsState.fromJson(j['notifications'] as Map) : null,
        quickSettings: j['qs'] is Map ? HostQuickSettingsState.fromJson(j['qs'] as Map) : null,
      );
}

/// Where the host window goes, in physical pixels.
class PcModeHostGeometry {
  const PcModeHostGeometry({required this.strip, required this.scale, required this.workArea, required this.desktopArea, required this.visible});

  /// The taskbar strip.
  final ScreenRect strip;

  /// The monitor's scale (logical = physical / scale).
  final double scale;

  /// The monitor's work area (popovers stay inside it).
  final ScreenRect workArea;

  /// The PC Mode window (the App Drawer is centred over it).
  final ScreenRect desktopArea;

  /// The PC Mode context is active (scrcpy or a PC Mode panel is in front).
  final bool visible;

  Map<String, Object?> toJson() => {'strip': strip.toJson(), 'scale': scale, 'work': workArea.toJson(), 'desk': desktopArea.toJson(), 'visible': visible};
  static PcModeHostGeometry? fromJson(Map j) {
    final strip = ScreenRect.fromJson(j['strip']), work = ScreenRect.fromJson(j['work']), desk = ScreenRect.fromJson(j['desk']);
    final scale = j['scale'];
    if (strip == null || work == null || desk == null || scale is! num) return null;
    return PcModeHostGeometry(strip: strip, scale: scale.toDouble(), workArea: work, desktopArea: desk, visible: _v(j, 'visible', false));
  }

  @override
  bool operator ==(Object other) =>
      other is PcModeHostGeometry && other.strip == strip && other.scale == scale && other.workArea == workArea && other.desktopArea == desktopArea && other.visible == visible;
  @override
  int get hashCode => Object.hash(strip, scale, workArea, desktopArea, visible);
}
