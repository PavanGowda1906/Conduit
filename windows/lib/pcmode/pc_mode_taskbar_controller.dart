// Port of PcModeTaskbarController.swift and PcModeTrayController.swift: runs the PC Mode taskbar
// (a 48 px strip at the bottom of the monitor's work area, or right under the scrcpy window in the
// windowed style), the Overview, App Drawer, notifications and Quick Settings popovers and the
// taskbar toast. They render in the `--pcmode-host` process (Flutter desktop has one window per
// process); this side owns every decision and sends it plain state.
//
// Windows adaptations: the scrcpy window is found with `windowsOfProcesses` and placed with
// `windowSetRect` (physical pixels); the PC Mode context (scrcpy or a PC Mode panel in front) is
// the foreground process id, polled every 300 ms; keyboard focus goes back to scrcpy through the
// host (the foreground process after a click) with `windowFocus`. Notification content stays in
// memory and only crosses to the host while the notifications popover is open.

import 'dart:async';
import 'dart:io';

import '../app/app_catalog.dart';
import '../app/env.dart';
import '../scrcpy/session_manager.dart';
import '../scrcpy/stream_route.dart';
import '../scrcpy/wireless_scrcpy_helpers.dart';
import '../shortcuts/keyboard_shortcuts.dart';
import '../src/rust/api/device.dart' as dev;
import '../src/rust/api/hotkeys.dart' as hk;
import '../src/rust/api/prefs.dart' as prefs;
import '../src/rust/api/types.dart' show RouteKind;
import '../src/rust/api/window.dart' as rw;
import 'host/pcmode_host_process.dart';
import 'host/pcmode_protocol.dart';
import 'pc_mode_controller.dart';
import 'pc_mode_core.dart';
import 'pc_mode_taskbar_core.dart';
import 'pc_mode_tiling_controller.dart';
import 'pc_mode_tray_core.dart';
import 'phone_quick_actions.dart';
import 'phone_shell.dart';
import 'phone_system_controls.dart';
import 'phone_tasks.dart';
import 'tile_engine.dart';

/// Win32 window calls (the Rust bridge in the app; a fake in tests).
abstract interface class PcModeWindows {
  List<ScrcpyWindowCandidate> windowsOf(int pid);
  bool setRect(int hwnd, ScreenRect rect);
  bool focus(int hwnd);
  int foregroundPid();
}

class RustPcModeWindows implements PcModeWindows {
  const RustPcModeWindows();

  @override
  List<ScrcpyWindowCandidate> windowsOf(int pid) {
    try {
      return [
        for (final w in rw.windowsOfProcesses(pids: [pid]))
          ScrcpyWindowCandidate(hwnd: w.hwnd, pid: w.pid, bounds: ScreenRect(w.x, w.y, w.width, w.height), isVisible: w.visible, isMinimized: w.minimized),
      ];
    } catch (_) {
      return const [];
    }
  }

  @override
  bool setRect(int hwnd, ScreenRect r) {
    try {
      return rw.windowSetRect(hwnd: hwnd, x: r.x, y: r.y, width: r.width, height: r.height, activate: false);
    } catch (_) {
      return false;
    }
  }

  @override
  bool focus(int hwnd) {
    try {
      return rw.windowFocus(hwnd: hwnd);
    } catch (_) {
      return false;
    }
  }

  @override
  int foregroundPid() {
    try {
      return hk.foregroundProcessId();
    } catch (_) {
      return 0;
    }
  }
}

class PcModeTaskbarController {
  PcModeTaskbarController({
    required this.env,
    required this.pcMode,
    required this.tiling,
    required this.hotspot,
    this.windows = const RustPcModeWindows(),
    PcModeHostProcess? host,
  }) {
    this.host = host ?? PcModeHostProcess(onMessage: _onHostMessage);
    pinned = PinnedApps.decode(env.settings.value<Object?>(PinnedApps.defaultsKey, null));
    pcMode.onActionError = showToast;
    pcMode.onWindowsChanged = (w, startedAt) {
      tiling.windowsChanged(w, startedAt);
      _locateScrcpyWindow();
    };
    pcMode.addListener(_scheduleRefresh);
    tiling.addListener(_scheduleRefresh);
    env.addListener(_scheduleRefresh);
  }

  final AppEnv env;
  final PcModeController pcMode;
  final PcModeTilingController tiling;
  final PcModeWindows windows;

  /// Whether this PC is on the phone's own Mobile Hotspot (null: unknown).
  final HotspotProbe hotspot;
  late final PcModeHostProcess host;

  /// Quick Settings' Settings button: shows the Conduit workspace.
  void Function()? onOpenSettings;

  late PinnedApps pinned;

  bool _sessionActive = false;
  bool _contextActive = false;
  bool _torn = false;
  bool _refreshScheduled = false;
  Timer? _contextTimer;
  HostPopover? _popover;
  ({int taskId, DateTime until})? _optimisticFocus;
  ScrcpyWindowCandidate? _scrcpyWindow;
  bool _scrcpyPlaced = false;
  int _drawerOpenCount = 0;
  int? _lastScopeKey;

