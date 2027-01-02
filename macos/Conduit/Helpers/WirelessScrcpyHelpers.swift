import Foundation

/// Pure helpers for Wireless scrcpy over the encrypted ADB bridge (Slice 8.3). No I/O: the app
/// target runs adb and feeds its output here, so every parsing and policy rule is unit-tested.
public enum WirelessScrcpy {
    /// adbd's conventional TCP port, shared with Shizuku (approved 2026-12-12). adbd listens on
    /// one TCP port only, so arming this one lets a single cable plug-in after a phone reboot
    /// serve both. Conduit never moves adbd off it, and its disarm leaves it open.
    public static let sharedPort: UInt16 = 5555

    /// The dynamic range older builds armed in; still accepted so an existing arm keeps working.
    public static let armedPortRange: ClosedRange<UInt16> = 49152...65535

    /// `sharedPort` or the dynamic range: never adb's server port or the emulator ports.
    public static func isValidArmedPort(_ port: UInt16) -> Bool {
        port == sharedPort || armedPortRange.contains(port)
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
        /// adbd already listens on the shared port: reuse it and skip the adbd restart (which
        /// would drop USB adb sessions and any Shizuku start in progress).
        case reuse(UInt16)
        /// Nothing armed, or another port (an older Conduit's random one): move adbd to the
        /// shared port.
        case rearm(UInt16)
    }

    public static func armPlan(currentTcpPort: UInt16?) -> ArmPlan {
        currentTcpPort == sharedPort ? .reuse(sharedPort) : .rearm(sharedPort)
    }

    /// Restarting adbd closes every window of the phone, also the one its PIN is being typed in: what Conduit
    /// does by itself waits until none is open.
    public static func armWaits(_ plan: ArmPlan, byItself: Bool, windowOpen: Bool) -> Bool {
        if case .rearm = plan { return byItself && windowOpen }
        return false
    }

    /// Disarming runs `adb usb` (closing adbd's TCP port) only for a port Conduit owns alone.
    /// The shared port stays open for Shizuku; the phone just stops forwarding to it.
    public static func disarmClosesPort(_ armed: UInt16?) -> Bool {
        guard let armed else { return true }
        return armed != sharedPort
    }

    /// `getprop persist.adb.tcp.port` after setting it: adbd then listens on the shared port again
    /// after a reboot, and the Mac can re-arm without the cable.
    public static func persistedPortHolds(_ output: String) -> Bool {
        parseTcpPort(output) == sharedPort
    }

    /// Arm by itself when the phone is plugged in (one try per plug-in): the user wants Wireless
    /// scrcpy (`autoArm`), the phone supports it, and it is not already armed on the shared port.
    /// The phone's own kill switch still refuses (409), and that is reported, not retried.
    public static func shouldAutoArm(autoArm: Bool, tunnelActive: Bool, supported: Bool, usbSerial: String?,
                                     alreadyTriedThisPlug: Bool, enabled: Bool, armedPort: UInt16?) -> Bool {
        guard autoArm, tunnelActive, supported, usbSerial != nil, !alreadyTriedThisPlug else { return false }
        return !(enabled && armedPort == sharedPort)
    }

    /// The once-per-plug guard after a USB change. Arming restarts adbd, which reads as an unplug
    /// for a moment: while an operation runs the guard is kept, so a failure after the restart can
    /// never start a re-arm loop. A real unplug (nothing running) clears it.
    public static func autoArmGuard(tried: String?, usbSerial: String?, busy: Bool) -> String? {
        (usbSerial == nil && !busy) ? nil : tried
    }

