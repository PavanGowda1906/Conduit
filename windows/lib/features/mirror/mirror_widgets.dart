// Shared pieces of the Mirror & Camera page and Settings > Mirror & Camera: status headers, the mirror option
// rows bound to AppSettings.mirror, level sliders with honest availability, and small copy helpers.

import 'dart:async';

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../core/failure_copy.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/controls.dart';
import '../../ui/pixel/surfaces.dart';
import '../settings/settings_widgets.dart';

/// The phone a session starts on: the connected one.
String? activePhoneId(ConduitEnv env) => env.session.value?.phoneId ?? env.phones.value?.activePhoneId ?? env.currentSettings.activePhoneId;

String phaseLabel(MirrorPhase p) => switch (p) {
      MirrorPhase.idle => 'Off',
      MirrorPhase.starting => 'Starting…',
      MirrorPhase.running => 'Running',
      MirrorPhase.stopping => 'Stopping…',
      MirrorPhase.error => 'Stopped',
    };

ChipTone phaseTone(MirrorPhase p) => switch (p) {
      MirrorPhase.running => ChipTone.positive,
      MirrorPhase.error => ChipTone.error,
      _ => ChipTone.neutral,
    };

bool isLive(MirrorPhase p) => p == MirrorPhase.starting || p == MirrorPhase.running || p == MirrorPhase.stopping;

/// "0:07", "12:30", "1:02:03".
String formatElapsed(Duration d) {
  String two(int n) => n.toString().padLeft(2, '0');
  final h = d.inHours, m = d.inMinutes % 60, s = d.inSeconds % 60;
  return h > 0 ? '$h:${two(m)}:${two(s)}' : '$m:${two(s)}';
}

/// File name and its folder name only; a full local path never reaches the screen.
(String, String) fileAndFolder(String path) {
  final parts = path.split(RegExp(r'[\\/]')).where((s) => s.isNotEmpty).toList();
  return (parts.isEmpty ? '' : parts.last, parts.length > 1 ? parts[parts.length - 2] : '');
}

String savedCopy(String path) {
  final (file, folder) = fileAndFolder(path);
  return folder.isEmpty ? 'Recording saved: $file' : 'Recording saved: $file, in the $folder folder';
}

// ---- mirror options (AppSettings.mirror.options) ------------------------------------------------------

const _keep = Object();

MirrorOptions copyOptions(MirrorOptions o, {Object? maxSize = _keep, Object? bitrate = _keep, Object? maxFps = _keep, Object? rotation = _keep, bool? screenOff, bool? stayAwake, bool? showTouches, MirrorEngine? engine}) =>
    MirrorOptions(
      maxSize: identical(maxSize, _keep) ? o.maxSize : maxSize as int?,
      bitrate: identical(bitrate, _keep) ? o.bitrate : bitrate as int?,
      maxFps: identical(maxFps, _keep) ? o.maxFps : maxFps as int?,
      rotation: identical(rotation, _keep) ? o.rotation : rotation as MirrorRotation?,
      screenOff: screenOff ?? o.screenOff,
      stayAwake: stayAwake ?? o.stayAwake,
      showTouches: showTouches ?? o.showTouches,
      engine: engine ?? o.engine,
    );

void saveOptions(BuildContext context, MirrorOptions o) => patchSettings(context, SettingsPatch(mirror: MirrorSettingsPatch(options: o)));

const sizeChoices = <int?>[null, 1024, 1280, 1600, 1920];
const bitrateChoices = <int?>[null, 4000000, 8000000, 16000000, 24000000];
const fpsChoices = <int?>[null, 30, 60, 120];

String sizeLabel(int? v) => v == null ? 'Phone' : '$v px';
String bitrateLabel(int? v) => v == null ? 'Auto' : '${v ~/ 1000000} Mbps';
String fpsLabel(int? v) => v == null ? 'Auto' : '$v fps';
String rotationLabel(MirrorRotation r) => switch (r) {
      MirrorRotation.natural => 'Natural',
      MirrorRotation.rot90 => '90°',
      MirrorRotation.rot180 => '180°',
      MirrorRotation.rot270 => '270°',
    };
