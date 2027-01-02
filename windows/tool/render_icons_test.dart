// One-off generator (run: flutter test tool/render_icons_test.dart): renders the app and tray
// icons from the bundled Material Symbols font in Pixel Blue, writes PNGs and a multi-size ICO.

import 'dart:io';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/painting.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

const _bg = Color(0xFFA8C7FA); // primaryContainer
const _fg = Color(0xFF062E6F); // onPrimaryContainer
const _hub = 0xe9f4;

Future<Uint8List> _render(int size, {required bool filled}) async {
  final recorder = ui.PictureRecorder();
  final canvas = Canvas(recorder);
  final s = size.toDouble();
  final r = RRect.fromRectAndRadius(Rect.fromLTWH(0, 0, s, s), Radius.circular(s * 0.28));
  canvas.drawRRect(r, Paint()..color = _bg);
  final pb = ui.ParagraphBuilder(ui.ParagraphStyle(textAlign: TextAlign.center))
    ..pushStyle(ui.TextStyle(
      color: _fg,
      fontFamily: 'MaterialSymbolsRounded',
      fontSize: s * 0.72,
      fontVariations: [ui.FontVariation('FILL', filled ? 1 : 0), ui.FontVariation('wght', 500), ui.FontVariation('opsz', 48)],
    ))
    ..addText(String.fromCharCode(_hub));
  final p = pb.build()..layout(ui.ParagraphConstraints(width: s));
  canvas.drawParagraph(p, Offset(0, (s - p.height) / 2));
  final img = await recorder.endRecording().toImage(size, size);
  final data = await img.toByteData(format: ui.ImageByteFormat.png);
  return data!.buffer.asUint8List();
}

/// ICO with embedded PNG images (Vista+).
Uint8List _ico(List<(int, Uint8List)> images) {
  final header = BytesBuilder()
    ..add([0, 0, 1, 0, images.length & 0xFF, images.length >> 8]);
  var offset = 6 + 16 * images.length;
  final dir = BytesBuilder();
  for (final (size, png) in images) {
    final b = ByteData(16)
      ..setUint8(0, size >= 256 ? 0 : size)
      ..setUint8(1, size >= 256 ? 0 : size)
      ..setUint16(4, 1, Endian.little)
      ..setUint16(6, 32, Endian.little)
      ..setUint32(8, png.length, Endian.little)
      ..setUint32(12, offset, Endian.little);
    dir.add(b.buffer.asUint8List());
    offset += png.length;
  }
  final out = BytesBuilder()
    ..add(header.toBytes())
    ..add(dir.toBytes());
  for (final (_, png) in images) {
    out.add(png);
  }
  return out.toBytes();
}

void main() {
  testWidgets('render icons', (tester) async {
    await tester.runAsync(() async {
      final font = FontLoader('MaterialSymbolsRounded')..addFont(rootBundle.load('assets/fonts/MaterialSymbolsRounded.ttf'));
      await font.load();
      final sizes = [16, 20, 24, 32, 48, 64, 256];
      final app = [for (final s in sizes) (s, await _render(s, filled: true))];
      File('windows/runner/resources/app_icon.ico').writeAsBytesSync(_ico(app));
      final trayOn = [for (final s in [16, 20, 24, 32, 48]) (s, await _render(s, filled: true))];
      final trayOff = [for (final s in [16, 20, 24, 32, 48]) (s, await _render(s, filled: false))];
      File('assets/tray/tray_connected.ico').writeAsBytesSync(_ico(trayOn));
      File('assets/tray/tray_disconnected.ico').writeAsBytesSync(_ico(trayOff));
      File('assets/tray/tray_connected.png').writeAsBytesSync(await _render(44, filled: true));
      File('assets/tray/tray_disconnected.png').writeAsBytesSync(await _render(44, filled: false));
      File('assets/tray/app_icon_1024.png').writeAsBytesSync(await _render(1024, filled: true));
    });
  });
}
