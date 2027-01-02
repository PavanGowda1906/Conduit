// Port of UI/ThemeStudioCard.swift: Settings › Wallpaper & Style — dynamic color source (Off /
// Wallpaper / Phone / Now Playing), the static or fallback theme (Material You seeds, 819 bundled
// terminal themes, user theme files), the accent hue for terminal themes, and Appearance.

import 'package:file_selector/file_selector.dart';
import 'package:flutter/widgets.dart';
import 'package:material_ui/material_ui.dart' show TextField, InputDecoration, InputBorder;

import '../../../app/env.dart';
import '../../../app/theme_resolver.dart';
import '../../../app/theme_store.dart';
import '../../../app/user_theme_library.dart';
import '../../../theme/motion.dart';
import '../../../theme/palette.dart';
import '../../../theme/pixel_icon.dart';
import '../../../theme/pixel_theme.dart';
import '../../../theme/terminal_themes.dart';
import '../../../theme/theme_parser.dart';
import '../../../theme/typography.dart';
import '../../pixel/buttons.dart';
import '../../pixel/controls.dart';
import '../../pixel/surfaces.dart';
import '../../pixel/tactile.dart';

enum _Tab { material, terminal, mine }

class ThemeStudioCard extends StatefulWidget {
  const ThemeStudioCard({super.key});

  @override
  State<ThemeStudioCard> createState() => _ThemeStudioCardState();
}

class _ThemeStudioCardState extends State<ThemeStudioCard> {
  late _Tab _tab;
  String? _importError;

  @override
  void initState() {
    super.initState();
    final id = AppEnv.read(context).settings.staticTheme;
    _tab = id.startsWith('terminal:') ? _Tab.terminal : (id.startsWith('custom:') ? _Tab.mine : _Tab.material);
  }

