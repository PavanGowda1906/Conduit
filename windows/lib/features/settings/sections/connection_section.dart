// Settings > Connection: transport mode (setTransportMode), hiding sensitive apps (setHideSensitiveApps) and the
// network cable: off by default; on, Wi-Fi traffic to the phone goes through the wired adapter picked from
// networkAdapters() (setCableInterface). Status lines say what is true now, never what we hope.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../../bridge/conduit_api.dart';
import '../../../core/conduit_env.dart';
import '../../../shell/page.dart';
import '../../../ui/pixel/buttons.dart';
import '../settings_widgets.dart';

String transportModeLabel(TransportMode m) => switch (m) {
      TransportMode.auto => 'Auto',
      TransportMode.usbOnly => 'USB only',
      TransportMode.wifiOnly => 'Wi-Fi only',
    };

String transportModeDetail(TransportMode m) => switch (m) {
      TransportMode.auto => 'USB when the cable is in, encrypted Wi-Fi otherwise.',
      TransportMode.usbOnly => 'Only through the USB cable. Unplugged means offline.',
      TransportMode.wifiOnly => 'Only on the local network, even with the cable in.',
    };

class ConnectionSection extends StatefulWidget {
  const ConnectionSection({super.key});

  @override
  State<ConnectionSection> createState() => _ConnectionSectionState();
}

class _ConnectionSectionState extends State<ConnectionSection> {
  List<NetworkAdapter>? _adapters;
  ConduitFailure? _adapterError;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_adapters == null && _adapterError == null) _loadAdapters();
  }

  Future<void> _loadAdapters() async {
    try {
      final a = await context.envRead.api.networkAdapters();
      if (!mounted) return;
      setState(() {
        _adapters = a;
        _adapterError = null;
      });
    } on ConduitFailure catch (f) {
      if (mounted) setState(() => _adapterError = f);
    }
  }

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: env.settings,
      builder: (context, _) {
        final c = env.currentSettings.connection;
        final wired = [for (final a in _adapters ?? const <NetworkAdapter>[]) if (a.isWired && a.isUp) a];
        NetworkAdapter? chosen;
        for (final a in wired) {
          if (a.index == c.cableInterfaceIndex) chosen = a;
        }
        final cableOn = c.useNetworkCable;
        final String cableStatus;
        if (!cableOn) {
          cableStatus = 'Off. Conduit uses whatever network Windows picks.';
        } else if (chosen == null) {
          cableStatus = 'The chosen adapter is not connected, so Conduit uses whatever network Windows picks.';
        } else {
          final addr = chosen.addresses.isEmpty ? '' : ' (${chosen.addresses.first})';
          cableStatus = 'Wi-Fi traffic to the phone goes through ${chosen.name}$addr from the next connection.';
        }
        final noCable = _adapters != null && wired.isEmpty;
        return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          SettingsGroup(title: 'Transport', rows: [
            SettingsChoiceRow<TransportMode>(
              title: 'Connect over',
              subtitle: transportModeDetail(c.transportMode),
              options: TransportMode.values,
              selected: c.transportMode,
              label: transportModeLabel,
              onSelect: (m) => env.messages.run(() => env.api.setTransportMode(m)),
            ),
          ]),
          const SizedBox(height: 16),
          if (_adapterError != null)
            FailureState(failure: _adapterError!, onRetry: () {
              setState(() => _adapterError = null);
              _loadAdapters();
            })
          else
            SettingsGroup(title: 'Network cable', footer: cableStatus, rows: [
              SettingsSwitchRow(
                title: 'Use a network cable',
                subtitle: 'Send Wi-Fi traffic to the phone through a wired adapter on this PC.',
                value: cableOn,
                enabled: _adapters != null && (cableOn || !noCable),
                disabledReason: _adapters == null ? 'Reading network adapters…' : 'No wired network adapter is connected. Plug in an Ethernet cable to use this.',
                onChanged: (v) => env.messages.run(() => env.api.setCableInterface(v ? wired.first.index : null)),
              ),
              if (cableOn && wired.isNotEmpty)
                SettingsChoiceRow<int>(
                  title: 'Adapter',
                  options: [for (final a in wired) a.index],
                  selected: chosen?.index ?? wired.first.index,
                  label: (i) => wired.firstWhere((a) => a.index == i).name,
                  onSelect: (i) => env.messages.run(() => env.api.setCableInterface(i)),
                ),
              if (_adapters != null)
                SettingsInfoRow(
                  title: 'Adapters on this PC',
                  subtitle: _adapters!.isEmpty ? 'None found.' : _adapters!.map((a) => '${a.name}: ${a.isWired ? 'wired' : 'wireless'}, ${a.isUp ? 'connected' : 'not connected'}').join('\n'),
                  trailing: PixelPillButton('Refresh', icon: 'refresh', role: PillRole.surface, height: 32, onPressed: _loadAdapters),
                ),
            ]),
          const SizedBox(height: 16),
          SettingsGroup(title: 'Privacy', rows: [
            SettingsSwitchRow(
              title: 'Hide sensitive apps',
              subtitle: c.hideSensitiveApps ? 'Banking and sign-in alerts show the app name only.' : 'Alerts from sensitive apps show their full text.',
              value: c.hideSensitiveApps,
              onChanged: (v) => env.messages.run(() => env.api.setHideSensitiveApps(v)),
            ),
          ]),
        ]);
      },
    );
  }
}
