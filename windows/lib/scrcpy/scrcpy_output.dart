// Ports of ScrcpyOutput.swift (line scanner, error summary) and VirtualDisplayInfo
// (PhoneTasks.swift). Nothing here is stored beyond the current line; only the parsed display and
// a short error summary are ever kept.

import 'dart:convert' show utf8;

/// Splits scrcpy's stdout / stderr byte stream into lines. Holds at most [maxLineBytes] of a
/// partial line; longer lines are dropped whole.
class ScrcpyLineScanner {
  static const maxLineBytes = 1024;

  final List<int> _pending = [];
  bool _discarding = false;

  /// Complete lines in `chunk` (CR and LF stripped). A trailing partial line waits for the next chunk.
  List<String> feed(List<int> chunk) {
    final lines = <String>[];
    for (final byte in chunk) {
      if (byte == 0x0A) {
        if (!_discarding) {
          if (_pending.isNotEmpty && _pending.last == 0x0D) _pending.removeLast();
          lines.add(utf8.decode(_pending, allowMalformed: true));
        }
        _pending.clear();
        _discarding = false;
      } else if (!_discarding) {
        _pending.add(byte);
        if (_pending.length > maxLineBytes) {
          _pending.clear();
          _discarding = true;
        }
      }
    }
    return lines;
  }
}

abstract final class ScrcpyLog {
  /// Missing window-icon warnings (two lines at every start of some builds).
  static bool isNoise(String line) =>
      line.contains('Could not open icon image') || (line.contains('Could not load') && line.endsWith('icon'));

  /// Last `ERROR` line if any, otherwise the last non-empty line; icon noise ignored; <= 200 chars.
  static String? summary(String text) {
    final lines = text.split(RegExp(r'[\r\n]+')).map((l) => l.trim()).where((l) => l.isNotEmpty && !isNoise(l)).toList();
    if (lines.isEmpty) return null;
    final pick = lines.lastWhere((l) => l.startsWith('ERROR'), orElse: () => lines.last);
    return pick.length > 200 ? pick.substring(0, 200) : pick;
  }
}

/// Keeps the last few KiB of scrcpy's stderr in memory to explain a failed launch. Never written
/// to disk or printed; only [summary] (one short line) reaches the UI.
class OutputTail {
  static const limit = 4096;
  final List<int> _data = [];

  void append(List<int> chunk) {
    _data.addAll(chunk);
    if (_data.length > limit) _data.removeRange(0, _data.length - limit);
  }

  String? get summary => ScrcpyLog.summary(utf8.decode(_data, allowMalformed: true));
}

/// `[server] INFO: New display: 1920x1080/160 (id=37)`, printed by the scrcpy server.
class VirtualDisplayInfo {
  const VirtualDisplayInfo({required this.width, required this.height, required this.dpi, required this.displayId});

  final int width;
  final int height;
  final int dpi;
  final int displayId;

  static final _re = RegExp(r'New display: (\d+)x(\d+)/(\d+) \(id=(\d+)\)');

  static VirtualDisplayInfo? parse(String line) {
    final m = _re.firstMatch(line);
    if (m == null) return null;
    final w = int.tryParse(m[1]!), h = int.tryParse(m[2]!), dpi = int.tryParse(m[3]!), id = int.tryParse(m[4]!);
    if (w == null || h == null || dpi == null || id == null) return null;
    if (w < 1 || w > 16384 || h < 1 || h > 16384 || dpi < 1 || dpi > 2000 || id <= 0) return null;
    return VirtualDisplayInfo(width: w, height: h, dpi: dpi, displayId: id);
  }

  @override
  bool operator ==(Object other) =>
      other is VirtualDisplayInfo && other.width == width && other.height == height && other.dpi == dpi && other.displayId == displayId;
  @override
  int get hashCode => Object.hash(width, height, dpi, displayId);
}

/// Finds scrcpy's `New display` line on stdout or stderr. Only that one parsed value is kept.
class DisplayLineWatcher {
  final Map<int, ScrcpyLineScanner> _scanners = {};
  VirtualDisplayInfo? display;

  /// Returns the display the first time its line appears on any stream.
  VirtualDisplayInfo? feed(List<int> chunk, int stream) {
    if (display != null) return null;
    final scanner = _scanners.putIfAbsent(stream, ScrcpyLineScanner.new);
    for (final line in scanner.feed(chunk)) {
      final info = VirtualDisplayInfo.parse(line);
      if (info != null) {
        display = info;
        _scanners.clear();
        return info;
      }
    }
    return null;
  }
}
