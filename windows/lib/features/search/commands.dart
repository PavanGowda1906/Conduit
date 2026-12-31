// What the Ctrl+K palette can find: the sections, every Settings section and the everyday actions, with a
// small fuzzy matcher (word starts and runs of letters score higher). Pure apart from the closures.

import 'package:flutter/services.dart' show Clipboard, ClipboardData;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../shell/conduit_shell.dart';
import '../../shell/sections.dart';
import '../settings/settings_page.dart';

enum CommandGroup {
  recent('Recent'),
  go('Go to'),
  settings('Settings'),
  actions('Actions');

  const CommandGroup(this.label);

  final String label;
}

class PaletteCommand {
  const PaletteCommand({required this.id, required this.title, required this.group, required this.icon, required this.run, this.keywords = const [], this.shortcut, this.disabledReason});

  /// Stable id ("go.files", "settings.shortcuts", "action.connect"), used for Recent.
  final String id;
  final String title;
  final CommandGroup group;
  final String icon;
  final List<String> keywords;

  /// In-app shortcut shown on the right ("Ctrl+2").
  final String? shortcut;

  /// Why the command cannot run now (shown instead of running it).
  final String? disabledReason;
  final Future<void> Function() run;

  bool get enabled => disabledReason == null;
}

/// Score of one search [term] in [text]: higher is better, null when the letters are not all there in order.
int? fuzzyTermScore(String term, String text) {
  final q = term.toLowerCase(), s = text.toLowerCase();
  if (q.isEmpty) return 0;
  bool wordStart(int i) => i == 0 || !RegExp('[a-z0-9]').hasMatch(s[i - 1]);
  final at = s.indexOf(q);
  if (at >= 0) return 1000 + (wordStart(at) ? 400 : 0) + (at == 0 ? 200 : 0) - at - (s.length - q.length);
  var from = 0, prev = -2, score = 0;
  for (var k = 0; k < q.length; k++) {
    final j = s.indexOf(q[k], from);
    if (j < 0) return null;
    score += j == prev + 1 ? 12 : (wordStart(j) ? 9 : 1);
    prev = j;
    from = j + 1;
  }
  return score;
}

/// Score of [query] for [c] (every word must match the title or a keyword), or null.
int? commandScore(String query, PaletteCommand c) {
  final terms = query.trim().split(RegExp(r'\s+')).where((t) => t.isNotEmpty);
  var total = 0;
  for (final t in terms) {
    final inTitle = fuzzyTermScore(t, c.title);
    final inKeywords = [for (final k in [c.group.label, ...c.keywords]) ?fuzzyTermScore(t, k)].fold<int?>(null, (a, b) => a == null || b > a ? b : a);
    final best = [?inTitle, if (inKeywords != null) inKeywords - 300];
    if (best.isEmpty) return null;
    total += best.reduce((a, b) => a > b ? a : b);
  }
  return total;
}

/// Groups shown for [query]: Recent first while empty, otherwise ordered by each group's best match.
List<(CommandGroup, List<PaletteCommand>)> searchCommands(List<PaletteCommand> all, String query, {List<String> recent = const []}) {
  if (query.trim().isEmpty) {
    final byId = {for (final c in all) c.id: c};
    final rec = [for (final id in recent) ?byId[id]];
    return [
      if (rec.isNotEmpty) (CommandGroup.recent, rec),
      for (final g in [CommandGroup.go, CommandGroup.settings, CommandGroup.actions]) (g, all.where((c) => c.group == g).toList()),
    ];
  }
  final scored = <CommandGroup, List<(int, PaletteCommand)>>{};
  for (final c in all) {
    final s = commandScore(query, c);
    if (s != null) scored.putIfAbsent(c.group, () => []).add((s, c));
  }
  final groups = [
    for (final e in scored.entries) (e.key, (e.value..sort((a, b) => b.$1.compareTo(a.$1))).toList()),
  ]..sort((a, b) => b.$2.first.$1.compareTo(a.$2.first.$1));
  return [for (final (g, list) in groups) (g, [for (final (_, c) in list) c])];
}

