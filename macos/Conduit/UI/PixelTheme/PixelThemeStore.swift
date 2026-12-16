import AppKit
import Combine
import ConduitHelpers
import SwiftUI

/// Where dynamic color comes from. When the source has nothing to offer (no song playing, phone
/// not connected yet, unreadable wallpaper) the app falls back to the chosen static theme.
public enum DynamicThemeSource: String, CaseIterable, Identifiable, Sendable {
    case off
    case wallpaper
    case phone
    case nowPlaying = "now_playing"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .off: return "Off"
        case .wallpaper: return "Wallpaper"
        case .phone: return "Phone"
        case .nowPlaying: return "Now Playing"
        }
    }

    public var icon: String {
        switch self {
        case .off: return "close"
        case .wallpaper: return "wallpaper"
        case .phone: return "smartphone"
        case .nowPlaying: return "music_note"
        }
    }
}

/// A static theme: a Material You seed preset, a bundled terminal theme, or a user theme file.
public enum StaticThemeRef: Hashable, Sendable {
    case monet(MonetSeedPreset)
    case terminal(String)
    /// Absolute path of a user theme file (or the pywal cache).
    case custom(String)

    var storageValue: String {
        switch self {
        case .monet(let p): return "monet:\(p.rawValue)"
        case .terminal(let name): return "terminal:\(name)"
        case .custom(let path): return "custom:\(path)"
        }
    }

    init?(storageValue: String) {
        guard let colon = storageValue.firstIndex(of: ":") else { return nil }
        let kind = storageValue[..<colon]
        let value = String(storageValue[storageValue.index(after: colon)...])
        guard !value.isEmpty else { return nil }
        switch kind {
        case "monet":
            guard let p = MonetSeedPreset(rawValue: value) else { return nil }
            self = .monet(p)
        case "terminal": self = .terminal(value)
        case "custom": self = .custom(value)
        default: return nil
        }
    }

    var isTerminalStyle: Bool {
        if case .monet = self { return false }
        return true
    }
}

// MARK: - Live Theme Store

@MainActor
public final class PixelThemeStore: ObservableObject {
    public static let shared = PixelThemeStore()

    private enum Keys {
        static let legacyPreset = DefaultsKey.themeLegacyPreset.rawValue
        static let legacyDynamicMedia = DefaultsKey.themeLegacyDynamicMedia.rawValue
        static let appearance = DefaultsKey.themeAppearance.rawValue
        static let staticTheme = DefaultsKey.themeStatic.rawValue
        static let dynamicSource = DefaultsKey.themeDynamicSource.rawValue
        static let accent = DefaultsKey.themeAccent.rawValue
        static let phoneTones = DefaultsKey.themePhoneTones.rawValue
    }

    private let defaults = UserDefaults.standard

    @Published public var dynamicSource: DynamicThemeSource {
        didSet {
            guard dynamicSource != oldValue else { return }
            defaults.set(dynamicSource.rawValue, forKey: Keys.dynamicSource)
            updateSourceLifecycle()
        }
    }

    @Published public var staticTheme: StaticThemeRef {
        didSet {
            defaults.set(staticTheme.storageValue, forKey: Keys.staticTheme)
            if case .terminal = staticTheme { catalog.loadIfNeeded() }
        }
    }

    @Published public var accent: ThemeAccent {
        didSet { defaults.set(accent.rawValue, forKey: Keys.accent) }
    }

    @Published public var appearance: AppearancePreference {
        didSet { defaults.set(appearance.rawValue, forKey: Keys.appearance) }
    }

    /// Seed from the current album art (only while `dynamicSource == .nowPlaying` and playing).
    @Published private(set) var artworkSeed: MonetSeedExtractor.Seed?
    /// Last palette the phone reported; kept (and persisted) while the phone is offline.
    @Published private(set) var phonePalettes: ThemeRoleMapper.TonalPalettes?
    @Published private(set) var phoneConnected = false
    /// The connected phone runs a companion or Android version without Material You colors.
    @Published private(set) var phoneUnsupported = false

    let catalog = TerminalThemeCatalog.shared
    let library = UserThemeLibrary()
    let wallpaper = WallpaperThemeSource()

    private var lastArtworkDigest: Int?
    private var cancellables: Set<AnyCancellable> = []
    private var appearanceApplyScheduled = false
    private var paletteCache: [ResolutionKey: PixelPalette] = [:]