  // Tray (notifications + Quick Settings), memory only.
  final NotificationUnread _unread = NotificationUnread();
  final Set<String> _dismissedKeys = {};
  final Set<String> _busyKeys = {};
  final Map<String, String> _errors = {};
  final Set<String> _sentKeys = {};
  PhoneSystemState _system = const PhoneSystemState();
  bool _systemLoaded = false;
  final Map<PhoneSystemToggle, bool> _pendingToggles = {};
  final Map<PhoneSystemToggle, DateTime> _pendingSince = {};
  PhoneRingerMode? _pendingRinger;
  DateTime? _ringerPendingSince;
  ({PhoneSystemToggle toggle, bool on})? _confirmationTarget;
  String? _confirmation;
  MediaVolume? _volume;
  int _pendingVolumeSteps = 0;
  Future<void> _volumeChain = Future.value();
  String _screenshot = 'idle';
  String? _message;
  Timer? _messageTimer;
  Timer? _screenshotTimer;
  Timer? _systemPoll;
  static const pendingLifetime = Duration(seconds: 8);
  static const toastDuration = Duration(milliseconds: 4500);

  /// The PC Mode context: scrcpy's PC Mode window or a PC Mode panel is in front.
  bool get contextActive => _contextActive;

  /// `com.android.settings` -> `Settings`.
  static String fallbackLabel(String package) {
    final last = package.split('.').last;
    if (last.isEmpty) return package;
    return last[0].toUpperCase() + last.substring(1);
  }

  /// Shows `message` above the taskbar for a few seconds (a newer message replaces it).
  void showToast(String message) {
    if (!_sessionActive || _torn) return;
    host.showToast(message);
  }

  void _scheduleRefresh() {
    if (_refreshScheduled) return;
    _refreshScheduled = true;
    scheduleMicrotask(() {
      _refreshScheduled = false;
      refresh();
    });
  }

  /// Every store, PC Mode or tiling change.
  void refresh() {
    if (_torn) return;
    if (pcMode.display == null || pcMode.plan == null) {
      if (_sessionActive) _endSession();
      return;
    }
    if (!_sessionActive) _beginSession();
    _pushState();
    _pushGeometry();
  }

  /// App quit: close the host and stop observing.
  void tearDown() {
    _torn = true;
    _endSession();
    pcMode.removeListener(_scheduleRefresh);
    tiling.removeListener(_scheduleRefresh);
    env.removeListener(_scheduleRefresh);
  }

  void _beginSession() {
    _sessionActive = true;
    _scrcpyPlaced = false;
    _contextActive = true;
    host.setIconDir(_iconDir());
    unawaited(host.start());
    _contextTimer = Timer.periodic(const Duration(milliseconds: 300), (_) => _updateContext());
    _locateScrcpyWindow();
  }

  void _endSession() {
    final was = _sessionActive;
    _sessionActive = false;
    _contextTimer?.cancel();
    _contextTimer = null;
    _optimisticFocus = null;
    _scrcpyWindow = null;
    _popover = null;
    tiling.reset();
    _resetTray();
    if (was || host.isRunning) host.stop();
    _setScope(const {});
  }

  String? _iconDir() {
    try {
      final base = prefs.appDataDir();
      if (base.isEmpty) return null;
      final sep = Platform.pathSeparator;
      return '$base${sep}AppIcons$sep${AppCatalog.sanitizedDevice(env.tunnel.phone?.model)}';
    } catch (_) {
      return null;
    }
  }

  // MARK: Context, placement, focus

  int? get _scrcpyPid => env.scrcpy.pid(ScrcpySessionKey.desktop);

  void _setScope(Set<int> pids) {
    final key = Object.hashAllUnordered(pids);
    if (key == _lastScopeKey) return;
    _lastScopeKey = key;
    env.shortcuts.setScopeForegroundPids(ShortcutScope.pcMode, pids);
  }

  void _updateContext() {
    if (!_sessionActive) return;
    final scrcpyPid = _scrcpyPid, hostPid = host.pid;
    _setScope({?scrcpyPid, ?hostPid});
    final fg = windows.foregroundPid();
    // 0: not knowable on this platform (macOS dev builds), so the bar stays up.
    final active = fg == 0 || fg == scrcpyPid || fg == hostPid;
    if (!active && _popover != null) {
      // Switching to another app closes the popovers, so the PC Mode context ends with it.
      _popover = null;
      _pushState();
    }
    if (active != _contextActive) {
      _contextActive = active;
      if (active) _locateScrcpyWindow();
      _pushGeometry();
    }
  }

  /// Finds scrcpy's PC Mode window; the full-screen style's window is put exactly on the plan's
  /// rect once (SDL may round or offset it), the windowed style's taskbar follows the window.
  void _locateScrcpyWindow() {
    final pid = _scrcpyPid, plan = pcMode.plan;
    if (!_sessionActive || pid == null || plan == null) return;
    final found = ScrcpyWindowPick.pick(windows.windowsOf(pid), pid);
    if (found == null) return;
    if (plan.borderless && !_scrcpyPlaced) {
      _scrcpyPlaced = true;
      if (found.bounds != plan.window) windows.setRect(found.hwnd, plan.window);
    }
    final changed = _scrcpyWindow?.bounds != found.bounds || _scrcpyWindow?.hwnd != found.hwnd;
    _scrcpyWindow = found;
    if (changed) _pushGeometry();
  }

