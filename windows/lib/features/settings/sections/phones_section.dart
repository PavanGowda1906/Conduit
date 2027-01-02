// Settings > Phones: paired phones (switch, rename, forget), pairing with a code or a QR code, guided phone setup,
// the Bluetooth LE finder and the Windows Hello lock. Zero-click USB offers appear app-wide (UsbOfferListener).

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../../bridge/conduit_api.dart';
import '../../../core/conduit_env.dart';
import '../../../theme/pixel_theme.dart';
import '../../../theme/typography.dart';
import '../../../ui/pixel/buttons.dart';
import '../../../ui/pixel/surfaces.dart';
import '../../phones/ble_and_security.dart';
import '../../phones/pairing_panel.dart';
import '../../phones/phone_roster_view.dart';
import '../../phones/phone_setup.dart';

class PhonesSection extends StatefulWidget {
  const PhonesSection({super.key});

  @override
  State<PhonesSection> createState() => PhonesSectionState();
}

class PhonesSectionState extends State<PhonesSection> {
  PairingMethod? _pairing;

  /// Opens the code or QR pairing panel (also used by "Add phone" entry points).
  void startPairing(PairingMethod m) => setState(() => _pairing = m);

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final p = context.palette;
    return ListenableBuilder(
      listenable: env.phones,
      builder: (context, _) {
        final phones = env.phones.value?.phones ?? const <PairedPhone>[];
        final m = _pairing;
        final buttons = Wrap(spacing: 8, runSpacing: 8, children: [
          PixelPillButton('Pair with a code', icon: 'key', role: phones.isEmpty ? PillRole.primary : PillRole.tonal, onPressed: () => startPairing(PairingMethod.code)),
          PixelPillButton('Pair with a QR code', icon: 'qr_code_2', onPressed: () => startPairing(PairingMethod.qr)),
        ]);
        final Widget add;
        if (m != null) {
          add = PairingPanel(key: ValueKey(m), method: m, onClose: () => setState(() => _pairing = null));
        } else if (phones.isEmpty) {
          add = PixelCard(
            child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
              const PixelEmptyState(icon: 'mobile_off', title: 'No phone paired', message: 'Pair a phone to get its alerts, files, clipboard and screen on this PC. Install Conduit on the phone first.'),
              Center(child: buttons),
              const SizedBox(height: 8),
            ]),
          );
        } else {
          add = Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 8, 16, 8),
              child: Semantics(header: true, child: Text('Add a phone', style: PixelType.labelLarge.copyWith(color: p.primary))),
            ),
            PixelSegmentedGroup(children: [
              PixelGroupRow(
                position: SegmentPosition.single,
                child: Row(children: [
                  Expanded(child: Text('A code is a link you copy on the phone. A QR code is scanned with the phone on the same Wi-Fi.', style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant))),
                  const SizedBox(width: 12),
                  buttons,
                ]),
              ),
            ]),
          ]);
        }
        return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          if (phones.isNotEmpty) ...[const PhoneRosterView(), const SizedBox(height: 16)],
          add,
          const SizedBox(height: 16),
          const PhoneSetupChecklist(),
          const SizedBox(height: 16),
          const BleFinderGroup(),
          const SizedBox(height: 16),
          const SecurityGroup(),
        ]);
      },
    );
  }
}
