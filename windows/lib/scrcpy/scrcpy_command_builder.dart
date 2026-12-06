// Port of macos/Conduit/Scrcpy/ScrcpyCommandBuilder.swift: turns a `ScrcpyConfig` into scrcpy 5.0.1
// arguments. The result is an argument array for `Process.start` (no shell is ever involved);
// every value is validated or generated from typed fields.
//
// Windows differences: record paths are drive-letter paths (`C:\Users\me\Videos\x.mp4`), and the
// serial must be a USB serial or Conduit's own loopback bridge serial (never `host:5555`).

import 'dart:convert' show utf8;
import 'dart:io' show Platform;

import 'package:flutter/widgets.dart' show StringCharacters;

import 'scrcpy_config.dart';
import 'wireless_scrcpy_helpers.dart';

abstract final class ScrcpyCommandBuilder {
  static const captureOrientations = {'0', '90', '180', '270'};

  /// `windows` selects the record-path rules; it defaults to the running platform.
  static List<String> arguments(ScrcpyConfig config, {bool? windows}) {
    final win = windows ?? Platform.isWindows;
    final args = <String>[];
    final serial = config.serial;
    if (serial != null) {
      if (!isValidSerial(serial)) throw const ScrcpyConfigError.invalidSerial();
      args.add('--serial=$serial');
    }
    switch (config.mode) {
      case ScreenMode(:final options):
        _appendScreen(options, args, win);
      case DesktopMode(:final options):
        _appendDesktop(options, config.wifiTuning, args);
      case CameraMode(:final options):
        _appendCamera(options, args, win);
      case AppWindowMode(:final options):
        _appendAppWindow(options, args);
    }
    final tuning = config.wifiTuning;
    if (tuning != null) _appendWifiTuning(tuning, config.mode, args);
    final title = config.windowTitle == null ? null : _sanitizedTitle(config.windowTitle!);
    if (title != null && title.isNotEmpty) args.add('--window-title=$title');
    return args;
  }

  // Wi-Fi bridge tuning

  static bool _bufferOk(int ms) => ms >= 0 && ms <= 1000;

  static void _appendWifiTuning(ScrcpyWifiTuning t, ScrcpyMode mode, List<String> args) {
    // The camera source has no input to control; PC Mode and App Windows may set their own keyboard.
    final kb = t.keyboard;
    if (kb != null && mode is! CameraMode && _ownKeyboard(mode) == null) args.add('--keyboard=${kb.name}');
    // PC Mode already sets its own (larger) video buffer.
    final v = t.videoBufferMs;
    if (v != null && mode is! DesktopMode) {
      if (!_bufferOk(v)) throw const ScrcpyConfigError.invalidValue('videoBuffer');
      args.add('--video-buffer=$v');
    }
    final a = t.audioBufferMs;
    if (a != null && _audioEnabled(mode)) {
      if (!_bufferOk(a)) throw const ScrcpyConfigError.invalidValue('audioBuffer');
      args.add('--audio-buffer=$a');
    }
  }

  static ScrcpyKeyboardMode? _ownKeyboard(ScrcpyMode mode) => switch (mode) {
        DesktopMode(:final options) => options.keyboard,
        AppWindowMode(:final options) => options.keyboard,
        ScreenMode() || CameraMode() => null,
      };

  /// Only add an audio buffer when the session actually forwards audio.
  static bool _audioEnabled(ScrcpyMode mode) => switch (mode) {
        ScreenMode(:final options) => options.audioEnabled,
        DesktopMode(:final options) => options.audioEnabled,
        CameraMode(:final options) => options.playsAudio,
        AppWindowMode() => false,
      };

  // Modes

  static void _appendScreen(ScrcpyScreenOptions o, List<String> args, bool win) {
    if (o.flexDisplay) {
      // scrcpy only resizes displays it created itself: mirror on a virtual display that starts at
      // the main display's size and follows the window.
      args.addAll(['--new-display', '--flex-display']);
    }
    _appendQuality(o.maxSize, o.maxFps, o.bitRate, o.codec, args);
    args.add('--render-driver=${o.renderDriver.arg}');
    switch (o.rotationLock) {
      case RotationUnlocked():
        break;
      case RotationInitial():
        args.add('--capture-orientation=@');
      case RotationLocked(:final degrees):
        if (!captureOrientations.contains('$degrees')) throw const ScrcpyConfigError.invalidOrientation();
        args.add('--capture-orientation=@$degrees');
    }
    if (!o.audioEnabled) args.add('--no-audio');
    if (o.stayAwake) args.add('--stay-awake');
    if (o.screenOff) args.add('--turn-screen-off');
    if (o.alwaysOnTop) args.add('--always-on-top');
    if (o.borderless) args.add('--window-borderless');
    final path = o.recordPath;
    if (path != null) {
      if (!isValidRecordPath(path, windows: win)) throw const ScrcpyConfigError.invalidValue('recordPath');
      args.add('--record=$path');
    }
  }

