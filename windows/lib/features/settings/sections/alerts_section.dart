// Settings > Alerts: pop-ups (on, position, how long, Copy code), what Focus does to them, the call panel, and the
// optional generic Windows notification (off by default; an enum only, never alert text).

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../../bridge/conduit_api.dart';
import '../../../core/conduit_env.dart';
import '../../alerts/alerts_page.dart' show focusLabel;
import '../../alerts/overlay_presenter.dart';
import '../../alerts/overlay_preview.dart';
import '../settings_widgets.dart';

class AlertsSettingsSection extends StatelessWidget {
  const AlertsSettingsSection({super.key});

  static String focusBehaviorLabel(FocusBehavior b) => switch (b) {
        FocusBehavior.deliver => 'Show',
        FocusBehavior.queue => 'Hold',
        FocusBehavior.suppress => 'Skip',
      };

  static final _sample = AlertItem(id: 'preview', phoneId: 'preview', appLabel: 'Messages', title: 'Sample alert', body: 'This is how alerts from your phone pop up.', when: DateTime.utc(2026));

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: Listenable.merge([env.settings, env.focus]),
      builder: (context, _) {
        final s = env.currentSettings;
        final a = s.alerts;
        final focus = env.focus.value?.mode ?? FocusMode.normal;
        final focusOn = focus != FocusMode.normal && focus != FocusMode.unknown;
        final toastAvailable = env.capabilities.systemToastAvailable;
        void patch(AlertSettingsPatch p) => patchSettings(context, SettingsPatch(alerts: p));
        const offReason = 'Turn on pop-ups above to change this.';
        return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          SettingsGroup(
            title: 'Pop-ups',
            footer: 'Pop-ups are Conduit\'s own cards on top of other windows. They are never Windows notifications, so Windows keeps no copy of what they say.',
            rows: [
              SettingsSwitchRow(
                title: 'Show alerts as pop-ups',
                subtitle: 'A small card for each new alert. Alerts always stay in the Alerts list.',
                value: a.overlayEnabled,
                onChanged: (v) => patch(AlertSettingsPatch(overlayEnabled: v)),
              ),
              SettingsChoiceRow<OverlayPosition>(
                title: 'Position',
                subtitle: 'On the main screen.',
                options: OverlayPosition.values,
                selected: a.overlayPosition,
                label: positionLabel,
                onSelect: (v) => patch(AlertSettingsPatch(overlayPosition: v)),
                enabled: a.overlayEnabled,
                disabledReason: offReason,
              ),
              SettingsSliderRow(
                title: 'Stay on screen for',
                value: a.overlayTimeout.inSeconds.clamp(3, 15).toDouble(),
                min: 3,
                max: 15,
                step: 1,
                valueLabel: (v) => '${v.round()} s',
                onChanged: (v) => patch(AlertSettingsPatch(overlayTimeout: Duration(seconds: v.round()))),
              ),
              SettingsSwitchRow(
                title: 'Copy code button',
                subtitle: 'Alerts with a one-time code get a Copy button. Codes are never saved or logged.',
                value: a.otpActions,
                onChanged: (v) => patch(AlertSettingsPatch(otpActions: v)),
              ),
              Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                const SettingsInfoRow(title: 'Preview', subtitle: 'What a pop-up looks like with these settings.'),
                const SizedBox(height: 12),
                OverlayPreview(spec: alertOverlaySpec(_sample, s)),
              ]),
            ],
          ),
          const SizedBox(height: 16),
          SettingsGroup(title: 'Focus', rows: [
            SettingsChoiceRow<FocusBehavior>(
              title: 'While Windows Focus is on',
              subtitle: '${switch (a.focusModeBehavior) {
                FocusBehavior.deliver => 'Pop-ups show as usual.',
                FocusBehavior.queue => 'Pop-ups wait; the Alerts page offers to show them.',
                FocusBehavior.suppress => 'No pop-ups; alerts still arrive in the list.',
              }} Covers Do not disturb, presenting and full-screen apps. Now: ${focusOn ? focusLabel(focus) : 'off'}.',
              options: FocusBehavior.values,
              selected: a.focusModeBehavior,
              label: focusBehaviorLabel,
              onSelect: (v) => patch(AlertSettingsPatch(focusModeBehavior: v)),
              enabled: a.overlayEnabled,
              disabledReason: offReason,
            ),
          ]),
          const SizedBox(height: 16),
          SettingsGroup(title: 'Calls', rows: [
            SettingsSwitchRow(
              title: 'Call panel',
              subtitle: 'Answer or decline when the phone rings, even while Focus is on. The phone does not share who is calling.',
              value: a.callOverlayEnabled,
              onChanged: (v) => patch(AlertSettingsPatch(callOverlayEnabled: v)),
            ),
          ]),
          const SizedBox(height: 16),
          SettingsGroup(
            title: 'Windows notifications',
            footer: 'Windows keeps every notification in Action Center history, so this one only ever says "New alert on your phone" or "Incoming call", never who or what.',
            rows: [
              SettingsSwitchRow(
                title: 'Also show a generic Windows notification',
                subtitle: 'Off by default. At most one per burst of alerts.',
                value: a.genericSystemToast && toastAvailable,
                onChanged: (v) => patch(AlertSettingsPatch(genericSystemToast: v)),
                enabled: toastAvailable,
                disabledReason: 'Windows notifications are not available to Conduit on this PC. Pop-ups still work.',
              ),
            ],
          ),
        ]);
      },
    );
  }
}