    public init() {
        let d = UserDefaults.standard
        appearance = d.string(forKey: Keys.appearance).flatMap(AppearancePreference.init(rawValue:)) ?? .dark
        if let saved = d.string(forKey: Keys.staticTheme).flatMap(StaticThemeRef.init(storageValue:)) {
            staticTheme = saved
        } else {
            let legacy = d.string(forKey: Keys.legacyPreset).flatMap(MonetSeedPreset.init(rawValue:)) ?? .pixelBlue
            staticTheme = .monet(legacy)
        }
        if let saved = d.string(forKey: Keys.dynamicSource).flatMap(DynamicThemeSource.init(rawValue:)) {
            dynamicSource = saved
        } else {
            dynamicSource = d.bool(forKey: Keys.legacyDynamicMedia) ? .nowPlaying : .off
        }
        accent = d.string(forKey: Keys.accent).flatMap(ThemeAccent.init(rawValue:)) ?? .auto
        phonePalettes = Self.loadPhoneTones(from: d)

        // Child sources publish on their own; surface those as store changes.
        for publisher in [catalog.objectWillChange, library.objectWillChange, wallpaper.objectWillChange] {
            publisher.sink { [weak self] _ in self?.objectWillChange.send() }.store(in: &cancellables)
        }
        // Keep AppKit windows (appearance + background) in step with every theme change.
        objectWillChange.sink { [weak self] _ in self?.scheduleWindowAppearanceUpdate() }.store(in: &cancellables)

        if case .terminal = staticTheme { catalog.loadNow() }
        updateSourceLifecycle()
    }

    // MARK: Selection

    /// The selected terminal / user theme, if the static selection is one and it is available.
    var selectedTerminalTheme: TerminalTheme? {
        switch staticTheme {
        case .monet: return nil
        case .terminal(let name): return catalog.theme(named: name)
        case .custom(let path): return library.entry(id: path)?.theme
        }
    }

    var staticThemeDisplayName: String {
        switch staticTheme {
        case .monet(let p): return p.displayName
        case .terminal(let name): return name
        case .custom(let path):
            return library.entry(id: path)?.displayName ?? URL(fileURLWithPath: path).deletingPathExtension().lastPathComponent
        }
    }

    // MARK: Dynamic availability

    /// Whether the dynamic source currently provides colors (otherwise the static theme shows).
    var isDynamicActive: Bool {
        switch dynamicSource {
        case .off: return false
        case .wallpaper: return wallpaper.seed != nil
        case .phone: return phonePalettes != nil
        case .nowPlaying: return artworkSeed != nil
        }
    }

    /// One-line explanation of what is driving the colors right now.
    var dynamicStatusLine: String {
        let fallback = "Using \(staticThemeDisplayName)"
        switch dynamicSource {
        case .off:
            return "Dynamic color is off. \(fallback)."
        case .wallpaper:
            switch wallpaper.status {
            case .ready(let name): return "Following your Mac wallpaper (\(name))."
            case .reading: return "Reading your Mac wallpaper…"
            case .failed(let why): return "\(why). \(fallback)."
            case .idle: return "\(fallback)."
            }
        case .phone:
            if phoneUnsupported && phonePalettes == nil {
                return "Your phone doesn't share Material You colors (needs Android 12+ and an updated Conduit app). \(fallback)."
            }
            if phonePalettes == nil { return "Connect your phone to pick up its Material You colors. \(fallback)." }
            return phoneConnected ? "Following your phone's Material You colors." : "Phone offline. Keeping its last colors."
        case .nowPlaying:
            return artworkSeed != nil ? "Following the album art of what's playing." : "Nothing playing with artwork. \(fallback)."
        }
    }

    // MARK: Palette resolution

    private struct ResolutionKey: Hashable {
        let isDark: Bool
        let source: String
        let theme: TerminalTheme?
        let accent: ThemeAccent
        let seed: MonetSeedExtractor.Seed?
        let phone: ThemeRoleMapper.TonalPalettes?
        let preset: MonetSeedPreset?
    }

    /// Dark/light forced by the active terminal / user theme, which defines its own background.
    var forcedIsDark: Bool? {
        guard !isDynamicActive else { return nil }
        return selectedTerminalTheme?.isDark
    }

