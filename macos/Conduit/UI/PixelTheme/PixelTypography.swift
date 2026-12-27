import AppKit
import ConduitHelpers
import CoreText
import SwiftUI

/// Registers bundled open-source fonts (`MaterialSymbolsRounded.ttf` and `PlusJakartaSans.ttf`)
/// once via CoreText and exposes safe accessors with system fallbacks.
public enum PixelFonts {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var didRegister = false
    nonisolated(unsafe) private static var symbolsAvailable = false
    nonisolated(unsafe) private static var jakartaAvailable = false
    /// The user's choice, in memory: it is asked for with every label.
    nonisolated(unsafe) private static var chosen = InterfaceFont(
        saved: UserDefaults.standard.string(forKey: DefaultsKey.interfaceFont.rawValue))

    static var interfaceFont: InterfaceFont {
        get {
            lock.lock()
            defer { lock.unlock() }
            return chosen
        }
        set {
            lock.lock()
            chosen = newValue
            lock.unlock()
        }
    }

    public static func registerIfNeeded() {
        lock.lock()
        defer { lock.unlock() }
        guard !didRegister else { return }
        didRegister = true
        symbolsAvailable = registerFont(named: "MaterialSymbolsRounded")
        jakartaAvailable = registerFont(named: "PlusJakartaSans")
    }

    public static var hasMaterialSymbols: Bool {
        registerIfNeeded()
        lock.lock()
        defer { lock.unlock() }
        return symbolsAvailable
    }

    public static var hasPlusJakartaSans: Bool {
        registerIfNeeded()
        lock.lock()
        defer { lock.unlock() }
        return jakartaAvailable
    }

    private static func registerFont(named name: String) -> Bool {
        guard let url = findFontURL(named: name) else { return false }
        var error: Unmanaged<CFError>?
        let ok = CTFontManagerRegisterFontsForURL(url as CFURL, .process, &error)
        if ok { return true }
        if let err = error?.takeRetainedValue() {
            let code = CFErrorGetCode(err)
            // kCTFontManagerErrorAlreadyRegistered == 105
            if code == 105 { return true }
        }
        return false
    }

    private static func findFontURL(named name: String) -> URL? {
        #if SWIFT_PACKAGE
        let bundles = [Bundle.main, Bundle.module] + Bundle.allBundles
        #else
        let bundles = [Bundle.main] + Bundle.allBundles
        #endif
        let subdirs: [String?] = [nil, "Fonts", "Resources/Fonts"]
        for bundle in bundles {
            for sub in subdirs {
                if let url = bundle.url(forResource: name, withExtension: "ttf", subdirectory: sub) {
                    return url
                }
            }
        }
        return nil
    }

    // MARK: Plus Jakarta Sans helpers

    public static func uiFont(size: CGFloat, weight: Font.Weight = .regular) -> Font {
        registerIfNeeded()
        if interfaceFont == .system { return .system(size: size, weight: weight) }
        if hasPlusJakartaSans {
            let psName = jakartaPostScriptName(for: weight)
            if let ns = NSFont(name: psName, size: size) {
                return Font(ns)
            }
            return Font.custom("Plus Jakarta Sans", size: size).weight(weight)
        }
        return .system(size: size, weight: weight, design: .rounded)
    }

    public static func uiNSFont(size: CGFloat, weight: NSFont.Weight = .regular) -> NSFont {
        registerIfNeeded()
        if interfaceFont == .system { return NSFont.systemFont(ofSize: size, weight: weight) }
        if hasPlusJakartaSans {
            let ps = jakartaPostScriptName(forNSWeight: weight)
            if let ns = NSFont(name: ps, size: size) {
                return ns
            }
        }
        return NSFont.systemFont(ofSize: size, weight: weight)
    }

    /// System rounded font with true tabular numbers for jitter-free ping, battery, temp, and byte readouts.
    public static func numericFont(size: CGFloat, weight: Font.Weight = .medium) -> Font {
        .system(size: size, weight: weight, design: .rounded).monospacedDigit()
    }