  static void _appendDesktop(ScrcpyDesktopOptions o, ScrcpyWifiTuning? tuning, List<String> args) {
    args.add('--new-display=${_displaySpec(o.width, o.height, o.dpi)}');
    final pkg = o.startApp;
    if (pkg != null) {
      if (!isValidPackage(pkg)) throw const ScrcpyConfigError.invalidPackage();
      args.add('--start-app=$pkg');
    }
    // One --video-buffer only: the larger of PC Mode's 100 ms and any Wi-Fi tuning.
    final tv = tuning?.videoBufferMs ?? 0;
    final buffer = tv > 100 ? tv : 100;
    if (!_bufferOk(buffer)) throw const ScrcpyConfigError.invalidValue('videoBuffer');
    args.addAll(['--keep-active', '--video-buffer=$buffer', '--render-driver=${o.renderDriver.arg}']);
    final f = o.maxFps;
    if (f != null) {
      if (f < 1 || f > 240) throw const ScrcpyConfigError.invalidValue('maxFPS');
      args.add('--max-fps=$f');
    }
    final b = o.bitRate;
    if (b != null) {
      if (b < 100000 || b > 200000000) throw const ScrcpyConfigError.invalidValue('bitRate');
      args.add('--video-bit-rate=$b');
    }
    if (o.codec != null) args.add('--video-codec=${o.codec!.name}');
    if (o.keyboard != null) args.add('--keyboard=${o.keyboard!.name}');
    if (o.mouse != null) args.add('--mouse=${o.mouse!.name}');
    final bind = o.mouseBind;
    if (bind != null) {
      if (!isValidMouseBind(bind)) throw const ScrcpyConfigError.invalidValue('mouseBind');
      args.add('--mouse-bind=$bind');
    }
    if (o.imePolicy != null) args.add('--display-ime-policy=${o.imePolicy!.name}');
    if (o.moveAppsToPhoneOnClose) args.add('--no-vd-destroy-content');
    if (!o.systemDecorations) args.add('--no-vd-system-decorations');
    final frame = o.windowFrame;
    if (frame != null) _appendWindowFrame(frame, args);
    if (o.borderless) args.add('--window-borderless');
    if (!o.audioEnabled) args.add('--no-audio');
  }

  static bool _inOrigin(int v) => v >= -32768 && v <= 32768;
  static bool _inSize(int v) => v >= 160 && v <= 16384;

  static void _appendWindowFrame(ScrcpyWindowFrame f, List<String> args) {
    if (!_inOrigin(f.x) || !_inOrigin(f.y) || !_inSize(f.width) || !_inSize(f.height)) {
      throw const ScrcpyConfigError.invalidValue('windowFrame');
    }
    args.addAll(['--window-x=${f.x}', '--window-y=${f.y}', '--window-width=${f.width}', '--window-height=${f.height}']);
  }

  /// One or two groups of exactly four of `+ - b h s n`, separated by `:`.
  static bool isValidMouseBind(String s) {
    final groups = s.split(':');
    if (groups.isEmpty || groups.length > 2) return false;
    return groups.every((g) => g.length == 4 && g.split('').every('+-bhsn'.contains));
  }