    private func preferredIsDark(systemScheme: ColorScheme) -> Bool {
        switch appearance {
        case .dark: return true
        case .light: return false
        case .system: return systemScheme == .dark
        }
    }

    public func palette(forSystemColorScheme scheme: ColorScheme) -> PixelPalette {
        let isDark = preferredIsDark(systemScheme: scheme)
        let key: ResolutionKey
        if isDynamicActive {
            switch dynamicSource {
            case .wallpaper:
                key = ResolutionKey(isDark: isDark, source: "wallpaper", theme: nil, accent: .auto, seed: wallpaper.seed, phone: nil, preset: nil)
            case .nowPlaying:
                key = ResolutionKey(isDark: isDark, source: "media", theme: nil, accent: .auto, seed: artworkSeed, phone: nil, preset: nil)
            case .phone:
                key = ResolutionKey(isDark: isDark, source: "phone", theme: nil, accent: .auto, seed: nil, phone: phonePalettes, preset: nil)
            case .off:
                key = staticKey(isDark: isDark)
            }
        } else {
            key = staticKey(isDark: isDark)
        }
        if let cached = paletteCache[key] { return cached }
        let palette = Self.build(key)
        if paletteCache.count > 8 { paletteCache.removeAll() }
        paletteCache[key] = palette
        return palette
    }

    private func staticKey(isDark: Bool) -> ResolutionKey {
        if let theme = selectedTerminalTheme {
            return ResolutionKey(isDark: theme.isDark, source: "terminal", theme: theme, accent: accent, seed: nil, phone: nil, preset: nil)
        }
        let preset: MonetSeedPreset
        if case .monet(let p) = staticTheme { preset = p } else { preset = .pixelBlue }
        return ResolutionKey(isDark: isDark, source: "monet", theme: nil, accent: .auto, seed: nil, phone: nil, preset: preset)
    }

    private static func build(_ key: ResolutionKey) -> PixelPalette {
        if let theme = key.theme {
            return PixelPalette(roles: ThemeRoleMapper.roles(for: theme, accent: key.accent))
        }
        if let phone = key.phone {
            return PixelPalette(roles: ThemeRoleMapper.roles(for: phone, isDark: key.isDark))
        }
        if let seed = key.seed {
            return PixelPalette.derive(hue: seed.hue, saturation: seed.saturation, seedHex: seed.preview.hex, isDark: key.isDark)
        }
        return PixelPalette.forPreset(key.preset ?? .pixelBlue, isDark: key.isDark)
    }

    /// Current AppKit palette using NSApp effectiveAppearance when set to `.system`.
    public var currentAppKitPalette: PixelPalette {
        let isSystemDark = NSApp?.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        return palette(forSystemColorScheme: isSystemDark ? .dark : .light)
    }

    /// SwiftUI color scheme to force (nil follows the system).
    var preferredColorScheme: ColorScheme? {
        if let forced = forcedIsDark { return forced ? .dark : .light }
        switch appearance {
        case .dark: return .dark
        case .light: return .light
        case .system: return nil
        }
    }

    public var nsAppearance: NSAppearance? {
        switch preferredColorScheme {
        case .dark: return NSAppearance(named: .darkAqua)
        case .light: return NSAppearance(named: .aqua)
        default: return nil
        }
    }

    /// The palette the Mac is painting with right now, for the phone companion's "Match Mac" theme.
    var companionThemeInfo: MacThemeInfo {
        let p = currentAppKitPalette
        let name: String
        if isDynamicActive {
            name = "\(dynamicSource.displayName) colors"
        } else {
            name = staticThemeDisplayName
        }
        let roles: [Color] = [
            p.surface, p.surfaceContainerLowest, p.surfaceContainerLow, p.surfaceContainer, p.surfaceContainerHigh,
            p.surfaceContainerHighest, p.primary, p.onPrimary, p.primaryContainer, p.onPrimaryContainer,
            p.secondaryContainer, p.onSecondaryContainer, p.onSurface, p.onSurfaceVariant, p.outline, p.outlineVariant,
            p.error, p.errorContainer, p.onErrorContainer, p.primaryContainer,
        ]
        return MacThemeInfo(name: String(name.prefix(128)), isDark: p.isDark, colors: roles.map(Self.rgb24))
    }

