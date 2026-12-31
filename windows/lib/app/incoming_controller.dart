// Port of ScreenshotHandoffController.swift + the phone->PC half of HandoffController.swift:
// screenshot previews (Copy / Save to Desktop / Dismiss, optional auto-copy) and shares from the
// phone (links, text, clipboard, files saved to Downloads\Conduit). Content stays in memory until
// the user saves it; nothing is logged.

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';

import '../src/rust/api/files.dart' as rf;
import '../src/rust/api/incoming.dart' as inc;
import '../src/rust/api/pc_clipboard.dart' as pc;
import '../src/rust/api/types.dart';
import '../toasts/toast_process.dart';
import 'files_store.dart' show formatBytes;
import 'handoff_controller.dart' show sanitizeFileName, validatedLink;
import 'settings_store.dart';

const _riskyExtensions = {
  'app', 'command', 'sh', 'zsh', 'bash', 'tool', 'pkg', 'mpkg', 'dmg', 'scpt', 'scptd', 'workflow', 'action', 'jar', 'exe',
  'bat', 'cmd', 'com', 'msi', 'pif', 'terminal', 'webloc', 'url', 'inetloc', 'fileloc', 'py', 'pl', 'rb', 'js', 'vbs', 'ps1',
  'apk', 'lnk', 'scr', 'hta', 'wsf', 'reg', 'cpl', 'msc', 'appx', 'msix',
};

bool isRiskyToOpen(String name) {
  final dot = name.lastIndexOf('.');
  return dot >= 0 && _riskyExtensions.contains(name.substring(dot + 1).toLowerCase());
}

String? _userDir(String sub) {
  final home = Platform.isWindows ? Platform.environment['USERPROFILE'] : Platform.environment['HOME'];
  if (home == null || home.isEmpty) return null;
  return '$home${Platform.pathSeparator}$sub';
}

/// A not-yet-existing file in [dir]: "name", "name (2)", "name (3)"...
File? uniqueFile(String dir, String name) {
  final safe = sanitizeFileName(name);
  final dot = safe.lastIndexOf('.');
  final base = dot > 0 ? safe.substring(0, dot) : safe;
  final ext = dot > 0 ? safe.substring(dot) : '';
  for (var i = 1; i < 1000; i++) {
    final f = File('$dir${Platform.pathSeparator}${i == 1 ? safe : '$base ($i)$ext'}');
    if (!f.existsSync()) return f;
  }
  return null;
}

/// Opens a file or URL with the default app (argument arrays, never a shell string).
Future<void> openWithDefault(String target) async {
  if (Platform.isWindows) {
    await Process.run('explorer.exe', [target]);
  } else if (Platform.isMacOS) {
    await Process.run('open', [target]);
  }
}

Future<void> revealInFolder(String path) async {
  if (Platform.isWindows) {
    await Process.run('explorer.exe', ['/select,', path]);
  } else if (Platform.isMacOS) {
    await Process.run('open', ['-R', path]);
  }
}

/// Decodes PNG/JPEG bytes and puts the image on this PC's clipboard.
Future<bool> copyImageBytes(Uint8List encoded) async {
  try {
    final codec = await ui.instantiateImageCodec(encoded);
    final frame = await codec.getNextFrame();
    final img = frame.image;
    final data = await img.toByteData(format: ui.ImageByteFormat.rawStraightRgba);
    if (data == null) return false;
    await pc.pcClipSetImage(width: img.width, height: img.height, rgba: data.buffer.asUint8List());
    img.dispose();
    return true;
  } catch (_) {
    return false;
  }
}

class IncomingController extends ChangeNotifier {
  IncomingController(this.settings) {
    _lastEnabled = settings.screenshotHandoffEnabled;
    settings.addListener(() {
      final on = settings.screenshotHandoffEnabled;
      if (on != _lastEnabled) {
        _lastEnabled = on;
        applyEnabled();
      }
    });
  }

  late bool _lastEnabled;

  final SettingsStore settings;
  ToastProcess? toasts;
  bool connected = false;
  StreamSubscription<inc.Screenshot>? _shots;
  StreamSubscription<inc.IncomingShare>? _shares;
  int _seq = 0;

  void attach() {
    _shots?.cancel();
    _shares?.cancel();
    try {
      _shots = inc.watchScreenshots().listen(_onScreenshot);
      _shares = inc.watchShares().listen(_onShare);
    } on BridgeError {
      // No client yet.
    }
  }