String engineLabel(MirrorEngine e) => switch (e) {
      MirrorEngine.scrcpy => 'scrcpy',
      MirrorEngine.native => 'Built-in',
    };

/// Quality presets: one tap sets size, bitrate and frame rate together.
enum MirrorPreset {
  auto('Auto', null, null, null),
  light('Light', 1280, 4000000, 30),
  balanced('Balanced', 1600, 8000000, 60),
  sharp('Sharp', 1920, 16000000, 60),
  custom('Custom', null, null, null);

  const MirrorPreset(this.label, this.maxSize, this.bitrate, this.maxFps);

  final String label;
  final int? maxSize;
  final int? bitrate;
  final int? maxFps;

  static MirrorPreset of(MirrorOptions o) =>
      values.firstWhere((p) => p != custom && p.maxSize == o.maxSize && p.bitrate == o.bitrate && p.maxFps == o.maxFps, orElse: () => custom);
}

String presetSummary(MirrorOptions o) => o.maxSize == null && o.bitrate == null && o.maxFps == null
    ? 'The phone\'s own resolution, up to 60 fps. Over Wi-Fi a smaller picture.'
    : '${sizeLabel(o.maxSize)} · ${bitrateLabel(o.bitrate)} · ${fpsLabel(o.maxFps)}';

List<Widget> rotationAndToggleRows(BuildContext context, MirrorOptions o) => [
      SettingsChoiceRow<MirrorRotation>(
        title: 'Rotation',
        subtitle: 'Turns the picture in the mirror window. The phone itself does not rotate.',
        options: MirrorRotation.values,
        selected: o.rotation ?? MirrorRotation.natural,
        label: rotationLabel,
        onSelect: (r) => saveOptions(context, copyOptions(o, rotation: r == MirrorRotation.natural ? null : r)),
      ),
      SettingsSwitchRow(
        title: 'Turn the phone screen off',
        subtitle: 'The picture keeps streaming while the phone display stays dark.',
        value: o.screenOff ?? false,
        onChanged: (v) => saveOptions(context, copyOptions(o, screenOff: v)),
      ),
      SettingsSwitchRow(
        title: 'Keep the phone awake',
        subtitle: 'Stops the phone from locking while it is mirrored.',
        value: o.stayAwake ?? false,
        onChanged: (v) => saveOptions(context, copyOptions(o, stayAwake: v)),
      ),
      SettingsSwitchRow(
        title: 'Show touches',
        subtitle: 'Draws a dot on the phone where you click.',
        value: o.showTouches ?? false,
        onChanged: (v) => saveOptions(context, copyOptions(o, showTouches: v)),
      ),
    ];

// ---- layout pieces --------------------------------------------------------------------------------------

/// First row of a group: badge, title, a short line, and a state chip.
class StatusHeader extends StatelessWidget {
  const StatusHeader({super.key, required this.icon, required this.title, this.subtitle, this.status, this.tone = ChipTone.neutral, this.highlighted = false});

  final String icon;
  final String title;
  final String? subtitle;
  final String? status;
  final ChipTone tone;
  final bool highlighted;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return MergeSemantics(
      child: Row(children: [
        PixelCircularBadge(icon, highlighted: highlighted),
        const SizedBox(width: 14),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Semantics(header: true, child: Text(title, style: PixelType.titleMedium.copyWith(color: p.onSurface))),
            if (subtitle != null) Text(subtitle!, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
          ]),
        ),
        if (status != null) ...[const SizedBox(width: 12), PixelStatusChip(status!, tone: tone)],
      ]),
    );
  }
}

/// A paragraph inside a group row.
class NoteText extends StatelessWidget {
  const NoteText(this.text, {super.key, this.icon, this.error = false});

  final String text;
  final String? icon;
  final bool error;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final color = error ? p.error : p.onSurfaceVariant;
    final t = Text(text, style: PixelType.bodyMedium.copyWith(color: error ? p.error : p.onSurface));
    if (icon == null) return t;
    return Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
      Padding(padding: const EdgeInsets.only(top: 1), child: PixelIcon(icon!, size: 18, color: color)),
      const SizedBox(width: 10),
      Expanded(child: t),
    ]);
  }
}

