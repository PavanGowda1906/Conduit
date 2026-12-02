import Foundation

/// Client-side rotation for the phone camera preview.
///
/// scrcpy applies `--capture-orientation` on the device when the process starts. Changing that
/// value requires a new process, which used to close and reopen the preview on every rotation.
/// The bundled scrcpy build can rotate its window at runtime instead, so the camera stays open.
public enum CameraDisplayRotation {
    /// Snaps an arbitrary physical angle to the nearest 90° quadrant (0, 90, 180, 270).
    public static func quadrant(_ degrees: UInt16) -> Int {
        ((Int(degrees) % 360 + 45) / 90 % 4) * 90
    }

    /// Clockwise 90° display steps (0...3) that keep the preview upright relative to the
    /// orientation it was launched with.
    ///
    /// `physicalDegrees` is the clockwise angle from the phone's natural orientation, as reported
    /// by Android's `OrientationEventListener`. Back lenses follow the device rotation; front
    /// lenses mirror it, which is why their correction is mirrored too.
    public static func targetSteps(isFront: Bool, launchDegrees: UInt16, currentDegrees: UInt16) -> Int {
        let launch = quadrant(launchDegrees)
        let current = quadrant(currentDegrees)
        var delta = (current - launch + 360) % 360
        if delta > 180 {
            delta -= 360
        }
        let steps = (delta / 90 + 4) % 4
        return isFront ? (4 - steps) % 4 : steps
    }

    /// Shortest signed number of 90° steps (-2...2) to move from `applied` to `target`.
    public static func deltaSteps(from applied: Int, to target: Int) -> Int {
        var delta = (target - applied + 4) % 4
        if delta == 3 {
            delta = -1
        }
        return delta
    }
}
