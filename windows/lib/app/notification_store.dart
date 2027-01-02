// Port of NotificationStore.swift + Helpers/NotificationFeedHealth.swift.
// Notification content is held in memory only: never logged, never persisted.

import 'dart:async';

import 'package:flutter/foundation.dart';

import '../src/rust/api/notifications.dart' as rn;
import '../src/rust/api/system.dart' as sys;
import '../src/rust/api/types.dart';
import 'settings_store.dart';

enum StaleReason { disconnected, listenerOff, syncFailed }

/// Live vs stale, with a 5 s grace so a USB <-> Wi-Fi failover never flashes "Not live".
class FeedHealth {
  static const grace = Duration(seconds: 5);
  DateTime? staleSince;
  StaleReason? reason;

  void didSync(bool listenerBound, DateTime now) {
    if (listenerBound) {
      staleSince = null;
      reason = null;
    } else {
      markStale(StaleReason.listenerOff, now);
    }
  }

  void markStale(StaleReason r, DateTime now) {
    staleSince ??= now;
    reason = r;
  }

  bool isLive(DateTime now) => staleSince == null || now.difference(staleSince!) < grace;
  DateTime? get graceDeadline => staleSince?.add(grace);

  String? statusLine(DateTime now) {
    if (isLive(now) || reason == null) return null;
    return switch (reason!) {
      StaleReason.disconnected => 'Phone notifications: not live (phone disconnected)',
      StaleReason.listenerOff => 'Phone notifications: not live (listener not connected on phone)',
      StaleReason.syncFailed => 'Phone notifications: not live (retrying)',
    };
  }

  String? banner(DateTime now, String Function(DateTime) time) {
    if (isLive(now) || staleSince == null || reason == null) return null;
    final asOf = 'Showing notifications as of ${time(staleSince!)}.';
    return switch (reason!) {
      StaleReason.disconnected => 'Not live: the phone is disconnected. $asOf',
      StaleReason.listenerOff => "Not live: Conduit's notification access is not connected on the phone. $asOf",
      StaleReason.syncFailed => "Not live: couldn't read the phone's notifications; retrying. $asOf",
    };
  }
}

/// Alerts vs quiet (ongoing or silent) rows, both newest first, ties by key.
(List<rn.Notif>, List<rn.Notif>) splitSections(Iterable<rn.Notif> items) {
  final sorted = items.toList()
    ..sort((a, b) => a.postTimeMs != b.postTimeMs ? b.postTimeMs.compareTo(a.postTimeMs) : a.key.compareTo(b.key));
  final alerts = <rn.Notif>[], quiet = <rn.Notif>[];
  for (final n in sorted) {
    (n.isOngoing || n.isSilent ? quiet : alerts).add(n);
  }
  return (alerts, quiet);
}

/// Shown as floating toasts (implemented by the toast layer).
abstract interface class ToastPresenter {
  void show(rn.Notif item);
  void dismiss(String key);
  void dismissAll();
}

String formatTime(DateTime t) {
  final h = t.hour % 12 == 0 ? 12 : t.hour % 12;
  final m = t.minute.toString().padLeft(2, '0');
  return '$h:$m ${t.hour < 12 ? 'AM' : 'PM'}';
}

class NotificationStore extends ChangeNotifier {
  NotificationStore(this.settings);

  final SettingsStore settings;
  final Map<String, rn.Notif> active = {};
  bool? listenerBound;
  sys.Permissions? permissions;
  bool isRefreshingPermissions = false;
  final FeedHealth health = FeedHealth();
  ToastPresenter? toasts;

  StreamSubscription<rn.NotifEvent>? _sub;
  Timer? _graceTimer;

  static const testKeyPrefix = 'conduit.test.';

  List<rn.Notif> get alerting => splitSections(active.values).$1;
  List<rn.Notif> get quiet => splitSections(active.values).$2;
  bool get isLive => health.isLive(DateTime.now());
  String? get staleBanner => health.banner(DateTime.now(), formatTime);

  String get statusLine {
    final line = health.statusLine(DateTime.now());
    if (line != null) return line;
    switch (listenerBound) {
      case null:
        return 'Phone notifications: waiting for phone';
      case true:
        return 'Phone notifications: ${active.length} active';
      case false:
        if (permissions?.notificationListenerGranted == false) return 'Phone notifications: access not granted on phone';
        return 'Phone notifications: listener not connected on phone';
    }
  }

  /// A new client: re-subscribe. Rows from the previous client are stale until it syncs.
  void attach() {
    _sub?.cancel();
    if (active.isNotEmpty) _markStale(StaleReason.disconnected);
    try {
      rn.setHideSensitiveApps(enabled: settings.hideSensitiveApps);
      _sub = rn.watchNotifications().listen(_handle);
    } on BridgeError {
      // No client yet.
    }
  }

  void setHideSensitive(bool v) {
    settings.hideSensitiveApps = v;
    try {
      rn.setHideSensitiveApps(enabled: v);
    } on BridgeError {
      // Applied on the next attach.
    }
    notifyListeners();
  }

  void setFloatingAlerts(bool v) {
    settings.floatingAlertsEnabled = v;
    if (!v) toasts?.dismissAll();
    notifyListeners();
  }

