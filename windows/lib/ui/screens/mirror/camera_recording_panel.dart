// Port of UI/CameraRecordingPanel.swift: Record / Stop Recording with a live timer and size, the
// audio, format and folder choices for the next take, and the last saved take. Listens to the
// recorder's own 1 s tick, so the timer re-renders only this panel.

import 'dart:io' show Platform;

import 'package:file_selector/file_selector.dart';
import 'package:flutter/widgets.dart';
import 'package:material_ui/material_ui.dart' show Tooltip;

import '../../../scrcpy/camera_recording.dart';
import '../../../scrcpy/camera_recording_controller.dart';
import '../../../theme/motion.dart';
import '../../../theme/pixel_icon.dart';
import '../../../theme/pixel_theme.dart';
import '../../../theme/typography.dart';
import '../../pixel/buttons.dart';
import '../../pixel/controls.dart';
import '../../pixel/surfaces.dart';
import '../../pixel/tactile.dart';

class CameraRecordingPanel extends StatelessWidget {
  const CameraRecordingPanel({super.key, required this.recorder, required this.routeAllowsRecording});

  final CameraRecordingController recorder;

  /// The current route can record (USB or Wireless scrcpy).
  final bool routeAllowsRecording;

  static String get _fileManager => Platform.isWindows ? 'Explorer' : 'Finder';

  String get _recordHelp => switch (recorder.phase) {
        RecordingPhase.idle =>
          routeAllowsRecording ? 'Record the phone camera to ${recorder.directory}' : 'Recording needs scrcpy over USB or Wireless scrcpy',
        RecordingPhase.starting => 'Starting the recording',
        RecordingPhase.recording => 'Stop and save the recording, then go back to the preview',
        RecordingPhase.finalizing => 'Saving the recording',
      };

  Future<void> _chooseFolder() async {
    final path = await getDirectoryPath(initialDirectory: recorder.directory, confirmButtonText: 'Use Folder');
    recorder.chooseFolder(path);
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final s = recorder.settings;
    final active = recorder.isActive;
    final dir = recorder.directory;
    final folderName = dir.split(RegExp(r'[\\/]')).where((c) => c.isNotEmpty).lastOrNull ?? dir;
    Widget choice(String title, String help, Widget child) => Expanded(
          child: Tooltip(
            message: help,
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text(title, style: PixelType.labelSmall.copyWith(color: p.outline)),
              const SizedBox(height: 6),
              child,
            ]),
          ),
        );
    return Container(
      padding: const EdgeInsets.all(14),
      decoration: ShapeDecoration(color: p.surfaceContainer, shape: squircle(18)),
      child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        Row(children: [
          Text('RECORDING', style: PixelType.labelSmall.copyWith(color: p.outline)),
          const Spacer(),
          Text('${s.format.title} · ${s.includeMicrophone ? 'Phone Mic' : 'Muted'}', style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
        ]),
        const SizedBox(height: 14),
        Tooltip(
          message: _recordHelp,
          child: ValueListenableBuilder<int>(
            valueListenable: recorder.tick,
            builder: (context, _, _) => _RecordButton(
              phase: recorder.phase,
              elapsed: recorder.elapsed,
              bytes: recorder.liveBytes,
              enabled: recorder.canToggle,
              onTap: recorder.toggle,
            ),
          ),
        ),
        const SizedBox(height: 14),
        IgnorePointer(
          ignoring: active,
          child: Opacity(
            opacity: active ? 0.45 : 1,
            child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
              choice(
                'AUDIO',
                'Phone Mic records the phone microphone with the video; it is not played on the PC. Muted records video only.',
                PixelSegmentedButtons<bool>(
                  options: const [true, false],
                  selected: s.includeMicrophone,
                  height: 32,
                  trackColor: p.surfaceContainerHigh,
                  label: (v) => v ? 'Phone Mic' : 'Muted',
                  onSelect: (v) => recorder.settings = s.copyWith(includeMicrophone: v),
                ),
              ),
              const SizedBox(width: 12),
              choice(
                'FORMAT',
                'MP4 plays everywhere. MKV stays playable even if the recording is cut off (crash or unplugged cable).',
                PixelSegmentedButtons<CameraRecordingFormat>(
                  options: CameraRecordingFormat.values,
                  selected: s.format,
                  height: 32,
                  trackColor: p.surfaceContainerHigh,
                  label: (f) => f.title,
                  onSelect: (f) => recorder.settings = s.copyWith(format: f),
                ),
              ),
            ]),
          ),
        ),
        const SizedBox(height: 14),
        Row(children: [
          Expanded(
            child: Tooltip(
              message: '$dir\nClick to choose another folder',
              child: _FolderButton(name: folderName, enabled: !active, onTap: _chooseFolder),
            ),
          ),
          const SizedBox(width: 8),
          Tooltip(
            message: 'Show the recordings folder in $_fileManager',
            child: PixelPillButton('Open', icon: 'folder_open', role: PillRole.tonal, height: 44, onPressed: recorder.openFolder),
          ),
        ]),
        if (active) ...[
          const SizedBox(height: 14),
          Text(
            Platform.isWindows
                ? 'Lens, orientation, aspect ratio, zoom and torch stay as they are until the recording stops. The preview and the file keep the orientation the take started with.'
                : 'Lens, orientation, aspect ratio, zoom and torch stay as they are until the recording stops. The preview keeps turning upright; the file keeps the orientation it started with.',
            style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant),
          ),
        ] else if (!routeAllowsRecording) ...[
          const SizedBox(height: 14),
          Text('Recording needs scrcpy over USB or Wireless scrcpy.', style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
        ],
        if (recorder.lastError != null) ...[
          const SizedBox(height: 14),
          _ErrorBanner(message: recorder.lastError!, onDismiss: recorder.clearError),
        ],
        if (recorder.lastRecording != null) ...[
          const SizedBox(height: 14),
          _LastRecording(take: recorder.lastRecording!, recorder: recorder),
        ],
      ]),
    );
  }
}