    private static func jakartaPostScriptName(for weight: Font.Weight) -> String {
        switch weight {
        case .bold, .heavy, .black: return "PlusJakartaSans-Regular_Bold"
        case .semibold: return "PlusJakartaSans-Regular_SemiBold"
        case .medium: return "PlusJakartaSans-Regular_Medium"
        case .light, .thin, .ultraLight: return "PlusJakartaSans-Regular_Light"
        default: return "PlusJakartaSans-Regular"
        }
    }

    private static func jakartaPostScriptName(forNSWeight weight: NSFont.Weight) -> String {
        if weight >= .bold { return "PlusJakartaSans-Regular_Bold" }
        if weight >= .semibold { return "PlusJakartaSans-Regular_SemiBold" }
        if weight >= .medium { return "PlusJakartaSans-Regular_Medium" }
        return "PlusJakartaSans-Regular"
    }

    // MARK: Material Symbols Rounded helpers

    public static func symbolFont(size: CGFloat, filled: Bool, weight: Font.Weight = .regular) -> Font? {
        guard let ns = symbolNSFont(size: size, filled: filled, weight: weight) else { return nil }
        return Font(ns)
    }

    public static func symbolNSFont(size: CGFloat, filled: Bool, weight: Font.Weight = .regular) -> NSFont? {
        registerIfNeeded()
        guard hasMaterialSymbols else { return nil }
        let base = CTFontCreateWithName("MaterialSymbolsRounded-Regular" as CFString, size, nil)
        var desc = CTFontCopyFontDescriptor(base)
        let fillVal: Double = filled ? 1.0 : 0.0
        let wghtVal = symbolWeightNumber(weight)
        let opszVal = min(max(Double(size), 20.0), 48.0)

        desc = CTFontDescriptorCreateCopyWithVariation(desc, NSNumber(value: fourCharTag("FILL")), fillVal)
        desc = CTFontDescriptorCreateCopyWithVariation(desc, NSNumber(value: fourCharTag("wght")), wghtVal)
        desc = CTFontDescriptorCreateCopyWithVariation(desc, NSNumber(value: fourCharTag("opsz")), opszVal)
        let varied = CTFontCreateWithFontDescriptor(desc, size, nil)
        return varied as NSFont
    }

    private static func symbolWeightNumber(_ weight: Font.Weight) -> Double {
        switch weight {
        case .bold, .heavy, .black: return 600
        case .semibold: return 500
        case .medium: return 450
        case .light, .thin, .ultraLight: return 300
        default: return 400
        }
    }

    private static func fourCharTag(_ s: String) -> Int {
        var r = 0
        for byte in s.utf8 { r = (r << 8) | Int(byte) }
        return r
    }
}

/// The face of labels and headings. Windows follow at once (`PixelPalette.typeface`).
@MainActor
final class InterfaceFontStore: ObservableObject {
    static let shared = InterfaceFontStore()

    @Published var choice = PixelFonts.interfaceFont {
        didSet {
            guard choice != oldValue else { return }
            PixelFonts.interfaceFont = choice
            UserDefaults.standard.set(choice.rawValue, forKey: DefaultsKey.interfaceFont.rawValue)
        }
    }
}

/// Material 3 Expressive typography scale backed by Plus Jakarta Sans (with `.rounded` fallback).
public enum PixelTypography {
    public static var displaySmall: Font { PixelFonts.uiFont(size: 34, weight: .semibold) }
    public static var headlineMedium: Font { PixelFonts.uiFont(size: 24, weight: .semibold) }
    public static var titleLarge: Font { PixelFonts.uiFont(size: 20, weight: .semibold) }
    public static var titleMedium: Font { PixelFonts.uiFont(size: 16, weight: .semibold) }
    public static var labelLarge: Font { PixelFonts.uiFont(size: 14, weight: .semibold) }
    public static var bodyMedium: Font { PixelFonts.uiFont(size: 14, weight: .regular) }
    public static var labelMedium: Font { PixelFonts.uiFont(size: 12, weight: .medium) }
    public static var labelSmall: Font { PixelFonts.uiFont(size: 11, weight: .medium) }

    public static func numeric(_ size: CGFloat, weight: Font.Weight = .medium) -> Font {
        PixelFonts.numericFont(size: size, weight: weight)
    }
}
