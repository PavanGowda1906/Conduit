// Port of macos/Conduit/Scrcpy/CameraDisplayRotation.swift: client-side rotation for the phone
// camera preview. The patched macOS scrcpy client rotates its window at runtime (SIGUSR1/SIGUSR2);
// stock scrcpy (and every Windows build) relaunches with a new `--capture-orientation` instead.

abstract final class CameraDisplayRotation {
  /// Snaps an arbitrary physical angle to the nearest 90° quadrant (0, 90, 180, 270).
  static int quadrant(int degrees) => ((degrees % 360 + 45) ~/ 90 % 4) * 90;

  /// Clockwise 90° display steps (0...3) that keep the preview upright relative to the orientation
  /// it was launched with. Back lenses follow the device rotation; front lenses mirror it.
  static int targetSteps({required bool isFront, required int launchDegrees, required int currentDegrees}) {
    final launch = quadrant(launchDegrees);
    final current = quadrant(currentDegrees);
    var delta = (current - launch + 360) % 360;
    if (delta > 180) delta -= 360;
    // Swift's `/` truncates toward zero, like `~/`.
    final steps = ((delta ~/ 90) + 4) % 4;
    return isFront ? (4 - steps) % 4 : steps;
  }

  /// Shortest signed number of 90° steps (-2...2) to move from `applied` to `target`.
  static int deltaSteps({required int from, required int to}) {
    var delta = (to - from + 4) % 4;
    if (delta == 3) delta = -1;
    return delta;
  }
}