    private static func rgb24(_ color: Color) -> UInt32 {
        let ns = NSColor(color).usingColorSpace(.sRGB) ?? .black
        func c(_ v: CGFloat) -> UInt32 { UInt32((min(max(v, 0), 1) * 255).rounded()) }
        return (c(ns.redComponent) << 16) | (c(ns.greenComponent) << 8) | c(ns.blueComponent)
    }

    public func applyWindowAppearances() {
        let target = nsAppearance
        let surface = currentAppKitPalette.nsSurface
        // Our own windows only: not panels, and never the system's status-bar window behind the
        // menu-bar item, which would otherwise be painted as an opaque box around the icon.
        for window in NSApp?.windows ?? [] where !(window is NSPanel) && window.level < .statusBar {
            window.appearance = target
            window.backgroundColor = surface
        }
    }

    private func scheduleWindowAppearanceUpdate() {
        guard !appearanceApplyScheduled else { return }
        appearanceApplyScheduled = true
        // objectWillChange fires before the new value lands: apply on the next main-queue turn.
        DispatchQueue.main.async { [weak self] in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.appearanceApplyScheduled = false
                self.applyWindowAppearances()
            }
        }
    }

    // MARK: Sources

    private func updateSourceLifecycle() {
        if dynamicSource == .wallpaper { wallpaper.start() } else if wallpaper.isRunning { wallpaper.stop() }
        if dynamicSource != .nowPlaying, artworkSeed != nil {
            artworkSeed = nil
            lastArtworkDigest = nil
        }
    }

    /// Feeds the phone's Material You palette from telemetry. `telemetrySynced` is true once the
    /// phone answered a telemetry snapshot; a synced phone without a theme is an older companion.
    func updateFromPhone(_ info: PhoneThemeInfo?, telemetrySynced: Bool) {
        if phoneConnected != telemetrySynced { phoneConnected = telemetrySynced }
        guard let info else {
            let unsupported = telemetrySynced
            if phoneUnsupported != unsupported { phoneUnsupported = unsupported }
            return
        }
        guard info.available,
              let palettes = ThemeRoleMapper.TonalPalettes(
                accent1: info.accent1, accent2: info.accent2, accent3: info.accent3,
                neutral1: info.neutral1, neutral2: info.neutral2
              ) else {
            if !phoneUnsupported { phoneUnsupported = true }
            return
        }
        if phoneUnsupported { phoneUnsupported = false }
        guard palettes != phonePalettes else { return }
        phonePalettes = palettes
        let flat = info.accent1 + info.accent2 + info.accent3 + info.neutral1 + info.neutral2
        defaults.set(flat.map { Int($0) }, forKey: Keys.phoneTones)
    }

    private static func loadPhoneTones(from d: UserDefaults) -> ThemeRoleMapper.TonalPalettes? {
        guard let ints = d.array(forKey: Keys.phoneTones) as? [Int], ints.count == 65,
              ints.allSatisfy({ (0...0xFFFFFF).contains($0) }) else { return nil }
        let v = ints.map { UInt32($0) }
        return ThemeRoleMapper.TonalPalettes(
            accent1: Array(v[0..<13]), accent2: Array(v[13..<26]), accent3: Array(v[26..<39]),
            neutral1: Array(v[39..<52]), neutral2: Array(v[52..<65])
        )
    }

    /// Updates the album-art seed purely in memory from `MediaInfo`. Never logs or writes to disk.
    public func updateFromMedia(isPlaying: Bool, artworkJpeg: Data?) {
        guard dynamicSource == .nowPlaying, isPlaying, let data = artworkJpeg, !data.isEmpty else {
            if artworkSeed != nil {
                artworkSeed = nil
                lastArtworkDigest = nil
            }
            return
        }
        let digest = data.hashValue
        guard digest != lastArtworkDigest else { return }
        lastArtworkDigest = digest
        Task.detached(priority: .utility) { [weak self] in
            let seed = NSImage(data: data)
                .flatMap { $0.cgImage(forProposedRect: nil, context: nil, hints: nil) }
                .flatMap(MonetSeedExtractor.seed(from:))
            await MainActor.run {
                guard let self, self.dynamicSource == .nowPlaying, self.lastArtworkDigest == digest else { return }
                self.artworkSeed = seed
            }
        }
    }
}
