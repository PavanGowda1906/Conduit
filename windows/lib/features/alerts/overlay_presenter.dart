// The overlay presenter (W-P1-04, W-P3-09, W-P3-14): turns new phone alerts and calls into OverlaySpecs for the
// native overlay host, honours Windows Focus and the Alerts settings, maps overlay clicks back to the contract,
// and asks for a generic Windows toast (an enum only) when the user turned that on. Alert text lives in memory
// only: it goes to the overlay host and nowhere else, never into a log, a toast or a file.

import 'dart:async';

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';

/// Copies a one-time code to the PC clipboard with the Windows clipboard-history and cloud exclusions. The
/// contract has no such member yet (see the B3 report), so the app passes none and the UI says so.
typedef OtpCopier = Future<void> Function(String alertId, String code);

/// What happens to one alert or call while Windows is in [FocusMode].
enum OverlayDecision { show, queue, suppress, off }

/// The Focus Assist policy. Normal and unknown (neutral) focus always deliver; quiet hours, presentation, full
/// screen and locked follow [AlertSettings.focusModeBehavior]. Calls are time-critical, so they surface in every
/// focus state unless the call overlay is off; the alert overlay switch does not hide calls.
OverlayDecision overlayDecision({required FocusMode focus, required AlertSettings settings, required OverlayKind kind}) {
  if (kind == OverlayKind.call) return settings.callOverlayEnabled ? OverlayDecision.show : OverlayDecision.off;
  if (!settings.overlayEnabled) return OverlayDecision.off;
  if (focus == FocusMode.normal || focus == FocusMode.unknown) return OverlayDecision.show;
  return switch (settings.focusModeBehavior) {
    FocusBehavior.deliver => OverlayDecision.show,
    FocusBehavior.queue => OverlayDecision.queue,
    FocusBehavior.suppress => OverlayDecision.suppress,
  };
}

/// Alerts that may pop up: not ongoing, not silent, not already stale.
bool isPoppable(AlertItem a) => !a.isOngoing && !a.isSilent && a.kind != AlertKind.silent && !a.isStale;

/// Overlay action ids (the host echoes them back in [OverlayAction.actionId]).
abstract final class OverlayActions {
  static const dismiss = 'dismiss';
  static const open = 'open';
  static const copyOtp = 'copyOtp';
  static const answer = 'answer';
  static const decline = 'decline';
}

const callOverlayId = 'call';
const clipboardOverlayId = 'clipboard';

/// The overlay id for [a]: one per app, so a burst from one app replaces its card instead of stacking.
String alertOverlayId(AlertItem a) => 'alert:${a.packageName ?? a.id}';

/// The design token set the host renders with.
String tokenSetFor(AppSettings s) => s.appearance.look == AppLook.liquidGlass ? 'liquidGlass' : 'pixel';

/// An alert shown as a placeholder: the core sent no content, or the app is sensitive and the user hides
/// sensitive apps (Settings > Connection). The core already strips the text; this is the UI's second lock.
bool isHiddenAlert(AlertItem a, AppSettings s) => (a.title == null && a.body == null) || (a.isSensitive && s.connection.hideSensitiveApps);

/// The spec for an alert card. Sensitive alerts carry no title or body; a code gets "Copy code" only when the
/// OTP setting is on and the PC can copy it privately.
/// With [callsOff] the card of a call says what to turn on for Answer and Decline.
OverlaySpec alertOverlaySpec(AlertItem a, AppSettings s, {bool canCopyOtp = false, bool callsOff = false}) {
  final hidden = isHiddenAlert(a, s);
  final otp = !hidden && a.otp != null && s.alerts.otpActions && canCopyOtp;
  return OverlaySpec(
    overlayId: alertOverlayId(a),
    kind: OverlayKind.alert,
    variant: s.alerts.overlayPosition == OverlayPosition.topCenter ? OverlayVariant.banner : OverlayVariant.toast,
    appLabel: a.appLabel ?? 'Phone',
    title: hidden ? 'Hidden for privacy' : a.title,
    body: callsOff && a.kind == AlertKind.call
        ? 'To answer or decline here, turn on Calls in Conduit on the phone.'
        : (hidden ? 'Content from this app is not shown on the PC.' : a.body),
    actions: [
      if (otp) const OverlayActionSpec(id: OverlayActions.copyOtp, label: 'Copy code', kind: OverlayActionKind.primary),
      const OverlayActionSpec(id: OverlayActions.open, label: 'Open Alerts', kind: OverlayActionKind.secondary),
      const OverlayActionSpec(id: OverlayActions.dismiss, label: 'Dismiss', kind: OverlayActionKind.dismiss),
    ],
    autoDismissAfter: s.alerts.overlayTimeout,
    position: s.alerts.overlayPosition,
    tokenSet: tokenSetFor(s),
  );
}

