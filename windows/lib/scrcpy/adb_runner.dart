// Runs adb with an argument array (never a shell) and a timeout. Output stays in memory: callers
// only parse short replies (getprop, get-state, connect). Device commands always carry `-s`; the
// argument arrays come from `WirelessScrcpy` builders.

import 'dart:async';
import 'dart:convert';
import 'dart:io';

class AdbResult {
  const AdbResult(this.exitCode, this.output);
  final int exitCode;

  /// stdout + stderr.
  final String output;
  bool get succeeded => exitCode == 0;
}

typedef AdbRun = Future<AdbResult?> Function(List<String> args, {Duration timeout});

class AdbRunner {
  AdbRunner(this.adbPath);

  /// Resolved lazily (the Rust bridge's `locatedAdb()`).
  final String? Function() adbPath;

  /// Null when adb is missing, could not start, or timed out (the process is killed).
  Future<AdbResult?> run(List<String> args, {Duration timeout = const Duration(seconds: 8)}) async {
    final adb = adbPath();
    if (adb == null) return null;
    final Process p;
    try {
      p = await Process.start(adb, args, runInShell: false);
    } on ProcessException {
      return null;
    }
    unawaited(p.stdin.close());
    final out = StringBuffer();
    final a = p.stdout.transform(const Utf8Decoder(allowMalformed: true)).listen(out.write);
    final b = p.stderr.transform(const Utf8Decoder(allowMalformed: true)).listen(out.write);
    try {
      final code = await p.exitCode.timeout(timeout);
      await Future.wait([a.asFuture<void>(), b.asFuture<void>()]).timeout(const Duration(seconds: 1), onTimeout: () => const []);
      return AdbResult(code, out.toString());
    } on TimeoutException {
      p.kill();
      await a.cancel();
      await b.cancel();
      return null;
    }
  }
}
