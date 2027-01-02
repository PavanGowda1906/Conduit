// Bluetooth LE finder and the Windows Hello vault lock / proximity lock rows. Each says plainly when this PC or
// build cannot do it, and the vault never flips its state locally: Windows Hello confirms first, the host decides.

import 'dart:async';

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../core/failure_copy.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/surfaces.dart';
import '../settings/settings_widgets.dart';

const noBleAdapterCopy = 'This PC has no Bluetooth LE adapter, so Conduit cannot look for the phone over Bluetooth. USB and Wi-Fi work as usual.';

String bleResultCopy(String? r) => switch (r) {
      null => 'Looks for a paired phone nearby when Wi-Fi discovery cannot find it.',
      'found' => 'Found a paired phone nearby.',
      'noPhoneNearby' => 'No paired phone answered nearby. Check that Bluetooth is on and the phone is close.',
      'noAdapter' => noBleAdapterCopy,
      _ => 'The last search has finished.',
    };

class BleFinderGroup extends StatefulWidget {
  const BleFinderGroup({super.key});

  @override
  State<BleFinderGroup> createState() => _BleFinderGroupState();
}

class _BleFinderGroupState extends State<BleFinderGroup> {
  @override
  void initState() {
    super.initState();
    // BLE is a phone-time domain the env starts once online; Settings needs it while offline too.
    final env = context.envRead;
    if (env.ble.value == null && !env.ble.loading) unawaited(env.ble.start());
  }

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: env.ble,
      builder: (context, _) {
        final s = env.ble.value;
        final available = env.capabilities.bleAvailable && (s?.available ?? true) && s?.lastResult != 'noAdapter';
        final finding = s?.finding ?? false;
        final Widget row;
        if (!available) {
          row = const SettingsInfoRow(title: 'Find the phone over Bluetooth', subtitle: noBleAdapterCopy, trailing: PixelStatusChip('No adapter', icon: 'bluetooth_disabled'));
        } else {
          final adapter = s?.adapterName ?? env.capabilities.bleAdapterName;
          row = SettingsInfoRow(
            title: 'Find the phone over Bluetooth',
            subtitle: [?adapter, finding ? 'Looking for the phone…' : bleResultCopy(s?.lastResult)].join(' · '),
            trailing: finding
                ? PixelPillButton('Stop', icon: 'close', height: 32, onPressed: () => env.messages.run(env.api.stopBleFind))
                : PixelPillButton('Find', icon: 'bluetooth', height: 32, onPressed: () => env.messages.run(env.api.startBleFind)),
          );
        }
        return SettingsGroup(title: 'Bluetooth', rows: [row]);
      },
    );
  }
}

class SecurityGroup extends StatefulWidget {
  const SecurityGroup({super.key});

  @override
  State<SecurityGroup> createState() => _SecurityGroupState();
}

class _SecurityGroupState extends State<SecurityGroup> {
  late final ConduitEnv _env = context.envRead;
  VaultStatus? _vault;
  ConduitFailure? _vaultFailure;
  ProximityLockState? _proximity;
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final v = await _env.api.vaultStatus();
      if (mounted) setState(() => _vault = v);
    } on ConduitFailure catch (f) {
      if (mounted) setState(() => _vaultFailure = f);
    }
    try {
      final p = await _env.api.proximityLockState();
      if (mounted) setState(() => _proximity = p);
    } on ConduitFailure {
      if (mounted) setState(() => _proximity = const ProximityLockState(enabled: false, available: false, engaged: false));
    }
  }

  Future<void> _setVault(bool on) async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      final ok = await _env.api.verifyHello(on ? 'Turn on the Windows Hello lock' : 'Turn off the Windows Hello lock');
      if (!ok) {
        _env.messages.show(const AppMessage('Windows Hello did not confirm. Nothing changed.', tone: MessageTone.warning));
      } else {
        await _env.api.setVaultLockEnabled(on);
        _env.messages.success(on ? 'Windows Hello lock on' : 'Windows Hello lock off');
      }
    } on ConduitFailure catch (f) {
      if (f.code == FailureCode.notSupported) {
        if (mounted) setState(() => _vaultFailure = f);
      } else {
        _env.messages.failure(f);
      }
    }
    if (!mounted) return;
    setState(() => _busy = false);
    // Show what the host says now, never a locally flipped value.
    if (_vaultFailure == null) await _load();
  }

  /// Why the vault switch is off-limits, or null when it can be used.
  String? get vaultDisabledReason {
    if (_vaultFailure?.code == FailureCode.notSupported) return 'Not available on this build yet. Phones and pairing keys stay protected by Windows sign-in.';
    if (_vaultFailure != null) return '${failureTitle(_vaultFailure!.code)}. ${failureHint(_vaultFailure!.code)}';
    final v = _vault;
    if (v == null) return 'Checking Windows Hello…';
    if (!v.helloAvailable) return 'Windows Hello is not set up on this PC. Add a PIN, face or fingerprint in Windows Settings > Accounts > Sign-in options.';
    return null;
  }

  @override
  Widget build(BuildContext context) {
    final reason = vaultDisabledReason;
    final v = _vault;
    final px = _proximity;
    final pxAvailable = px?.available ?? false;
    return SettingsGroup(title: 'Security', rows: [
      SettingsSwitchRow(
        key: const Key('vault-switch'),
        title: 'Require Windows Hello for sensitive actions',
        subtitle: v?.lockEnabled ?? false ? 'On. Forgetting a phone and other sensitive actions ask for Windows Hello first.' : 'Asks for your PIN, face or fingerprint before sensitive actions such as forgetting a phone.',
        value: reason == null && (v?.lockEnabled ?? false),
        enabled: reason == null && !_busy,
        disabledReason: reason,
        onChanged: _setVault,
      ),
      SettingsSwitchRow(
        title: 'Lock this PC when the phone walks away',
        subtitle: px?.engaged ?? false ? 'Watching the phone over Bluetooth LE.' : 'Uses the phone\'s Bluetooth LE signal strength only, never its location.',
        value: pxAvailable && (px?.enabled ?? false),
        enabled: pxAvailable && !_busy,
        disabledReason: !_env.capabilities.bleAvailable
            ? 'Needs a Bluetooth LE adapter, and this PC has none.'
            : 'Not available yet: this is a stretch feature that needs Bluetooth LE and is not in this build.',
        onChanged: (on) async {
          final ok = await _env.messages.run(() => _env.api.setProximityLockEnabled(on));
          if (ok) await _load();
        },
      ),
    ]);
  }
}
