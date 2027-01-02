// Settings: a list of sections and the selected section's rows. Wide windows show both side by side; narrow
// windows show the list, then the section with a Back button.

import 'package:flutter/widgets.dart';

import '../../design/look.dart';
import '../../shell/page.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/tactile.dart';
import 'sections/about_section.dart';
import 'sections/alerts_section.dart';
import 'sections/appearance_section.dart';
import 'sections/connection_section.dart';
import 'sections/files_section.dart';
import 'sections/general_section.dart';
import 'sections/mirror_section.dart';
import 'sections/phones_section.dart';
import 'sections/shortcuts_section.dart';

enum SettingsSectionId {
  general('General', 'tune'),
  phones('Phones', 'smartphone'),
  connection('Connection', 'link'),
  alerts('Alerts', 'notifications'),
  files('Files', 'folder'),
  mirror('Mirror & Camera', 'screen_share'),
  shortcuts('Keyboard shortcuts', 'keyboard'),
  appearance('Wallpaper & Style', 'palette'),
  about('About & Diagnostics', 'info');

  const SettingsSectionId(this.label, this.icon);

  final String label;
  final String icon;

  Widget build() => switch (this) {
        general => const GeneralSection(),
        phones => const PhonesSection(),
        connection => const ConnectionSection(),
        alerts => const AlertsSettingsSection(),
        files => const FilesSettingsSection(),
        mirror => const MirrorSettingsSection(),
        shortcuts => const ShortcutsSection(),
        appearance => const AppearanceSection(),
        about => const AboutSection(),
      };
}

class SettingsPage extends StatefulWidget {
  const SettingsPage({super.key, this.initial = SettingsSectionId.general});

  final SettingsSectionId initial;

  @override
  State<SettingsPage> createState() => SettingsPageState();
}

class SettingsPageState extends State<SettingsPage> {
  late SettingsSectionId selected = widget.initial;
  bool _showingSection = false;

  /// Opens [id] (tray, search and deep links use this).
  void open(SettingsSectionId id) => setState(() {
        selected = id;
        _showingSection = true;
      });

  @override
  Widget build(BuildContext context) {
    return LayoutBuilder(builder: (context, c) {
      final wide = c.maxWidth >= 820;
      final list = _SectionList(selected: wide ? selected : null, onSelect: open);
      final section = KeyedSubtree(key: ValueKey(selected), child: selected.build());
      if (wide) {
        return ConduitPage(title: 'Settings', scroll: false, children: [
          Expanded(
            child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
              SizedBox(width: 248, child: SingleChildScrollView(child: list)),
              const SizedBox(width: 24),
              Expanded(
                child: SingleChildScrollView(
                  child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
                    Padding(
                      padding: const EdgeInsets.only(left: 4, bottom: 12),
                      child: Semantics(header: true, child: Text(selected.label, style: PixelType.titleLarge.copyWith(color: context.palette.onSurface))),
                    ),
                    section,
                  ]),
                ),
              ),
            ]),
          ),
        ]);
      }
      if (!_showingSection) return ConduitPage(title: 'Settings', children: [list]);
      return ConduitPage(
        title: selected.label,
        actions: [PixelPillButton('Back', icon: 'arrow_back', onPressed: () => setState(() => _showingSection = false))],
        children: [section],
      );
    });
  }
}

class _SectionList extends StatelessWidget {
  const _SectionList({required this.selected, required this.onSelect});

  final SettingsSectionId? selected;
  final ValueChanged<SettingsSectionId> onSelect;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      for (final s in SettingsSectionId.values)
        Padding(
          padding: const EdgeInsets.only(bottom: 4),
          child: PixelTactile(
            onTap: () => onSelect(s),
            semanticLabel: s.label,
            focusShape: FocusShape.rounded,
            focusRadius: 20,
            builder: (context, hovered, _) {
              final active = s == selected;
              return Container(
                height: 48,
                padding: const EdgeInsets.symmetric(horizontal: 14),
                decoration: active
                    ? surfaceDecoration(context, base: p.secondaryContainer, radius: 20)
                    : ShapeDecoration(color: hovered ? p.surfaceContainerHigh : const Color(0x00000000), shape: lookShape(20)),
                child: Row(children: [
                  PixelIcon(s.icon, size: 20, filled: active, color: active ? p.onSecondaryContainer : p.onSurfaceVariant),
                  const SizedBox(width: 14),
                  Expanded(child: Text(s.label, style: PixelType.labelLarge.copyWith(color: active ? p.onSecondaryContainer : p.onSurface))),
                ]),
              );
            },
          ),
        ),
    ]);
  }
}