  /// The strip: the planner's for the full-screen style; under the located window when windowed.
  ScreenRect? _stripRect() {
    final plan = pcMode.plan;
    if (plan == null) return null;
    final w = _scrcpyWindow;
    if (plan.borderless || w == null) return plan.taskbar;
    return TaskbarPlacement.strip(w.bounds, plan.taskbar.height, _workArea());
  }

  ScreenRect? _workArea() {
    final plan = pcMode.plan;
    if (plan == null) return null;
    // The taskbar strip is the bottom of the work area for the full-screen style.
    try {
      final strip = plan.taskbar;
      for (final m in rw.listMonitors()) {
        final work = ScreenRect(m.workX, m.workY, m.workWidth, m.workHeight);
        if (work.contains(strip.x, strip.y)) return work;
      }
    } catch (_) {}
    return ScreenRect(plan.taskbar.x, plan.window.y, plan.taskbar.width, plan.taskbar.bottom - plan.window.y);
  }

  void _pushGeometry() {
    final plan = pcMode.plan, strip = _stripRect();
    if (!_sessionActive || plan == null || strip == null) return;
    final desk = plan.borderless ? plan.window : (_scrcpyWindow?.bounds ?? plan.window);
    host.sendGeometry(PcModeHostGeometry(
      strip: strip,
      scale: plan.scale,
      workArea: _workArea() ?? strip,
      desktopArea: desk,
      visible: _contextActive || _popover != null,
    ));
  }

  /// Hands keyboard focus back to scrcpy after a popover closed or a taskbar action, unless the
  /// user is still using a popover or switched to another app.
  void reactivateScrcpy() {
    if (!_sessionActive || _popover != null) return;
    final w = _scrcpyWindow;
    if (w == null) return;
    final fg = windows.foregroundPid();
    if (fg != 0 && fg != _scrcpyPid && fg != host.pid && fg != pid) return;
    host.focusWindow(w.hwnd);
    windows.focus(w.hwnd);
  }

  // MARK: State

  void _pushState() {
    if (!_sessionActive) return;
    final ws = pcMode.windows;
    var focusedId = TaskbarItems.focusedWindow(ws)?.taskId;
    final o = _optimisticFocus;
    if (o != null) {
      final pending = o.until.isAfter(DateTime.now()) && ws.any((w) => w.taskId == o.taskId);
      if (!pending || focusedId == o.taskId) {
        _optimisticFocus = null;
      } else {
        focusedId = o.taskId;
      }
    }
    final items = TaskbarItems.make(pinned, ws, focusedTaskId: focusedId, useFocusOverride: true);
    final labels = <String, String>{};
    for (final a in env.appCatalog.apps) {
      if (a.label.isNotEmpty) labels.putIfAbsent(a.package, () => a.label);
    }
    String label(String p) => labels[p] ?? fallbackLabel(p);

    // Tray: unread count over active, non-quiet notifications.
    final notifications = env.notifications;
    final viewing = _popover == HostPopover.notifications;
    final candidates = <String, int>{
      for (final n in notifications.active.values)
        if (!n.isOngoing && !n.isSilent) n.key: n.postTimeMs.toInt(),
    };
    final unread = _unread.update(candidates, viewing: viewing);
    final connected = env.tunnel.isActive;
    final battery = env.telemetry.battery;

    host.sendState(PcModeHostState(
      items: [
        for (final i in items)
          HostAppEntry(
            package: i.package,
            label: label(i.package),
            isPinned: i.isPinned,
            isRunning: i.isRunning,
            isFocused: i.isFocused,
            isMinimized: i.isMinimized,
            isMaximized: _isTopMaximized(i),
          ),
      ],
      windows: [
        for (final w in ws)
          HostWindowEntry(
            taskId: w.taskId,
            package: w.package,
            label: label(w.package),
            width: w.bounds.width,
            height: w.bounds.height,
            isFocused: w.taskId == focusedId,
            isMinimized: !w.isVisible,
            isMaximized: tiling.isMaximized(w),
          ),
      ],
      layout: tiling.layout?.name,
      pinnedFull: pinned.isFull,
      drawerHelp: _drawerHelp(),
      unreadCount: unread,
      routeIcon: connected ? _routeIcon() : null,
      routeText: connected ? env.tunnel.routeLabel : null,
      batteryPercent: battery?.levelPct,
      batteryCharging: battery?.isCharging ?? false,
      popover: _popover,
      drawer: _popover == HostPopover.drawer ? _drawerState() : null,
      notifications: viewing ? _notificationsState() : null,
      quickSettings: _popover == HostPopover.quickSettings ? _quickSettingsState() : null,
    ));
  }

  bool _isTopMaximized(TaskbarItem i) {
    final t = _topWindow(i);
    return t != null && tiling.isMaximized(t);
  }

  String _routeIcon() => switch (env.tunnel.route.kind) {
        RouteKind.usb => 'usb',
        RouteKind.wifi => 'wifi',
        RouteKind.disconnected => 'link_off',
      };

