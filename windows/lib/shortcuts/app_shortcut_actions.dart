// The app-level shortcut actions that exist today (ShortcutCoordinator.performApp). Navigation and
// Open Settings are registered by the workspace (it owns the selected section); Focus Search by the
// screens that have a search field. Mirror, Camera, PC Mode, Mount, screenshot, screen-off and Quick
// Settings actions are registered by those features when they land; until then they are no-ops.

import 'package:window_manager/window_manager.dart';

import '../app/env.dart';
import 'keyboard_shortcuts.dart';

/// Registers the app actions and starts the dispatcher. Call once the window is ready.
void startShortcuts(AppEnv env) {
  final shortcuts = env.shortcuts;
  shortcuts.register(ShortcutAction.toggleWorkspace, _toggleWorkspace);
  shortcuts.register(ShortcutAction.toggleClipboardSync, () => env.clipboard.setAutoSync(!env.clipboard.autoSync));
  shortcuts.register(ShortcutAction.toggleMirror, env.toggleMirror);
  shortcuts.register(ShortcutAction.toggleCamera, env.toggleCamera);
  shortcuts.start();
}

/// Hides the workspace when it is in front (to the tray, like closing it), otherwise shows it.
Future<void> _toggleWorkspace() async {
  if (await windowManager.isVisible() && await windowManager.isFocused()) {
    await windowManager.hide();
  } else {
    await windowManager.show();
    await windowManager.focus();
  }
}