  @override
  Widget build(BuildContext context) {
    final theme = AppEnv.of(context).theme;
    return ListenableBuilder(
      listenable: Listenable.merge([theme, UserThemeLibrary.instance]),
      builder: (context, _) {
        final s = AppEnv.of(context).settings;
        final terminal = selectedTerminalTheme(s);
        final terminalStyle = s.staticTheme.startsWith('terminal:') || s.staticTheme.startsWith('custom:');
        return PixelCard(
          radius: 28,
          padding: 22,
          child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
            _header(context),
            const SizedBox(height: 22),
            _dynamicSection(context, theme),
            const SizedBox(height: 22),
            _themeSection(context, theme),
            if (terminalStyle && terminal != null) ...[
              const SizedBox(height: 22),
              _accentSection(context, terminal),
            ],
            const SizedBox(height: 22),
            _appearanceSection(context, theme),
          ]),
        );
      },
    );
  }

  Widget _label(BuildContext context, String t) => Text(t, style: PixelType.labelSmall.copyWith(color: context.palette.onSurfaceVariant));

  Widget _header(BuildContext context) {
    final p = context.palette;
    return Row(children: [
      Container(
        width: 44,
        height: 44,
        decoration: BoxDecoration(shape: BoxShape.circle, color: p.surfaceContainerLow),
        child: Center(child: PixelIcon('palette', size: 22, filled: true, color: p.primaryContainer)),
      ),
      const SizedBox(width: 12),
      Expanded(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text('Wallpaper & Style', style: PixelType.titleLarge.copyWith(color: p.onSurface)),
          const SizedBox(height: 2),
          Text('Dynamic color, terminal themes and your own rice', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
        ]),
      ),
      Container(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
        decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: const StadiumBorder()),
        child: Row(mainAxisSize: MainAxisSize.min, children: [
          Container(width: 8, height: 8, decoration: BoxDecoration(shape: BoxShape.circle, color: p.primaryContainer)),
          const SizedBox(width: 6),
          Text('Accent ${p.seedHex}', style: PixelType.numeric(11, weight: 600).copyWith(color: p.primary)),
        ]),
      ),
    ]);
  }

  Widget _dynamicSection(BuildContext context, ThemeStore theme) {
    final p = context.palette;
    final s = AppEnv.of(context).settings;
    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      _label(context, 'DYNAMIC COLOR'),
      const SizedBox(height: 10),
      ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 520),
        child: PixelSegmentedButtons<DynamicThemeSource>(
          options: DynamicThemeSource.values,
          selected: theme.source,
          label: (v) => v.displayName,
          trackColor: p.surfaceContainerLow,
          onSelect: (v) => s.dynamicSource = v.id,
        ),
      ),
      const SizedBox(height: 10),
      Row(children: [
        PixelIcon(theme.source.icon, size: 16, filled: theme.isDynamicActive, color: theme.isDynamicActive ? p.primary : p.onSurfaceVariant),
        const SizedBox(width: 8),
        Expanded(
          child: AnimatedSwitcher(
            duration: PixelMotion.defaultEffects.duration,
            child: Text(theme.statusLine, key: ValueKey(theme.statusLine), style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
          ),
        ),
        if (theme.source == DynamicThemeSource.wallpaper)
          PixelPillButton('Re-read', icon: 'refresh', role: PillRole.surface, height: 30, tooltip: 'Read the current desktop picture again', onPressed: () => theme.refreshWallpaper(force: true)),
      ]),
    ]);
  }

  Widget _themeSection(BuildContext context, ThemeStore theme) {
    final p = context.palette;
    final s = AppEnv.of(context).settings;
    final source = theme.source;
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      Row(crossAxisAlignment: CrossAxisAlignment.baseline, textBaseline: TextBaseline.alphabetic, children: [
        Expanded(child: _label(context, source == DynamicThemeSource.off ? 'THEME' : 'FALLBACK THEME')),
        Flexible(child: Text(theme.staticThemeDisplayName, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelMedium.copyWith(color: p.primary))),
      ]),
      if (source != DynamicThemeSource.off) ...[
        const SizedBox(height: 12),
        Text("Shown whenever ${source.displayName.toLowerCase()} colors aren't available.", style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
      ],
      const SizedBox(height: 12),
      Align(
        alignment: AlignmentDirectional.centerStart,
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 520),
          child: PixelSegmentedButtons<_Tab>(
            options: _Tab.values,
            selected: _tab,
            trackColor: p.surfaceContainerLow,
            label: (t) => switch (t) { _Tab.material => 'Material You', _Tab.terminal => 'Terminal Themes', _Tab.mine => 'My Themes' },
            onSelect: (t) => setState(() => _tab = t),
          ),
        ),
      ),
      const SizedBox(height: 12),
      AnimatedSwitcher(
        duration: PixelMotion.defaultEffects.duration,
        child: switch (_tab) {
          _Tab.material => Wrap(key: const ValueKey('m'), spacing: 14, runSpacing: 14, children: [
              for (final preset in MonetSeedPreset.values)
                _Swatch(preset: preset, selected: s.staticTheme == 'monet:${preset.id}', onTap: () => s.staticTheme = 'monet:${preset.id}'),
            ]),
          _Tab.terminal => const _TerminalThemeBrowser(key: ValueKey('t')),
          _Tab.mine => _UserThemesPanel(
              key: const ValueKey('u'),
              importError: _importError,
              onImportError: (e) => setState(() => _importError = e),
            ),
        },
      ),
    ]);
  }

  Widget _accentSection(BuildContext context, TerminalTheme terminal) {
    final p = context.palette;
    final s = AppEnv.of(context).settings;
    final current = ThemeAccent.byId(s.themeAccent);
    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      _label(context, 'ACCENT'),
      const SizedBox(height: 10),
      Wrap(spacing: 8, runSpacing: 8, children: [
        for (final a in ThemeAccent.values)
          _AccentChip(title: a.displayName, color: resolvedAccent(terminal, a).color, selected: current == a, onTap: () => s.themeAccent = a.name),
      ]),
      const SizedBox(height: 10),
      Text("Which of the theme's ANSI colors becomes the app accent. Auto prefers blue.", style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
    ]);
  }

  Widget _appearanceSection(BuildContext context, ThemeStore theme) {
    final p = context.palette;
    final s = AppEnv.of(context).settings;
    final forced = theme.forcedIsDark;
    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      _label(context, 'APPEARANCE'),
      const SizedBox(height: 10),
      ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 320),
        child: IgnorePointer(
          ignoring: forced != null,
          child: Opacity(
            opacity: forced != null ? 0.5 : 1,
            child: PixelSegmentedButtons<AppearancePreference>(
              options: AppearancePreference.values,
              selected: AppearancePreference.byId(s.appearance),
              trackColor: p.surfaceContainerLow,
              label: (a) => a.displayName,
              onSelect: (a) => s.appearance = a.id,
            ),
          ),
        ),
      ),
      if (forced != null) ...[
        const SizedBox(height: 10),
        Text('${theme.staticThemeDisplayName} has a ${forced ? 'dark' : 'light'} background, so it sets the appearance.',
            style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
      ],
    ]);
  }
}

