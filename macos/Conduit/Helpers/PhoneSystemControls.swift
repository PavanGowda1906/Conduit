import Foundation

// Pure model of the phone system controls PC Mode's Quick Settings drives over `adb shell` (UID
// 2000). Every command is a constant; the read-back parser takes the phone's own output. No I/O.
// Verified on V2437 / Android 16 (OriginOS 6): each toggle flips and reads back within ~2 s.
// Hotspot is left out: `cmd tethering` has no shell implementation and `cmd wifi` has no soft AP
// start command on user builds.

/// The phone's ringer, `settings get global mode_ringer` (AudioManager.RINGER_MODE_*).
public enum PhoneRingerMode: Int, Sendable, CaseIterable {
    case silent = 0
    case vibrate = 1
    case normal = 2

    /// Quick Settings cycles Ring -> Vibrate -> Mute -> Ring.
    public var next: PhoneRingerMode {
        switch self {
        case .normal: return .vibrate
        case .vibrate: return .silent
        case .silent: return .normal
        }
    }

    /// `cmd audio set-ringer-mode` argument.
    public var shellName: String {
        switch self {
        case .normal: return "NORMAL"
        case .vibrate: return "VIBRATE"
        case .silent: return "SILENT"
        }
    }

    public var title: String {
        switch self {
        case .normal: return "Ring"
        case .vibrate: return "Vibrate"
        case .silent: return "Mute"
        }
    }
}

/// On/off phone controls.
public enum PhoneSystemToggle: String, Sendable, CaseIterable {
    case wifi
    case mobileData
    case bluetooth
    case airplane
    case doNotDisturb
    case location

    public var title: String {
        switch self {
        case .wifi: return "Wi-Fi"
        case .mobileData: return "Mobile data"
        case .bluetooth: return "Bluetooth"
        case .airplane: return "Airplane"
        case .doNotDisturb: return "Do Not Disturb"
        case .location: return "Location"
        }
    }

    /// Whether turning this control `on` / off can cut a Conduit link that runs over Wi-Fi.
    /// Wi-Fi off and airplane mode on always can. On the phone's own Mobile Hotspot the phone's
    /// Wi-Fi client is already off, and turning it on can stop the hotspot on phones that can't
    /// run both at once, so Wi-Fi changes in either direction count there.
    public func cutsWirelessLink(turningOn on: Bool, phoneHotspot: Bool) -> Bool {
        switch self {
        case .wifi: return !on || phoneHotspot
        case .airplane: return on
        case .mobileData, .bluetooth, .doNotDisturb, .location: return false
        }
    }

    /// The change must be confirmed (or refused) first: it can cut the link Conduit uses to the
    /// phone, or the Mac's own link through the phone's Mobile Hotspot. R-34: the hotspot counts
    /// even when the tunnel itself runs over USB, because the Mac can still depend on it.
    public func needsLinkConfirmation(turningOn on: Bool, phoneHotspot: Bool, wirelessSession: Bool) -> Bool {
        cutsWirelessLink(turningOn: on, phoneHotspot: phoneHotspot) && (wirelessSession || phoneHotspot)
    }

    /// What a request may do on the current link.
    public enum LinkDecision: Equatable, Sendable {
        case apply
        /// Over a Wi-Fi link: ask first.
        case confirm
        /// This Mac is on the phone's hotspot.
        case refuse
    }

    public func linkDecision(turningOn on: Bool, phoneHotspot: Bool, wirelessSession: Bool) -> LinkDecision {
        guard needsLinkConfirmation(turningOn: on, phoneHotspot: phoneHotspot, wirelessSession: wirelessSession) else { return .apply }
        return phoneHotspot ? .refuse : .confirm
    }

    /// Why a change was refused.
    public func hotspotRefusal(turningOn on: Bool) -> String {
        "\(self == .airplane ? "Airplane mode" : title) stays \(on ? "off" : "on"): this Mac is on the phone's Mobile Hotspot, "
            + "and the change would cut it off."
    }
}

/// What the phone reported. `nil` fields were missing or unreadable.
public struct PhoneSystemState: Equatable, Sendable {
    public var wifi: Bool?
    public var mobileData: Bool?
    public var bluetooth: Bool?
    public var airplane: Bool?
    public var ringer: PhoneRingerMode?
    public var doNotDisturb: Bool?
    public var location: Bool?

    public init(wifi: Bool? = nil, mobileData: Bool? = nil, bluetooth: Bool? = nil, airplane: Bool? = nil,
                ringer: PhoneRingerMode? = nil, doNotDisturb: Bool? = nil, location: Bool? = nil) {
        self.wifi = wifi
        self.mobileData = mobileData
        self.bluetooth = bluetooth
        self.airplane = airplane
        self.ringer = ringer
        self.doNotDisturb = doNotDisturb
        self.location = location
    }

    public subscript(toggle: PhoneSystemToggle) -> Bool? {
        get {
            switch toggle {
            case .wifi: return wifi
            case .mobileData: return mobileData
            case .bluetooth: return bluetooth
            case .airplane: return airplane
            case .doNotDisturb: return doNotDisturb
            case .location: return location
            }
        }
        set {
            switch toggle {
            case .wifi: wifi = newValue
            case .mobileData: mobileData = newValue
            case .bluetooth: bluetooth = newValue
            case .airplane: airplane = newValue
            case .doNotDisturb: doNotDisturb = newValue
            case .location: location = newValue
            }
        }
    }

