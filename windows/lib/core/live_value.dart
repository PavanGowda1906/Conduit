// One live domain of the contract as a Listenable: subscribe to the stream first, then read the snapshot,
// then keep whichever value is newer (Master Plan §9.3). Screens listen to this instead of the raw API.

import 'dart:async';

import 'package:flutter/foundation.dart';

import '../bridge/conduit_api.dart';

class LiveValue<T> extends ChangeNotifier implements ValueListenable<T?> {
  LiveValue(this._stream, this._snapshot, {int Function(T value)? sequenceOf}) : _sequenceOf = sequenceOf; // ignore: prefer_initializing_formals

  final Stream<T> _stream;
  final Future<T> Function() _snapshot;
  final int Function(T value)? _sequenceOf;
  StreamSubscription<T>? _sub;
  T? _value;
  ConduitFailure? _error;
  bool _loading = false;
  bool _disposed = false;

  /// Latest value, or null before the first snapshot arrives.
  @override
  T? get value => _value;

  /// Failure of the last snapshot read, if any.
  ConduitFailure? get error => _error;

  bool get loading => _loading;

  /// Subscribes, then reads the snapshot. Safe to call again (re-reads the snapshot only).
  Future<void> start() async {
    _sub ??= _stream.listen(_offer, onError: (Object e) {
      if (e is ConduitFailure) _setError(e);
    });
    await refresh();
  }

  /// Reads the snapshot again (retry after an error, or after the phone switched).
  Future<void> refresh() async {
    _loading = true;
    _notify();
    try {
      final v = await _snapshot();
      _error = null;
      _offer(v);
    } on ConduitFailure catch (e) {
      _setError(e);
    } finally {
      _loading = false;
      _notify();
    }
  }

  void _offer(T v) {
    final seq = _sequenceOf;
    final cur = _value;
    // A snapshot that arrives after a newer streamed value must not roll the state back.
    if (seq != null && cur != null && seq(v) < seq(cur)) return;
    _value = v;
    _error = null;
    _notify();
  }

  void _setError(ConduitFailure e) {
    _error = e;
    _notify();
  }

  void _notify() {
    if (!_disposed) notifyListeners();
  }

  @override
  void dispose() {
    _disposed = true;
    _sub?.cancel();
    super.dispose();
  }
}
