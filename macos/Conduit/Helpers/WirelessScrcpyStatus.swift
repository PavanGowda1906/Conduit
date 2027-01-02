import Foundation

/// What "Screen over Wi-Fi" (Wireless scrcpy) can do now and how Conduit says it: chip, sentence, menu row and buttons
/// (the Linux app's `StatusInputs`). No I/O.
public struct WirelessScrcpyStatus: Equatable, Sendable {
    /// What runs now ("Turning on…").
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
    /// The user pressed Turn off: nothing arms by itself until they turn it on again or plug the phone in.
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

    /// Switched on, but it doesn't run: Settings has a button for that. Otherwise the switch does everything.
    public var needsTurnOn: Bool { enabled && !isArmed && canArm }
    public var canClosePort: Bool { portMayBeOpen && canDisarm }

    /// The menu row and its button disarm (or close a port left open) instead of arming.
    public var offersDisarm: Bool { isArmed || portMayBeOpen }

    public var menuTitle: String {
        if let busy { return busy }
        // Until it is turned on again or the phone is plugged in; the switch in Settings stays on.
        if isArmed { return "Pause screen over Wi-Fi" }
        if portMayBeOpen { return "Close the phone's adb port" }
        return "Turn on screen over Wi-Fi"
    }

    public static let menuHelp = "The phone's screen, PC Mode, apps and camera without the cable, encrypted. The first time needs the cable once, "
        + "or this Mac paired in the phone's Wireless debugging (Android 11 or later). Pausing it works without it."
    public static let withoutTheCable = "Turn on Wireless debugging in the phone's Developer options and pair this Mac there, "
        + "and it turns on by itself. Or plug the phone in once."
    public static let disarmHelp = "Once off, the phone no longer forwards to its adb port. Port \(WirelessScrcpy.sharedPort) itself stays open for Shizuku. "
        + "Works over Wi-Fi without the cable."

    /// Short chip text.
    public var label: String {
        if let busy { return busy }
        if !tunnelActive { return "Phone offline" }
        if !supported { return peerKnown ? "Update phone app" : "Checking phone…" }
        if bridgeReady { return "On" }
        if !enabled { return portMayBeOpen ? "Off on phone" : "Off" }
        if isArmed { return "On" }
        let reachable = usbAttached || armsOverWifi
        if needsRearm { return "Phone restarted" }
        if userDisarmed { return "Paused" }
        if armsOverWifi && !knownPhone { return "Not set up yet" }
        return reachable ? "Ready to turn on" : "Needs the cable once"
    }

    /// One sentence on what happens next.
    public var detail: String {
        if !tunnelActive { return "Connect your phone to set this up." }
        if !supported {
            return peerKnown ? "Update Conduit on the phone to use this." : "Waiting for the phone…"
        }
        if bridgeReady { return "The phone's screen, PC Mode, apps and camera run over Wi-Fi, encrypted." }
        if !enabled {
            if portMayBeOpen {
                return usbAttached
                    ? "Turned off on the phone, but its adb port is still open."
                    : "Turned off on the phone. Its adb port stays open until you plug it in and close it here, or the phone restarts."
            }
            if armsOverWifi && !knownPhone && !cableOnly { return "The phone's screen, PC Mode and apps without the cable, encrypted. " + Self.withoutTheCable }
            return knownPhone && !cableOnly
                ? "The phone's screen, PC Mode and apps without the cable, encrypted. Turning it on needs Wireless debugging on the phone, or the cable."
                : "The phone's screen, PC Mode and apps without the cable, encrypted. Plug the phone in once and it turns on by itself."
        }
        if needsRearm {
            if cableOnly && !usbAttached { return "The phone restarted, which turned this off. Plug it in for a few seconds to turn it on again." }
            return usbAttached
                ? "The phone restarted, which turned this off. Turning it on again…"
                : "The phone restarted, which turned this off. It comes back by itself once the phone is on Wi-Fi with Wireless debugging on, or plug it in for a few seconds."
        }
        if isArmed {
            return usbAttached
                ? "On. Unplug the cable and everything goes on over Wi-Fi."
                : "On. Waiting for the phone on Wi-Fi…"
        }
        if userDisarmed {
            if usbAttached { return "Paused. Press Turn on to use it again." }
            if armsOverWifi && cableOnly { return "Paused. Press Turn on to use it again, no cable needed." }
            return armsOverWifi
                ? "Paused. Press Turn on to use it again over Wireless debugging, no cable needed."
                : "Paused. Plug the phone in to turn it on again."
        }
        if usbAttached { return "Plugged in: turning on by itself…" }
        if armsOverWifi && !knownPhone { return Self.withoutTheCable }
        if armsOverWifi {
            return "Turns on over this network, no cable needed. Keep Wireless debugging on (with \"Always allow on this network\") in the phone's Developer options."
        }
        return "Plug the phone in once and it turns on by itself."
    }
}