/// The plain copy for a session's last failure.
class FailureLine extends StatelessWidget {
  const FailureLine(this.code, {super.key});

  final FailureCode code;

  @override
  Widget build(BuildContext context) {
    final hint = failureHint(code);
    return NoteText(hint.isEmpty ? failureTitle(code) : '${failureTitle(code)}. $hint', icon: 'error', error: true);
  }
}

/// Buttons at the end of a group.
class ActionRow extends StatelessWidget {
  const ActionRow(this.children, {super.key, this.note});

  final List<Widget> children;

  /// Why the main action is disabled, shown next to it.
  final String? note;

  @override
  Widget build(BuildContext context) => Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        if (note != null) ...[NoteText(note!, icon: 'info'), const SizedBox(height: 10)],
        Wrap(spacing: 8, runSpacing: 8, children: children),
      ]);
}

/// Two columns on wide windows, one column on narrow ones.
class TwoColumns extends StatelessWidget {
  const TwoColumns({super.key, required this.left, required this.right});

  final List<Widget> left;
  final List<Widget> right;

  @override
  Widget build(BuildContext context) => LayoutBuilder(builder: (context, c) {
        Widget col(List<Widget> ws) => Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
              for (var i = 0; i < ws.length; i++) ...[if (i > 0) const SizedBox(height: 16), ws[i]],
            ]);
        if (c.maxWidth < 860) return col([...left, ...right]);
        return Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Expanded(flex: 11, child: col(left)),
          const SizedBox(width: 16),
          Expanded(flex: 9, child: col(right)),
        ]);
      });
}

/// A 0..100 level slider that sends its value shortly after the drag settles and says why when disabled.
class LevelRow extends StatefulWidget {
  const LevelRow({super.key, required this.title, required this.icon, required this.value, required this.enabled, required this.disabledReason, required this.onCommit});

  final String title;
  final String icon;
  final int? value;
  final bool enabled;
  final String disabledReason;
  final Future<void> Function(int) onCommit;

  @override
  State<LevelRow> createState() => _LevelRowState();
}

class _LevelRowState extends State<LevelRow> {
  double? _drag;
  Timer? _debounce;

  @override
  void dispose() {
    _debounce?.cancel();
    super.dispose();
  }

  void _changed(double v) {
    setState(() => _drag = v);
    _debounce?.cancel();
    _debounce = Timer(const Duration(milliseconds: 150), () async {
      await widget.onCommit(v.round());
      if (mounted) setState(() => _drag = null);
    });
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final on = widget.enabled && widget.value != null;
    final v = (_drag ?? widget.value?.toDouble() ?? 0).clamp(0, 100).toDouble();
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      Row(children: [
        PixelIcon(widget.icon, size: 18, color: on ? p.onSurfaceVariant : p.onSurfaceVariant.withValues(alpha: 0.5)),
        const SizedBox(width: 10),
        Expanded(child: Text(widget.title, style: PixelType.labelLarge.copyWith(color: on ? p.onSurface : p.onSurface.withValues(alpha: 0.5)))),
        if (on) Text('${v.round()}%', style: PixelType.labelLarge.copyWith(color: p.onSurfaceVariant)),
      ]),
      if (!on) ...[
        const SizedBox(height: 2),
        Text(widget.disabledReason, style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
      ],
      const SizedBox(height: 6),
      Semantics(
        label: widget.title,
        value: on ? '${v.round()}%' : 'unavailable',
        enabled: on,
        child: IgnorePointer(ignoring: !on, child: Opacity(opacity: on ? 1 : 0.4, child: PixelSlider(value: v, min: 0, max: 100, step: 1, onChanged: _changed))),
      ),
    ]);
  }
}

/// A small primary/tonal/destructive button.
Widget pill(String label, {String? icon, PillRole role = PillRole.surface, VoidCallback? onPressed, bool enabled = true}) =>
    PixelPillButton(label, icon: icon, role: role, onPressed: onPressed, enabled: enabled);
