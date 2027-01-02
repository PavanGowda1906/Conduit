// Settings > Wallpaper & Style: the look (Pixel or Liquid Glass, Clear to Tinted), light or dark, the colour
// preset, reduce motion, compact. Every change goes through updateSettings and shows at once.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../../bridge/conduit_api.dart';
import '../../../core/conduit_env.dart';
import '../../../design/look.dart';
import '../../../theme/palette.dart';
import '../../../theme/pixel_theme.dart';
import '../../../theme/typography.dart';
import '../../../ui/pixel/tactile.dart';
import '../settings_widgets.dart';
import '../theme_studio.dart';

class AppearanceSection extends StatelessWidget {
  const AppearanceSection({super.key});

  static String lookLabel(AppLook l) => switch (l) {
        AppLook.pixel => 'Pixel',
        AppLook.liquidGlass => 'Liquid Glass',
      };

  static String modeLabel(ColorMode m) => switch (m) {
        ColorMode.system => 'System',
        ColorMode.light => 'Light',
        ColorMode.dark => 'Dark',
      };

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final a = env.currentSettings.appearance;
    final reduced = context.look.reduceTransparency;
    void patch(AppearanceSettingsPatch p) => patchSettings(context, SettingsPatch(appearance: p));
    final selectedPreset = (a.themeId ?? 'monet:pixel_blue').startsWith('monet:') ? MonetSeedPreset.byId((a.themeId ?? 'monet:pixel_blue').substring(6)) : null;
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      SettingsGroup(title: 'Look', rows: [
        SettingsChoiceRow<AppLook>(
          title: 'Look',
          subtitle: 'Changes cards, the pill, buttons and panels only. Colours, text and order stay the same.',
          options: AppLook.values,
          selected: a.look,
          label: lookLabel,
          onSelect: (l) => patch(AppearanceSettingsPatch(look: l)),
        ),
        if (a.look == AppLook.liquidGlass)
          SettingsSliderRow(
            title: 'Glass',
            subtitle: reduced ? 'Windows transparency effects are off, so Conduit shows the Pixel surfaces.' : 'From Clear to Tinted.',
            value: a.glassTint,
            min: 0,
            max: 1,
            onChanged: (v) => patch(AppearanceSettingsPatch(glassTint: v)),
            valueLabel: (v) => v < 0.34 ? 'Clear' : (v > 0.66 ? 'Tinted' : 'Balanced'),
          ),
      ]),
      const SizedBox(height: 16),
      SettingsGroup(title: 'Colours', rows: [
        SettingsChoiceRow<ColorMode>(
          title: 'Mode',
          options: ColorMode.values,
          selected: a.colorMode,
          label: modeLabel,
          onSelect: (m) => patch(AppearanceSettingsPatch(colorMode: m)),
        ),
        Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text('Colour', style: PixelType.labelLarge.copyWith(color: context.palette.onSurface)),
          const SizedBox(height: 10),
          Wrap(spacing: 12, runSpacing: 12, children: [
            for (final preset in MonetSeedPreset.values)
              _PresetSwatch(preset: preset, selected: preset == selectedPreset, onTap: () => patch(AppearanceSettingsPatch(themeId: 'monet:${preset.id}'))),
          ]),
        ]),
      ]),
      const SizedBox(height: 16),
      // Monet presets and the bundled terminal themes with a live preview in both looks.
      const ThemeStudio(),
      const SizedBox(height: 16),
      SettingsGroup(title: 'Comfort', rows: [
        SettingsSwitchRow(
          title: 'Reduce motion',
          subtitle: 'Fades instead of slides and springs.',
          value: a.reduceMotion,
          onChanged: (v) => patch(AppearanceSettingsPatch(reduceMotion: v)),
        ),
        SettingsSwitchRow(
          title: 'Compact',
          subtitle: 'Tighter spacing for small windows.',
          value: a.compact,
          onChanged: (v) => patch(AppearanceSettingsPatch(compact: v)),
        ),
      ]),
    ]);
  }
}

class _PresetSwatch extends StatelessWidget {
  const _PresetSwatch({required this.preset, required this.selected, required this.onTap});

  final MonetSeedPreset preset;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return PixelTactile(
      onTap: onTap,
      semanticLabel: '${preset.displayName}${selected ? ', selected' : ''}',
      builder: (context, hovered, _) => Column(children: [
        Container(
          width: 52,
          height: 52,
          padding: const EdgeInsets.all(3),
          decoration: BoxDecoration(shape: BoxShape.circle, border: Border.all(color: selected ? p.primary : (hovered ? p.outline : const Color(0x00000000)), width: 2)),
          child: ClipOval(
            child: GridView.count(
              crossAxisCount: 2,
              physics: const NeverScrollableScrollPhysics(),
              children: [for (final c in preset.swatch) ColoredBox(color: Color(c))],
            ),
          ),
        ),
        const SizedBox(height: 6),
        Text(preset.displayName, style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
      ]),
    );
  }
}