  String _drawerHelp() {
    final combo = env.shortcuts.store.combo(ShortcutAction.pcToggleAppDrawer)?.displayString;
    final title = combo == null ? 'App Drawer' : 'App Drawer  $combo';
    final failed = env.shortcuts.unavailable.where((a) => a.scope == ShortcutScope.pcMode).toList();
    if (failed.isEmpty) return title;
    final keys = failed.map((a) => env.shortcuts.store.combo(a)?.displayString).whereType<String>().join(', ');
    final drawerFailed = failed.contains(ShortcutAction.pcToggleAppDrawer);
    return '${drawerFailed ? 'App Drawer' : title}\nUnavailable shortcuts (used by Windows or another app): $keys';
  }

  HostDrawerState _drawerState() {
    final apps = env.appCatalog.apps;
    final seen = <String>{};
    final entries = <HostDrawerApp>[
      for (final a in apps)
        if (AndroidName.isValidPackage(a.package) && seen.add(a.package))
          HostDrawerApp(package: a.package, label: a.label.isEmpty ? fallbackLabel(a.package) : a.label, isSystem: a.isSystem),
    ]..sort((a, b) => a.label.toLowerCase().compareTo(b.label.toLowerCase()));
    final plan = pcMode.plan;
    final desk = plan == null ? null : (plan.borderless ? plan.window : (_scrcpyWindow?.bounds ?? plan.window));
    final scale = plan?.scale ?? 1;
    final size = desk == null ? (width: 960.0, height: 640.0) : AppDrawerGeometry.size(desk.width / scale, desk.height / scale);
    final combo = env.shortcuts.store.combo(ShortcutAction.pcToggleAppDrawer)?.displayString;
    final drawerFailed = env.shortcuts.unavailable.contains(ShortcutAction.pcToggleAppDrawer);
    return HostDrawerState(
      apps: entries,
      pinned: pinned.packages.toSet(),
      pinnedFull: pinned.isFull,
      installedCount: apps.length,
      isLoading: env.appCatalog.isLoading,
      catalogError: env.appCatalog.lastError,
      shortcutLabel: combo,
      shortcutNote: drawerFailed
          ? '${combo ?? 'This shortcut'} is already used by Windows or another app. Use the App Drawer button, or pick another shortcut in Conduit Settings › Keyboard Shortcuts.'
          : null,
      width: size.width,
      height: size.height,
      openCount: _drawerOpenCount,
    );
  }

  HostNotificationsState _notificationsState() {
    final store = env.notifications;
    final active = store.active;
    _dismissedKeys.removeWhere((k) => !active.containsKey(k));
    // Alerts only (newest first); ongoing and silent rows stay in the workspace's Alerts list.
    final cards = [
      for (final n in store.alerting)
        if (!_dismissedKeys.contains(n.key))
          HostCard(
            key: n.key,
            package: n.package,
            appLabel: n.appLabel.isEmpty ? n.package : n.appLabel,
            title: n.redacted ? HostCard.redactedTitle : n.title,
            text: n.redacted ? HostCard.redactedText : n.text,
            redacted: n.redacted,
            isOngoing: n.isOngoing,
            canReply: n.actions.any((a) => a.hasReply),
            postTimeMs: n.postTimeMs.toInt(),
          ),
    ];
    final shown = cards.map((c) => c.key).toSet();
    _busyKeys.removeWhere((k) => !shown.contains(k));
    _errors.removeWhere((k, _) => !shown.contains(k));
    final sent = {..._sentKeys};
    _sentKeys.clear();
    return HostNotificationsState(
      cards: cards,
      listenerNote: (!store.isLive || store.listenerBound == false) ? store.statusLine : null,
      busyKeys: {..._busyKeys},
      errors: {..._errors},
      sentKeys: sent,
    );
  }

  /// How the PC Mode session reaches the phone: `USB`, or `Wi-Fi` through the encrypted bridge.
  String? _sessionRouteName() {
    final s = pcMode.sessionSerial;
    if (s != null) return WirelessScrcpy.isBridgeSerial(s) ? 'Wi-Fi' : 'USB';
    return switch (env.streamRoute) {
      UsbScrcpyRoute() => 'USB',
      BridgeScrcpyRoute() => 'Wi-Fi',
      _ => null,
    };
  }

