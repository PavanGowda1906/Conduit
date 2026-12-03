import Foundation

/// Pure helpers for Wireless scrcpy over the encrypted ADB bridge (Slice 8.3). No I/O: the app
/// target runs adb and feeds its output here, so every parsing and policy rule is unit-tested.
public enum WirelessScrcpy {
    /// `adb tcpip` is armed only in the IANA dynamic range, never on 5555.
    public static let armedPortRange: ClosedRange<UInt16> = 49152...65535

    public static func isValidArmedPort(_ port: UInt16) -> Bool {
        armedPortRange.contains(port)
    }

    public static func randomArmedPort<G: RandomNumberGenerator>(using rng: inout G) -> UInt16 {
        UInt16.random(in: armedPortRange, using: &rng)
    }

    public static func randomArmedPort() -> UInt16 {
        var rng = SystemRandomNumberGenerator()
        return randomArmedPort(using: &rng)
    }

    /// The adb serial of the bridge proxy: always loopback, never the phone's LAN address.
    public static func bridgeSerial(localPort: UInt16) -> String {
        "127.0.0.1:\(localPort)"
    }

    /// True for serials this app creates for the bridge, so tuning and cleanup never touch an
    /// unrelated adb device such as an emulator or another TCP device.
    public static func isBridgeSerial(_ serial: String) -> Bool {
        let prefix = "127.0.0.1:"
        guard serial.hasPrefix(prefix), let port = UInt16(serial.dropFirst(prefix.count)) else { return false }
        // adb owns 5037 and probes 5554-5585 for emulators; the bridge never binds those.
        return port != 0 && port != 5037 && !(5554...5585).contains(port)
    }

    public enum ConnectResult: Equatable, Sendable {
        case connected
        case alreadyConnected
        case failed(String)
    }

    /// Parses `adb connect <serial>` output. adb exits 0 even on failure, so the text decides.
    public static func parseConnect(_ output: String) -> ConnectResult {
        let text = output.trimmingCharacters(in: .whitespacesAndNewlines)
        let lower = text.lowercased()
        if lower.hasPrefix("already connected to") { return .alreadyConnected }
        if lower.hasPrefix("connected to") { return .connected }
        let firstLine = text.split(whereSeparator: \.isNewline).first.map(String.init) ?? ""
        return .failed(String(firstLine.prefix(160)))
    }

    /// `getprop service.adb.tcp.port`: the armed port, or nil for unset, `0`, or junk.
    public static func parseTcpPort(_ output: String) -> UInt16? {
        let text = output.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let port = UInt16(text), port != 0 else { return nil }
        return port
    }

    /// `getprop ro.serialno`, validated to the characters a hardware serial uses.
    public static func parseSerialNo(_ output: String) -> String? {
        let text = output.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, text.utf8.count <= 64 else { return nil }
        let ok = text.unicodeScalars.allSatisfy {
            $0.isASCII && ($0.properties.isAlphabetic || ("0"..."9").contains($0) || $0 == "-" || $0 == "_" || $0 == ".")
        }
        return ok ? text : nil
    }

    /// `adb get-state` output: `device`, `offline`, `unauthorized`, ...
    public static func parseState(_ output: String) -> String? {
        let text = output.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !text.lowercased().hasPrefix("error") else { return nil }
        return text.split(whereSeparator: \.isNewline).first.map(String.init)
    }

    /// `adb usb` succeeded when adbd said it is restarting in USB mode.
    public static func didRestartInUsbMode(_ output: String) -> Bool {
        output.lowercased().contains("restarting in usb mode")
    }

    /// What to do about the adbd TCP port when arming.
    public enum ArmPlan: Equatable, Sendable {
        /// adbd already listens on a dynamic-range port: reuse it and skip the adbd restart
        /// (which would blink USB tethering and drop USB adb sessions).
        case reuse(UInt16)
        /// Nothing armed, or a well-known port such as 5555: re-arm on a fresh random port.
        case rearm(UInt16)
    }

    public static func armPlan(currentTcpPort: UInt16?, freshPort: UInt16) -> ArmPlan {
        if let current = currentTcpPort, isValidArmedPort(current) { return .reuse(current) }
        return .rearm(freshPort)
    }
}

/// Opt-in automatic disarm after a quiet period. Off by default: re-arming needs the cable.
public enum IdleAutoDisarm: String, CaseIterable, Sendable {
    case off
    case thirtyMinutes
    case twoHours

    public var interval: TimeInterval? {
        switch self {
        case .off: return nil
        case .thirtyMinutes: return 30 * 60
        case .twoHours: return 2 * 60 * 60
        }
    }

    public var label: String {
        switch self {
        case .off: return "Off"
        case .thirtyMinutes: return "30 min"
        case .twoHours: return "2 h"
        }
    }

    public func isDue(lastActivity: Date, now: Date) -> Bool {
        guard let interval else { return false }
        return now.timeIntervalSince(lastActivity) >= interval
    }
}