    /// Parses `PhoneSystemCommand.read`: `key=value` lines from `settings list global`, then
    /// `location=true|false`. Unknown keys and junk lines are ignored.
    public static func parse(_ output: String) -> PhoneSystemState {
        var s = PhoneSystemState()
        for raw in output.split(whereSeparator: \.isNewline) {
            let line = raw.trimmingCharacters(in: .whitespaces)
            guard let eq = line.firstIndex(of: "=") else { continue }
            let key = line[..<eq]
            let value = line[line.index(after: eq)...].trimmingCharacters(in: .whitespaces)
            let number = Int(value)
            switch key {
            // WIFI_ON: 0 off, 1 on, 2 on (kept on in airplane mode), 3 off (airplane mode).
            case "wifi_on": s.wifi = number.map { $0 == 1 || $0 == 2 }
            case "mobile_data": s.mobileData = number.map { $0 != 0 }
            // BLUETOOTH_ON: 0 off, 1 on, 2 on (kept on in airplane mode).
            case "bluetooth_on": s.bluetooth = number.map { $0 == 1 || $0 == 2 }
            case "airplane_mode_on": s.airplane = number.map { $0 != 0 }
            case "mode_ringer": s.ringer = number.flatMap(PhoneRingerMode.init(rawValue:))
            // ZEN_MODE: 0 off, 1 priority, 2 total silence, 3 alarms only.
            case "zen_mode": s.doNotDisturb = number.map { $0 != 0 }
            case "location":
                if value == "true" { s.location = true } else if value == "false" { s.location = false }
            default: continue
            }
        }
        return s
    }
}

public enum PhoneSystemCommand {
    /// One round trip: the six global settings, then location (`location_mode` is stale on
    /// Android 16; `cmd location` is the real state. Android 11 has that command, but it only sets).
    public static let read: [String] = [
        "settings list global | grep -E '^(wifi_on|mobile_data|bluetooth_on|airplane_mode_on|mode_ringer|zen_mode)=';"
            + " echo location=$(\(sdk) if [ $s -ge 31 ]; then cmd location is-location-enabled;"
            + " elif [ $s -ge 29 ]; then case $(settings get secure location_mode) in (0) echo false;; (*) echo true;; esac;"
            + " else case $(settings get secure location_providers_allowed) in (*gps*|*network*) echo true;; (*) echo false;; esac; fi)",
    ]

    /// Commands differ between Android versions, and the phone knows its own best.
    private static let sdk = "s=$(getprop ro.build.version.sdk); s=${s:-30};"

    public static func set(_ toggle: PhoneSystemToggle, on: Bool) -> [String] {
        switch toggle {
        // The shell may not use `cmd wifi` before Android 11.
        case .wifi:
            return ["\(sdk) if [ $s -ge 30 ]; then cmd wifi set-wifi-enabled \(on ? "enabled" : "disabled");"
                + " else svc wifi \(on ? "enable" : "disable"); fi"]
        case .mobileData: return ["svc", "data", on ? "enable" : "disable"]
        // Android 12 has only `svc`, which says nothing; 11 refuses it to the shell. So this looks whether it changed.
        case .bluetooth:
            let verb = on ? "enable" : "disable"
            return ["\(sdk) if [ $s -ge 33 ]; then cmd bluetooth_manager \(verb); exit; fi; svc bluetooth \(verb) >/dev/null 2>&1; i=0;"
                + " while [ $((i+=1)) -le 8 ]; do [ \"$(settings get global bluetooth_on)\" \(on ? "!=" : "=") 0 ] && exit 0; sleep 0.3; done;"
                + " echo 'No shell command implementation.'"]
        case .airplane: return ["cmd", "connectivity", "airplane-mode", on ? "enable" : "disable"]
        // Priority only (zen 1), like the phone's own DND tile; `on` would be total silence.
        case .doNotDisturb: return ["cmd", "notification", "set_dnd", on ? "priority" : "off"]
        case .location:
            let one = on ? "+" : "-"
            return ["\(sdk) if [ $s -ge 30 ]; then cmd location set-location-enabled \(on);"
                + " elif [ $s = 29 ]; then settings put secure location_mode \(on ? 3 : 0);"
                + " else settings put secure location_providers_allowed \(one)gps;"
                + " settings put secure location_providers_allowed \(one)network; fi"]
        }
    }

    /// Android 13 and 14 take the command, say nothing and do nothing. Then this answers as 12 does by itself.
    public static func setRinger(_ mode: PhoneRingerMode) -> [String] {
        ["\(sdk) cmd audio set-ringer-mode \(mode.shellName); [ $s -ge 35 ] && exit 0; i=0; while [ $((i+=1)) -le 6 ]; do"
            + " [ \"$(settings get global mode_ringer)\" = \(mode.rawValue) ] && exit 0; sleep 0.2; done; echo 'No shell command implementation.'"]
    }
}

/// Phone apps the QR Scanner tile opens, best first: Google Lens, then common camera apps (most
/// have a scan mode). Only packages the phone actually lists are used.
public enum QrScannerApps {
    public static let candidates = [
        "com.google.ar.lens",
        "com.google.android.GoogleCamera",
        "com.android.camera",
        "com.sec.android.app.camera",
        "com.oplus.camera",
        "com.motorola.camera3",
        "com.android.camera2",
    ]

    public static func pick(installed: Set<String>) -> String? {
        candidates.first { installed.contains($0) }
    }
}