  HostQuickSettingsState _quickSettingsState() {
    final tunnel = env.tunnel;
    final connected = tunnel.isActive;
    final media = env.telemetry.media;
    final installed = env.appCatalog.apps.map((a) => a.package).toSet();
    final scanner = QrScannerApps.pick(installed);
    String? scannerLabel;
    if (scanner != null) {
      final app = env.appCatalog.apps.where((a) => a.package == scanner).firstOrNull;
      scannerLabel = (app == null || app.label.isEmpty) ? fallbackLabel(scanner) : app.label;
    }
    final d = pcMode.display;
    final v = _volume;
    return HostQuickSettingsState(
      deviceModel: (tunnel.phone?.model.isNotEmpty ?? false) ? tunnel.phone!.model : 'Phone',
      statusLine: PcModeTrayText.statusLine(route: _sessionRouteName(), refreshRate: PcModeController.maxFps, batteryPercent: env.telemetry.battery?.levelPct),
      nowPlaying: media != null && media.available
          ? (title: media.title.isEmpty ? 'Unknown title' : media.title, artist: media.artist, isPlaying: media.isPlaying, canPrevious: media.canPrev, canNext: media.canNext)
          : null,
      isConnected: connected,
      routeIcon: connected ? _routeIcon() : 'link_off',
      routeText: connected ? tunnel.routeLabel : 'Offline',
      displayLine: d == null ? null : PcModeTrayText.displayLine(id: d.displayId, width: d.width, height: d.height),
      toggles: {for (final t in PhoneSystemToggle.values) t.name: _displayed(t)},
      pending: _pendingToggles.keys.map((t) => t.name).toSet(),
      ringer: (_pendingRinger ?? _system.ringer)?.name,
      ringerPending: _pendingRinger != null,
      systemLoaded: _systemLoaded,
      confirmation: _confirmation,
      clipboardSync: env.clipboard.autoSync,
      // Mount in Explorer is not available on Windows yet (docs/PORTING-STATUS.md).
      mount: 'unavailable',
      screenOff: pcMode.isScreenOff,
      autoTile: tiling.autoTile,
      floatingAlerts: env.settings.floatingAlertsEnabled,
      qrScannerLabel: scannerLabel,
      screenshot: _screenshot,
      volumeLevel: v?.level,
      volumeMin: v?.min ?? 0,
      volumeMax: v?.max ?? 0,
      message: _message,
    );
  }

  bool? _displayed(PhoneSystemToggle t) => _pendingToggles[t] ?? _system[t];

  // MARK: Host messages

  void _onHostMessage(Map<String, Object?> m) {
    switch (m['type']) {
      case 'ready':
        _pushState();
        _pushGeometry();
      case 'dismissed':
        if (_popover != null && (m['which'] == null || m['which'] == _popover!.name)) {
          _closePopover();
        }
      case 'action':
        _perform(m);
    }
  }

  void _perform(Map<String, Object?> m) {
    if (!_sessionActive) return;
    final name = m['name'];
    final pkg = m['package'] is String ? m['package'] as String : '';
    final taskId = m['taskId'] is int ? m['taskId'] as int : -1;
    final item = _items().where((i) => i.package == pkg).firstOrNull;
    final window = pcMode.windows.where((w) => w.taskId == taskId).firstOrNull;
    final side = m['side'] == 'right' ? TileSnap.right : TileSnap.left;
    switch (name) {
      case 'toggleDrawer':
        toggleAppDrawer(fromHotkey: false);
      case 'toggleOverview':
        _togglePopover(HostPopover.overview);
      case 'toggleNotifications':
        _togglePopover(HostPopover.notifications);
      case 'toggleQuickSettings':
        toggleQuickSettings();
      case 'showDesktop':
        _optimisticFocus = null;
        pcMode.showDesktop();
        reactivateScrcpy();
      case 'back':
        pcMode.back();
        reactivateScrcpy();
      case 'activate':
        if (item != null) _activate(item);
      case 'closeTop':
        final w = item == null ? null : _topWindow(item);
        if (w != null) _closeWindow(w);
      case 'snap':
        final w = window ?? (item == null ? null : _topWindow(item));
        if (w != null) {
          _focus(w);
          tiling.snap(side, w);
        }
      case 'monocle':
        final w = item == null ? null : _topWindow(item);
        if (w != null) {
          _setOptimisticFocus(w.taskId);
          tiling.monocle(w);
          reactivateScrcpy();
        }
      case 'toggleMinimize':
        final w = window ?? (item == null ? null : _topWindow(item));
        if (w != null) _toggleMinimize(w);
      case 'toggleMaximize':
        final w = window ?? (item == null ? null : _topWindow(item));
        if (w != null) {
          _focus(w);
          tiling.toggleMaximize(w);
        }
      case 'focusWindow':
        if (window != null) {
          _closePopover(refocus: false);
          _focus(window);
        }
      case 'closeWindow':
        if (window != null) _closeWindow(window);
      case 'togglePin':
        if (pkg.isNotEmpty) togglePin(pkg);
      case 'selectLayout':
        final l = TileLayout.fromName(m['layout']);
        if (l != null) {
          tiling.toggle(l);
          reactivateScrcpy();
        }
      case 'launch':
        if (pkg.isNotEmpty) launchFromDrawer(pkg);
      case 'reply':
        final text = m['text'];
        final key = m['key'];
        if (key is String && text is String) _reply(key, text);
      case 'dismissNotification':
        final key = m['key'];
        if (key is String) _dismissNotification(key);
      case 'qs':
        _quickSetting(m);
    }
  }

  List<TaskbarItem> _items() => TaskbarItems.make(pinned, pcMode.windows);

  PhoneTask? _topWindow(TaskbarItem item) {
    if (item.taskIds.isEmpty) return null;
    final id = item.taskIds.first;
    return pcMode.windows.where((w) => w.taskId == id).firstOrNull;
  }

  void _activate(TaskbarItem item) {
    final w = _topWindow(item);
    if (w != null) {
      _focus(w);
    } else if (item.isPinned) {
      pcMode.launch(item.package, tiling.slotForNewWindow());
      reactivateScrcpy();
    }
  }

  void _focus(PhoneTask w) {
    _setOptimisticFocus(w.taskId);
    tiling.noteFocused(w.taskId);
    pcMode.focus(w);
    reactivateScrcpy();
  }