/// The large Record / Stop Recording button: a red dot that blinks with the 1 s timer, the action,
/// and the live `MM:SS · MB` readout while recording.
class _RecordButton extends StatelessWidget {
  const _RecordButton({required this.phase, required this.elapsed, required this.bytes, required this.enabled, required this.onTap});

  final RecordingPhase phase;
  final double elapsed;
  final int bytes;
  final bool enabled;
  final VoidCallback onTap;

  String get _title => switch (phase) {
        RecordingPhase.idle => 'Record',
        RecordingPhase.starting => 'Starting…',
        RecordingPhase.recording => 'Stop Recording',
        RecordingPhase.finalizing => 'Saving…',
      };

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final recording = phase == RecordingPhase.recording;
    final hot = recording || phase == RecordingPhase.finalizing;
    final fg = recording ? p.onErrorContainer : p.onSurface;
    final blinkOff = recording && !PixelMotion.reduceMotion && elapsed.floor().isOdd;
    return PixelTactile(
      onTap: onTap,
      enabled: enabled,
      semanticLabel: recording ? 'Stop Recording, ${CameraRecordingPlanner.formatElapsed(elapsed)}' : _title,
      builder: (context, hovered, _) => AnimatedFill(
        color: hot ? (hovered ? p.errorContainer.withValues(alpha: 0.9) : p.errorContainer) : (hovered ? p.surfaceContainerHighest : p.surfaceContainerHigh),
        shape: const StadiumBorder(),
        padding: const EdgeInsets.symmetric(horizontal: 18),
        child: SizedBox(
          height: 48,
          child: Row(children: [
            AnimatedOpacity(
              opacity: blinkOff ? 0.35 : 1,
              duration: PixelMotion.defaultEffects.duration,
              child: Container(width: 12, height: 12, decoration: BoxDecoration(shape: BoxShape.circle, color: p.error)),
            ),
            const SizedBox(width: 10),
            Expanded(child: Text(_title, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelLarge.copyWith(color: fg))),
            if (recording)
              Text('${CameraRecordingPlanner.formatElapsed(elapsed)} · ${CameraRecordingPlanner.formatLiveSize(bytes)}',
                  maxLines: 1, style: PixelType.numeric(13, weight: 600).copyWith(color: fg)),
          ]),
        ),
      ),
    );
  }
}

