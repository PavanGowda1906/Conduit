// PC Mode tab: setup and start/stop of the Android desktop on a virtual display (the window itself is drawn by
// the native PC Mode host), its app windows (open, focus, close), the phone's levels with honest
// availability, and the Game Mode explanation (it arrives with the PC Mode host).

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../shell/page.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/controls.dart';
import '../settings/settings_widgets.dart';
import 'mirror_widgets.dart';

const _sizes = [(1280, 800), (1600, 900), (1920, 1080), (2560, 1440)];
const _dpis = <int?>[null, 160, 200, 240, 320];

String taskbarLabel(TaskbarPosition t) => switch (t) {
      TaskbarPosition.bottom => 'Bottom',
      TaskbarPosition.top => 'Top',
      TaskbarPosition.left => 'Left',
      TaskbarPosition.right => 'Right',
    };

class PcModeTab extends StatefulWidget {
  const PcModeTab({super.key});

  @override
  State<PcModeTab> createState() => _PcModeTabState();
}

class _PcModeTabState extends State<PcModeTab> {
  int _monitor = 0;
  bool _match = true;
  (int, int) _size = (1920, 1080);
  int? _dpi;
  bool _keepAwake = true;
  TaskbarPosition _taskbar = TaskbarPosition.bottom;
  bool _busy = false;

