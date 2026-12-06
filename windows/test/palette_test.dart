import 'package:conduit_windows/theme/palette.dart';
import 'package:flutter/painting.dart';
import 'package:flutter_test/flutter_test.dart';

/// Expected values from docs/mac-design-spec.md (computed from the Mac app's formulas).
void main() {
  int dist(String hex, Color c) {
    final v = int.parse(hex.substring(1), radix: 16);
    final r = (v >> 16) & 0xFF, g = (v >> 8) & 0xFF, b = v & 0xFF;
    int ch(double x) => (x * 255).round();
    return [(r - ch(c.r)).abs(), (g - ch(c.g)).abs(), (b - ch(c.b)).abs()].reduce((a, b) => a > b ? a : b);
  }

  test('Pixel Blue dark is the hard-coded table', () {
    final p = PixelPalette.pixelBlueDark;
    expect(hexOf(p.surface), '#111318');
    expect(hexOf(p.primaryContainer), '#A8C7FA');
    expect(hexOf(p.onPrimaryContainer), '#062E6F');
    expect(hexOf(p.outlineVariant), '#43474F');
  });

  test('derived presets match the Mac values within 1 per channel', () {
    final cases = <(MonetSeedPreset, bool, List<String>)>[
      (MonetSeedPreset.sage, true, ['#161816', '#1E201D', '#222522', '#292C29', '#333733', '#D8FCD6', '#254723', '#B4F5B0', '#285226', '#E2E8E2', '#C0C7C0', '#8F948F', '#4C4F4B']),
      (MonetSeedPreset.terracotta, false, ['#F9F2EE', '#F1E9E5', '#EBE3DE', '#E4DBD6', '#DDD3CD', '#945D3B', '#FFFFFF', '#F5D8C6', '#3D2414', '#21201F', '#524E4C', '#7D7977', '#C7C0BC']),
      (MonetSeedPreset.monochrome, true, ['#181818', '#202020', '#252525', '#2C2C2C', '#373737', '#F7F9FC', '#454647', '#F0F2F5', '#4E5052', '#E8E8E8', '#C6C7C7', '#949494', '#4F4F4F']),
    ];
    for (final (preset, dark, hexes) in cases) {
      final p = PixelPalette.forPreset(preset, isDark: dark);
      final roles = [p.surface, p.surfaceContainerLow, p.surfaceContainer, p.surfaceContainerHigh, p.surfaceContainerHighest, p.primary, p.onPrimary, p.primaryContainer, p.onPrimaryContainer, p.onSurface, p.onSurfaceVariant, p.outline, p.outlineVariant];
      for (var i = 0; i < roles.length; i++) {
        expect(dist(hexes[i], roles[i]) <= 1, isTrue, reason: '${preset.id} dark=$dark role#$i ${hexOf(roles[i])} vs ${hexes[i]}');
      }
    }
  });

  test('Pixel Blue light surface', () {
    expect(dist('#F1F4F9', PixelPalette.pixelBlueLight.surface) <= 1, isTrue);
    expect(dist('#4F6A94', PixelPalette.pixelBlueLight.primary) <= 1, isTrue);
  });
}