  /// Applies the Screenshot Handoff preference on the phone when connected.
  Future<void> connectionChanged(bool active) async {
    connected = active;
    if (active) await applyEnabled();
  }

  Future<void> applyEnabled() async {
    if (!connected) return;
    try {
      await inc.setScreenshotHandoff(enabled: settings.screenshotHandoffEnabled);
    } on BridgeError {
      // Older phones: the toggle stays local.
    }
  }

  // --- Screenshots -------------------------------------------------------------------------

  Future<void> _onScreenshot(inc.Screenshot s) async {
    if (s.offline || !settings.screenshotHandoffEnabled) return;
    final t = toasts;
    if (t == null) return;
    final id = 'shot-${s.mediaId}-${_seq++}';
    t.showPanel(id, {
      'icon': 'screenshot',
      'title': s.name.isEmpty ? 'Screenshot' : s.name,
      'detail': '${s.width} × ${s.height}',
      'numericDetail': true,
      'imageB64': s.previewJpeg.isEmpty ? null : base64Encode(s.previewJpeg),
      'buttons': [
        {'id': 'copy', 'title': 'Copy', 'primary': true},
        {'id': 'save', 'title': 'Save to Desktop'},
        {'id': 'close', 'title': 'Dismiss'},
      ],
      'timeoutMs': 8000,
    }, (b) => _shotAction(id, s, b));
    if (settings.screenshotAutoCopyEnabled) await _copyShot(id, s);
  }

  Future<void> _shotAction(String id, inc.Screenshot s, String button) async {
    switch (button) {
      case 'copy':
        await _copyShot(id, s);
      case 'save':
        await _saveShot(id, s);
    }
  }

  Future<void> _copyShot(String id, inc.Screenshot s) async {
    final t = toasts!;
    if (!connected) return t.updatePanel(id, status: 'Phone not connected', timeoutMs: 4000);
    if (s.sizeBytes > BigInt.from(16 * 1024 * 1024)) return t.updatePanel(id, status: 'Image is too large to copy', timeoutMs: 4000);
    t.updatePanel(id, spec: {'busy': true}, status: 'Copying…');
    try {
      final bytes = await rf.readFile(path: s.vfsPath, maxBytes: 16 * 1024 * 1024);
      final ok = await copyImageBytes(Uint8List.fromList(bytes));
      t.updatePanel(id, spec: {'busy': false}, status: ok ? 'Copied' : 'Could not copy image', timeoutMs: 4000);
    } on BridgeError {
      t.updatePanel(id, spec: {'busy': false}, status: 'Could not copy image', timeoutMs: 4000);
    }
  }

  Future<void> _saveShot(String id, inc.Screenshot s) async {
    final t = toasts!;
    if (!connected) return t.updatePanel(id, status: 'Phone not connected', timeoutMs: 4000);
    final desktop = _userDir('Desktop');
    final f = desktop == null ? null : uniqueFile(desktop, s.name.isEmpty ? 'Screenshot.png' : s.name);
    if (f == null) return t.updatePanel(id, status: 'Desktop folder unavailable', timeoutMs: 4000);
    t.updatePanel(id, spec: {'busy': true}, status: 'Saving…');
    try {
      await rf.download(remotePath: s.vfsPath, localPath: f.path);
      t.updatePanel(id, spec: {'busy': false}, status: 'Saved to Desktop', timeoutMs: 4000);
    } on BridgeError {
      t.updatePanel(id, spec: {'busy': false}, status: 'Could not save image', timeoutMs: 4000);
    }
  }

  // --- Shares from the phone ----------------------------------------------------------------