const _sectionKeywords = <ShellSection, List<String>>{
  ShellSection.home: ['dashboard', 'battery', 'phone', 'overview'],
  ShellSection.files: ['storage', 'transfers', 'download', 'upload', 'sdcard'],
  ShellSection.apps: ['install', 'apk', 'launch', 'packages'],
  ShellSection.alerts: ['notifications', 'messages'],
  ShellSection.mirror: ['scrcpy', 'screen', 'camera', 'webcam', 'pc mode'],
  ShellSection.activity: ['history', 'problems', 'log'],
  ShellSection.settings: ['preferences', 'options'],
};

const _settingsKeywords = <SettingsSectionId, List<String>>{
  SettingsSectionId.general: ['startup', 'tray', 'start on login', 'minimized'],
  SettingsSectionId.phones: ['pair', 'pairing', 'rename', 'forget', 'qr', 'code'],
  SettingsSectionId.connection: ['usb', 'wifi', 'wireless', 'lan', 'cable', 'adb'],
  SettingsSectionId.alerts: ['notifications', 'toasts', 'quiet'],
  SettingsSectionId.files: ['downloads', 'folder', 'transfers'],
  SettingsSectionId.mirror: ['scrcpy', 'camera', 'bitrate', 'record'],
  SettingsSectionId.shortcuts: ['hotkeys', 'keys', 'keyboard', 'chord'],
  SettingsSectionId.appearance: ['theme', 'colour', 'color', 'dark', 'light', 'look', 'glass', 'pixel', 'wallpaper', 'style', 'theme studio'],
  SettingsSectionId.about: ['diagnostics', 'version', 'problems', 'licences'],
};

