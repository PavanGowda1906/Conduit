// Port of Helpers/CameraRecording.swift: the camera recording settings (persisted under the Mac's
// key `conduit.cameraRecording.v1`, as a map with the Mac's field names), the timestamped file
// name planner, the live readout formats, and an MP4 duration reader (the Mac uses AVFoundation).
// No file system access except in [Mp4Inspector], which reads box headers only (never media data).

import 'dart:convert' show utf8;
import 'dart:io';
import 'dart:typed_data';

import '../app/host_os.dart';

enum CameraRecordingFormat {
  /// Plays everywhere; only valid once scrcpy writes the index when the recording stops.
  mp4,

  /// Stays playable if the recording is cut off (crash, cable pulled).
  mkv;

  String get fileExtension => name;
  String get title => name.toUpperCase();
}

class CameraRecordingSettings {
  const CameraRecordingSettings({this.directoryPath, this.format = CameraRecordingFormat.mp4, this.includeMicrophone = true});

  static const defaultsKey = 'conduit.cameraRecording.v1';

  /// Absolute folder path; null records to the default folder (Videos\Conduit / ~/Movies/Conduit).
  final String? directoryPath;
  final CameraRecordingFormat format;

  /// Records the phone microphone with the video ("Phone Mic"); off is video only ("Muted").
  final bool includeMicrophone;

  /// Missing or unknown values fall back to the defaults one by one, and a folder that is not a
  /// usable absolute path is dropped.
  factory CameraRecordingSettings.fromJson(Object? json, {bool? windows}) {
    if (json is! Map) return const CameraRecordingSettings();
    final path = json['directoryPath'];
    final format = json['format'];
    final mic = json['includeMicrophone'];
    return CameraRecordingSettings(
      directoryPath: path is String && CameraRecordingPlanner.isUsableDirectoryPath(path, windows: windows) ? path : null,
      format: CameraRecordingFormat.values.firstWhere((f) => f.name == format, orElse: () => CameraRecordingFormat.mp4),
      includeMicrophone: mic is bool ? mic : true,
    );
  }

  Map<String, Object?> toJson() => {
        if (directoryPath != null) 'directoryPath': directoryPath,
        'format': format.name,
        'includeMicrophone': includeMicrophone,
      };

  CameraRecordingSettings copyWith({String? directoryPath, CameraRecordingFormat? format, bool? includeMicrophone}) => CameraRecordingSettings(
        directoryPath: directoryPath ?? this.directoryPath,
        format: format ?? this.format,
        includeMicrophone: includeMicrophone ?? this.includeMicrophone,
      );

  @override
  bool operator ==(Object other) =>
      other is CameraRecordingSettings && other.directoryPath == directoryPath && other.format == format && other.includeMicrophone == includeMicrophone;
  @override
  int get hashCode => Object.hash(directoryPath, format, includeMicrophone);
}

abstract final class CameraRecordingPlanner {
  static const filePrefix = 'Conduit-Camera-';
  static const defaultFolderName = 'Conduit';
  static const maxSuffix = 999;

  /// `%USERPROFILE%\Videos\Conduit` on Windows, the XDG Videos folder (`~/Videos/Conduit`,
  /// localized through `user-dirs.dirs`) on Linux, `~/Movies/Conduit` on macOS.
  static String defaultDirectory({Map<String, String>? environment, bool? windows, bool? linux, String? userDirsText}) {
    final env = environment ?? Platform.environment;
    if (windows ?? Platform.isWindows) {
      final home = env['USERPROFILE'] ?? 'C:\\Users\\Public';
      return '$home\\Videos\\$defaultFolderName';
    }
    final home = env['HOME'] ?? '';
    if (linux ?? Platform.isLinux) {
      var dirs = userDirsText;
      if (dirs == null && environment == null) {
        final config = (env['XDG_CONFIG_HOME'] ?? '').startsWith('/') ? env['XDG_CONFIG_HOME']! : '$home/.config';
        try {
          dirs = File('$config/user-dirs.dirs').readAsStringSync();
        } on FileSystemException {
          dirs = null;
        }
      }
      final videos = HostOs.parseUserDirs(dirs ?? '', home)['VIDEOS'] ?? '$home/Videos';
      return '$videos/$defaultFolderName';
    }
    return '$home/Movies/$defaultFolderName';
  }

  /// The folder to record into: the chosen one if usable, else the default.
  static String directory(CameraRecordingSettings s, {Map<String, String>? environment, bool? windows, bool? linux}) {
    final p = s.directoryPath;
    if (p != null && isUsableDirectoryPath(p, windows: windows)) return p;
    return defaultDirectory(environment: environment, windows: windows, linux: linux);
  }

  static bool _isControl(int c) => c < 0x20 || (c >= 0x7F && c <= 0x9F);

  /// An absolute folder path scrcpy can record into: no control characters, no `.` / `..`
  /// components, at most 900 bytes (room for the file name within scrcpy's 1024-byte limit).
  static bool isUsableDirectoryPath(String path, {bool? windows}) {
    final win = windows ?? Platform.isWindows;
    if (utf8.encode(path).length > 900 || path.runes.any(_isControl)) return false;
    final List<String> components;
    if (win) {
      if (!RegExp(r'^[A-Za-z]:([\\/]|$)').hasMatch(path)) return false;
      components = path.substring(2).split(RegExp(r'[\\/]')).where((c) => c.isNotEmpty).toList();
      if (components.any((c) => RegExp(r'[<>:"|?*]').hasMatch(c))) return false;
    } else {
      if (!path.startsWith('/')) return false;
      components = path.split('/').where((c) => c.isNotEmpty).toList();
    }
    return !components.any((c) => c == '.' || c == '..');
  }