  Future<void> _onShare(inc.IncomingShare s) async {
    final t = toasts;
    if (t == null || s.kind == inc.ShareKind.offline) return;
    final id = 'share-${s.shareId}-${_seq++}';
    switch (s.kind) {
      case inc.ShareKind.clipboard:
        if (s.text.isEmpty || utf8.encode(s.text).length > 64 * 1024) return;
        bool copied;
        try {
          await pc.pcClipSetText(text: s.text, concealed: false);
          copied = true;
        } on BridgeError {
          copied = false;
        }
        t.showPanel(id, {
          'icon': 'content_paste',
          'title': copied ? 'Phone clipboard copied' : 'Clipboard not copied',
          'detail': '${s.text.runes.length} characters',
          'buttons': const [],
          'timeoutMs': 6000,
        }, (_) {});
      case inc.ShareKind.url:
        final url = validatedLink(s.text);
        if (url == null) return;
        t.showPanel(id, {
          'icon': 'link',
          'title': 'Link from phone',
          'detail': url.host,
          'buttons': [
            {'id': 'open', 'title': 'Open', 'primary': true},
            {'id': 'copy', 'title': 'Copy'},
          ],
          'timeoutMs': 8000,
        }, (b) async {
          if (b == 'open') {
            await openWithDefault(url.toString());
            t.closePanel(id);
          } else if (b == 'copy') {
            await pc.pcClipSetText(text: url.toString(), concealed: false);
            t.updatePanel(id, status: 'Copied', timeoutMs: 6000);
          }
        });
      case inc.ShareKind.text:
        if (s.text.isEmpty || utf8.encode(s.text).length > 64 * 1024) return;
        final flat = s.text.replaceAll('\n', ' ');
        t.showPanel(id, {
          'icon': 'chat',
          'title': 'Text from phone',
          'detail': flat.length > 90 ? '${flat.substring(0, 90)}…' : flat,
          'buttons': [
            {'id': 'copy', 'title': 'Copy', 'primary': true},
          ],
          'timeoutMs': 8000,
        }, (b) async {
          if (b == 'copy') {
            await pc.pcClipSetText(text: s.text, concealed: false);
            t.updatePanel(id, status: 'Copied', timeoutMs: 6000);
          }
        });
      case inc.ShareKind.files:
        await _receiveFiles(id, s);
      case inc.ShareKind.offline:
        break;
    }
  }

  Future<void> _receiveFiles(String id, inc.IncomingShare s) async {
    final t = toasts!;
    final files = s.files;
    if (files.isEmpty || files.length > 32 || files.any((f) => f.sizeBytes > BigInt.from(4) * BigInt.from(1 << 30))) return;
    final names = [for (var i = 0; i < files.length; i++) sanitizeFileName(files[i].name, fallback: 'Shared File ${i + 1}')];
    final total = files.fold<int>(0, (a, f) => a + f.sizeBytes.toInt());
    final detail = files.length == 1 ? '${names[0]} · ${formatBytes(total)}' : '${files.length} files · ${formatBytes(total)}';
    final downloads = _userDir('Downloads');
    if (downloads == null) {
      t.showPanel(id, {'icon': 'error', 'title': "Can't receive files", 'detail': 'Downloads folder unavailable', 'buttons': const [], 'timeoutMs': 6000}, (_) {});
      return;
    }
    final root = Directory('$downloads${Platform.pathSeparator}Conduit');
    t.showPanel(id, {'icon': 'download', 'title': 'Receiving from phone', 'detail': detail, 'busy': true, 'buttons': const [], 'timeoutMs': 0}, (_) {});
    final saved = <String>[];
    String? failure;
    try {
      root.createSync(recursive: true);
      for (var i = 0; i < files.length; i++) {
        final f = uniqueFile(root.path, names[i]);
        if (f == null) {
          failure = 'No free file name in Downloads\\Conduit';
          break;
        }
        try {
          await inc.downloadShared(shareId: s.shareId, index: i, localPath: f.path, expectedSize: files[i].sizeBytes);
          saved.add(f.path);
        } on BridgeError catch (e) {
          failure = e.message;
          break;
        }
      }
    } on FileSystemException {
      failure = 'Downloads folder unavailable';
    } finally {
      try {
        await inc.releaseShared(shareId: s.shareId);
      } on BridgeError {
        // Best effort.
      }
    }
    if (saved.isEmpty) {
      t.updatePanel(id, spec: {'icon': 'error', 'title': "Couldn't receive from phone", 'detail': failure ?? 'Transfer failed', 'busy': false}, timeoutMs: 8000);
      return;
    }
    final canOpen = !names.any(isRiskyToOpen);
    t.showPanel(id, {
      'icon': 'download',
      'title': failure == null ? 'Saved to Downloads\\Conduit' : 'Partly saved to Downloads\\Conduit',
      'detail': detail,
      'buttons': [
        if (canOpen && saved.length == 1) {'id': 'open', 'title': 'Open', 'primary': true},
        {'id': 'reveal', 'title': Platform.isWindows ? 'Show in Explorer' : 'Reveal in Finder', 'primary': !(canOpen && saved.length == 1)},
      ],
      'timeoutMs': 8000,
    }, (b) async {
      if (b == 'open') {
        await openWithDefault(saved.first);
        t.closePanel(id);
      } else if (b == 'reveal') {
        await revealInFolder(saved.first);
        t.closePanel(id);
      }
    });
  }

  @override
  void dispose() {
    _shots?.cancel();
    _shares?.cancel();
    super.dispose();
  }
}