  void _closeWindow(PhoneTask w) {
    pcMode.close(w);
    reactivateScrcpy();
  }

  /// A visible window goes behind the desktop; a minimized one comes back (focus).
  void _toggleMinimize(PhoneTask w) {
    if (w.isVisible) {
      if (_optimisticFocus?.taskId == w.taskId) _optimisticFocus = null;
      pcMode.minimize(w);
      reactivateScrcpy();
    } else {
      _focus(w);
    }
  }

  void _setOptimisticFocus(int taskId) {
    _optimisticFocus = (taskId: taskId, until: DateTime.now().add(const Duration(seconds: 2)));
    _pushState();
  }

  void togglePin(String package) {
    pinned.toggle(package);
    env.settings.setValue(PinnedApps.defaultsKey, pinned.encoded());
    _pushState();
  }

  // MARK: Popovers

  void _togglePopover(HostPopover p) {
    if (_popover == p) return _closePopover();
    _openPopover(p);
  }

  void _openPopover(HostPopover p) {
    _popover = p;
    if (p == HostPopover.drawer) _drawerOpenCount++;
    _pushState();
    _pushGeometry();
  }

  void _closePopover({bool refocus = true}) {
    if (_popover == HostPopover.notifications) _resetNotificationsDraftState();
    if (_popover == HostPopover.quickSettings) _stopSystemPolling();
    _popover = null;
    _pushState();
    _pushGeometry();
    if (refocus) reactivateScrcpy();
  }

  /// The App Drawer button and its shortcut.
  void toggleAppDrawer({required bool fromHotkey}) {
    if (_popover == HostPopover.drawer) return _closePopover();
    final catalog = env.appCatalog;
    // The drawer lists every launchable app, system apps included.
    if ((catalog.apps.isEmpty || !catalog.includesSystemApps) && !catalog.isLoading && env.tunnel.isActive) {
      catalog.refresh(device: env.tunnel.phone?.model);
    }
    _openPopover(HostPopover.drawer);
  }

  /// Focuses the app's window when it already runs on the PC Mode display; otherwise opens it in
  /// the active layout's master slot (or the phone's cascade when Floating).
  void launchFromDrawer(String package) {
    if (!_sessionActive || !AndroidName.isValidPackage(package)) return;
    if (_popover == HostPopover.drawer) _closePopover(refocus: false);
    final w = pcMode.windows.where((w) => w.package == package).firstOrNull;
    if (w != null) {
      _focus(w);
    } else {
      pcMode.launch(package, tiling.slotForNewWindow());
      reactivateScrcpy();
    }
  }

  void toggleQuickSettings() {
    if (_popover == HostPopover.quickSettings) return _closePopover();
    _openPopover(HostPopover.quickSettings);
    _loadVolume();
    _startSystemPolling();
  }

  // MARK: Keyboard shortcuts

  /// Registers every PC Mode shortcut handler (they fire only while the PC Mode scope's processes
  /// are in front: scrcpy's PC Mode window or the taskbar host).
  void registerShortcuts() {
    final s = env.shortcuts;
    for (final a in ShortcutAction.values.where((a) => a.scope == ShortcutScope.pcMode)) {
      s.register(a, () => performShortcut(a));
    }
  }

  void performShortcut(ShortcutAction action) {
    if (!_sessionActive) return;
    void act(void Function() body) {
      if (_popover != null) _closePopover(refocus: false);
      body();
      reactivateScrcpy();
    }

    PhoneTask? focused() {
      final id = _optimisticFocus?.taskId ?? TaskbarItems.focusedWindow(pcMode.windows)?.taskId;
      return id == null ? null : pcMode.windows.where((w) => w.taskId == id).firstOrNull;
    }

    final layoutIndex = action.pcLayoutIndex;
    if (layoutIndex != null) {
      return act(() => tiling.apply(TileLayout.values[layoutIndex]));
    }
    switch (action) {
      case ShortcutAction.pcToggleAppDrawer:
        toggleAppDrawer(fromHotkey: true);
      case ShortcutAction.pcSnapLeft || ShortcutAction.pcSnapRight:
        final w = focused();
        if (w != null) act(() => tiling.snap(action == ShortcutAction.pcSnapLeft ? TileSnap.left : TileSnap.right, w));
      case ShortcutAction.pcMonocle:
        final w = focused() ?? pcMode.windows.firstOrNull;
        if (w != null) {
          act(() {
            _setOptimisticFocus(w.taskId);
            tiling.monocle(w);
          });
        }
      case ShortcutAction.pcFocusNext || ShortcutAction.pcFocusPrevious:
        final f = focused()?.taskId;
        final target = action == ShortcutAction.pcFocusNext ? WindowCycle.next(pcMode.windows, f) : WindowCycle.previous(pcMode.windows, f);
        if (target != null) act(() => _focus(target));
      case ShortcutAction.pcCloseWindow:
        final w = focused();
        if (w != null) act(() => pcMode.close(w));
      case ShortcutAction.pcMinimizeWindow:
        final w = focused();
        if (w != null && w.isVisible) {
          act(() {
            if (_optimisticFocus?.taskId == w.taskId) _optimisticFocus = null;
            pcMode.minimize(w);
          });
        }
      case ShortcutAction.pcBack:
        act(pcMode.back);
      case ShortcutAction.pcHome:
        act(() {
          _optimisticFocus = null;
          pcMode.showDesktop();
        });
      case ShortcutAction.pcOverview:
        _togglePopover(HostPopover.overview);
      case ShortcutAction.pcQuickSettings:
        toggleQuickSettings();
      case ShortcutAction.pcNotifications:
        _togglePopover(HostPopover.notifications);
      case ShortcutAction.pcScreenshot:
        unawaited(pcMode.copyScreenshot().then((e) => showToast(e ?? 'Screenshot copied')));
      case ShortcutAction.pcScreenOff:
        final on = !pcMode.isScreenOff;
        pcMode.setScreenOff(on, completion: (e) {
          showToast(e ?? (on ? 'Phone screen off' : 'Phone screen on'));
          _pushState();
        });
      case ShortcutAction.pcStop:
        _popover = null;
        pcMode.stop();
      default:
        break;
    }
  }

