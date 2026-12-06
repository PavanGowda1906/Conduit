// Port of PixelIcon.swift: Material Symbols Rounded glyphs with the same axis mapping.

import 'package:flutter/widgets.dart';

import 'pixel_icon_codepoints.dart';

/// `regular` 400, `medium` 450, `semibold` 500, `bold` 600, `light` 300 (PixelIcon.swift).
enum IconWeight {
  light(300),
  regular(400),
  medium(450),
  semibold(500),
  bold(600);

  const IconWeight(this.value);
  final double value;
}

IconData? pixelIconData(String name) => pixelIcons[name];

class PixelIcon extends StatelessWidget {
  const PixelIcon(this.name, {super.key, this.size = 20, this.filled = false, this.weight = IconWeight.regular, this.color});

  final String name;
  final double size;
  final bool filled;
  final IconWeight weight;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    final data = pixelIconData(name);
    if (data == null) {
      // Unmapped names (download_done, wireless) draw a placeholder circle like the Mac fallback.
      return SizedBox(
        width: size,
        height: size,
        child: Center(
          child: Container(
            width: size * 0.5,
            height: size * 0.5,
            decoration: BoxDecoration(shape: BoxShape.circle, border: Border.all(color: color ?? const Color(0xFF888888), width: 1.5)),
          ),
        ),
      );
    }
    return Icon(
      data,
      size: size,
      color: color,
      fill: filled ? 1 : 0,
      weight: weight.value,
      opticalSize: size.clamp(20, 48).toDouble(),
      grade: 0,
    );
  }
}