  void _handle(rn.NotifEvent e) {
    switch (e.kind) {
      case rn.NotifEventKind.toast:
        final item = e.item!;
        active[item.key] = item;
        if (settings.floatingAlertsEnabled) toasts?.show(item);
      case rn.NotifEventKind.changed:
        active[e.item!.key] = e.item!;
      case rn.NotifEventKind.removed:
        active.remove(e.key);
        toasts?.dismiss(e.key!);
      case rn.NotifEventKind.synced:
        listenerBound = e.listenerBound;
        if (e.listenerBound) {
          active
            ..clear()
            ..addEntries(e.items.map((n) => MapEntry(n.key, n)));
          health.didSync(true, DateTime.now());
          _graceTimer?.cancel();
          _graceTimer = null;
        } else {
          _markStale(StaleReason.listenerOff);
          refreshPermissions();
        }
      case rn.NotifEventKind.listenerChanged:
        listenerBound = e.listenerBound;
        if (!e.listenerBound) {
          _markStale(StaleReason.listenerOff);
          refreshPermissions();
        }
      case rn.NotifEventKind.stale:
        _markStale(e.staleSyncFailed ? StaleReason.syncFailed : StaleReason.disconnected);
    }
    notifyListeners();
  }

  void _markStale(StaleReason r) {
    health.markStale(r, DateTime.now());
    if (_graceTimer != null) return;
    final deadline = health.graceDeadline;
    if (deadline == null) return;
    _graceTimer = Timer(deadline.difference(DateTime.now()) + const Duration(milliseconds: 50), () {
      _graceTimer = null;
      if (!health.isLive(DateTime.now())) {
        toasts?.dismissAll();
        notifyListeners();
      }
    });
  }

  Future<void> refreshPermissions() async {
    isRefreshingPermissions = true;
    notifyListeners();
    try {
      permissions = await sys.getPermissions();
    } on BridgeError {
      permissions = null;
    }
    isRefreshingPermissions = false;
    notifyListeners();
  }

  void showTestAlert() {
    const title = 'Test alert';
    const text = 'Your Conduit verification code is 482913.';
    final item = rn.Notif(
      key: '$testKeyPrefix${DateTime.now().microsecondsSinceEpoch}',
      package: 'com.google.android.apps.messaging',
      appLabel: 'Conduit test',
      postTimeMs: DateTime.now().millisecondsSinceEpoch,
      isOngoing: false,
      isSilent: false,
      isCall: false,
      isSensitive: false,
      redacted: false,
      title: title,
      text: text,
      otp: rn.extractOtp(title: title, text: text),
      actions: const [rn.NotifAction(index: 0, title: 'Reply', hasReply: true), rn.NotifAction(index: 1, title: 'Mark as read', hasReply: false)],
    );
    active[item.key] = item;
    if (settings.floatingAlertsEnabled) toasts?.show(item);
    notifyListeners();
  }

  /// Dismisses a row on the phone (test rows are local only). Returns an error message or null.
  Future<String?> dismiss(String key) async {
    toasts?.dismiss(key);
    if (key.startsWith(testKeyPrefix)) {
      active.remove(key);
      notifyListeners();
      return null;
    }
    try {
      await rn.dismissNotification(key: key);
      active.remove(key);
      notifyListeners();
      return null;
    } on BridgeError catch (e) {
      return message(e);
    }
  }

  Future<String?> clearAll() async {
    toasts?.dismissAll();
    active.removeWhere((k, _) => k.startsWith(testKeyPrefix));
    String? firstError;
    for (final item in active.values.where((n) => !n.isOngoing).toList()) {
      try {
        await rn.dismissNotification(key: item.key);
        active.remove(item.key);
      } on BridgeError catch (e) {
        firstError ??= message(e);
      }
    }
    notifyListeners();
    return firstError;
  }

  Future<String?> reply(String key, String text) async {
    try {
      await rn.replyNotification(key: key, text: text);
      return null;
    } on BridgeError catch (e) {
      return message(e);
    }
  }

  Future<String?> action(String key, int index) async {
    try {
      await rn.invokeNotificationAction(key: key, index: index);
      return null;
    } on BridgeError catch (e) {
      return message(e);
    }
  }

  static String message(BridgeError e) {
    switch (e.kind) {
      case ErrorKind.notConnected:
        return 'Phone not connected';
      case ErrorKind.timeout:
        return 'Phone did not answer';
      case ErrorKind.invalidArgument:
        return 'Invalid request: ${e.message}';
      case ErrorKind.transport:
        return 'Connection error';
      case ErrorKind.needsUsb:
        return e.message;
      case ErrorKind.notFound:
        return 'No longer on the phone';
      case ErrorKind.permissionDenied:
        return 'Not allowed on the phone';
      case ErrorKind.conflict:
        return "Conflicts with the phone's current state";
      case ErrorKind.storageFull:
        return 'Not enough free space';
      case ErrorKind.fileSystem:
        return 'File error on the phone';
      case ErrorKind.focusRequired:
        return 'Open Conduit on the phone to read its clipboard';
      case ErrorKind.remote:
        return switch (e.status) {
          404 => 'No longer on the phone',
          409 => "This notification can't be dismissed",
          410 => 'The app cancelled this action',
          503 => 'Notification access is off on the phone',
          _ => 'Phone error ${e.status}',
        };
      case ErrorKind.noClient:
        return 'Not paired';
      case ErrorKind.adbMissing:
      case ErrorKind.cancelled:
      case ErrorKind.phoneRefused:
      case ErrorKind.phoneBusy:
      case ErrorKind.oldPhoneApp:
      case ErrorKind.notSavedHere:
      case ErrorKind.platform:
        return e.message;
    }
  }

  @override
  void dispose() {
    _sub?.cancel();
    _graceTimer?.cancel();
    super.dispose();
  }
}