/// The spec for the call panel. The phone does not share who is calling, so neither does the panel. It stays
/// until the call stops ringing.
OverlaySpec callOverlaySpec(AppSettings s, {bool canControl = true}) => OverlaySpec(
      overlayId: callOverlayId,
      kind: OverlayKind.call,
      variant: OverlayVariant.callPanel,
      appLabel: 'Phone',
      title: 'Incoming call',
      body: canControl ? 'Answer or decline on this PC.' : 'Answer it on the phone. To do it here, allow Conduit the Phone permission there.',
      actions: canControl
          ? const [
              OverlayActionSpec(id: OverlayActions.answer, label: 'Answer', kind: OverlayActionKind.primary),
              OverlayActionSpec(id: OverlayActions.decline, label: 'Decline', kind: OverlayActionKind.secondary),
            ]
          : const [OverlayActionSpec(id: OverlayActions.dismiss, label: 'Dismiss', kind: OverlayActionKind.dismiss)],
      position: s.alerts.overlayPosition,
      tokenSet: tokenSetFor(s),
    );

/// "Text received": something the phone copied or sent is on this PC's clipboard now. Says what kind, never what.
OverlaySpec clipboardOverlaySpec(ClipboardKind kind, AppSettings s) => OverlaySpec(
      overlayId: clipboardOverlayId,
      kind: OverlayKind.alert,
      variant: s.alerts.overlayPosition == OverlayPosition.topCenter ? OverlayVariant.banner : OverlayVariant.toast,
      appLabel: 'Clipboard',
      title: kind == ClipboardKind.image ? 'Picture received from your phone' : 'Text received from your phone',
      body: 'Press Ctrl+V to paste it.',
      actions: const [OverlayActionSpec(id: OverlayActions.dismiss, label: 'Dismiss', kind: OverlayActionKind.dismiss)],
      autoDismissAfter: const Duration(seconds: 3),
      position: s.alerts.overlayPosition,
      tokenSet: tokenSetFor(s),
    );

class AlertOverlayPresenter extends ChangeNotifier {
  AlertOverlayPresenter(this.env, {this.copyOtp, this.onOpenAlerts, this.toastBurst = const Duration(seconds: 10)});

  final ConduitEnv env;
  final OtpCopier? copyOtp;
  final VoidCallback? onOpenAlerts;

  /// At most one generic Windows toast per burst of this length.
  final Duration toastBurst;

  ConduitApi get api => env.api;
  AppSettings get _settings => env.currentSettings;
  FocusMode get _focus => env.focus.value?.mode ?? FocusMode.normal;

  final Set<String> _seen = {};
  bool _primed = false;
  final Map<String, String> _overlayAlert = {}; // overlayId -> alert id shown in it
  bool _callShown = false;
  bool _clipPrimed = false;
  DateTime? _clipAt;
  final List<String> _queued = []; // alert ids held back during Focus (ids only)
  StreamSubscription<OverlayAction>? _actions;
  Timer? _toastWindow;
  bool _started = false;

  /// Alerts held back while Focus was on that are still in the list.
  int get queuedCount => _queued.length;