// --- Terminal theme browser -------------------------------------------------------------------

enum _Brightness { all, dark, light }

class _TerminalThemeBrowser extends StatefulWidget {
  const _TerminalThemeBrowser({super.key});

  @override
  State<_TerminalThemeBrowser> createState() => _TerminalThemeBrowserState();
}

class _TerminalThemeBrowserState extends State<_TerminalThemeBrowser> {
  final _search = TextEditingController();
  _Brightness _brightness = _Brightness.all;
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
    final s = AppEnv.of(context).settings;
    final all = BundledThemes.cached ?? const <TerminalTheme>[];
    final q = _search.text.trim().toLowerCase();
    final themes = all.where((t) {
      if (_brightness == _Brightness.dark && !t.isDark) return false;
      if (_brightness == _Brightness.light && t.isDark) return false;
      return q.isEmpty || t.name.toLowerCase().contains(q);
    }).toList();
    final selected = s.staticTheme.startsWith('terminal:') ? s.staticTheme.substring(9) : null;
    if (_scroll == null) {
      final idx = selected == null ? -1 : themes.indexWhere((t) => t.name == selected);
      // Centre the selected theme in the 320 px list on first show (row 44 + 2 spacing).
      _scroll = ScrollController(initialScrollOffset: idx < 0 ? 0 : (idx * 46.0 - 140).clamp(0, double.infinity));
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
                  decoration: InputDecoration(
                    isCollapsed: true,
                    border: InputBorder.none,
                    hintText: 'Search ${all.length} themes (Catppuccin, Gruvbox, Nord…)',
                    hintStyle: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant),
                  ),
                  onChanged: (_) => setState(() {}),
                ),
              ),
              if (_search.text.isNotEmpty)
                PixelTactile(
                  onTap: () => setState(_search.clear),
                  focusShape: FocusShape.circle,
                  semanticLabel: 'Clear search',
                  builder: (context, _, _) => PixelIcon('close', size: 15, color: p.onSurfaceVariant),
                ),
            ]),
          ),
        ),
        const SizedBox(width: 10),
        PixelFilterChip('All', selected: _brightness == _Brightness.all, onTap: () => setState(() => _brightness = _Brightness.all)),
        const SizedBox(width: 6),
        PixelFilterChip('Dark', icon: 'dark_mode', selected: _brightness == _Brightness.dark, onTap: () => setState(() => _brightness = _Brightness.dark)),
        const SizedBox(width: 6),
        PixelFilterChip('Light', icon: 'light_mode', selected: _brightness == _Brightness.light, onTap: () => setState(() => _brightness = _Brightness.light)),
      ]),
      const SizedBox(height: 10),
      if (all.isEmpty)
        SizedBox(height: 120, child: Center(child: Text('Loading themes…', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant))))
      else if (themes.isEmpty)
        SizedBox(height: 120, child: Center(child: Text('No themes match “${_search.text}”.', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant))))
      else
        Container(
          height: 320,
          decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: squircle(20)),
          child: ListView.builder(
            controller: _scroll,
            padding: const EdgeInsets.all(6),
            itemCount: themes.length,
            itemExtent: 46,
            itemBuilder: (context, i) => Padding(
              padding: const EdgeInsets.only(bottom: 2),
              child: _ThemeListRow(theme: themes[i], selected: selected == themes[i].name, onTap: () => s.staticTheme = 'terminal:${themes[i].name}'),
            ),
          ),
        ),
      const SizedBox(height: 10),
      Text('Themes bundled from Ghostty (iTerm2-Color-Schemes, MIT). Each theme sets its own light or dark background.',
          style: PixelType.labelSmall.copyWith(color: p.outline)),
    ]);
  }
}

