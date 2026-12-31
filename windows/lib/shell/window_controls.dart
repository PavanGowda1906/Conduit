// The native window behind the custom title bar. The runner keeps a real resizable Win32 frame (Aero Snap,
// per-monitor DPI, Narrator); Flutter only hides the caption and draws its own drag area and buttons, which call
// back into the native window here. Tests and fake previews without a window use [NoWindowControls].

import 'package:window_manager/window_manager.dart';

abstract interface class WindowControls {
  Future<void> minimize();
  Future<void> toggleMaximize();
  Future<void> close();
  Future<void> startDragging();
  Future<bool> isMaximized();
}

class NativeWindowControls implements WindowControls {
  const NativeWindowControls();

  @override
  Future<void> minimize() => windowManager.minimize();

  @override
  Future<void> toggleMaximize() async => await windowManager.isMaximized() ? windowManager.unmaximize() : windowManager.maximize();

  /// Close goes through the shell: with close-to-tray on it hides instead (A4 provides the tray).
  @override
  Future<void> close() => windowManager.close();

  @override
  Future<void> startDragging() => windowManager.startDragging();

  @override
  Future<bool> isMaximized() => windowManager.isMaximized();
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
}
