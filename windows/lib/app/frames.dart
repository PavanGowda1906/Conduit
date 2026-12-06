// Waiting for a laid-out frame in the helper windows (toasts, PC Mode taskbar), which measure their
// content before they size and show their window.

import 'dart:io' show Platform;

import 'package:flutter/scheduler.dart';
import 'package:flutter/widgets.dart';

/// Completes after the next frame has been laid out. On Linux an unmapped GTK window gets no
/// vsync, so `endOfFrame` alone would wait forever while the window is hidden; a warm-up frame
/// lays it out without one (Windows and macOS keep ticking hidden windows).
Future<void> laidOutFrame({required bool windowVisible, bool? linux}) {
  final done = WidgetsBinding.instance.endOfFrame;
  if ((linux ?? Platform.isLinux) && !windowVisible) {
    SchedulerBinding.instance.scheduleWarmUpFrame();
  }
  return done;
}