// --- User themes -----------------------------------------------------------------------------

class _UserThemesPanel extends StatelessWidget {
  const _UserThemesPanel({super.key, required this.importError, required this.onImportError});

  final String? importError;
  final ValueChanged<String?> onImportError;

  Future<void> _import(BuildContext context) async {
    final s = AppEnv.read(context).settings;
    final file = await openFile(confirmButtonText: 'Import');
    if (file == null) return;
    try {
      final id = UserThemeLibrary.instance.importTheme(file.path);
      onImportError(null);
      s.staticTheme = 'custom:$id';
    } on ThemeParseException catch (e) {
      onImportError("Couldn't import ${file.name}: ${e.message}");
    } catch (_) {
      onImportError("Couldn't import ${file.name}: the file couldn't be read.");
    }
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final s = AppEnv.of(context).settings;
    final lib = UserThemeLibrary.instance;
    final selected = s.staticTheme.startsWith('custom:') ? s.staticTheme.substring(7) : null;
    final folder = UserThemeLibrary.tilde(UserThemeLibrary.themesFolder);
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      Wrap(spacing: 10, runSpacing: 10, children: [
        PixelPillButton('Import Theme…', icon: 'upload_file', role: PillRole.primary, height: 36, onPressed: () => _import(context)),
        PixelPillButton('Open Themes Folder', icon: 'folder_open', role: PillRole.tonal, height: 36, onPressed: lib.revealThemesFolder),
        PixelPillButton('Reload', icon: 'refresh', role: PillRole.surface, height: 36, onPressed: lib.rescan),
      ]),
      if (importError != null) ...[
        const SizedBox(height: 12),
        Container(
          padding: const EdgeInsets.all(12),
          decoration: ShapeDecoration(color: p.errorContainer, shape: squircle(16)),
          child: Row(children: [
            PixelIcon('error', size: 16, filled: true, color: p.onErrorContainer),
            const SizedBox(width: 8),
            Expanded(child: Text(importError!, style: PixelType.bodyMedium.copyWith(color: p.onErrorContainer))),
            PixelTactile(
              onTap: () => onImportError(null),
              focusShape: FocusShape.circle,
              semanticLabel: 'Dismiss',
              builder: (context, _, _) => PixelIcon('close', size: 15, color: p.onErrorContainer),
            ),
          ]),
        ),
      ],
      const SizedBox(height: 12),
      if (lib.entries.isEmpty)
        Container(
          padding: const EdgeInsets.all(16),
          decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: squircle(20)),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text('No theme files yet', style: PixelType.labelLarge.copyWith(color: p.onSurface)),
            const SizedBox(height: 6),
            Text('Import a file or drop one into $folder. Run pywal and its colors appear here automatically.',
                style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
          ]),
        )
      else
        Container(
          constraints: const BoxConstraints(maxHeight: 280),
          decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: squircle(20)),
          child: ListView(
            shrinkWrap: true,
            padding: const EdgeInsets.all(6),
            children: [
              for (final e in lib.entries)
                Padding(
                  padding: const EdgeInsets.only(bottom: 2),
                  child: e.theme != null
                      ? _ThemeListRow(
                          theme: e.theme!,
                          caption: [?e.format?.label, e.sourceLabel].join(' · '),
                          live: e.isLive,
                          selected: selected == e.id,
                          tooltip: e.id,
                          onTap: () => s.staticTheme = 'custom:${e.id}',
                        )
                      : _brokenRow(context, e),
                ),
            ],
          ),
        ),
      const SizedBox(height: 12),
      Text(
        'Reads Ghostty, kitty, Alacritty (TOML/YAML), pywal colors.json, base16/base24 YAML, Xresources, iTerm2 .itermcolors and Windows Terminal JSON. '
        'Files in $folder, ${UserThemeLibrary.tilde(UserThemeLibrary.ghosttyThemesFolder)} and the pywal cache re-apply live when they change.',
        style: PixelType.labelSmall.copyWith(color: p.outline),
      ),
    ]);
  }

  Widget _brokenRow(BuildContext context, UserThemeEntry e) {
    final p = context.palette;
    return Padding(
      padding: const EdgeInsets.all(8),
      child: Row(children: [
        SizedBox(width: 44, child: Center(child: PixelIcon('warning', size: 18, filled: true, color: p.error))),
        const SizedBox(width: 12),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(e.fileName, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
            const SizedBox(height: 2),
            Text(e.error ?? "Couldn't read this file", style: PixelType.labelSmall.copyWith(color: p.error)),
          ]),
        ),
      ]),
    );
  }
}