/// Shows the save folder's name; click to pick another one.
class _FolderButton extends StatelessWidget {
  const _FolderButton({required this.name, required this.enabled, required this.onTap});
  final String name;
  final bool enabled;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return PixelTactile(
      onTap: onTap,
      enabled: enabled,
      semanticLabel: 'Save Folder $name',
      builder: (context, hovered, _) => AnimatedFill(
        color: hovered ? p.surfaceContainerHighest : p.surfaceContainerHigh,
        shape: const StadiumBorder(),
        padding: const EdgeInsets.symmetric(horizontal: 14),
        child: SizedBox(
          height: 44,
          child: Row(children: [
            PixelIcon('folder', size: 18, filled: true, color: p.primary),
            const SizedBox(width: 10),
            Expanded(
              child: Column(mainAxisAlignment: MainAxisAlignment.center, crossAxisAlignment: CrossAxisAlignment.start, children: [
                Text('Save Folder', style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
                const SizedBox(height: 1),
                Text(name, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
              ]),
            ),
            const SizedBox(width: 4),
            Text('Change', style: PixelType.labelMedium.copyWith(color: p.primary)),
          ]),
        ),
      ),
    );
  }
}

class _ErrorBanner extends StatelessWidget {
  const _ErrorBanner({required this.message, required this.onDismiss});
  final String message;
  final VoidCallback onDismiss;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
      decoration: ShapeDecoration(color: p.errorContainer, shape: squircle(14)),
      child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
        PixelIcon('warning', size: 16, filled: true, color: p.onErrorContainer),
        const SizedBox(width: 8),
        Expanded(child: Text(message, style: PixelType.bodyMedium.copyWith(color: p.onErrorContainer))),
        const SizedBox(width: 4),
        PixelIconCircle('close', size: 24, iconSize: 16, color: const Color(0x00000000), hoverColor: p.onErrorContainer.withValues(alpha: 0.12), iconColor: p.onErrorContainer, tooltip: 'Dismiss', onPressed: onDismiss),
      ]),
    );
  }
}

class _LastRecording extends StatelessWidget {
  const _LastRecording({required this.take, required this.recorder});
  final RecordingTake take;
  final CameraRecordingController recorder;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Container(
      padding: const EdgeInsets.all(12),
      decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: squircle(16)),
      child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        Row(children: [
          Container(
            width: 36,
            height: 36,
            decoration: ShapeDecoration(color: p.surfaceContainerHigh, shape: squircle(10)),
            child: Center(child: PixelIcon('movie', size: 18, filled: true, color: p.primary)),
          ),
          const SizedBox(width: 10),
          Expanded(
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text('LAST RECORDING', style: PixelType.labelSmall.copyWith(color: p.outline)),
              const SizedBox(height: 2),
              Text(take.fileName, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
              const SizedBox(height: 2),
              Text('${CameraRecordingPlanner.formatElapsed(take.duration)} · ${CameraRecordingPlanner.formatBytes(take.bytes)}',
                  style: PixelType.numeric(11, weight: 600).copyWith(color: p.onSurfaceVariant)),
            ]),
          ),
        ]),
        const SizedBox(height: 10),
        Row(children: [
          Expanded(child: PixelPillButton('Open', icon: 'play_arrow', role: PillRole.tonal, height: 32, fillWidth: true, onPressed: recorder.openLastRecording)),
          const SizedBox(width: 8),
          Expanded(
            child: PixelPillButton(Platform.isWindows ? 'Show in Explorer' : 'Reveal in Finder',
                icon: 'folder_open', role: PillRole.surface, height: 32, fillWidth: true, onPressed: recorder.revealLastRecording),
          ),
        ]),
      ]),
    );
  }
}