  // MARK: Notifications popover

  void _reply(String key, String text) {
    final reply = text.trim();
    if (reply.isEmpty || _busyKeys.contains(key)) return;
    _busyKeys.add(key);
    _errors.remove(key);
    _pushState();
    () async {
      final error = await env.notifications.reply(key, reply);
      _busyKeys.remove(key);
      if (error != null) {
        _errors[key] = error;
      } else {
        _sentKeys.add(key);
      }
      _pushState();
    }();
  }

  void _dismissNotification(String key) {
    if (_busyKeys.contains(key)) return;
    _busyKeys.add(key);
    _errors.remove(key);
    _pushState();
    () async {
      final error = await env.notifications.dismiss(key);
      _busyKeys.remove(key);
      if (error != null) {
        _errors[key] = error;
      } else {
        _dismissedKeys.add(key);
      }
      _pushState();
    }();
  }

  void _resetNotificationsDraftState() {
    _busyKeys.clear();
    _errors.clear();
    _sentKeys.clear();
  }

  // MARK: Quick Settings

  void _quickSetting(Map<String, Object?> m) {
    switch (m['what']) {
      case 'openSettings':
        _closePopover(refocus: false);
        onOpenSettings?.call();
      case 'stop':
        _closePopover(refocus: false);
        pcMode.stop();
      case 'mediaPrev':
        unawaited(env.telemetry.mediaCommand(dev.MediaCommand.prev));
      case 'mediaPlayPause':
        unawaited(env.telemetry.playPause());
      case 'mediaNext':
        unawaited(env.telemetry.mediaCommand(dev.MediaCommand.next));
      case 'toggleSystem':
        final t = PhoneSystemToggle.values.where((t) => t.name == m['toggle']).firstOrNull;
        if (t != null) _toggleSystem(t);
      case 'cycleRinger':
        _cycleRinger();
      case 'confirm':
        final target = _confirmationTarget;
        _confirmationTarget = null;
        _confirmation = null;
        if (target != null) _send(target.toggle, target.on);
        _pushState();
      case 'cancel':
        _confirmationTarget = null;
        _confirmation = null;
        _pushState();
      case 'screenshot':
        _takeScreenshot();
      case 'clipboardSync':
        env.clipboard.setAutoSync(!env.clipboard.autoSync);
      case 'mount':
        _showMessage('Mount in Explorer is not available on Windows yet');
      case 'screenOff':
        final on = !pcMode.isScreenOff;
        pcMode.setScreenOff(on, completion: (e) {
          if (e != null) _showMessage(e);
          _pushState();
        });
      case 'autoTile':
        tiling.autoTile = !tiling.autoTile;
      case 'floatingAlerts':
        env.notifications.setFloatingAlerts(!env.settings.floatingAlertsEnabled);
      case 'qrScanner':
        final pkg = QrScannerApps.pick(env.appCatalog.apps.map((a) => a.package).toSet());
        if (pkg == null) {
          _showMessage('No QR scanner or camera app found on the phone');
        } else {
          _closePopover(refocus: false);
          launchFromDrawer(pkg);
        }
      case 'volume':
        _stepVolume(up: m['up'] == true);
    }
    _pushState();
  }

  /// Flips a phone control. On (or possibly on) the phone's own Mobile Hotspot, Wi-Fi either way
  /// and Airplane on are refused (Windows rule). Turning Wi-Fi off or Airplane on while PC Mode
  /// runs over the Wi-Fi bridge would end the session, so that asks first, as on the Mac.
  void _toggleSystem(PhoneSystemToggle toggle) {
    final current = _displayed(toggle);
    if (current == null) return;
    final on = !current;
    final onHotspot = hotspot();
    final refusal = hotspotRefusal(toggle, turningOn: on, onHotspot: onHotspot);
    if (refusal != null) return _showMessage('${refusal.title}. ${refusal.detail}');
    if (toggle.cutsWirelessLink(turningOn: on, phoneHotspot: onHotspot ?? true) && _isWirelessSession()) {
      _confirmationTarget = (toggle: toggle, on: on);
      _confirmation = toggle == PhoneSystemToggle.airplane ? 'airplaneOn' : (on ? 'wifiOnHotspot' : 'wifiOff');
      return _pushState();
    }
    _send(toggle, on);
  }

