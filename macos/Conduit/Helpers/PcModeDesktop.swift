import Foundation

// What the PC Mode desktop shows, and how its App Drawer sorts the phone's apps. Pure.

/// The picture behind PC Mode's windows. Conduit on the phone draws it (`DesktopStyle` in the companion);
/// the coloured ones come without the clock.
public enum PcModeWallpaper: String, CaseIterable, Sendable {
    /// Dark waves with a clock: what the phone shows until it is told otherwise.
    case clock
    case blue, tide, graphite, meadow, ember

    public var title: String {
        self == .clock ? "Dark with clock" : rawValue.capitalized
    }

    /// Sky at the top left and at the bottom right, back wave, front wave, light on the back wave.
    /// The same as in the Linux app. `nil`: the phone's own.
    public var colors: [UInt32]? {
        switch self {
        case .clock: return nil
        case .blue: return [0x0E2238, 0x2C6C9E, 0x154A78, 0x081626, 0xE9B98F]
        case .tide: return [0x08262A, 0x2A7D7C, 0x135154, 0x051719, 0xBFE0CF]
        case .graphite: return [0x17171A, 0x505157, 0x2F3035, 0x0D0D0F, 0xA9A9AF]
        case .meadow: return [0x12261A, 0x3F7F56, 0x1F5637, 0x0A1710, 0xE3D9A0]
        case .ember: return [0x2B1420, 0x9A4A46, 0x5E2536, 0x160A11, 0xF0B98A]
        }
    }
}

/// Apps opened in PC Mode, latest first. Package names only.
public struct RecentApps: Equatable, Sendable {
    public static let maxCount = 12

    public private(set) var packages: [String]

    public init(_ packages: [String] = []) {
        self.packages = PinnedApps(packages).packages
    }

    public mutating func opened(_ package: String) {
        guard AndroidName.isValidPackage(package) else { return }
        packages.removeAll { $0 == package }
        packages.insert(package, at: 0)
        packages = Array(packages.prefix(Self.maxCount))
    }
}

/// The App Drawer's groups. The phone only tells which apps are games; the others go by words in their
/// name and package. The same words as in the Linux app (`desktop_model.rs`).
public enum AppCategory: String, CaseIterable, Sendable {
    case communication, social, media, productivity, internet, games, shopping, travel, tools, system, other

    public var title: String {
        switch self {
        case .media: return "Photos & Media"
        case .shopping: return "Shopping & Money"
        case .travel: return "Maps & Travel"
        default: return rawValue.capitalized
        }
    }

    public static func of(label: String, package: String, isSystem: Bool, isGame: Bool) -> AppCategory {
        if isGame { return .games }
        let text = "\(label.lowercased()) \(package.lowercased())"
        for (category, words) in keywords where words.contains(where: { text.contains($0) }) { return category }
        return isSystem ? .system : .other
    }

    /// Asked in this order.
    private static let keywords: [(AppCategory, [String])] = [
        (.communication, ["message", "messag", "sms", "mms", "dialer", "contacts", "phone", "whatsapp", "telegram", "signal",
                          "mail", "gmail", "outlook", "chat", "meet", "zoom", "teams", "skype", "discord", "slack", "viber", "duo"]),
        (.social, ["instagram", "facebook", "twitter", "x.android", "reddit", "snapchat", "tiktok", "musically", "linkedin",
                   "threads", "mastodon", "pinterest", "tumblr", "bluesky"]),
        (.media, ["photo", "gallery", "camera", "music", "spotify", "youtube", "video", "player", "netflix", "prime",
                  "podcast", "audio", "radio", "vlc", "media", "album", "tv", "hotstar", "jiocinema"]),
        (.productivity, ["docs", "sheets", "slides", "office", "word", "excel", "powerpoint", "notes", "keep", "notion",
                         "calendar", "drive", "dropbox", "onedrive", "task", "todo", "pdf", "scanner", "evernote", "obsidian"]),
        (.internet, ["browser", "chrome", "firefox", "opera", "brave", "edge", "duckduckgo", "vivaldi", "search", "news"]),
        (.games, ["game", "games", "play.games", "puzzle", "chess", "craft", "legends", "pubg", "royale", "clash", "candy", "battle"]),
        (.shopping, ["shop", "amazon", "flipkart", "store.app", "pay", "wallet", "bank", "upi", "paytm", "phonepe", "money",
                     "finance", "zomato", "swiggy", "food", "myntra", "meesho"]),
        (.travel, ["maps", "map", "uber", "ola", "lyft", "travel", "booking", "airbnb", "flight", "rail", "irctc", "transit", "weather"]),
        (.tools, ["settings", "files", "filemanager", "calculator", "clock", "compass", "recorder", "flashlight", "translate",
                  "keyboard", "authenticator", "vpn", "termux", "backup", "security", "cleaner", "manager"]),
    ]
}

/// Which app a tap on a notification can open in PC Mode.
public enum PcModeLaunch {
    /// `listed`: the phone's launchable apps, `nil` while they are not known. An app that has a window is
    /// brought to the front, listed or not. The phone's Conduit app does not open itself there.
    public static func canOpen(_ package: String, listed: Set<String>?, windows: [PhoneTask]) -> Bool {
        guard AndroidName.isValidPackage(package) else { return false }
        if windows.contains(where: { $0.package == package }) { return true }
        return package != PhoneSetup.package && listed?.contains(package) != false
    }
}
