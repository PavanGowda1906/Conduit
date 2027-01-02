// The native window behind the custom title bar. The runner keeps a real resizable Win32 frame (Aero Snap,
// per-monitor DPI, Narrator); Flutter only hides the caption and draws its own drag area and buttons, which call
// back into the native window here. Tests and fake previews without a window use [NoWindowControls].

import 'package:window_manager/window_manager.dart';

abstract interface class WindowControls {
  Future<void> minimize();
  Future<void> toggleMaximize();

  /// Like Alt+F4: hides to the tray when the user wants that, else [quit].
  Future<void> close();
  Future<void> startDragging();
  Future<bool> isMaximized();

  /// Shows the window and brings it forward, also from the tray or minimized.
  Future<void> show();
  Future<void> hide();

  /// Ends the program, after [onClosing]'s `cleanUp`.
  Future<void> quit();

  /// What closing does; set once by the startup widget.
  Future<void> onClosing({required Future<bool> Function() keepInTray, required Future<void> Function() cleanUp});
}

class NativeWindowControls with WindowListener implements WindowControls {
  Future<bool> Function()? _keepInTray;
  Future<void> Function()? _cleanUp;
  bool _quitting = false;

  @override
  Future<void> minimize() => windowManager.minimize();

  @override
  Future<void> toggleMaximize() async => await windowManager.isMaximized() ? windowManager.unmaximize() : windowManager.maximize();

  @override
  Future<void> close() => windowManager.close();

  @override
  Future<void> startDragging() => windowManager.startDragging();

  @override
  Future<bool> isMaximized() => windowManager.isMaximized();

  @override
  Future<void> show() async {
    if (await windowManager.isMinimized()) await windowManager.restore();
    await windowManager.show();
    await windowManager.focus();
  }

  @override
  Future<void> hide() => windowManager.hide();

  @override
  Future<void> quit() async {
    if (_quitting) return;
    _quitting = true;
    // Gone at once; the clean-up may take a moment.
    await windowManager.hide();
    await _cleanUp?.call();
    await windowManager.destroy();
  }

  @override
  Future<void> onClosing({required Future<bool> Function() keepInTray, required Future<void> Function() cleanUp}) async {
    _keepInTray = keepInTray;
    _cleanUp = cleanUp;
    windowManager.addListener(this);
    await windowManager.setPreventClose(true);
  }

  @override
  void onWindowClose() async => await (_keepInTray?.call() ?? false) ? await hide() : await quit();
}

class NoWindowControls implements WindowControls {
  const NoWindowControls();

  @override
  Future<void> minimize() async {}

  @override
  Future<void> toggleMaximize() async {}

  @override
  Future<void> close() async {}

  @override
  Future<void> startDragging() async {}

  @override
  Future<bool> isMaximized() async => false;

  @override
  Future<void> show() async {}

  @override
  Future<void> hide() async {}

  @override
  Future<void> quit() async {}

  @override
  Future<void> onClosing({required Future<bool> Function() keepInTray, required Future<void> Function() cleanUp}) async {}
}
