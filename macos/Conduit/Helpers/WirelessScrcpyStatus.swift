import Foundation

/// What Wireless scrcpy can do now and how Conduit says it: chip, sentence, menu row and buttons
/// (the Linux app's `StatusInputs`). No I/O.
public struct WirelessScrcpyStatus: Equatable, Sendable {
    /// What runs now ("Arming…").
    public var busy: String?
    public var tunnelActive = false
    public var supported = false
    /// The phone's hello has arrived, so "not supported" is a real answer.
    public var peerKnown = false
    /// The switch on the phone.
    public var enabled = false
    /// The port the phone forwards to.
    public var armedPort: UInt16?
    public var bridgeReady = false
    public var usbAttached = false
    /// The port this Mac armed, still known.
    public var rememberedPort: UInt16?
    public var onWifi = false
    /// Armed from here since it was paired. Any other phone may first need Wireless debugging or the cable.
    public var knownPhone = false
    /// The user pressed Disarm: nothing arms by itself until they arm again or plug the phone in.
    public var userDisarmed = false
    /// Android 9 and 10 have no Wireless debugging: after a restart only the cable arms them.
    public var cableOnly = false

    public init() {}

    public var isArmed: Bool { armedPort != nil }

    /// Armed from here before and still switched on, but the phone has no port: it restarted, or adb was reset.
    public var needsRearm: Bool { tunnelActive && supported && enabled && !isArmed && rememberedPort != nil }

    /// The phone forwards nothing, but adbd may still listen on a port of an older Conduit's own. The shared
    /// port is not meant: it stays open for Shizuku.
    public var portMayBeOpen: Bool {
        !isArmed && !enabled && rememberedPort != nil && WirelessScrcpy.disarmClosesPort(rememberedPort)
    }

    public var canToggle: Bool { tunnelActive && supported && busy == nil }

    /// Without the cable: through the port the phone still has open, or its Wireless debugging.
    public var armsOverWifi: Bool { !usbAttached && onWifi && (!cableOnly || (userDisarmed && !needsRearm)) }
    public var canArm: Bool { canToggle && (usbAttached || (armsOverWifi && !bridgeReady)) }
    public var canDisarm: Bool { canToggle && (isArmed || (portMayBeOpen && usbAttached)) }

    /// The menu row and its button disarm (or close a port left open) instead of arming.
    public var offersDisarm: Bool { isArmed || portMayBeOpen }

    public var armLabel: String { "\(needsRearm ? "Re-arm" : "Arm") \(armsOverWifi ? "over Wi-Fi" : "via USB")" }

    public var menuTitle: String {
        if let busy { return busy }
        if isArmed { return "Disarm Wireless scrcpy" }
        if portMayBeOpen { return "Close Phone adb Port" }
        return "\(needsRearm ? "Re-arm" : "Arm") Wireless scrcpy (\(armsOverWifi ? "over Wi-Fi" : "via USB"))"
    }

    public static let menuHelp = "scrcpy over Wi-Fi through the encrypted bridge. The first time needs the cable once, "
        + "or this Mac paired in the phone's Wireless debugging (Android 11 or later). Disarming works without it."
    public static let withoutTheCable = "Turn on Wireless debugging in the phone's Developer options and pair this Mac there, "
        + "and it arms by itself. Or plug the phone in once."
    public static let disarmHelp = "The phone stops forwarding to its adb port. Port \(WirelessScrcpy.sharedPort) itself stays open for Shizuku. "
        + "Works over Wi-Fi without the cable."

    /// Short chip text.
    public var label: String {
        if let busy { return busy }
        if !tunnelActive { return "Phone offline" }
        if !supported { return peerKnown ? "Update phone app" : "Checking phone…" }
        if bridgeReady { return "Connected · encrypted" }
        if !enabled { return portMayBeOpen ? "Off on phone" : "Off" }
        if let armedPort { return "Armed · port \(armedPort)" }
        let reachable = usbAttached || armsOverWifi
        if needsRearm { return reachable ? "Ready to re-arm" : "Re-arm needed" }
        if armsOverWifi && !knownPhone { return "Not armed yet" }
        return reachable ? "Ready to arm" : "Needs cable once"
    }

    /// One sentence on what happens next.
    public var detail: String {
        if !tunnelActive { return "Connect your phone to set up Wireless scrcpy." }
        if !supported {
            return peerKnown ? "Update Conduit on the phone to use stock scrcpy over Wi-Fi." : "Waiting for the phone to say hello…"
        }
        if bridgeReady { return "Mirror, PC Mode, App Windows and Camera run through the encrypted bridge." }
        if !enabled {
            if portMayBeOpen {
                return usbAttached
                    ? "Turned off on the phone. Use Disarm to close the phone's adb port now."
                    : "Turned off on the phone. Its adb port stays open until you plug in and disarm, or the phone restarts."
            }
            if armsOverWifi && !knownPhone && !cableOnly { return "Stock scrcpy over Wi-Fi, end-to-end encrypted. " + Self.withoutTheCable }
            return knownPhone && !cableOnly
                ? "Stock scrcpy over Wi-Fi, end-to-end encrypted. Turn it on and it arms over Wireless debugging, or with the cable."
                : "Stock scrcpy over Wi-Fi, end-to-end encrypted. Plug the phone in once and it arms by itself."
        }
        if needsRearm {
            if cableOnly && !usbAttached { return "The phone restarted, so its adb port closed. Plug it in for a few seconds to arm it again." }
            return usbAttached
                ? "The phone restarted, so its adb port closed. Re-arming over USB…"
                : "The phone restarted, so its adb port closed. Conduit re-arms it over Wireless debugging once the phone is on Wi-Fi, or plug it in for a few seconds."
        }
        if isArmed {
            return usbAttached
                ? "Armed. Unplug the cable and scrcpy continues over encrypted Wi-Fi."
                : "Armed. Waiting for the phone on Wi-Fi…"
        }
        if userDisarmed {
            if usbAttached { return "Disarmed. Press Arm to turn it on again." }
            if armsOverWifi && cableOnly { return "Disarmed. Press Arm to turn it on again, no cable needed." }
            return armsOverWifi
                ? "Disarmed. Press Arm to turn it on again over Wireless debugging, no cable needed."
                : "Disarmed. Plug the phone in to turn it on again."
        }
        if usbAttached { return "Plugged in: arming by itself…" }
        if armsOverWifi && !knownPhone { return Self.withoutTheCable }
        if armsOverWifi {
            return "Arms over Wireless debugging on this network, no cable needed. Keep Wireless debugging on (with \"Always allow on this network\") in the phone's Developer options."
        }
        return "Plug the phone in once and it arms by itself, on port \(WirelessScrcpy.sharedPort) shared with Shizuku."
    }
}