    /// adbd names its Wireless debugging service `adb-<serial>-<suffix>`: the serial, validated,
    /// or nil. The Mac only ever connects to the instance carrying the phone it armed before, or, after a
    /// new pairing, to the one at the authenticated tunnel's own address (`tlsServices`).
    /// A phone that announces itself again while its old entry is still known gets " (2)" added.
    public static func serialFromTlsInstance(_ name: String) -> String? {
        let name = splitConflictNumber(name).name
        guard name.hasPrefix("adb-") else { return nil }
        let body = name.dropFirst(4)
        guard let dash = body.lastIndex(of: "-"), dash > body.startIndex else { return nil }
        let id = body[body.index(after: dash)...]
        guard !id.isEmpty, id.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "_" || $0 == ".") }) else { return nil }
        return parseSerialNo(String(body[..<dash]))
    }

    /// "name (2)" as its name and number; 1 without one.
    private static func splitConflictNumber(_ instance: String) -> (name: String, number: Int) {
        guard instance.hasSuffix(")"), let open = instance.range(of: " (", options: .backwards) else { return (instance, 1) }
        let digits = instance[open.upperBound...].dropLast()
        guard (1...3).contains(digits.count), digits.allSatisfy({ $0.isASCII && $0.isNumber }), let n = Int(digits) else {
            return (instance, 1)
        }
        return (String(instance[..<open.lowerBound]), n)
    }

    /// Instance names still announced in `dns-sd -B _adb-tls-connect._tcp` output, each once and
    /// limited to the characters adbd uses, so it is safe to pass back to `dns-sd -L` as an argument.
    public static func parseTlsBrowse(_ output: String) -> [String] {
        // One row per network interface: a name is gone once every one of them removed it.
        var seen: [(name: String, interface: Substring)] = []
        for line in output.split(whereSeparator: \.isNewline) {
            let fields = line.split(separator: " ", omittingEmptySubsequences: true)
            guard fields.count >= 7, fields[1] == "Add" || fields[1] == "Rmv",
                  let type = line.range(of: "_adb-tls-connect._tcp.") else { continue }
            let name = line[type.upperBound...].trimmingCharacters(in: .whitespaces)
            let plain = splitConflictNumber(name).name
            guard !plain.isEmpty, name.count <= 63,
                  plain.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "_" || $0 == ".") })
            else { continue }
            seen.removeAll { $0.name == name && $0.interface == fields[3] }
            if fields[1] == "Add" { seen.append((name, fields[3])) }
        }
        return seen.reduce(into: []) { if !$0.contains($1.name) { $0.append($1.name) } }
    }

    /// The entries of the phone with this serial, the newest first. The older ones can name a port
    /// nobody listens on any more, so the caller tries them in turn.
    /// Without a serial (a phone paired since the last arm): every entry that names one.
    public static func tlsInstances(_ browse: String, serial: String?) -> [String] {
        parseTlsBrowse(browse).filter { name in serialFromTlsInstance(name).map { serial == nil || $0 == serial } ?? false }
            .sorted { splitConflictNumber($0).number > splitConflictNumber($1).number }
    }

    /// One announced Wireless debugging service, looked up.
    public struct TlsService: Equatable, Sendable {
        public let instance: String
        public let port: UInt16
        public let addresses: [String]

        public init(instance: String, port: UInt16, addresses: [String]) {
            self.instance = instance
            self.port = port
            self.addresses = addresses
        }
    }

    /// The entries of a phone whose serial this Mac does not know (paired again): those at `host`, the address
    /// of the authenticated tunnel. They must all name one serial, else nobody can tell which is the phone: none.
    public static func tlsServices(_ services: [TlsService], at host: String) -> (serial: String, ports: [UInt16])? {
        let there = services.filter { $0.addresses.contains(host) }
        let serials = Set(there.map { serialFromTlsInstance($0.instance) })
        guard serials.count == 1, let first = serials.first, let serial = first else { return nil }
        return (serial, there.map(\.port))
    }

    /// `pm path <package>`: whether the app is installed there.
    public static func isInstalled(_ pmPath: String) -> Bool {
        pmPath.split(whereSeparator: \.isNewline).contains { $0.hasPrefix("package:/") }
    }

    /// The port in `dns-sd -L` output (`… can be reached at <host>:<port> (interface …)`).
    public static func parseTlsLookupPort(_ output: String) -> UInt16? {
        for line in output.split(whereSeparator: \.isNewline) {
            guard let range = line.range(of: "can be reached at ") else { continue }
            let target = line[range.upperBound...].split(separator: " ").first.map(String.init) ?? ""
            guard let colon = target.lastIndex(of: ":"), let port = UInt16(target[target.index(after: colon)...]),
                  port != 0 else { continue }
            return port
        }
        return nil
    }

    /// The target host of a `dns-sd -L` answer (`Android.local.`), for resolving the phone's own
    /// Wireless debugging address when the tunnel runs over another subnet. Hostname characters only.
    public static func parseTlsLookupHost(_ output: String) -> String? {
        for line in output.split(whereSeparator: \.isNewline) {
            guard let range = line.range(of: "can be reached at ") else { continue }
            let target = line[range.upperBound...].split(separator: " ").first.map(String.init) ?? ""
            guard let colon = target.lastIndex(of: ":") else { continue }
            let host = String(target[..<colon])
            guard !host.isEmpty, host.count <= 255,
                  host.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "." || $0 == "_") })
            else { continue }
            return host
        }
        return nil
    }

    /// The IPv4 addresses in a `dns-sd -G v4 <host>` answer, in order.
    public static func parseAddrInfoIPv4(_ output: String) -> [String] {
        var out: [String] = []
        for line in output.split(whereSeparator: \.isNewline) where line.contains(" Add ") {
            for field in line.split(separator: " ") {
                let parts = field.split(separator: ".")
                guard parts.count == 4, parts.allSatisfy({ UInt8($0) != nil }) else { continue }
                let ip = String(field)
                if !out.contains(ip) { out.append(ip) }
            }
        }
        return out
    }

    /// Re-arm the shared port over Wireless debugging after a phone restart (10.7e): no cable, the
    /// phone on Wi-Fi, and not before `nextTryAt`.
    ///
    /// Wait after the n-th search in a row that found nothing: 10 s, 30 s, 2 min, 5 min, then 10 min,
    /// so a phone without Wireless debugging costs one `dns-sd` run every 10 minutes, not every
    /// minute. The first wait is short: the phone turns Wireless debugging on only once the LAN
    /// session is up (`AdbWifiKeeper`), so the search that starts with the session often misses.
    public static func wirelessDebuggingBackoff(misses: Int) -> TimeInterval {
        let steps: [TimeInterval] = [10, 30, 120, 300, 600]
        return steps[min(max(misses, 1), steps.count) - 1]
    }

    /// `macArmed`: this Mac still holds its armed port, so the phone lost it by restarting.
    /// `userDisarmed`: the user pressed Disarm (or idle auto-disarm ran) and has not armed or turned
    /// the switch on since; nothing re-arms behind their back then. With the switch on and no such
    /// Disarm, the phone is armed over Wireless debugging even if this Mac never held a port (the
    /// switch was turned off and on away from the cable): the same network is enough, no cable.
    /// A new pairing switches the phone's side off and makes this Mac forget its serial. Neither stops this,
    /// just as neither stops a plug-in; only the phone's own kill switch does (`switchRefused`).
    public static func shouldRearmViaWirelessDebugging(autoArm: Bool, tunnelActive: Bool, onWifi: Bool, supported: Bool,
                                                       enabled: Bool, armedPort: UInt16?, bridgeBroken: Bool = false,
                                                       switchRefused: Bool = false, macArmed: Bool, userDisarmed: Bool = false,
                                                       usbPresent: Bool, searching: Bool, nextTryAt: Date,
                                                       now: Date) -> Bool {
        // The phone lost its port (restart), or still names one adbd no longer serves (`adb usb`,
        // another tool moved adbd): both are repaired the same way.
        autoArm && tunnelActive && onWifi && supported && (enabled || !switchRefused) && (armedPort == nil || bridgeBroken)
            && (macArmed || !userDisarmed) && !usbPresent && !searching && now >= nextTryAt
    }

    /// The bridge is armed but failed this many connects in a row: adbd moved off the port.
    public static let bridgeBrokenAfterFailures = 2

    /// Re-arm with no cable after a phone restart, when this Mac saw the shared port made
    /// persistent (adbd listens on it again after boot). One try per connection; a failed bridge
    /// connect then clears `persistent`.
    public static func shouldRearmWithoutCable(autoArm: Bool, tunnelActive: Bool, onWifi: Bool, supported: Bool,
                                               enabled: Bool, armedPort: UInt16?, knownPhone: Bool,
                                               persistent: Bool, alreadyTriedThisConnection: Bool) -> Bool {
        autoArm && tunnelActive && onWifi && supported && enabled && armedPort == nil && knownPhone
            && persistent && !alreadyTriedThisConnection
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
        case .off: return "Never"
        case .thirtyMinutes: return "30 min"
        case .twoHours: return "2 h"
        }
    }

    public func isDue(lastActivity: Date, now: Date) -> Bool {
        guard let interval else { return false }
        return now.timeIntervalSince(lastActivity) >= interval
    }
}
