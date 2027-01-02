// Rows every settings section uses. A disabled row always says why ([disabledReason]) instead of hiding.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../core/conduit_env.dart';
import '../../bridge/conduit_api.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/controls.dart';
import '../../ui/pixel/surfaces.dart';

/// A titled group of rows (Android 16 grouped list).
class SettingsGroup extends StatelessWidget {
  const SettingsGroup({super.key, this.title, required this.rows, this.footer});

  final String? title;
  final List<Widget> rows;
  final String? footer;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      if (title != null)
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 8, 16, 8),
          child: Semantics(header: true, child: Text(title!, style: PixelType.labelLarge.copyWith(color: p.primary))),
        ),
      PixelSegmentedGroup(children: [
        for (var i = 0; i < rows.length; i++) PixelGroupRow(position: SegmentPosition.of(i, rows.length), child: rows[i]),
      ]),
      if (footer != null)
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
          child: Text(footer!, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
        ),
    ]);
  }
}

class _RowText extends StatelessWidget {
  const _RowText(this.title, this.subtitle, this.disabledReason, this.enabled);

  final String title;
  final String? subtitle;
  final String? disabledReason;
  final bool enabled;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final second = !enabled && disabledReason != null ? disabledReason : subtitle;
    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      Text(title, style: PixelType.labelLarge.copyWith(color: enabled ? p.onSurface : p.onSurface.withValues(alpha: 0.5))),
      if (second != null) ...[
        const SizedBox(height: 2),
        Text(second, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
      ],
    ]);
  }
}

class SettingsSwitchRow extends StatelessWidget {
  const SettingsSwitchRow({super.key, required this.title, this.subtitle, required this.value, required this.onChanged, this.enabled = true, this.disabledReason});

  final String title;
  final String? subtitle;
  final bool value;
  final ValueChanged<bool> onChanged;
  final bool enabled;

  /// Shown instead of [subtitle] while disabled: why, and how to fix it.
  final String? disabledReason;

  @override
  Widget build(BuildContext context) => MergeSemantics(
        child: Row(children: [
          Expanded(child: _RowText(title, subtitle, disabledReason, enabled)),
          const SizedBox(width: 12),
          PixelSwitch(value: value, onChanged: onChanged, enabled: enabled),
        ]),
      );
}

class SettingsChoiceRow<T> extends StatelessWidget {
  const SettingsChoiceRow({super.key, required this.title, this.subtitle, required this.options, required this.selected, required this.label, required this.onSelect, this.enabled = true, this.disabledReason});

  final String title;
  final String? subtitle;
  final List<T> options;
  final T selected;
  final String Function(T) label;
  final ValueChanged<T> onSelect;
  final bool enabled;
  final String? disabledReason;

  @override
  Widget build(BuildContext context) => Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        _RowText(title, subtitle, disabledReason, enabled),
        const SizedBox(height: 10),
        IgnorePointer(
          ignoring: !enabled,
          child: Opacity(
            opacity: enabled ? 1 : 0.5,
            child: PixelSegmentedButtons<T>(options: options, selected: selected, label: label, onSelect: onSelect),
          ),
        ),
      ]);
}

class SettingsSliderRow extends StatelessWidget {
  const SettingsSliderRow({super.key, required this.title, this.subtitle, required this.value, required this.min, required this.max, this.step, required this.onChanged, this.valueLabel});

  final String title;
  final String? subtitle;
  final double value;
  final double min;
  final double max;
  final double? step;
  final ValueChanged<double> onChanged;
  final String Function(double)? valueLabel;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      Row(children: [
        Expanded(child: _RowText(title, subtitle, null, true)),
        if (valueLabel != null) Text(valueLabel!(value), style: PixelType.labelLarge.copyWith(color: p.onSurfaceVariant)),
      ]),
      const SizedBox(height: 6),
      Semantics(label: title, value: valueLabel?.call(value), child: PixelSlider(value: value, min: min, max: max, step: step, onChanged: onChanged)),
    ]);
  }
}

/// A plain row: title, subtitle and an optional trailing widget.
class SettingsInfoRow extends StatelessWidget {
  const SettingsInfoRow({super.key, required this.title, this.subtitle, this.trailing});

  final String title;
  final String? subtitle;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) => MergeSemantics(
        child: Row(children: [
          Expanded(child: _RowText(title, subtitle, null, true)),
          if (trailing != null) ...[const SizedBox(width: 12), trailing!],
        ]),
      );
}

/// Applies a patch and reports a failure through the messenger.
Future<void> patchSettings(BuildContext context, SettingsPatch patch) async {
  final env = context.envRead;
  await env.messages.run(() => env.updateSettings(patch));
}