// --- Shared rows & chips ---------------------------------------------------------------------

/// One theme in a list: a mini terminal preview, the name, the six ANSI hues, and a check.
class _ThemeListRow extends StatelessWidget {
  const _ThemeListRow({required this.theme, required this.selected, required this.onTap, this.caption, this.live = false, this.tooltip});

  final TerminalTheme theme;
  final bool selected;
  final VoidCallback onTap;
  final String? caption;
  final bool live;
  final String? tooltip;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return PixelTactile(
      onTap: onTap,
      pressedScale: 0.98,
      focusShape: FocusShape.rounded,
      focusRadius: 14,
      tooltip: tooltip,
      semanticLabel: theme.name,
      builder: (context, hovered, _) => AnimatedFill(
        color: selected ? p.secondaryContainer : p.onSurface.withValues(alpha: hovered ? 0.06 : 0),
        shape: squircle(14),
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
        child: Row(children: [
          Container(
            width: 44,
            height: 30,
            foregroundDecoration: ShapeDecoration(shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(10), side: BorderSide(color: p.outlineVariant.withValues(alpha: 0.5)))),
            decoration: ShapeDecoration(color: theme.background.color, shape: squircle(10)),
            child: Center(child: Text('Aa', style: PixelType.numeric(12, weight: 700).copyWith(color: theme.foreground.color))),
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Column(mainAxisAlignment: MainAxisAlignment.center, crossAxisAlignment: CrossAxisAlignment.start, children: [
              Row(children: [
                Flexible(
                  child: Text(theme.name, maxLines: 1, overflow: TextOverflow.ellipsis,
                      style: PixelType.labelLarge.copyWith(color: selected ? p.onSecondaryContainer : p.onSurface)),
                ),
                if (live) ...[
                  const SizedBox(width: 6),
                  Container(
                    padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                    decoration: ShapeDecoration(color: p.primaryContainer, shape: const StadiumBorder()),
                    child: Text('LIVE', style: PixelType.numeric(9, weight: 700).copyWith(color: p.onPrimaryContainer)),
                  ),
                ],
              ]),
              if (caption != null && caption!.isNotEmpty)
                Text(caption!, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
            ]),
          ),
          const SizedBox(width: 8),
          for (var i = 1; i < 7; i++)
            Padding(
              padding: EdgeInsets.only(left: i == 1 ? 0 : 4),
              child: Container(width: 11, height: 11, decoration: BoxDecoration(shape: BoxShape.circle, color: theme.ansi[i].color)),
            ),
          const SizedBox(width: 12),
          AnimatedScale(
            scale: selected || PixelMotion.reduceMotion ? 1 : 0.4,
            duration: PixelMotion.fastSpatial.duration,
            curve: PixelMotion.fastSpatial.curve,
            child: AnimatedOpacity(
              opacity: selected ? 1 : 0,
              duration: PixelMotion.fastSpatial.duration,
              child: PixelIcon('check', size: 16, weight: IconWeight.bold, color: p.primary),
            ),
          ),
        ]),
      ),
    );
  }
}

