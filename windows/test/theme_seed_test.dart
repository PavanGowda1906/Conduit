import 'dart:typed_data';

import 'package:conduit_windows/app/theme_store.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('seed extraction matches the Mac MonetSeedExtractor', () {
    final px = <int>[];
    for (var i = 0; i < 256; i++) {
      px.addAll([(i * 37) % 256, (i * 91 + 40) % 256, (i * 13 + 120) % 256, 255]);
    }
    final s = seedFromRgba(Uint8List.fromList(px))!;
    // Printed by the Mac app's Swift MonetSeedExtractor for the same pixels.
    expect(s.hue, closeTo(0.813478723, 1e-8));
    expect(s.saturation, closeTo(0.432268408, 1e-8));
  });

  test('grey image has no seed', () {
    expect(seedFromRgba(Uint8List.fromList(List.filled(16 * 16 * 4, 128))), isNull);
  });
}
