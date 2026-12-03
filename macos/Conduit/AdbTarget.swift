import Foundation

/// The adb serials of the Conduit phone, shared with every place that runs `adb` or scrcpy so
/// commands never hit another adb device on the bus (e.g. an Arduino UNO Q).
/// `serial` is written by `TunnelModel`'s USB probe, `bridgeSerial` by
/// `WirelessScrcpyController`; both are read from any thread.
final class AdbTarget: @unchecked Sendable {
    static let shared = AdbTarget()

    private let lock = NSLock()
    private var current: String?
    private var bridge: String?

    /// The phone over USB.
    var serial: String? {
        get { lock.lock(); defer { lock.unlock() }; return current }
        set { lock.lock(); current = newValue; lock.unlock() }
    }

    /// The phone through the encrypted Wi-Fi bridge (`127.0.0.1:<port>`), once verified.
    var bridgeSerial: String? {
        get { lock.lock(); defer { lock.unlock() }; return bridge }
        set { lock.lock(); bridge = newValue; lock.unlock() }
    }

    /// Where scrcpy and app launches go: USB when plugged in, otherwise the verified bridge.
    var streamingSerial: String? {
        lock.lock()
        defer { lock.unlock() }
        return current ?? bridge
    }

    /// `["-s", serial]` for the USB phone, otherwise empty (adb picks the only device).
    var selector: [String] {
        serial.map { ["-s", $0] } ?? []
    }

    /// `["-s", serial]` for `streamingSerial`.
    var streamingSelector: [String] {
        streamingSerial.map { ["-s", $0] } ?? []
    }
}