/// Filter-chip-style accent choice with a dot in the hue it would apply.
class _AccentChip extends StatelessWidget {
  const _AccentChip({required this.title, required this.color, required this.selected, required this.onTap});

  final String title;
  final Color color;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return PixelTactile(
      onTap: onTap,
      semanticLabel: '$title accent',
      builder: (context, hovered, _) => AnimatedFill(
        color: selected ? p.primaryContainer : (hovered ? p.surfaceContainerHighest : p.surfaceContainer),
        shape: const StadiumBorder(),
        padding: const EdgeInsets.symmetric(horizontal: 12),
        child: SizedBox(
          height: 34,
          child: Row(mainAxisSize: MainAxisSize.min, children: [
            Container(
              width: 12,
              height: 12,
              decoration: BoxDecoration(shape: BoxShape.circle, color: color, border: Border.all(color: p.outlineVariant)),
            ),
            const SizedBox(width: 6),
            Text(title, style: PixelType.labelMedium.copyWith(color: selected ? p.onPrimaryContainer : p.onSurface)),
          ]),
        ),
      ),
    );
  }
}

class _Swatch extends StatelessWidget {
  const _Swatch({required this.preset, required this.selected, required this.onTap});

  final MonetSeedPreset preset;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final c = preset.swatch.map(Color.new).toList();
    return PixelTactile(
      onTap: onTap,
      pressedScale: 0.94,
      focusShape: FocusShape.rounded,
      focusRadius: 16,
      semanticLabel: preset.displayName,
      builder: (context, _, _) => Column(mainAxisSize: MainAxisSize.min, children: [
        SizedBox(
          width: 52,
          height: 52,
          child: Stack(alignment: Alignment.center, children: [
            Container(decoration: BoxDecoration(shape: BoxShape.circle, color: p.surfaceContainerLow)),
            ClipOval(
              child: SizedBox(
                width: 44,
                height: 44,
                child: Column(children: [
                  Expanded(child: Row(children: [Expanded(child: ColoredBox(color: c[0])), Expanded(child: ColoredBox(color: c[1]))])),
                  Expanded(child: Row(children: [Expanded(child: ColoredBox(color: c[2])), Expanded(child: ColoredBox(color: c[3]))])),
                ]),
              ),
            ),
            AnimatedScale(
              scale: selected ? 1 : 0.3,
              duration: PixelMotion.fastSpatial.duration,
              curve: PixelMotion.fastSpatial.curve,
              child: AnimatedOpacity(
                opacity: selected ? 1 : 0,
                duration: PixelMotion.fastSpatial.duration,
                child: Container(
                  width: 22,
                  height: 22,
                  decoration: BoxDecoration(shape: BoxShape.circle, color: p.surfaceContainerHighest),
                  child: Center(child: PixelIcon('check', size: 14, weight: IconWeight.bold, color: p.primary)),
                ),
              ),
            ),
          ]),
        ),
        const SizedBox(height: 6),
        Text(preset.displayName, maxLines: 1, style: PixelType.labelSmall.copyWith(color: selected ? p.primary : p.onSurfaceVariant)),
      ]),
    );
  }
}
