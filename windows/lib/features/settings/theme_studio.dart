// Theme Studio: pick the colours (a Material You preset or one of the bundled terminal themes) and see them at
// once, in both looks side by side. The choice is AppSettings.appearance.themeId ('monet:<id>' or
// 'terminal:<name>'); nothing is written to disk from here. An unknown id falls back to Pixel Blue (paletteFor).

import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:material_ui/material_ui.dart' show TextField, InputDecoration, InputBorder;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../design/look.dart';
import '../../theme/palette.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/terminal_themes.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/controls.dart';
import '../../ui/pixel/surfaces.dart';
import '../../ui/pixel/tactile.dart';
import 'settings_widgets.dart';

enum StudioSource { monet, terminal }

enum _Shade { all, dark, light }

class ThemeStudio extends StatefulWidget {
  const ThemeStudio({super.key});

  @override
  State<ThemeStudio> createState() => _ThemeStudioState();
}

class _ThemeStudioState extends State<ThemeStudio> {
  late StudioSource source = (context.envRead.currentSettings.appearance.themeId ?? '').startsWith('terminal:') ? StudioSource.terminal : StudioSource.monet;

  @override
  void initState() {
    super.initState();
    if (BundledThemes.cached == null) BundledThemes.load().then((_) => mounted ? setState(() {}) : null, onError: (Object _) {});
  }

  void _pick(String themeId) => patchSettings(context, SettingsPatch(appearance: AppearanceSettingsPatch(themeId: themeId)));

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final p = context.palette;
    final a = env.currentSettings.appearance;
    final id = a.themeId ?? 'monet:pixel_blue';
    final terminal = id.startsWith('terminal:') ? BundledThemes.byName(id.substring(9)) : null;
    final preset = id.startsWith('monet:') ? MonetSeedPreset.byId(id.substring(6)) : null;
    final name = terminal?.name ?? (preset ?? MonetSeedPreset.pixelBlue).displayName;
    return PixelCard(
      radius: 28,
      padding: 22,
      child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        Row(children: [
          PixelCircularBadge('palette', size: 44, iconSize: 22, iconColor: p.primary),
          const SizedBox(width: 12),
          Expanded(
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Semantics(header: true, child: Text('Theme Studio', style: PixelType.titleLarge.copyWith(color: p.onSurface))),
              const SizedBox(height: 2),
              Text('Every change shows at once, in both looks.', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
            ]),
          ),
          Semantics(
            label: 'Current theme $name',
            excludeSemantics: true,
            child: PixelStatusChip(name, icon: 'circle', tone: ChipTone.positive),
          ),
        ]),
        const SizedBox(height: 20),
        LayoutBuilder(builder: (context, c) {
          final previews = [
            for (final (label, look) in [('Pixel', AppLook.pixel), ('Liquid Glass', AppLook.liquidGlass)])
              LookPreview(label: label, look: LookData(look: look, tint: a.glassTint, compact: a.compact)),
          ];
          if (c.maxWidth < 620) return Column(children: [previews[0], const SizedBox(height: 12), previews[1]]);
          return Row(crossAxisAlignment: CrossAxisAlignment.start, children: [Expanded(child: previews[0]), const SizedBox(width: 12), Expanded(child: previews[1])]);
        }),
        const SizedBox(height: 20),
        ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 420),
          child: PixelSegmentedButtons<StudioSource>(
            options: StudioSource.values,
            selected: source,
            trackColor: p.surfaceContainerLow,
            label: (s) => s == StudioSource.monet ? 'Material You' : 'Terminal themes',
            onSelect: (s) => setState(() => source = s),
          ),
        ),
        const SizedBox(height: 14),
        if (source == StudioSource.monet)
          Wrap(spacing: 14, runSpacing: 14, children: [
            for (final m in MonetSeedPreset.values) _MonetSwatch(preset: m, selected: m == preset && terminal == null, onTap: () => _pick('monet:${m.id}')),
          ])
        else
          _TerminalBrowser(selected: terminal?.name, onPick: (t) => _pick('terminal:${t.name}')),
        const SizedBox(height: 10),
        Text(
          source == StudioSource.monet
              ? 'Material You presets follow Light, Dark or System in Mode.'
              : 'Terminal themes bring their own light or dark background. Bundled from Ghostty (iTerm2-Color-Schemes, MIT).',
          style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant),
        ),
      ]),
    );
  }
}

/// The palette's roles on sample surfaces, drawn in [look] over its own backdrop.
class LookPreview extends StatelessWidget {
  const LookPreview({super.key, required this.label, required this.look});

