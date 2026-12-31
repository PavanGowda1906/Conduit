// Settings rows for the Windows-only entry points (W-P3-01/02/03/10): Explorer "Send to phone", the Share sheet,
// the taskbar jump list and connection badge, and the phone drive in File Explorer. Built on D15
// shellIntegrationStatus + cloudFilesStatus; every row stays visible and says why while it is not available.
//
// Place it in any settings section: `const WindowsIntegrationSettings()`.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../settings/settings_widgets.dart';
import 'shell_files_listener.dart' show laterWindowsUpdate;

class WindowsIntegrationSettings extends StatefulWidget {
  const WindowsIntegrationSettings({super.key});

  static String title(ShellIntegrationKind k) => switch (k) {
        ShellIntegrationKind.sendToPhone => 'Send to phone in File Explorer',
        ShellIntegrationKind.shareTarget => 'Conduit in the Windows Share sheet',
        ShellIntegrationKind.jumpList => 'Taskbar jump list',
        ShellIntegrationKind.overlayIcon => 'Connection badge on the taskbar icon',
      };

  static String subtitle(ShellIntegrationKind k) => switch (k) {
        ShellIntegrationKind.sendToPhone => 'Right-click files, then Send to Conduit. You confirm before anything uploads.',
        ShellIntegrationKind.shareTarget => 'Share links and files from other apps to the phone.',
        ShellIntegrationKind.jumpList => 'Right-click Conduit on the taskbar for Mirror phone, Send file and Settings.',
        ShellIntegrationKind.overlayIcon => 'Connected, searching or a problem, at a glance.',
      };

  @override
  State<WindowsIntegrationSettings> createState() => _WindowsIntegrationSettingsState();
}

class _WindowsIntegrationSettingsState extends State<WindowsIntegrationSettings> {
  ShellIntegrationStatus? _shell;
  CloudFilesStatus? _cloud;
  bool _loaded = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    final api = context.envRead.api;
    ShellIntegrationStatus? shell;
    CloudFilesStatus? cloud;
    try {
      shell = await api.shellIntegrationStatus();
    } on ConduitFailure {
      shell = null;
    }
    try {
      cloud = await api.cloudFilesStatus();
    } on ConduitFailure {
      cloud = null;
    }
    if (!mounted) return;
    setState(() {
      _shell = shell;
      _cloud = cloud;
      _loaded = true;
    });
  }

  Future<void> _run(Future<void> Function() action) async {
    await context.envRead.messages.run(action);
    await _load();
  }

  String _reason(ShellIntegrationKind k, HostCapabilities caps) {
    if (!_loaded) return 'Checking…';
    if (k == ShellIntegrationKind.shareTarget && !caps.msixPackaged) return 'Needs the packaged (MSIX) Conduit. $laterWindowsUpdate';
    return laterWindowsUpdate;
  }

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final caps = env.capabilities;
    final cloud = _cloud;
    final cloudOn = (cloud?.available ?? false) && caps.cloudFilesAvailable;
    return SettingsGroup(
      title: 'Windows integration',
      footer: 'Conduit adds these for your Windows account only and removes them when it is uninstalled. '
          'They never put phone content into Recent files, Search or Action Center.',
      rows: [
        for (final k in ShellIntegrationKind.values)
          Builder(builder: (context) {
            // shellIntegrationStatus reports one kind today; any other kind counts as not reported (not available).
            final s = _shell?.kind == k ? _shell : null;
            final on = s?.available ?? false;
            return SettingsSwitchRow(
              title: WindowsIntegrationSettings.title(k),
              subtitle: WindowsIntegrationSettings.subtitle(k),
              value: on && s!.enabled,
              enabled: on,
              disabledReason: _reason(k, caps),
              onChanged: (v) => _run(() => env.api.setShellIntegrationEnabled(k, v)),
            );
          }),
        SettingsSwitchRow(
          title: 'Phone drive in File Explorer',
          subtitle: "Browse the phone's storage under This PC.",
          value: cloudOn && cloud!.mounted,
          enabled: cloudOn,
          disabledReason: _loaded ? laterWindowsUpdate : 'Checking…',
          onChanged: (v) => _run(() => env.api.setCloudFilesMountEnabled(v)),
        ),
      ],
    );
  }
}