/// Every command, built for the current state ([env.online], clipboard sync, the look).
List<PaletteCommand> paletteCommands(ConduitEnv env, ShellNav nav, ShellHooks? hooks) {
  final api = env.api, m = env.messages;
  final offline = env.online ? null : 'Needs a connected phone';
  final a = env.currentSettings.appearance;
  final clip = env.clipboard.value?.enabled ?? false;
  final mirrorOn = switch (env.mirror.value?.phase) { MirrorPhase.running || MirrorPhase.starting => true, _ => false };
  Future<void> patch(AppearanceSettingsPatch p, String done) => m.run(() => env.updateSettings(SettingsPatch(appearance: p)), done: done);
  return [
    for (final s in ShellSection.values)
      PaletteCommand(
        id: 'go.${s.id}',
        title: s.label,
        group: CommandGroup.go,
        icon: s.icon,
        keywords: _sectionKeywords[s] ?? const [],
        shortcut: s.shortcutNumber == null ? 'Ctrl+,' : 'Ctrl+${s.shortcutNumber}',
        run: () async => nav.go(s),
      ),
    for (final s in SettingsSectionId.values)
      PaletteCommand(
        id: 'settings.${s.name}',
        title: s.label,
        group: CommandGroup.settings,
        icon: s.icon,
        keywords: _settingsKeywords[s] ?? const [],
        run: () async => nav.openSettings(s),
      ),
    PaletteCommand(id: 'settings.themeStudio', title: 'Theme Studio', group: CommandGroup.settings, icon: 'palette', keywords: const ['terminal themes', 'colours', 'accent'], run: () async => nav.openSettings(SettingsSectionId.appearance)),
    if (env.online)
      PaletteCommand(id: 'action.disconnect', title: 'Disconnect', group: CommandGroup.actions, icon: 'link_off', run: () => m.run(api.disconnect, done: 'Disconnected'))
    else
      PaletteCommand(id: 'action.connect', title: 'Connect to phone', group: CommandGroup.actions, icon: 'link', keywords: const ['reconnect'], run: () => m.run(api.connect, done: 'Connecting…')),
    PaletteCommand(id: 'action.probe', title: 'Check the connection now', group: CommandGroup.actions, icon: 'refresh', keywords: const ['probe', 'ping', 'retry'], run: () => m.run(api.probeNow, done: 'Checking the connection')),
    PaletteCommand(id: 'action.testAlert', title: 'Send a test alert', group: CommandGroup.actions, icon: 'notifications_active', keywords: const ['notification', 'try'], disabledReason: offline, run: () => m.run(api.sendTestAlert, done: 'Test alert sent')),
    if (mirrorOn)
      PaletteCommand(id: 'action.stopMirror', title: 'Stop mirroring', group: CommandGroup.actions, icon: 'stop_circle', keywords: const ['scrcpy', 'screen'], run: () => m.run(api.stopMirror, done: 'Mirroring stopped'))
    else
      PaletteCommand(
        id: 'action.startMirror',
        title: 'Mirror phone',
        group: CommandGroup.actions,
        icon: 'screen_share',
        keywords: const ['start mirror', 'scrcpy', 'screen'],
        disabledReason: offline,
        run: () async {
          nav.go(ShellSection.mirror);
          final start = hooks?.startMirror;
          if (start != null) return start();
          final phone = env.phones.value?.activePhoneId;
          if (phone != null) await m.run(() => api.startMirror(MirrorRequest(phoneId: phone)), done: 'Mirroring started');
        },
      ),
    if (hooks?.sendToPhone != null)
      PaletteCommand(id: 'action.sendToPhone', title: 'Send to phone…', group: CommandGroup.actions, icon: 'send', keywords: const ['share', 'file', 'text'], disabledReason: offline, run: () async => hooks!.sendToPhone!()),
    PaletteCommand(id: 'action.clipboardToPhone', title: 'Send clipboard to phone', group: CommandGroup.actions, icon: 'content_paste', keywords: const ['copy', 'paste'], disabledReason: offline, run: () => m.run(api.copyClipboardToPhone, done: 'Clipboard sent')),
    PaletteCommand(
      id: 'action.clipboardSync',
      title: clip ? 'Turn clipboard sync off' : 'Turn clipboard sync on',
      group: CommandGroup.actions,
      icon: 'sync_alt',
      keywords: const ['toggle clipboard', 'copy', 'paste'],
      run: () => m.run(() => api.setClipboardSync(!clip), done: clip ? 'Clipboard sync off' : 'Clipboard sync on'),
    ),
    PaletteCommand(id: 'action.dismissAlerts', title: 'Dismiss all alerts', group: CommandGroup.actions, icon: 'clear_all', keywords: const ['clear', 'notifications'], run: () => m.run(api.dismissAllAlerts, done: 'Alerts dismissed')),
    PaletteCommand(
      id: 'action.copyDiagnostics',
      title: 'Copy diagnostics',
      group: CommandGroup.actions,
      icon: 'content_copy',
      keywords: const ['support', 'report', 'problems'],
      // Sanitized text from the core (no serials, content or paths); never logged.
      run: () => m.run(() async => Clipboard.setData(ClipboardData(text: await api.diagnosticsText())), done: 'Diagnostics copied'),
    ),
    PaletteCommand(
      id: 'action.switchLook',
      title: a.look == AppLook.pixel ? 'Switch to Liquid Glass' : 'Switch to Pixel',
      group: CommandGroup.actions,
      icon: 'auto_awesome',
      keywords: const ['look', 'glass', 'pixel', 'appearance'],
      run: () => patch(AppearanceSettingsPatch(look: a.look == AppLook.pixel ? AppLook.liquidGlass : AppLook.pixel), 'Look changed'),
    ),
    PaletteCommand(
      id: 'action.switchMode',
      title: a.colorMode == ColorMode.light ? 'Switch to dark mode' : 'Switch to light mode',
      group: CommandGroup.actions,
      icon: a.colorMode == ColorMode.light ? 'dark_mode' : 'light_mode',
      keywords: const ['theme', 'appearance', 'colour mode'],
      run: () => patch(AppearanceSettingsPatch(colorMode: a.colorMode == ColorMode.light ? ColorMode.dark : ColorMode.light), 'Mode changed'),
    ),
  ];
}
