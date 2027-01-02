// Port of AppCatalogStore.swift: installed apps + icons with a per-device on-disk PNG cache.

import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

import '../src/rust/api/apps.dart' as ra;
import '../src/rust/api/prefs.dart' as prefs;
import '../src/rust/api/types.dart';

final _packageRe = RegExp(r'^[A-Za-z][A-Za-z0-9_]*(\.[A-Za-z][A-Za-z0-9_]*)+$');

bool isValidPackage(String p) => p.length <= 255 && _packageRe.hasMatch(p);

class AppCatalog extends ChangeNotifier {
  List<ra.PhoneApp> apps = const [];
  final Map<String, ImageProvider> icons = {};
  bool isLoading = false;
  bool includesSystemApps = false;
  String? lastError;
  int _generation = 0;

  static String sanitizedDevice(String? raw) {
    final s = (raw ?? '').replaceAll(RegExp(r'[^A-Za-z0-9._-]'), '');
    final trimmed = s.replaceAll(RegExp(r'^\.+|\.+$'), '');
    final cut = trimmed.length > 64 ? trimmed.substring(0, 64) : trimmed;
    return cut.isEmpty ? 'device' : cut;
  }

  Directory? _cacheDir(String? device) {
    final base = prefs.appDataDir();
    if (base.isEmpty) return null;
    return Directory('$base${Platform.pathSeparator}AppIcons${Platform.pathSeparator}${sanitizedDevice(device)}');
  }

  static bool _isPng(Uint8List b) =>
      b.length >= 8 && b[0] == 0x89 && b[1] == 0x50 && b[2] == 0x4E && b[3] == 0x47 && b.length <= 128 * 1024;

  Future<void> refresh({String? device, bool includeSystem = true}) async {
    final gen = ++_generation;
    isLoading = true;
    lastError = null;
    notifyListeners();
    try {
      final list = await ra.listApps(includeSystem: includeSystem);
      if (gen != _generation) return;
      list.sort((a, b) => a.label.toLowerCase().compareTo(b.label.toLowerCase()));
      apps = list;
      includesSystemApps = includeSystem;
      notifyListeners();
      await _loadIcons(list, _cacheDir(device), gen);
    } on BridgeError catch (e) {
      if (gen != _generation) return;
      lastError = e.kind == ErrorKind.remote && e.status == 404 ? 'Update the Conduit app on the phone' : e.message;
    } finally {
      if (gen == _generation) {
        isLoading = false;
        notifyListeners();
      }
    }
  }

  Future<void> _loadIcons(List<ra.PhoneApp> list, Directory? dir, int gen) async {
    final missing = <ra.PhoneApp>[];
    for (final a in list) {
      if (icons.containsKey(a.package) || !isValidPackage(a.package)) continue;
      final f = dir == null ? null : File('${dir.path}${Platform.pathSeparator}${a.package}.png');
      if (f != null && f.existsSync()) {
        final mtime = f.lastModifiedSync().millisecondsSinceEpoch;
        final bytes = f.readAsBytesSync();
        if ((mtime - a.lastUpdateMs).abs() <= 1000 && _isPng(bytes)) {
          icons[a.package] = MemoryImage(bytes);
          continue;
        }
      }
      missing.add(a);
    }
    if (icons.isNotEmpty) notifyListeners();
    if (dir != null && !dir.existsSync()) dir.createSync(recursive: true);
    for (var i = 0; i < missing.length; i += 24) {
      if (gen != _generation) return;
      final batch = missing.sublist(i, i + 24 > missing.length ? missing.length : i + 24);
      List<ra.AppIcon> got;
      try {
        got = await ra.fetchAppIcons(packages: batch.map((a) => a.package).toList());
      } on BridgeError {
        return;
      }
      for (final icon in got) {
        final bytes = Uint8List.fromList(icon.png);
        if (!_isPng(bytes) || !isValidPackage(icon.package)) continue;
        icons[icon.package] = MemoryImage(bytes);
        if (dir != null) {
          try {
            final f = File('${dir.path}${Platform.pathSeparator}${icon.package}.png')..writeAsBytesSync(bytes);
            final app = batch.firstWhere((a) => a.package == icon.package);
            f.setLastModifiedSync(DateTime.fromMillisecondsSinceEpoch(app.lastUpdateMs));
          } catch (_) {
            // Cache is best effort.
          }
        }
      }
      notifyListeners();
    }
  }
}
