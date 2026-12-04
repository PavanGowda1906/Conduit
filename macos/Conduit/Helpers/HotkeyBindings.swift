import Foundation

// The window cycle behind PC Mode's Focus Next / Previous Window shortcuts (⌃⌥J / ⌃⌥K by
// default). The bindings themselves live in `ShortcutDefaults` and `ShortcutStore`. No I/O.

/// ⌃⌥J / ⌃⌥K: the window after or before the focused one, wrapping around. With no focused
/// window (the desktop is showing) `next` starts at the first window and `previous` at the last.
///
/// The cycle follows the windows' creation order (task id), not the z-order: focusing a window
/// moves it to the top of the z-order, so stepping through the z-order would bounce between the
/// two top windows and J and K would not undo each other.
public enum WindowCycle {
    public static func next(windows: [PhoneTask], focused: Int?) -> PhoneTask? {
        step(windows, focused: focused, by: 1)
    }

    public static func previous(windows: [PhoneTask], focused: Int?) -> PhoneTask? {
        step(windows, focused: focused, by: -1)
    }

    private static func step(_ windows: [PhoneTask], focused: Int?, by delta: Int) -> PhoneTask? {
        let ordered = windows.sorted { $0.taskId < $1.taskId }
        guard !ordered.isEmpty else { return nil }
        guard let focused, let index = ordered.firstIndex(where: { $0.taskId == focused }) else {
            return delta > 0 ? ordered.first : ordered.last
        }
        let n = ordered.count
        return ordered[((index + delta) % n + n) % n]
    }
}
