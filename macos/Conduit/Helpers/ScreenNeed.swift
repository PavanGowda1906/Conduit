/// Why the phone's screen, PC Mode and the camera can't be opened right now. They all need the same way to the phone.
public struct ScreenNeed: Equatable, Sendable {
    /// On the tile, at most five words.
    public let step: String
    /// The whole sentence, once above the tiles. nil: it passes by itself.
    public let sentence: String?
    /// Where Settings explains it. Nothing is ever switched on by a click on such a tile.
    public let explained: SettingsPart?

    public static let cable = ScreenNeed("Plug in the cable once", nil, .wirelessMirroring)

    private init(_ step: String, _ sentence: String? = nil, _ explained: SettingsPart? = nil) {
        self.step = step
        self.sentence = sentence
        self.explained = explained
    }

    /// nil: they can be opened.
    /// - Parameters:
    ///   - hasScrcpy: the program that shows the phone's screen is on this Mac.
    ///   - turnsOnByItself: the user has not switched the screen over Wi-Fi off.
    public static func now(route: PhoneStreamRoute, hasScrcpy: Bool, wireless: WirelessScrcpyStatus, turnsOnByItself: Bool) -> ScreenNeed? {
        guard case .unavailable = route else { return nil }
        guard hasScrcpy else {
            return ScreenNeed("See Settings",
                              "The program that shows the phone's screen is missing on this Mac. Settings says how to get it.", .tools)
        }
        guard wireless.tunnelActive else { return ScreenNeed("Reconnecting…") }
        if wireless.busy != nil || wireless.isArmed { return ScreenNeed("Connecting…") }
        guard wireless.supported else {
            return wireless.peerKnown
                ? ScreenNeed("Update Conduit on the phone",
                             "To see the phone's screen over Wi-Fi, update Conduit on the phone, or plug in the cable.", .wirelessMirroring)
                : ScreenNeed("Connecting…")
        }
        if !wireless.needsRearm, wireless.userDisarmed || (!wireless.enabled && !turnsOnByItself) {
            return ScreenNeed("Turn it on in Settings",
                              "The phone's screen over Wi-Fi is turned off. Turn it on in Settings, or plug in the cable.", .wirelessMirroring)
        }
        if wireless.armsOverWifi, !wireless.cableOnly {
            return ScreenNeed("Switch on Wireless debugging",
                              "To see the phone's screen over Wi-Fi, switch on Wireless debugging on the phone, or plug in the cable once.",
                              .wirelessMirroring)
        }
        return ScreenNeed("Plug in the cable once",
                          wireless.needsRearm ? "The phone was restarted. Plug in the cable once, and its screen opens over Wi-Fi again."
                              : "To see the phone's screen over Wi-Fi, plug in the cable once.", .wirelessMirroring)
    }
}