  Future<void> _guard(Future<void> Function() f) async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      await f();
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _start() => _guard(() async {
        final env = context.envRead;
        final phone = activePhoneId(env);
        if (phone == null) return env.messages.failure(const ConduitFailure.notPaired());
        await env.messages.run(() => env.api.startPcMode(PcModeRequest(
              phoneId: phone,
              monitorIndex: _monitor,
              matchMonitorResolution: _match,
              customWidth: _match ? null : _size.$1,
              customHeight: _match ? null : _size.$2,
              dpi: _match ? null : _dpi,
              keepAwake: _keepAwake,
              taskbarPosition: _taskbar,
            )));
      });

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: Listenable.merge([env.pcMode, env.appWindows, env.deviceLevels, env.apps, env.remotePc]),
      builder: (context, _) {
        final pc = env.pcMode.value;
        return TwoColumns(
          left: [_pcGroup(env, pc), _gameGroup()],
          right: [if (pc?.active ?? false) _windowsGroup(env, pc!), _levelsGroup(env)],
        );
      },
    );
  }

  Widget _pcGroup(ConduitEnv env, PcModeState? pc) {
    if (pc == null) return env.pcMode.error != null ? FailureState(failure: env.pcMode.error!, onRetry: env.pcMode.refresh) : const LoadingState(label: 'Reading PC Mode…');
    final monitors = env.remotePc.value?.monitorCount ?? 1;
    final live = pc.active || isLive(pc.phase);
    final windows = env.appWindows.value?.length ?? 0;
    return SettingsGroup(title: 'PC Mode', rows: [
      StatusHeader(
        icon: 'desktop_windows',
        title: 'PC Mode',
        subtitle: 'An Android desktop from the phone, in its own window on this PC.',
        status: phaseLabel(pc.phase),
        tone: phaseTone(pc.phase),
        highlighted: pc.phase == MirrorPhase.running,
      ),
      if (live) ...[
        NoteText(
          pc.phase == MirrorPhase.starting
              ? 'Making a display on the phone. The PC Mode window opens in a moment.'
              : 'Running on monitor ${(pc.monitorIndex ?? 0) + 1}. Apps open in the PC Mode window; the phone screen stays free.',
          icon: 'open_in_new',
        ),
        if (pc.phase == MirrorPhase.running) SettingsInfoRow(title: 'App windows', subtitle: '${windows > pc.windowCount ? windows : pc.windowCount} open'),
      ] else ...[
        if (monitors > 1)
          SettingsChoiceRow<int>(
            title: 'Monitor',
            options: [for (var i = 0; i < monitors; i++) i],
            selected: _monitor.clamp(0, monitors - 1),
            label: (i) => i == 0 ? 'Monitor 1 (main)' : 'Monitor ${i + 1}',
            onSelect: (i) => setState(() => _monitor = i),
          )
        else
          const SettingsInfoRow(title: 'Monitor', subtitle: 'Opens on the main monitor.'),
        SettingsSwitchRow(
          title: 'Match the monitor',
          subtitle: 'Uses the monitor\'s resolution and scale for the phone desktop.',
          value: _match,
          onChanged: (v) => setState(() => _match = v),
        ),
        if (!_match) ...[
          SettingsChoiceRow<(int, int)>(title: 'Size', options: _sizes, selected: _size, label: (s) => '${s.$1}×${s.$2}', onSelect: (s) => setState(() => _size = s)),
          SettingsChoiceRow<int?>(
            title: 'Density',
            subtitle: 'Higher makes text and buttons bigger.',
            options: _dpis,
            selected: _dpi,
            label: (d) => d == null ? 'Auto' : '$d dpi',
            onSelect: (d) => setState(() => _dpi = d),
          ),
        ],
        SettingsSwitchRow(title: 'Keep this PC awake', subtitle: 'While PC Mode is open.', value: _keepAwake, onChanged: (v) => setState(() => _keepAwake = v)),
        SettingsChoiceRow<TaskbarPosition>(
          title: 'Taskbar',
          options: TaskbarPosition.values,
          selected: _taskbar,
          label: taskbarLabel,
          onSelect: (t) => setState(() => _taskbar = t),
        ),
      ],
      if (pc.lastError != null) FailureLine(pc.lastError!),
      ActionRow([
        if (live)
          pill('Stop PC Mode', icon: 'stop_circle', role: PillRole.destructive, onPressed: _busy || pc.phase == MirrorPhase.stopping ? null : () => _guard(() => env.messages.run(env.api.stopPcMode, done: 'PC Mode stopped')))
        else
          pill('Start PC Mode', icon: 'play_arrow', role: PillRole.primary, onPressed: _busy ? null : _start),
      ]),
    ]);
  }

  Widget _windowsGroup(ConduitEnv env, PcModeState pc) {
    final p = context.palette;
    final list = env.appWindows.value ?? const <AppWindowInfo>[];
    final open = {for (final w in list) w.packageName};
    final apps = (env.apps.value ?? const <AppEntry>[]).where((a) => a.isSystem != true && !open.contains(a.packageName) && a.packageName != 'com.conduit.companion').take(6).toList();
    return SettingsGroup(title: 'App windows', rows: [
      if (list.isEmpty)
        NoteText(pc.windowCount > 0
            ? '${pc.windowCount} app window${pc.windowCount == 1 ? '' : 's'} open in PC Mode. The list fills in when a window opens, moves or closes.'
            : 'No app windows yet. Open one below or from the PC Mode start menu.'),
      for (final w in list)
        SettingsInfoRow(
          title: w.title,
          subtitle: w.isFocused ? 'In front' : null,
          trailing: Row(mainAxisSize: MainAxisSize.min, children: [
            if (!w.isFocused) Padding(padding: const EdgeInsets.only(right: 8), child: PixelPillButton('Bring to front', key: ValueKey('focus-${w.windowId}'), height: 32, onPressed: () => env.messages.run(() => env.api.focusAppWindow(w.windowId)))),
            PixelPillButton('Close', key: ValueKey('close-${w.windowId}'), height: 32, role: PillRole.surface, onPressed: () => env.messages.run(() => env.api.closeAppWindow(w.windowId), done: '${w.title} closed')),
          ]),
        ),
      if (apps.isNotEmpty)
        Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text('Open an app', style: PixelType.labelLarge.copyWith(color: p.onSurface)),
          const SizedBox(height: 10),
          Wrap(spacing: 8, runSpacing: 8, children: [
            for (final a in apps) PixelFilterChip(a.label, selected: false, icon: 'open_in_new', onTap: () => env.messages.run(() => env.api.openAppWindow(a.packageName), done: 'Opening ${a.label}')),
          ]),
        ]),
    ]);
  }

  Widget _levelsGroup(ConduitEnv env) {
    final l = env.deviceLevels.value;
    final all = l?.levelsAvailable ?? false;
    const notShared = 'The phone has not shared its levels. Update the Conduit app on the phone.';
    return SettingsGroup(title: 'Phone levels', rows: [
      LevelRow(
        title: 'Media volume',
        icon: 'volume_up',
        value: l?.mediaVolume,
        enabled: all && l!.volumeAvailable,
        disabledReason: all ? 'This phone does not let apps change the media volume.' : notShared,
        onCommit: (v) => env.messages.run(() => env.api.setMediaVolume(v)),
      ),
      LevelRow(
        title: 'Brightness',
        icon: 'light_mode',
        value: l?.brightness,
        enabled: all && l!.brightnessAvailable,
        disabledReason: all ? 'Allow “Modify system settings” for Conduit on the phone to change brightness.' : notShared,
        onCommit: (v) => env.messages.run(() => env.api.setBrightness(v)),
      ),
    ]);
  }

  Widget _gameGroup() => SettingsGroup(
        title: 'Game Mode',
        footer: 'Keys go to the phone only while a Game Mode window is open and in front. Closing it releases every key.',
        rows: [
          const StatusHeader(icon: 'keyboard', title: 'Game Mode', subtitle: 'Play phone games with the keyboard and mouse.', status: 'Coming'),
          const NoteText('Each key is mapped to a spot on the phone screen: WASD moves a joystick, the mouse aims, and other keys tap buttons you place over the game. Each game keeps its own map.'),
          const ActionRow(note: 'Game Mode arrives with the PC Mode host. Until then nothing here sends keys to the phone.', [PixelPillButton('Start Game Mode', icon: 'keyboard', enabled: false)]),
        ],
      );
}
