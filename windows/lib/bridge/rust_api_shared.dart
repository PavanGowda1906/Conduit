part of 'rust_conduit_api.dart';

/// What the domain mixins need from [RustConduitApi].
abstract class _Shared extends UnwiredConduitApi {
  DateTime _now();
  bool get _disposed;
  AppSettings get _settings;
  PhoneId? get _phoneId;
  bool get _online;
  int _nextSequence();

  void _requireOnline() {
    if (_phoneId == null) throw const ConduitFailure.notPaired();
    if (!_online) throw const ConduitFailure.phoneOffline();
  }

  // Each domain adds itself to these and calls super.

  /// A new client: listen to it. What another phone said was cleared before.
  @mustCallSuper
  void _attached() {}

  /// Another phone, or none: nothing of the last one may stay.
  @mustCallSuper
  void _cleared() {}
  @mustCallSuper
  void _wentOnline() {}
  @mustCallSuper
  void _wentOffline() {}
  @mustCallSuper
  void _settingsChanged(AppSettings was) {}
  @mustCallSuper
  void _closed() {}
}

/// A broadcast stream that is silent after the app closed it.
class _Out<T> {
  final _ctl = StreamController<T>.broadcast();

  Stream<T> get stream => _ctl.stream;

  void add(T value) {
    if (!_ctl.isClosed) _ctl.add(value);
  }

  void close() => unawaited(_ctl.close());
}

/// Like [_Out], and the first listener gets what came before it: what Conduit was started for must not get lost.
class _Held<T> {
  final _out = _Out<T>();
  List<T>? _waiting = [];

  late final Stream<T> stream = Stream.multi((c) {
    final sub = _out.stream.listen(c.add, onDone: c.close);
    c.onCancel = sub.cancel;
    final waiting = _waiting ?? const [];
    _waiting = null;
    waiting.forEach(c.add);
  }, isBroadcast: true);

  void add(T v) {
    final w = _waiting;
    if (w == null) return _out.add(v);
    if (w.length < 32) w.add(v);
  }

  void close() => _out.close();
}

/// Like [_Out], and a new listener gets the newest value: for the streams the contract has no snapshot for.
class _Latest<T> {
  final _out = _Out<T>();
  T? value;

  late final Stream<T> stream = Stream.multi((c) {
    if (value case final v?) c.add(v);
    final sub = _out.stream.listen(c.add, onDone: c.close);
    c.onCancel = sub.cancel;
  }, isBroadcast: true);

  void add(T v) {
    value = v;
    _out.add(v);
  }

  void close() => _out.close();
}

/// Calls [_run] at most ten times a second; the last request always gets its turn.
class _Pace {
  _Pace(this._run);

  static const _gap = Duration(milliseconds: 100);

  final void Function() _run;
  Timer? _timer;
  bool _again = false;

  void call() {
    if (_timer != null) {
      _again = true;
      return;
    }
    _run();
    _timer = Timer(_gap, () {
      _timer = null;
      if (_again) {
        _again = false;
        call();
      }
    });
  }

  void stop() {
    _timer?.cancel();
    _timer = null;
    _again = false;
  }
}

/// One Rust stream of the current client.
class _Feed<T> {
  StreamSubscription<T>? _sub;

  /// Replaces the earlier subscription. A client that just went away is no error: the next one attaches again.
  void listen(Stream<T> Function() open, void Function(T) onData, {void Function()? onDone}) {
    stop();
    try {
      _sub = open().listen(onData, onError: (Object _) {}, onDone: onDone);
    } on rust.BridgeError {
      // As above.
    }
  }

  void stop() {
    unawaited(_sub?.cancel());
    _sub = null;
  }
}

bool _isWebUri(Uri u) => (u.isScheme('http') || u.isScheme('https')) && u.host.isNotEmpty && u.toString().length <= 2048;

// Errors ------------------------------------------------------------------------------------------------

Future<T> _call<T>(Future<T> Function() run) async {
  try {
    return await run();
  } on rust.BridgeError catch (e) {
    throw _failure(e);
  }
}

/// For what is best effort: the client may just have gone away.
Future<void> _quietly(Future<void>? Function()? run) async {
  try {
    await run?.call();
  } on rust.BridgeError {
    // Applied again with the next client.
  } on ConduitFailure {
    // The same, already in our own words.
  }
}

/// The Rust text stays behind (it may name files); the code and our own words go on.
ConduitFailure _failure(rust.BridgeError e) => switch (e.kind) {
      rust.ErrorKind.noClient => const ConduitFailure.notPaired(),
      rust.ErrorKind.notConnected || rust.ErrorKind.transport => const ConduitFailure.phoneOffline(),
      rust.ErrorKind.invalidArgument => const ConduitFailure.invalidArgument(),
      rust.ErrorKind.notFound => const ConduitFailure.notFound(),
      rust.ErrorKind.cancelled => const ConduitFailure.cancelled(),
      rust.ErrorKind.timeout => const ConduitFailure(FailureCode.timeout, 'The phone did not answer in time.'),
      rust.ErrorKind.permissionDenied || rust.ErrorKind.phoneRefused => const ConduitFailure(FailureCode.permissionDenied, 'The phone did not allow it.'),
      rust.ErrorKind.phoneBusy => const ConduitFailure(FailureCode.phoneBusy, 'The phone is busy.'),
      rust.ErrorKind.conflict => const ConduitFailure(FailureCode.conflict, 'That conflicts with something.'),
      rust.ErrorKind.storageFull => const ConduitFailure(FailureCode.storageFull, 'There is not enough free space.'),
      rust.ErrorKind.adbMissing => const ConduitFailure(FailureCode.adbNotFound, 'adb was not found.'),
      rust.ErrorKind.needsUsb => const ConduitFailure(FailureCode.usbRequired, 'This works over the USB cable only.'),
      rust.ErrorKind.oldPhoneApp => const ConduitFailure(FailureCode.unsupported, 'The Conduit app on the phone is too old.'),
      rust.ErrorKind.notSavedHere => const ConduitFailure(FailureCode.hostUnavailable, 'This PC could not save the pairing.'),
      // The phone's answers, as the older app read them.
      rust.ErrorKind.remote => switch (e.status) {
          403 => const ConduitFailure(FailureCode.permissionDenied, 'The phone did not allow it.'),
          404 => const ConduitFailure(FailureCode.unsupported, 'The Conduit app on the phone does not know this.'),
          409 => const ConduitFailure(FailureCode.conflict, 'That conflicts with something.'),
          413 => const ConduitFailure.invalidArgument(),
          503 => const ConduitFailure(FailureCode.phoneBusy, 'The phone is busy.'),
          _ => const ConduitFailure.internal(),
        },
      rust.ErrorKind.focusRequired || rust.ErrorKind.fileSystem || rust.ErrorKind.platform => const ConduitFailure.internal(),
    };