  /// Joins a folder and a file name with the platform separator.
  static String join(String directory, String name, {bool? windows}) {
    final sep = (windows ?? Platform.isWindows) ? '\\' : '/';
    return directory.endsWith(sep) || directory.endsWith('/') ? '$directory$name' : '$directory$sep$name';
  }

  static String _two(int v) => v.toString().padLeft(2, '0');

  /// `Conduit-Camera-2025-12-04-061530` in local time (Gregorian, locale-independent).
  static String baseName(DateTime date) =>
      '$filePrefix${date.year.toString().padLeft(4, '0')}-${_two(date.month)}-${_two(date.day)}-${_two(date.hour)}${_two(date.minute)}${_two(date.second)}';

  /// `Conduit-Camera-....mp4`, or `...-2.mp4`, `...-3.mp4` while `exists` reports the name as taken.
  /// Null only if every suffix up to `-999` is taken.
  static String? fileName(DateTime date, CameraRecordingFormat format, bool Function(String) exists) {
    final base = baseName(date);
    final first = '$base.${format.fileExtension}';
    if (!exists(first)) return first;
    for (var n = 2; n <= maxSuffix; n++) {
      final candidate = '$base-$n.${format.fileExtension}';
      if (!exists(candidate)) return candidate;
    }
    return null;
  }

  /// `MM:SS` for the live timer; `H:MM:SS` from one hour on. Negative or non-finite input is 0.
  static String formatElapsed(double seconds) {
    final total = seconds.isFinite ? (seconds < 0 ? 0 : seconds.floor()) : 0;
    final h = total ~/ 3600, m = (total % 3600) ~/ 60, s = total % 60;
    if (h > 0) return '$h:${_two(m)}:${_two(s)}';
    return '${_two(m)}:${_two(s)}';
  }

  /// Live size readout: `0.0 MB`, `12.4 MB`, then `1.25 GB` from 1 GiB on.
  static String formatLiveSize(int bytes) {
    final mb = bytes / 1048576;
    if (mb >= 1024) return '${(mb / 1024).toStringAsFixed(2)} GB';
    return '${mb.toStringAsFixed(1)} MB';
  }

  /// `1.2 MB`-style size for the last-recording strip.
  static String formatBytes(int bytes) {
    if (bytes < 1024) return '$bytes B';
    if (bytes < 1048576) return '${(bytes / 1024).toStringAsFixed(1)} KB';
    if (bytes < 1073741824) return '${(bytes / 1048576).toStringAsFixed(1)} MB';
    return '${(bytes / 1073741824).toStringAsFixed(2)} GB';
  }
}

/// Reads an MP4's duration from its `moov`/`mvhd` box, walking top-level box headers only. A file
/// without `moov` (scrcpy was killed before writing the index) has no duration: it may not play.
abstract final class Mp4Inspector {
  /// Seconds, or null when there is no readable `moov`/`mvhd`.
  static Future<double?> duration(File file) async {
    RandomAccessFile? raf;
    try {
      raf = await file.open();
      final length = await raf.length();
      var offset = 0;
      for (var guard = 0; guard < 4096 && offset + 8 <= length; guard++) {
        await raf.setPosition(offset);
        final header = await raf.read(16);
        if (header.length < 8) return null;
        final bd = ByteData.sublistView(Uint8List.fromList(header));
        var size = bd.getUint32(0);
        final type = String.fromCharCodes(header.sublist(4, 8));
        var headerLen = 8;
        if (size == 1) {
          if (header.length < 16) return null;
          size = bd.getUint64(8);
          headerLen = 16;
        } else if (size == 0) {
          size = length - offset;
        }
        if (size < headerLen) return null;
        if (type == 'moov') {
          final moovLen = size - headerLen;
          if (moovLen > 64 * 1024 * 1024) return null;
          await raf.setPosition(offset + headerLen);
          return parseMoov(await raf.read(moovLen));
        }
        offset += size;
      }
      return null;
    } on FileSystemException {
      return null;
    } finally {
      await raf?.close();
    }
  }

  /// The duration in a `moov` payload (its child boxes), from `mvhd` v0 or v1.
  static double? parseMoov(List<int> moov) {
    final data = Uint8List.fromList(moov);
    final bd = ByteData.sublistView(data);
    var off = 0;
    while (off + 8 <= data.length) {
      final size = bd.getUint32(off);
      final type = String.fromCharCodes(data.sublist(off + 4, off + 8));
      if (size < 8 || off + size > data.length) return null;
      if (type == 'mvhd') {
        final p = off + 8;
        if (p + 4 > data.length) return null;
        final version = data[p];
        int timescale, duration;
        if (version == 1) {
          if (p + 32 > off + size) return null;
          timescale = bd.getUint32(p + 20);
          duration = bd.getUint64(p + 24);
        } else {
          if (p + 20 > off + size) return null;
          timescale = bd.getUint32(p + 12);
          duration = bd.getUint32(p + 16);
        }
        if (timescale == 0 || duration == 0) return null;
        return duration / timescale;
      }
      off += size;
    }
    return null;
  }
}
