// Settings > Mirror & Camera: the defaults every mirror session starts with (AppSettings.mirror.options), keeping
// this PC awake, the engine (the built-in one only where this PC has it) and wireless mirroring.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../../bridge/conduit_api.dart';
import '../../../core/conduit_env.dart';
import '../../mirror/mirror_widgets.dart';
import '../settings_widgets.dart';

class MirrorSettingsSection extends StatelessWidget {
  const MirrorSettingsSection({super.key});

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: env.settings,
      builder: (context, _) {
        final m = env.currentSettings.mirror;
        final o = m.options;
        final native = env.capabilities.nativeMirrorAvailable;
        return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          SettingsGroup(title: 'Picture', footer: 'Lower values use less of the cable or Wi-Fi and the phone\'s battery.', rows: [
            SettingsChoiceRow<int?>(
              title: 'Size',
              subtitle: 'The longest side of the picture. “Phone” keeps the phone\'s own resolution.',
              options: sizeChoices,
              selected: o.maxSize,
              label: sizeLabel,
              onSelect: (v) => saveOptions(context, copyOptions(o, maxSize: v)),
            ),
            SettingsChoiceRow<int?>(title: 'Bitrate', options: bitrateChoices, selected: o.bitrate, label: bitrateLabel, onSelect: (v) => saveOptions(context, copyOptions(o, bitrate: v))),
            SettingsChoiceRow<int?>(title: 'Frame rate', options: fpsChoices, selected: o.maxFps, label: fpsLabel, onSelect: (v) => saveOptions(context, copyOptions(o, maxFps: v))),
          ]),
          const SizedBox(height: 16),
          SettingsGroup(title: 'While mirroring', rows: [
            ...rotationAndToggleRows(context, o),
            SettingsSwitchRow(
              title: 'Keep this PC awake',
              subtitle: 'This PC does not sleep while a mirror, camera or PC Mode window is open.',
              value: m.keepAwake,
              onChanged: (v) => patchSettings(context, SettingsPatch(mirror: MirrorSettingsPatch(keepAwake: v))),
            ),
          ]),
          const SizedBox(height: 16),
          SettingsGroup(title: 'Engine', rows: [
            if (native)
              SettingsChoiceRow<MirrorEngine>(
                title: 'Mirroring engine',
                subtitle: 'Built-in decodes on this PC\'s graphics chip; scrcpy is the bundled, tried one.',
                options: MirrorEngine.values,
                selected: m.engine,
                label: engineLabel,
                onSelect: (e) => patchSettings(context, SettingsPatch(mirror: MirrorSettingsPatch(engine: e))),
              )
            else
              const SettingsInfoRow(
                title: 'Mirroring engine: scrcpy',
                subtitle: 'The built-in engine is not available on this PC or build, so Conduit uses the bundled scrcpy.',
              ),
          ]),
          const SizedBox(height: 16),
          SettingsGroup(
            title: 'Wireless',
            footer: 'Uses the phone\'s adb port 5555 through the encrypted tunnel only, and leaves that port as it is for other tools such as Shizuku.',
            rows: [
              SettingsSwitchRow(
                title: 'Mirror over Wi-Fi',
                subtitle: 'When no cable is plugged in. Needs the cable once to turn on.',
                value: env.currentSettings.connection.wirelessScrcpyEnabled ?? true,
                onChanged: (v) => patchSettings(context, SettingsPatch(connection: ConnectionSettingsPatch(wirelessScrcpyEnabled: v))),
              ),
            ],
          ),
        ]);
      },
    );
  }
}