  final String label;
  final LookData look;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Semantics(
      label: '$label preview',
      container: true,
      child: Look(
        data: look,
        child: Builder(builder: (context) {
          final glass = context.look.glass;
          return ClipRSuperellipse(
            borderRadius: BorderRadius.circular(22),
            child: LookBackdrop(
              child: Padding(
                padding: const EdgeInsets.all(14),
                child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
                  Row(children: [
                    Text(label, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
                    const Spacer(),
                    if (glass) Text('Glass ${(look.glassOpacity * 100).round()}%', style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
                  ]),
                  const SizedBox(height: 10),
                  Container(
                    padding: const EdgeInsets.all(14),
                    decoration: surfaceDecoration(context, base: p.surfaceContainerHigh, radius: 18),
                    child: Row(children: [
                      PixelIcon('smartphone', size: 22, color: p.primary),
                      const SizedBox(width: 10),
                      Expanded(
                        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                          Text('Pixel 9', style: PixelType.labelLarge.copyWith(color: p.onSurface)),
                          Text('Connected over USB · 82%', style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
                        ]),
                      ),
                      const PixelStatusChip('Live', tone: ChipTone.positive, padding: EdgeInsets.symmetric(horizontal: 10, vertical: 4)),
                    ]),
                  ),
                  const SizedBox(height: 8),
                  Container(
                    padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
                    decoration: surfaceDecoration(context, base: p.surfaceContainer, radius: 18),
                    child: Row(children: [
                      PixelIcon('notifications', size: 18, filled: true, color: p.onSurfaceVariant),
                      const SizedBox(width: 10),
                      Expanded(child: Text('Messages · 2 new', style: PixelType.labelMedium.copyWith(color: p.onSurface))),
                      Container(
                        padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 1),
                        decoration: ShapeDecoration(color: p.error, shape: const StadiumBorder()),
                        child: Text('2', style: PixelType.labelSmall.copyWith(color: p.surface)),
                      ),
                    ]),
                  ),
                  const SizedBox(height: 10),
                  Wrap(spacing: 6, runSpacing: 6, children: [
                    _RoleTile('Primary', p.primaryContainer, p.onPrimaryContainer),
                    _RoleTile('Secondary', p.secondaryContainer, p.onSecondaryContainer),
                    _RoleTile('Accent', p.primary, p.onPrimary),
                    _RoleTile('Error', p.errorContainer, p.onErrorContainer),
                  ]),
                  const SizedBox(height: 10),
                  const ExcludeSemantics(
                    child: Row(children: [
                      PixelPillButton('Mirror', icon: 'screen_share', role: PillRole.primary, height: 32, onPressed: _noop),
                      SizedBox(width: 6),
                      Flexible(child: PixelPillButton('Send', icon: 'send', height: 32, onPressed: _noop)),
                    ]),
                  ),
                ]),
              ),
            ),
          );
        }),
      ),
    );
  }
}

void _noop() {}

class _RoleTile extends StatelessWidget {
  const _RoleTile(this.name, this.fill, this.on);

  final String name;
  final Color fill;
  final Color on;

  @override
  Widget build(BuildContext context) => Container(
        width: 78,
        height: 40,
        padding: const EdgeInsets.symmetric(horizontal: 9),
        alignment: Alignment.centerLeft,
        decoration: surfaceDecoration(context, base: fill, radius: 12),
        child: Text(name, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelSmall.copyWith(color: on)),
      );
}

class _MonetSwatch extends StatelessWidget {
  const _MonetSwatch({required this.preset, required this.selected, required this.onTap});

  final MonetSeedPreset preset;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return PixelTactile(
      onTap: onTap,
      semanticLabel: '${preset.displayName}${selected ? ', selected' : ''}',
      focusShape: FocusShape.circle,
      builder: (context, hovered, _) => SizedBox(
        width: 72,
        child: Column(children: [
          Container(
            width: 56,
            height: 56,
            padding: const EdgeInsets.all(3),
            decoration: BoxDecoration(shape: BoxShape.circle, border: Border.all(color: selected ? p.primary : (hovered ? p.outline : const Color(0x00000000)), width: 2)),
            child: ClipOval(
              child: Column(children: [
                for (final row in [preset.swatch.sublist(0, 2), preset.swatch.sublist(2)])
                  Expanded(child: Row(crossAxisAlignment: CrossAxisAlignment.stretch, children: [for (final c in row) Expanded(child: ColoredBox(color: Color(c)))])),
              ]),
            ),
          ),
          const SizedBox(height: 6),
          Text(preset.displayName, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelSmall.copyWith(color: selected ? p.primary : p.onSurfaceVariant)),
        ]),
      ),
    );
  }
}

class _TerminalBrowser extends StatefulWidget {
  const _TerminalBrowser({required this.selected, required this.onPick});

  final String? selected;
  final ValueChanged<TerminalTheme> onPick;