  static void _appendCamera(ScrcpyCameraOptions o, List<String> args, bool win) {
    if (!captureOrientations.contains(o.captureOrientation)) throw const ScrcpyConfigError.invalidOrientation();
    args.addAll(['--video-source=camera', '--camera-facing=${o.facing.name}']);
    switch (o.aspectRatio) {
      case null:
        break;
      case CameraAspectSensor():
        args.add('--camera-ar=sensor');
      case CameraAspectRatio(:final width, :final height):
        if (width < 1 || width > 100 || height < 1 || height > 100) throw const ScrcpyConfigError.invalidValue('aspectRatio');
        args.add('--camera-ar=$width:$height');
    }
    final m = o.maxSize;
    if (m != null) {
      if (m < 64 || m > 8192) throw const ScrcpyConfigError.invalidValue('maxSize');
      args.add('--max-size=$m');
    }
    final zoom = o.zoom;
    if (zoom != null) {
      if (!zoom.isFinite || zoom < 0.1 || zoom > 100) throw const ScrcpyConfigError.invalidValue('zoom');
      args.add('--camera-zoom=${formatDecimal(zoom)}');
    }
    if (o.torch && o.facing == ScrcpyCameraFacing.back) args.add('--camera-torch');
    args.add('--capture-orientation=${o.captureOrientation}');
    args.add('--render-driver=${o.renderDriver.arg}');
    final format = _appendRecording(o.recordPath, o.recordFormat, args, win);
    if (o.capturesAudio) {
      // Explicit, although scrcpy picks the microphone for a camera source by itself.
      args.add('--audio-source=mic');
      // Recording without listening: no playback, so no echo through the PC speakers.
      if (!o.playsAudio) args.add('--no-audio-playback');
      // scrcpy's default Opus is not supported by every MP4 player; AAC is. MKV keeps Opus.
      if (o.isRecording && format == ScrcpyRecordFormat.mp4) args.add('--audio-codec=aac');
    } else {
      args.add('--no-audio');
    }
  }

  /// `--record` / `--record-format`. Returns the container in use, null when not recording.
  static ScrcpyRecordFormat? _appendRecording(String? path, ScrcpyRecordFormat? format, List<String> args, bool win) {
    if (path == null) {
      // scrcpy refuses a record format without a recording.
      if (format != null) throw const ScrcpyConfigError.invalidValue('recordFormat');
      return null;
    }
    final implied = isValidRecordPath(path, windows: win) ? ScrcpyRecordFormat.fromExtension(_extension(path)) : null;
    if (implied == null) throw const ScrcpyConfigError.invalidValue('recordPath');
    if (format != null && format != implied) throw const ScrcpyConfigError.invalidValue('recordFormat');
    args.add('--record=$path');
    if (format != null) args.add('--record-format=${format.name}');
    return format ?? implied;
  }

  static void _appendAppWindow(ScrcpyAppWindowOptions o, List<String> args) {
    if (!isValidPackage(o.package)) throw const ScrcpyConfigError.invalidPackage();
    final w = o.width, h = o.height, dpi = o.dpi;
    if (w != null && h != null) {
      args.add('--new-display=${_displaySpec(w, h, dpi)}');
    } else if (w == null && h == null) {
      if (dpi != null) {
        if (dpi < 72 || dpi > 640) throw const ScrcpyConfigError.invalidValue('dpi');
        args.add('--new-display=/$dpi');
      } else {
        args.add('--new-display');
      }
    } else {
      throw const ScrcpyConfigError.invalidValue('width and height must be set together');
    }
    args.add('--start-app=${o.package}');
    args.add('--render-driver=${o.renderDriver.arg}');
    if (o.keyboard != null) args.add('--keyboard=${o.keyboard!.name}');
    if (o.mouse != null) args.add('--mouse=${o.mouse!.name}');
    final bind = o.mouseBind;
    if (bind != null) {
      if (!isValidMouseBind(bind)) throw const ScrcpyConfigError.invalidValue('mouseBind');
      args.add('--mouse-bind=$bind');
    }
    if (o.imePolicy != null) args.add('--display-ime-policy=${o.imePolicy!.name}');
  }

  // Helpers

  static void _appendQuality(int? maxSize, int? maxFps, int? bitRate, ScrcpyVideoCodec codec, List<String> args) {
    if (maxSize != null) {
      if (maxSize < 64 || maxSize > 8192) throw const ScrcpyConfigError.invalidValue('maxSize');
      args.add('--max-size=$maxSize');
    }
    if (maxFps != null) {
      if (maxFps < 1 || maxFps > 240) throw const ScrcpyConfigError.invalidValue('maxFPS');
      args.add('--max-fps=$maxFps');
    }
    if (bitRate != null) {
      if (bitRate < 100000 || bitRate > 200000000) throw const ScrcpyConfigError.invalidValue('bitRate');
      args.add('--video-bit-rate=$bitRate');
    }
    args.add('--video-codec=${codec.name}');
  }

