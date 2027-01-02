// Settings > General: start with Windows, start minimized, close to tray (AppSettings.shell, which the shell
// hands to the host through ShellConfig), clipboard sync, keep this PC awake while mirroring, and the Windows
// media controls (SMTC) toggle, which is off by default: other programs on the PC can read what shows there.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../../bridge/conduit_api.dart';
import '../../../core/conduit_env.dart';
import '../../windows_exclusive/windows_integration_settings.dart';
import '../settings_widgets.dart';

class GeneralSection extends StatelessWidget {
  const GeneralSection({super.key});

  static const smtcReason = 'The Windows media controls are not available to Conduit on this PC.';

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: Listenable.merge([env.settings, env.clipboard, env.power]),
      builder: (context, _) {
        final s = env.currentSettings;
        final sh = s.shell;
        void shell(ShellSettingsPatch p) => patchSettings(context, SettingsPatch(shell: p));
        final clipOn = env.clipboard.value?.enabled ?? s.clipboard.syncEnabled;
        final held = env.power.value?.keepAwakeHeld ?? false;
        return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          SettingsGroup(
            title: 'Startup & tray',
            footer: 'Applied by Windows when you sign in or close the window.',
            rows: [
              SettingsSwitchRow(
                title: 'Start with Windows',
                subtitle: 'Opens Conduit when you sign in.',
                value: sh.startOnLogin,
                onChanged: (v) => shell(ShellSettingsPatch(startOnLogin: v)),
              ),
              SettingsSwitchRow(
                title: 'Start minimized',
                subtitle: 'Starts in the notification area instead of opening the window.',
                value: sh.startMinimized,
                onChanged: (v) => shell(ShellSettingsPatch(startMinimized: v)),
              ),
              SettingsSwitchRow(
                title: 'Close to tray',
                subtitle: sh.closeToTray ? 'Closing the window keeps Conduit running in the notification area.' : 'Closing the window quits Conduit.',
                value: sh.closeToTray,
                onChanged: (v) => shell(ShellSettingsPatch(closeToTray: v)),
              ),
            ],
          ),
          const SizedBox(height: 16),
          SettingsGroup(title: 'Clipboard', rows: [
            SettingsSwitchRow(
              title: 'Sync clipboard',
              subtitle: 'Copy on one device, paste on the other. Phone content never enters Windows clipboard history.',
              value: clipOn,
              onChanged: (v) => env.messages.run(() => env.api.setClipboardSync(v)),
            ),
          ]),
          const SizedBox(height: 16),
          SettingsGroup(title: 'Power & media', rows: [
            SettingsSwitchRow(
              title: 'Keep this PC awake while mirroring',
              subtitle: held ? 'Holding this PC awake now.' : 'Stops sleep only while a mirror or camera session runs.',
              value: s.mirror.keepAwake,
              onChanged: (v) => patchSettings(context, SettingsPatch(mirror: MirrorSettingsPatch(keepAwake: v))),
            ),
            SettingsSwitchRow(
              title: 'Phone media in Windows media controls',
              subtitle: 'Shows what the phone plays in the Windows volume flyout and media keys. Other programs on this PC can read it there.',
              value: sh.mediaControls && env.capabilities.smtcAvailable,
              enabled: env.capabilities.smtcAvailable,
              disabledReason: smtcReason,
              onChanged: (v) => shell(ShellSettingsPatch(mediaControls: v)),
            ),
          ]),
          const SizedBox(height: 16),
          // Send to phone in Explorer, the Share sheet, jump list, taskbar badge, phone drive (honest while off).
          const WindowsIntegrationSettings(),
        ]);
      },
    );
  }
}
