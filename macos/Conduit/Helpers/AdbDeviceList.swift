import Foundation

/// Pure parsing of `adb devices` output. Shared between app and `ConduitHelpersTests`.
public enum AdbDeviceList {
    /// Returns the serials of devices in the `device` state that are attached over USB.
    /// ADB-over-TCP entries (`host:port`, `adb-…._adb-tls-connect._tcp`) are excluded because
    /// scrcpy streaming needs the USB cable.
    public static func usbDeviceSerials(fromAdbDevicesOutput output: String) -> [String] {
        var serials: [String] = []
        for rawLine in output.split(whereSeparator: \.isNewline) {
            let line = rawLine.trimmingCharacters(in: .whitespaces)
            guard !line.isEmpty, !line.hasPrefix("List of devices"), !line.hasPrefix("*") else { continue }
            let fields = line.split(whereSeparator: { $0 == "\t" || $0 == " " })
            guard fields.count >= 2, fields[1] == "device" else { continue }
            let serial = String(fields[0])
            if serial.contains(":") || serial.contains("._tcp") { continue }
            serials.append(serial)
        }
        return serials
    }

    /// Android phones only, from `adb devices -l`: USB entries in `device` state that report a
    /// `model:` field. Other adb devices (Linux boards such as an Arduino UNO Q) have none.
    public static func androidUsbSerials(fromAdbDevicesLongOutput output: String) -> [String] {
        var serials: [String] = []
        for rawLine in output.split(whereSeparator: \.isNewline) {
            let fields = rawLine.split(whereSeparator: { $0 == "\t" || $0 == " " }).map(String.init)
            guard fields.count >= 3, fields[1] == "device", !fields[0].hasPrefix("*") else { continue }
            let serial = fields[0]
            if serial.contains(":") || serial.contains("._tcp") { continue }
            guard serial.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || "._-".contains($0)) }) else { continue }
            if fields.dropFirst(2).contains(where: { $0.hasPrefix("model:") }) {
                serials.append(serial)
            }
        }
        return serials
    }

    public static func hasUsbDevice(adbDevicesOutput output: String) -> Bool {
        !usbDeviceSerials(fromAdbDevicesOutput: output).isEmpty
    }

    /// Shortens a 32-hex-char peer id for display, e.g. `deadbeef…89abcdef`.
    public static func truncatedPeerId(_ peerId: String, head: Int = 8, tail: Int = 4) -> String {
        guard peerId.count > head + tail + 1 else { return peerId }
        return "\(peerId.prefix(head))…\(peerId.suffix(tail))"
    }
}
