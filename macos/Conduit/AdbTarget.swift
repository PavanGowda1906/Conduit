import Foundation

/// The adb serial of the USB-attached Conduit phone, shared with every place that runs `adb` or
/// scrcpy so commands never hit another adb device on the bus (e.g. an Arduino UNO Q).
/// Written by `TunnelModel`'s USB probe; read from any thread.
final class AdbTarget: @unchecked Sendable {
    static let shared = AdbTarget()

    private let lock = NSLock()
    private var current: String?

    var serial: String? {
        get { lock.lock(); defer { lock.unlock() }; return current }
        set { lock.lock(); current = newValue; lock.unlock() }
    }

    /// `["-s", serial]` when a phone is known, otherwise empty (adb picks the only device).
    var selector: [String] {
        serial.map { ["-s", $0] } ?? []
    }
}
