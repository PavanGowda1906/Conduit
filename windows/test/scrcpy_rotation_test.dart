// Port of macos/Tests/ConduitScrcpyTests/CameraDisplayRotationTests.swift.

import 'package:conduit_windows/scrcpy/camera_display_rotation.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('quadrant snapping', () {
    expect(CameraDisplayRotation.quadrant(0), 0);
    expect(CameraDisplayRotation.quadrant(44), 0);
    expect(CameraDisplayRotation.quadrant(45), 90);
    expect(CameraDisplayRotation.quadrant(80), 90);
    expect(CameraDisplayRotation.quadrant(134), 90);
    expect(CameraDisplayRotation.quadrant(135), 180);
    expect(CameraDisplayRotation.quadrant(359), 0);
    expect(CameraDisplayRotation.quadrant(400), 0);
  });

  test('back camera follows physical rotation', () {
    const cases = [
      (0, 0, 0), (0, 90, 1), (0, 180, 2), (0, 270, 3), //
      (90, 0, 3), (90, 90, 0), (90, 180, 1), (90, 270, 2),
      (180, 0, 2), (180, 90, 3), (180, 180, 0), (180, 270, 1),
      (270, 0, 1), (270, 90, 2), (270, 180, 3), (270, 270, 0),
    ];
    for (final (launch, current, expected) in cases) {
      expect(CameraDisplayRotation.targetSteps(isFront: false, launchDegrees: launch, currentDegrees: current), expected,
          reason: 'launch $launch, current $current');
    }
  });

  test('front camera mirrors rotation', () {
    const cases = [
      (0, 0, 0), (0, 90, 3), (0, 180, 2), (0, 270, 1), //
      (90, 0, 1), (90, 90, 0), (90, 180, 3), (90, 270, 2),
      (180, 0, 2), (180, 90, 1), (180, 180, 0), (180, 270, 3),
      (270, 0, 3), (270, 90, 2), (270, 180, 1), (270, 270, 0),
    ];
    for (final (launch, current, expected) in cases) {
      expect(CameraDisplayRotation.targetSteps(isFront: true, launchDegrees: launch, currentDegrees: current), expected,
          reason: 'launch $launch, current $current');
    }
  });

  test('raw angles snap before computing steps', () {
    expect(CameraDisplayRotation.targetSteps(isFront: false, launchDegrees: 80, currentDegrees: 359), 3);
  });

  test('delta uses the shortest path', () {
    expect(CameraDisplayRotation.deltaSteps(from: 0, to: 0), 0);
    expect(CameraDisplayRotation.deltaSteps(from: 0, to: 1), 1);
    expect(CameraDisplayRotation.deltaSteps(from: 0, to: 2), 2);
    expect(CameraDisplayRotation.deltaSteps(from: 0, to: 3), -1);
    expect(CameraDisplayRotation.deltaSteps(from: 3, to: 0), 1);
    expect(CameraDisplayRotation.deltaSteps(from: 2, to: 0), 2);
    expect(CameraDisplayRotation.deltaSteps(from: 1, to: 3), 2);
  });
}