  bool _isWirelessSession() => pcMode.isWirelessSession || env.streamRoute is BridgeScrcpyRoute;

  void _send(PhoneSystemToggle toggle, bool on) {
    _pendingToggles[toggle] = on;
    _pendingSince[toggle] = DateTime.now();
    _pushState();
    () async {
      try {
        await pcMode.setSystemToggle(toggle, on: on);
      } catch (e) {
        _pendingToggles.remove(toggle);
        _pendingSince.remove(toggle);
        _showMessage('${toggle.title} did not change: ${describeError(e)}');
      }
      _readBackSoon();
    }();
  }

  void _cycleRinger() {
    final current = _pendingRinger ?? _system.ringer;
    if (current == null) return;
    final next = current.next;
    _pendingRinger = next;
    _ringerPendingSince = DateTime.now();
    _pushState();
    () async {
      try {
        await pcMode.setRinger(next);
      } catch (e) {
        if (_pendingRinger == next) {
          _pendingRinger = null;
          _ringerPendingSince = null;
        }
        _showMessage('The ringer did not change: ${describeError(e)}');
      }
      _readBackSoon();
    }();
  }

  void _startSystemPolling() {
    if (_systemPoll != null) return;
    Future<void> tick() async => _applySystemState(await pcMode.systemState());
    unawaited(tick());
    _systemPoll = Timer.periodic(const Duration(seconds: 3), (_) => tick());
  }

  void _stopSystemPolling() {
    _systemPoll?.cancel();
    _systemPoll = null;
    _confirmationTarget = null;
    _confirmation = null;
  }

  /// A read-back: the phone's state replaces the tiles, and each pending change ends once the
  /// phone reports it (or after `pendingLifetime`, when the phone's answer wins).
  void _applySystemState(PhoneSystemState? state) {
    if (state == null) {
      _systemLoaded = true;
      return _pushState();
    }
    final now = DateTime.now();
    for (final t in _pendingToggles.keys.toList()) {
      final since = _pendingSince[t];
      final expired = since == null || now.difference(since) > pendingLifetime;
      if (state[t] == _pendingToggles[t] || expired) {
        _pendingToggles.remove(t);
        _pendingSince.remove(t);
      }
    }
    final wanted = _pendingRinger;
    if (wanted != null) {
      final since = _ringerPendingSince;
      if (state.ringer == wanted || since == null || now.difference(since) > pendingLifetime) {
        _pendingRinger = null;
        _ringerPendingSince = null;
      }
    }
    _system = state;
    _systemLoaded = true;
    _pushState();
  }

  void _readBackSoon() {
    for (final ms in [700, 2000]) {
      Future<void>.delayed(Duration(milliseconds: ms), () async {
        if (_systemPoll == null) return;
        _applySystemState(await pcMode.systemState());
      });
    }
  }

  void _loadVolume() {
    () async {
      final v = await pcMode.volumeLevel();
      if (v == null || _pendingVolumeSteps != 0) return;
      _volume = v;
      _pushState();
    }();
  }

  /// `input keyevent 24` / `25`. The bar moves at once; the phone's reading after the last queued
  /// key replaces it.
  void _stepVolume({required bool up}) {
    final v = _volume;
    if (v != null) _volume = PcModeTrayText.stepped(v, up: up);
    _pendingVolumeSteps++;
    final previous = _volumeChain;
    _volumeChain = () async {
      await previous;
      MediaVolume? level;
      String? failure;
      try {
        level = await pcMode.stepVolume(up: up);
      } catch (e) {
        failure = 'Volume did not reach the phone: ${describeError(e)}';
      }
      _pendingVolumeSteps--;
      if (_pendingVolumeSteps == 0 && level != null) _volume = level;
      if (failure != null) _showMessage(failure);
      _pushState();
    }();
  }

  void _takeScreenshot() {
    if (_screenshot == 'capturing') return;
    _screenshotTimer?.cancel();
    _screenshot = 'capturing';
    () async {
      final error = await pcMode.copyScreenshot();
      if (error != null) {
        _screenshot = 'idle';
        return _showMessage(error);
      }
      _screenshot = 'copied';
      _showMessage('Screenshot copied');
      _screenshotTimer = Timer(const Duration(milliseconds: 1600), () {
        if (_screenshot == 'copied') {
          _screenshot = 'idle';
          _pushState();
        }
      });
    }();
  }

  void _showMessage(String text) {
    _message = text;
    _messageTimer?.cancel();
    _messageTimer = Timer(const Duration(seconds: 3), () {
      if (_message == text) {
        _message = null;
        _pushState();
      }
    });
    _pushState();
  }

  void _resetTray() {
    _unread.reset();
    _dismissedKeys.clear();
    _resetNotificationsDraftState();
    _messageTimer?.cancel();
    _screenshotTimer?.cancel();
    _stopSystemPolling();
    _pendingToggles.clear();
    _pendingSince.clear();
    _pendingRinger = null;
    _ringerPendingSince = null;
    _system = const PhoneSystemState();
    _systemLoaded = false;
    _volume = null;
    _screenshot = 'idle';
    _message = null;
  }
}
