// Port of PixelTypography.swift. All styles are Plus Jakarta Sans (variable `wght`); letter spacing
// and line height are left at the font defaults, as on the Mac.


import 'package:flutter/painting.dart';

TextStyle _jakarta(double size, int weight) => TextStyle(
      fontFamily: 'PlusJakartaSans',
      fontSize: size,
      fontWeight: FontWeight.values[(weight ~/ 100 - 1).clamp(0, 8)],
      fontVariations: [FontVariation('wght', weight.toDouble())],
      leadingDistribution: TextLeadingDistribution.even,
    );

abstract final class PixelType {
  static final displaySmall = _jakarta(34, 600);
  static final headlineMedium = _jakarta(24, 600);
  static final titleLarge = _jakarta(20, 600);
  static final titleMedium = _jakarta(16, 600);
  static final labelLarge = _jakarta(14, 600);
  static final bodyMedium = _jakarta(14, 400);
  static final labelMedium = _jakarta(12, 500);
  static final labelSmall = _jakarta(11, 500);

  /// The Mac uses SF Pro Rounded with tabular digits (not bundled); Plus Jakarta Sans with tabular
  /// figures is the closest shipped match.
  static TextStyle numeric(double size, {int weight = 500}) =>
      _jakarta(size, weight).copyWith(fontFeatures: const [FontFeature.tabularFigures()]);
}