  void start() {
    if (_started) return;
    _started = true;
    _actions = api.overlayActions.listen(_onAction);
    env.alerts.addListener(_onAlerts);
    env.call.addListener(_onCall);
    env.clipboard.addListener(_onClipboard);
    _onAlerts();
    _onCall();
    _onClipboard();
  }

  void stop() {
    if (!_started) return;
    _started = false;
    env.alerts.removeListener(_onAlerts);
    env.call.removeListener(_onCall);
    env.clipboard.removeListener(_onClipboard);
    unawaited(_actions?.cancel());
    _actions = null;
    _toastWindow?.cancel();
  }

  @override
  void dispose() {
    stop();
    super.dispose();
  }

  void _onAlerts() {
    final snap = env.alerts.value;
    if (snap == null) return;
    final ids = {for (final a in snap.items) a.id};
    // Alerts already on the phone when the app starts go to the list, not to overlays.
    final fresh = _primed ? [for (final a in snap.items.reversed) if (!_seen.contains(a.id)) a] : const <AlertItem>[];
    _primed = true;
    _seen
      ..retainAll(ids)
      ..addAll(ids);
    final before = _queued.length;
    _queued.retainWhere(ids.contains);
    // A card whose alert was dismissed (here or on the phone) goes away too.
    for (final e in _overlayAlert.entries.where((e) => !ids.contains(e.value)).toList()) {
      _overlayAlert.remove(e.key);
      unawaited(_quiet(() => api.dismissOverlay(e.key)));
    }
    var toast = false;
    for (final a in fresh.where(isPoppable)) {
      final d = overlayDecision(focus: _focus, settings: _settings.alerts, kind: OverlayKind.alert);
      switch (d) {
        case OverlayDecision.show:
          _present(a);
          toast = true;
        case OverlayDecision.queue:
          _queued.add(a.id);
        case OverlayDecision.suppress:
          break;
        case OverlayDecision.off:
          toast = true;
      }
    }
    if (toast) _genericToast(GenericToastKind.phoneAlert);
    if (_queued.length != before || fresh.isNotEmpty) notifyListeners();
  }

  void _present(AlertItem a) {
    final spec = alertOverlaySpec(a, _settings, canCopyOtp: copyOtp != null, callsOff: !(env.call.value?.shared ?? true));
    final replace = _overlayAlert.containsKey(spec.overlayId);
    _overlayAlert[spec.overlayId] = a.id;
    unawaited(_quiet(() async {
      if (!replace) return api.showOverlay(spec);
      try {
        await api.updateOverlay(spec);
      } on ConduitFailure catch (f) {
        // The earlier card timed out: show a fresh one.
        if (f.code != FailureCode.notFound) rethrow;
        await api.showOverlay(spec);
      }
    }));
  }

  /// Shows the alerts held back during Focus (newest last), then forgets them.
  void showQueued() {
    final items = {for (final a in env.alerts.value?.items ?? const <AlertItem>[]) a.id: a};
    for (final id in _queued) {
      final a = items[id];
      if (a != null) _present(a);
    }
    clearQueued();
  }

  void clearQueued() {
    if (_queued.isEmpty) return;
    _queued.clear();
    notifyListeners();
  }

  void _onCall() {
    final ringing = env.call.value?.phase == CallPhase.ringing;
    if (ringing && !_callShown) {
      if (overlayDecision(focus: _focus, settings: _settings.alerts, kind: OverlayKind.call) != OverlayDecision.show) return;
      _callShown = true;
      unawaited(_quiet(() => api.showOverlay(callOverlaySpec(_settings, canControl: env.call.value?.canControl ?? true))));
      _genericToast(GenericToastKind.call);
    } else if (!ringing && _callShown) {
      _callShown = false;
      unawaited(_quiet(() => api.dismissOverlay(callOverlayId)));
    }
  }

