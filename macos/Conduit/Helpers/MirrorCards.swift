/// The cards of the Mirror page, in their order, and what they say.
public enum MirrorCard: String, CaseIterable, Sendable {
    case screen, pcMode, camera

    public enum State: Equatable, Sendable { case off, opening, on, closing }

    public var title: String {
        switch self {
        case .screen: return "Phone screen"
        case .pcMode: return "PC Mode"
        case .camera: return "Phone camera"
        }
    }

    public var icon: String {
        switch self {
        case .screen: return "smartphone"
        case .pcMode: return "desktop_windows"
        case .camera: return "photo_camera"
        }
    }

    public func line(_ state: State) -> String {
        switch (state, self) {
        case (.opening, _): return "Opening…"
        case (.on, .screen): return "On · Drop files on its window, or paste a picture there with ⌘V"
        case (.on, _): return "On"
        case (.closing, _): return "Closing…"
        case (.off, .screen): return "See and use it here"
        case (.off, .pcMode): return "Phone apps on a desktop"
        // No webcam: only the Linux app can be one.
        case (.off, .camera): return "See its picture here, or record it"
        }
    }

    /// What the card's closed Options hold.
    public var holds: String {
        switch self {
        case .screen: return "Picture quality, sound, window, recording"
        case .pcMode: return "Size, window, sound"
        case .camera: return "Lens, picture, light, recording"
        }
    }

    /// Whether its Options are open: remembered.
    public var optionsKey: DefaultsKey {
        switch self {
        case .screen: return .mirrorOptionsOpen
        case .pcMode: return .pcModeOptionsOpen
        case .camera: return .cameraOptionsOpen
        }
    }
}
