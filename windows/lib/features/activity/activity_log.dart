// What Conduit did recently, in this window only: the results of actions (the message line), connection changes
// and clipboard syncs. State words only, never content (no alert text, no clipboard text, no file contents),
// kept in memory, never printed or written to disk. One log per ConduitEnv, created on first use.

import 'package:flutter/foundation.dart';

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../core/failure_copy.dart';
import '../../core/session_copy.dart';

/// One recent action. [text] and [hint] are app copy (state words), never phone content.
@immutable
class ActivityAction {
  const ActivityAction({required this.at, required this.text, this.hint, required this.icon, this.tone = MessageTone.info});

  final DateTime at;
  final String text;
  final String? hint;
  final String icon;
  final MessageTone tone;
}

class ActivityLog extends ChangeNotifier {
  ActivityLog._(this.env) {
    env.messages.addListener(_onMessage);
    env.session.addListener(_onSession);
    env.clipboard.addListener(_onClipboard);
    _lastSession = _sessionTitle();
    _lastClipboard = env.clipboard.value?.lastAt;
  }

  static final _logs = Expando<ActivityLog>('activityLog');

  /// The log of [env]; starts recording on first use (the shell's entry points touch it at boot).
  static ActivityLog of(ConduitEnv env) => _logs[env] ??= ActivityLog._(env);

  /// The clock for new entries and "5 min ago" labels. Tests set it to the fake's clock.
  static DateTime Function() clock = DateTime.now;

  static const _max = 100;

  final ConduitEnv env;
  final List<ActivityAction> _actions = [];
  final Map<String, int> _clearedProblems = {};
  AppMessage? _lastMessage;
  String? _lastSession;
  DateTime? _lastClipboard;

  /// Newest first.
  List<ActivityAction> get actions => List.unmodifiable(_actions);

  /// Problems from the core, newest first, without the ones cleared here (a problem that happens again shows again).
  List<Problem> get problems => [for (final p in env.problems) if ((_clearedProblems[p.id] ?? 0) < p.count) p];

  void add(ActivityAction a) {
    _actions.insert(0, a);
    if (_actions.length > _max) _actions.removeLast();
    notifyListeners();
  }

  /// Clears the actions and the problems shown here, and the finished transfers (running ones stay).
  Future<void> clear() async {
    _actions.clear();
    for (final p in env.problems) {
      _clearedProblems[p.id] = p.count;
    }
    notifyListeners();
    await env.messages.run(env.api.clearTransferHistory);
    if (env.online) await env.transfers.refresh();
  }

  void _onMessage() {
    final m = env.messages.current;
    if (m == null || identical(m, _lastMessage)) return;
    _lastMessage = m;
    final icon = switch (m.tone) {
      MessageTone.success => 'check_circle',
      MessageTone.error => 'error',
      MessageTone.warning => 'warning',
      MessageTone.info => 'info',
    };
    add(ActivityAction(at: clock(), text: m.text, hint: m.hint, icon: icon, tone: m.tone));
  }

  String? _sessionTitle() {
    final s = env.session.value;
    if (s == null) return null;
    return sessionCopy(s, paired: env.phones.value?.phones.isNotEmpty ?? true).title;
  }

  void _onSession() {
    final s = env.session.value;
    final title = _sessionTitle();
    if (s == null || title == null || title == _lastSession) return;
    final first = _lastSession == null;
    _lastSession = title;
    if (first) return;
    final copy = sessionCopy(s, paired: env.phones.value?.phones.isNotEmpty ?? true);
    final tone = switch (copy.tone) {
      SessionTone.good => MessageTone.success,
      SessionTone.warning => MessageTone.warning,
      _ => MessageTone.info,
    };
    add(ActivityAction(at: clock(), text: copy.title, icon: copy.icon, tone: tone));
  }

  void _onClipboard() {
    final c = env.clipboard.value;
    final at = c?.lastAt;
    if (c == null || at == null || at == _lastClipboard) return;
    _lastClipboard = at;
    final what = c.lastKind == ClipboardKind.image ? 'An image' : 'Text';
    final text = c.lastDirection == ClipboardDirection.toPhone ? '$what copied to the phone' : '$what copied from the phone';
    add(ActivityAction(at: at, text: text, hint: 'Clipboard sync. The content is never kept here.', icon: 'content_paste'));
  }
}