  /// Held back while Windows Focus is on, like alerts, but never queued: it is only news for a moment.
  void _onClipboard() {
    final c = env.clipboard.value;
    if (c == null) return;
    final fresh = _clipPrimed && c.lastAt != null && c.lastAt != _clipAt && c.lastDirection == ClipboardDirection.fromPhone;
    _clipPrimed = true;
    _clipAt = c.lastAt;
    if (!fresh || overlayDecision(focus: _focus, settings: _settings.alerts, kind: OverlayKind.alert) != OverlayDecision.show) return;
    unawaited(_quiet(() => api.showOverlay(clipboardOverlaySpec(c.lastKind ?? ClipboardKind.text, _settings))));
  }

  void _onAction(OverlayAction a) {
    if (a.overlayId == callOverlayId) {
      switch (a.actionId) {
        case OverlayActions.answer:
          unawaited(env.messages.run(api.answerCall));
        case OverlayActions.decline:
          unawaited(env.messages.run(api.declineCall));
      }
      _callShown = false;
      unawaited(_quiet(() => api.dismissOverlay(callOverlayId)));
      return;
    }
    final alertId = _overlayAlert.remove(a.overlayId);
    unawaited(_quiet(() => api.dismissOverlay(a.overlayId)));
    if (alertId == null) return;
    switch (a.actionId) {
      case OverlayActions.dismiss:
        unawaited(env.messages.run(() => api.dismissAlert(alertId)));
      case OverlayActions.open:
        onOpenAlerts?.call();
      case OverlayActions.copyOtp:
        final code = env.alerts.value?.items.where((x) => x.id == alertId).firstOrNull?.otp;
        final copy = copyOtp;
        if (code != null && copy != null) unawaited(env.messages.run(() => copy(alertId, code), done: 'Code copied'));
    }
  }

  /// The generic Windows toast: only the enum, only when the user turned it on and Windows can show it, at most
  /// once per [toastBurst].
  void _genericToast(GenericToastKind kind) {
    if (!_settings.alerts.genericSystemToast || !env.capabilities.systemToastAvailable) return;
    if (_toastWindow?.isActive ?? false) return;
    _toastWindow = Timer(toastBurst, () {});
    unawaited(_quiet(() => api.requestGenericSystemToast(kind)));
  }

  /// Overlay plumbing never interrupts the app: a host that cannot show a card just shows nothing.
  static Future<void> _quiet(Future<void> Function() f) async {
    try {
      await f();
    } on ConduitFailure {
      // The list still has the alert; nothing to tell the user.
    }
  }
}

/// Starts the [AlertOverlayPresenter] for the app's lifetime and gives it to the pages below (the Alerts page
/// reads the "arrived during Focus" count from it). Mount it once, inside the shell, around the page area.
class AlertOverlayHost extends StatefulWidget {
  const AlertOverlayHost({super.key, required this.child, this.copyOtp, this.onOpenAlerts});

  final Widget child;
  final OtpCopier? copyOtp;

  /// Called for the overlay's "Open Alerts" button (the shell passes `() => go(ShellSection.alerts)`).
  final VoidCallback? onOpenAlerts;

  @override
  State<AlertOverlayHost> createState() => _AlertOverlayHostState();
}

class _AlertOverlayHostState extends State<AlertOverlayHost> {
  AlertOverlayPresenter? _presenter;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final env = context.envRead;
    if (_presenter?.env == env) return;
    _presenter?.dispose();
    _presenter = AlertOverlayPresenter(env, copyOtp: widget.copyOtp, onOpenAlerts: () => widget.onOpenAlerts?.call())..start();
  }

  @override
  void dispose() {
    _presenter?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertOverlayScope(presenter: _presenter!, child: widget.child);
}

class AlertOverlayScope extends InheritedNotifier<AlertOverlayPresenter> {
  const AlertOverlayScope({super.key, required AlertOverlayPresenter presenter, required super.child}) : super(notifier: presenter);

  /// The running presenter, or null when no [AlertOverlayHost] is mounted above [context].
  static AlertOverlayPresenter? maybeOf(BuildContext context) => context.dependOnInheritedWidgetOfExactType<AlertOverlayScope>()?.notifier;
}
