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
    /// `listed`: whether it is one of the phone's launchable apps, `nil` when the phone did not say. An app
    /// that has a window is brought to the front, listed or not. The phone's Conduit app does not open itself there.
    public static func canOpen(_ package: String, listed: Bool?, windows: [PhoneTask]) -> Bool {
        guard AndroidName.isValidPackage(package) else { return false }
        if windows.contains(where: { $0.package == package }) { return true }
        return package != PhoneSetup.package && listed != false
    }
}

// MARK: Desktop icons

/// What the computer asks of the icons that Conduit on the phone draws on the PC Mode desktop, below the
/// windows (`DesktopIconsRequest` in the companion). The phone keeps them and where the user put them.
public enum DesktopIconsRequest: Equatable, Sendable {
    case show(display: Int)
    case hide
    /// These instead of what is there.
    case replace([String])
    case add(String)
    case remove(String)
    /// Where the open windows are, top first: a click on an open app's icon shows its window there.
    case windows([DesktopIconWindow])
}

public struct DesktopIconWindow: Equatable, Sendable {
    public let package: String
    public let bounds: PixelRect

    public init(package: String, bounds: PixelRect) {
        self.package = package
        self.bounds = bounds
    }
}

/// The phone's answer to a `DesktopIconsRequest`.
public enum DesktopIconsAnswer: Equatable, Sendable {
    /// Nobody chose any icons yet.
    case unset
    case packages([String])

    /// `nil`: the phone app is too old for icons. `am` prints the answer as `…, data="icons:a.b,c.d"`.
    public static func parse(_ output: String) -> DesktopIconsAnswer? {
        guard let start = output.range(of: "data=\"icons:") else { return nil }
        let rest = output[start.upperBound...]
        guard let end = rest.firstIndex(of: "\"") else { return nil }
        let list = rest[..<end]
        if list == "?" { return .unset }
        return .packages(list.split(separator: ",").map(String.init).filter(AndroidName.isValidPackage))
    }
}

/// Icons for a desktop nobody arranged yet: the pinned apps, then one everyday app of each kind. The same
/// as in the Linux app (`first_icons`).
public enum FirstDesktopIcons {
    public static let count = 8
    private static let kinds: [AppCategory] = [.internet, .communication, .media, .productivity, .social, .travel, .tools, .games]

    /// `apps`: in the order of their names.
    public static func pick(pinned: [String], apps: [(package: String, category: AppCategory)]) -> [String] {
        let known = Set(apps.map(\.package))
        var out = Array(pinned.filter(known.contains).prefix(count))
        for kind in kinds where out.count < count {
            if let next = apps.first(where: { $0.category == kind && !out.contains($0.package) }) { out.append(next.package) }
        }
        return out
    }
}