  static String _displaySpec(int width, int height, int? dpi) {
    if (width < 320 || width > 7680 || height < 320 || height > 7680) throw const ScrcpyConfigError.invalidValue('display size');
    if (dpi == null) return '${width}x$height';
    if (dpi < 72 || dpi > 640) throw const ScrcpyConfigError.invalidValue('dpi');
    return '${width}x$height/$dpi';
  }

  /// "1.5", "2", "0.25": locale-independent, no exponent, trailing zeros dropped.
  static String formatDecimal(double v) {
    var s = v.toStringAsFixed(3);
    while (s.endsWith('0')) {
      s = s.substring(0, s.length - 1);
    }
    if (s.endsWith('.')) s = s.substring(0, s.length - 1);
    return s;
  }

  static bool _isLetter(int c) => (c >= 0x61 && c <= 0x7A) || (c >= 0x41 && c <= 0x5A);
  static bool _isDigit(int c) => c >= 0x30 && c <= 0x39;

  /// Android package grammar: >= 2 dot-separated segments of `[A-Za-z][A-Za-z0-9_]*`, <= 255 bytes.
  static bool isValidPackage(String name) {
    if (name.isEmpty || utf8.encode(name).length > 255) return false;
    final segments = name.split('.');
    if (segments.length < 2) return false;
    return segments.every((seg) {
      if (seg.isEmpty || !_isLetter(seg.codeUnitAt(0))) return false;
      return seg.codeUnits.every((c) => _isLetter(c) || _isDigit(c) || c == 0x5F);
    });
  }

  /// adb serials scrcpy may be pointed at: a USB serial (`[A-Za-z0-9._-]`, no mDNS service
  /// names), or Conduit's own loopback bridge serial `127.0.0.1:<port>`. Every other `host:port`
  /// serial is refused, so `:5555` (Shizuku's port) can never be addressed.
  static bool isValidSerial(String s) {
    if (s.isEmpty || utf8.encode(s).length > 64) return false;
    final ok = s.codeUnits.every((c) => _isLetter(c) || _isDigit(c) || c == 0x2E || c == 0x5F || c == 0x3A || c == 0x2D);
    if (!ok) return false;
    if (s.contains(':')) return WirelessScrcpy.isBridgeSerial(s);
    if (s.contains('._adb-tls') || s.endsWith('._tcp')) return false;
    return true;
  }

  static bool _isControl(int c) => c < 0x20 || (c >= 0x7F && c <= 0x9F);

  static String _extension(String path) {
    final name = path.split(RegExp(r'[\\/]')).last;
    final dot = name.lastIndexOf('.');
    return dot <= 0 ? '' : name.substring(dot + 1);
  }

  /// An absolute local `.mp4` / `.mkv` file path: at most 1024 bytes, no control characters, no
  /// `.` / `..` / empty components, not a folder, and a file name before the extension.
  /// POSIX: starts with `/`. Windows: `X:\` (either separator), no `<>:"|?*` in components.
  static bool isValidRecordPath(String path, {bool? windows}) {
    final win = windows ?? Platform.isWindows;
    if (path.isEmpty || utf8.encode(path).length > 1024) return false;
    if (path.runes.any(_isControl)) return false;
    final List<String> components;
    if (win) {
      if (!RegExp(r'^[A-Za-z]:[\\/]').hasMatch(path)) return false;
      if (path.endsWith('\\') || path.endsWith('/')) return false;
      components = path.substring(3).split(RegExp(r'[\\/]'));
      if (components.any((c) => RegExp(r'[<>:"|?*]').hasMatch(c) || c.endsWith(' ') || c.endsWith('.'))) return false;
    } else {
      if (!path.startsWith('/') || path.endsWith('/')) return false;
      components = path.substring(1).split('/');
    }
    if (components.any((c) => c.isEmpty || c == '.' || c == '..')) return false;
    final name = components.last;
    final dot = name.lastIndexOf('.');
    if (dot <= 0) return false; // no extension, or nothing before it
    return ScrcpyRecordFormat.fromExtension(name.substring(dot + 1)) != null;
  }

  static String _sanitizedTitle(String t) {
    final cleaned = String.fromCharCodes(t.runes.where((r) => !_isControl(r)));
    return cleaned.characters.take(128).toString();
  }
}