  @override
  State<_TerminalBrowser> createState() => _TerminalBrowserState();
}

class _TerminalBrowserState extends State<_TerminalBrowser> {
  final _search = TextEditingController();
  _Shade _shade = _Shade.all;
  ScrollController? _scroll;

  @override
  void dispose() {
    _search.dispose();
    _scroll?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final all = BundledThemes.cached ?? const <TerminalTheme>[];
    final q = _search.text.trim().toLowerCase();
    final themes = [
      for (final t in all)
        if ((_shade == _Shade.all || (_shade == _Shade.dark) == t.isDark) && (q.isEmpty || t.name.toLowerCase().contains(q))) t,
    ];
    if (_scroll == null && all.isNotEmpty) {
      final i = themes.indexWhere((t) => t.name == widget.selected);
      _scroll = ScrollController(initialScrollOffset: i < 0 ? 0 : (i * 46.0 - 120).clamp(0, double.infinity));
    }
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      Row(children: [
        Expanded(
          child: Container(
            height: 38,
            padding: const EdgeInsets.symmetric(horizontal: 14),
            decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: const StadiumBorder()),
            child: Row(children: [
              PixelIcon('search', size: 17, color: p.onSurfaceVariant),
              const SizedBox(width: 8),
              Expanded(
                child: TextField(
                  controller: _search,
                  style: PixelType.bodyMedium.copyWith(color: p.onSurface),
                  cursorColor: p.primary,
                  decoration: InputDecoration(
                    isCollapsed: true,
                    border: InputBorder.none,
                    hintText: 'Search ${all.length} themes',
                    hintStyle: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant),
                  ),
                  onChanged: (_) => setState(() {}),
                ),
              ),
            ]),
          ),
        ),
        for (final (s, label, icon) in [(_Shade.all, 'All', null), (_Shade.dark, 'Dark', 'dark_mode'), (_Shade.light, 'Light', 'light_mode')]) ...[
          const SizedBox(width: 6),
          PixelFilterChip(label, icon: icon, selected: _shade == s, onTap: () => setState(() => _shade = s)),
        ],
      ]),
      const SizedBox(height: 10),
      if (all.isEmpty)
        SizedBox(height: 96, child: Center(child: Text('Loading themes…', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant))))
      else if (themes.isEmpty)
        SizedBox(height: 96, child: Center(child: Text('No themes match “${_search.text}”.', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant))))
      else
        Container(
          height: 300,
          decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: squircle(20)),
          child: ListView.builder(
            controller: _scroll,
            padding: const EdgeInsets.all(6),
            itemCount: themes.length,
            itemExtent: 46,
            itemBuilder: (context, i) => _ThemeRow(theme: themes[i], selected: themes[i].name == widget.selected, onTap: () => widget.onPick(themes[i])),
          ),
        ),
    ]);
  }
}

class _ThemeRow extends StatelessWidget {
  const _ThemeRow({required this.theme, required this.selected, required this.onTap});

  final TerminalTheme theme;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final t = theme;
    return Padding(
      padding: const EdgeInsets.only(bottom: 2),
      child: PixelTactile(
        onTap: onTap,
        semanticLabel: '${t.name}, ${t.isDark ? 'dark' : 'light'}${selected ? ', selected' : ''}',
        pressedScale: 1,
        focusShape: FocusShape.rounded,
        focusRadius: 14,
        builder: (context, hovered, _) => Container(
          padding: const EdgeInsets.symmetric(horizontal: 10),
          decoration: ShapeDecoration(color: selected ? p.secondaryContainer : (hovered ? p.surfaceContainerHigh : const Color(0x00000000)), shape: squircle(14)),
          child: Row(children: [
            Container(
              width: 58,
              height: 26,
              padding: const EdgeInsets.symmetric(horizontal: 5),
              decoration: ShapeDecoration(color: t.background.color, shape: squircle(8)),
              child: Row(mainAxisAlignment: MainAxisAlignment.spaceBetween, children: [
                for (final i in [1, 2, 4, 5]) Container(width: 9, height: 9, decoration: BoxDecoration(shape: BoxShape.circle, color: t.ansi[i].color)),
              ]),
            ),
            const SizedBox(width: 12),
            Expanded(child: Text(t.name, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelLarge.copyWith(color: selected ? p.onSecondaryContainer : p.onSurface))),
            Text(t.isDark ? 'Dark' : 'Light', style: PixelType.labelSmall.copyWith(color: selected ? p.onSecondaryContainer : p.onSurfaceVariant)),
            if (selected) ...[const SizedBox(width: 8), PixelIcon('check', size: 16, color: p.onSecondaryContainer)],
          ]),
        ),
      ),
    );
  }
}
