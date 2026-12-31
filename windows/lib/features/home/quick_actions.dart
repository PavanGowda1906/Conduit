// Home: quick actions. Clipboard sync (metadata only: direction and kind, never the content), copy the PC
// clipboard now, open Mirror & Camera, Files, the keep-awake indicator and the start / tray settings link.
// A tile that cannot act says why in its subtitle.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../shell/conduit_shell.dart';
import '../../shell/sections.dart';
import '../../ui/pixel/controls.dart';
import '../settings/settings_page.dart';

/// One line about the clipboard from its metadata. Never the content.
String clipboardLine(ClipboardStatus? c) {
  if (c == null) return 'Reading clipboard status…';
  if (!c.enabled) return 'Off';
  final paused = switch (c.pausedReason) {
    null || 'disabled' => null,
    'phoneOffline' => 'Paused while the phone is offline',
    'concealed' => 'Skipped a hidden item',
    'oversized' => 'Skipped an item that is too large',
    _ => 'Paused',
  };
  if (paused != null) return paused;
  final kind = c.lastKind == ClipboardKind.image ? ' (image)' : '';
  return switch (c.lastDirection) {
    ClipboardDirection.toPhone => 'Copied to phone$kind',
    ClipboardDirection.fromPhone => 'Copied from phone$kind',
    null => 'On · nothing copied yet',
  };
}

class QuickActions extends StatelessWidget {
  const QuickActions({super.key});

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final nav = ShellNav.of(context);
    return ListenableBuilder(
      listenable: Listenable.merge([env.clipboard, env.power, env.settings, env.session]),
      builder: (context, _) {
        final clip = env.clipboard.value;
        final on = clip?.enabled ?? env.currentSettings.clipboard.syncEnabled;
        final online = env.online;
        final shell = env.currentSettings.shell;
        final awake = env.power.value?.keepAwakeHeld ?? false;
        final keepAwake = env.currentSettings.mirror.keepAwake;
        final tiles = <Widget>[
          PixelQuickTile(
            title: 'Clipboard sync',
            subtitle: clipboardLine(clip),
            icon: 'content_paste',
            active: on,
            onTap: () => env.messages.run(() => env.api.setClipboardSync(!on), done: on ? 'Clipboard sync off' : 'Clipboard sync on'),
          ),
          PixelQuickTile(
            title: 'Copy clipboard to phone',
            subtitle: !online ? 'Connect the phone first' : (on ? 'Sends what you copied on this PC' : 'Turn on clipboard sync first'),
            icon: 'content_copy',
            active: false,
            enabled: online && on,
            onTap: () => env.messages.run(env.api.copyClipboardToPhone, done: 'Copied to phone'),
          ),
          PixelQuickTile(
            title: 'Mirror & Camera',
            subtitle: 'Mirror the screen or use the camera',
            icon: 'screen_share',
            active: false,
            onTap: () => nav.go(ShellSection.mirror),
          ),
          PixelQuickTile(
            title: 'Phone files',
            subtitle: 'Browse and transfer',
            icon: 'folder',
            active: false,
            onTap: () => nav.go(ShellSection.files),
          ),
          PixelQuickTile(
            title: 'Keep awake',
            subtitle: awake ? 'Holding this PC awake' : (keepAwake ? 'On while mirroring' : 'Off'),
            icon: 'bolt',
            active: awake,
            onTap: () => nav.openSettings(SettingsSectionId.general),
          ),
          PixelQuickTile(
            title: 'Start & tray',
            subtitle: '${shell.startOnLogin ? 'Starts with Windows' : 'Starts when opened'} · ${shell.closeToTray ? 'closes to tray' : 'closing quits'}',
            icon: 'power_settings_new',
            active: false,
            onTap: () => nav.openSettings(SettingsSectionId.general),
          ),
        ];
        return LayoutBuilder(builder: (context, c) {
          final cols = c.maxWidth >= 560 ? 2 : 1;
          final w = (c.maxWidth - 12 * (cols - 1)) / cols;
          return Wrap(spacing: 12, runSpacing: 12, children: [for (final t in tiles) SizedBox(width: w, child: t)]);
        });
      },
    );
  }
}
