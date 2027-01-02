// Port of PhoneShell (PhoneTaskClient.swift) and the parts of AdbRunner.swift PC Mode needs: one
// `adb -s <serial> shell <tokens>` with a timeout and an output cap. Tokens come from
// `PhoneShellCommand` / `PhoneSystemCommand`, which validate every value they place in a command;
// adb is always started with an argument array, never a shell. Output stays in memory and is
// never logged (screenshots included).

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import '../scrcpy/scrcpy_command_builder.dart';

/// One finished adb run.
class AdbExecResult {
  const AdbExecResult({required this.status, required this.stdout, required this.stderr, this.timedOut = false});

  final int status;
  final Uint8List stdout;
  final Uint8List stderr;
  final bool timedOut;

  bool get succeeded => status == 0 && !timedOut;

  /// stdout + stderr as text (what the Mac's AdbRunner returned).
  String get text => utf8.decode([...stdout, ...stderr], allowMalformed: true);
}

/// Runs adb with full arguments (`-s <serial>` included). Null when adb is missing or could not
/// start. Tests inject a fake; the app uses [ProcessAdbExec].
typedef AdbExec = Future<AdbExecResult?> Function(List<String> args, {required Duration timeout, required int outputLimit});

/// The real runner: `Process.start(adb, args)` (no shell), each stream capped at `outputLimit`
/// bytes (the process is killed past it), killed on timeout.
class ProcessAdbExec {
  ProcessAdbExec(this.adbPath);

  final String? Function() adbPath;

  Future<AdbExecResult?> call(List<String> args, {required Duration timeout, required int outputLimit}) async {
    final adb = adbPath();
    if (adb == null) return null;
    final Process p;
    try {
      p = await Process.start(adb, args, runInShell: false);
    } on ProcessException {
      return null;
    }
    unawaited(p.stdin.close().catchError((_) {}));
    final out = BytesBuilder(copy: false), err = BytesBuilder(copy: false);
    var overflow = false;
    void add(BytesBuilder b, List<int> chunk) {
      if (b.length + chunk.length > outputLimit) {
        overflow = true;
        p.kill();
        return;
      }
      b.add(chunk);
    }

    final a = p.stdout.listen((c) => add(out, c), onError: (_) {});
    final b = p.stderr.listen((c) => add(err, c), onError: (_) {});
    int status;
    var timedOut = false;
    try {
      status = await p.exitCode.timeout(timeout);
    } on TimeoutException {
      p.kill();
      timedOut = true;
      status = -1;
    }
    await Future.wait([a.asFuture<void>(), b.asFuture<void>()]).timeout(const Duration(seconds: 1), onTimeout: () => const []);
    await a.cancel();
    await b.cancel();
    return AdbExecResult(status: overflow ? -2 : status, stdout: out.takeBytes(), stderr: err.takeBytes(), timedOut: timedOut);
  }
}

class PhoneShellError implements Exception {
  const PhoneShellError._(this.kind, [this.line = '']);

  const PhoneShellError.adbNotFound() : this._('adbNotFound');
  const PhoneShellError.invalidSerial() : this._('invalidSerial');
  const PhoneShellError.timedOut() : this._('timedOut');
  const PhoneShellError.failed(String line) : this._('failed', line);

  final String kind;
  final String line;

  String get message => switch (kind) {
        'adbNotFound' => 'adb not found',
        'invalidSerial' => 'Invalid phone serial',
        'timedOut' => 'The phone did not answer in time',
        _ => line.isEmpty ? 'The phone refused the command' : line,
      };

  @override
  bool operator ==(Object other) => other is PhoneShellError && other.kind == kind && other.line == line;
  @override
  int get hashCode => Object.hash(kind, line);
  @override
  String toString() => message;
}

/// A short, content-free description of any error, for toasts and status lines.
String describeError(Object e) => switch (e) {
      PhoneShellError() => e.message,
      _ => e.toString().replaceFirst(RegExp(r'^(Exception|Error): '), ''),
    };

class PhoneShell {
  PhoneShell(this.exec);

  final AdbExec exec;

  static const defaultOutputLimit = 16 * 1024;

  /// `adb -s <serial> shell <tokens>`. `checkRefusal` treats `Error...`, `Unknown command` and
  /// exception lines as failures; turn it off for listings, where such words can be app names.
  Future<String> run(String serial, List<String> tokens,
          {Duration timeout = const Duration(seconds: 4), int outputLimit = defaultOutputLimit, bool checkRefusal = true}) =>
      execText(serial, ['shell', ...tokens], timeout: timeout, outputLimit: outputLimit, checkRefusal: checkRefusal);

  /// Full adb arguments after `-s <serial>`.
  Future<String> execText(String serial, List<String> arguments,
      {required Duration timeout, int outputLimit = defaultOutputLimit, bool checkRefusal = true}) async {
    if (!ScrcpyCommandBuilder.isValidSerial(serial)) throw const PhoneShellError.invalidSerial();
    final r = await exec(['-s', serial, ...arguments], timeout: timeout, outputLimit: outputLimit);
    if (r == null) throw const PhoneShellError.adbNotFound();
    if (r.timedOut) throw const PhoneShellError.timedOut();
    final output = r.text;
    final refused = checkRefusal ? refusalLine(output) : null;
    if (r.status != 0 || refused != null) {
      final line = refused ?? 'adb exited with status ${r.status}';
      throw PhoneShellError.failed(line.length > 160 ? line.substring(0, 160) : line);
    }
    return output;
  }

  /// Raw stdout of `adb -s <serial> <arguments>` (`exec-out screencap ...`), or null unless adb
  /// exited cleanly within `maxBytes`.
  Future<Uint8List?> execData(String serial, List<String> arguments, {required Duration timeout, required int maxBytes}) async {
    if (!ScrcpyCommandBuilder.isValidSerial(serial)) return null;
    final r = await exec(['-s', serial, ...arguments], timeout: timeout, outputLimit: maxBytes);
    if (r == null || !r.succeeded) return null;
    return r.stdout;
  }

  /// The first `Error...`, `...Exception...` or `Unknown command` line.
  static String? refusalLine(String output) {
    for (final line in output.split(RegExp(r'\r\n|\r|\n'))) {
      if (line.startsWith('Error') || line.contains('Exception') || line.startsWith('Unknown command')) return line;
    }
    return null;
  }
}
