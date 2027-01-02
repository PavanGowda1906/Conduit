import Foundation
import Testing
@testable import ConduitHelpers

/// Settings > Look: what is saved, when glass is allowed, and that text stays readable on it.
@Suite struct LookTests {
    private static let steps = stride(from: 0.0, through: 1.0, by: 0.125).map { $0 }

    // MARK: Choice

    @Test func anythingUnknownIsPixel() {
        #expect(AppLook(saved: nil) == .pixel)
        #expect(AppLook(saved: "") == .pixel)
        #expect(AppLook(saved: "Glass") == .pixel)
        #expect(AppLook(saved: "pixel") == .pixel)
        #expect(AppLook(saved: "glass") == .glass)
        #expect(AppLook.allCases.map(\.title) == ["Pixel", "Liquid Glass"])
    }

    @Test func reduceTransparencyAlwaysShowsPixelSurfaces() {
        #expect(AppLook.glass.shown(reduceTransparency: true) == .pixel)
        #expect(AppLook.glass.shown(reduceTransparency: false) == .glass)
        #expect(AppLook.pixel.shown(reduceTransparency: true) == .pixel)
        #expect(AppLook.pixel.shown(reduceTransparency: false) == .pixel)
    }

    @Test func tintIsKeptBetweenClearAndTinted() {
        #expect(GlassTint.saved(nil) == GlassTint.standard)
        #expect(GlassTint.saved(0.0) == 0)
        #expect(GlassTint.saved(0.3) == 0.3)
        #expect(GlassTint.saved(-4) == 0)
        #expect(GlassTint.saved(7) == 1)
        #expect(GlassTint.saved(.nan) == GlassTint.standard)
        #expect(GlassTint.saved(.infinity) == GlassTint.standard)
        #expect((0.4...0.6).contains(GlassTint.standard))
    }

    @Test func theKeysAreTheOnesOnDisk() {
        #expect(DefaultsKey.look.rawValue == "conduit.look")
        #expect(DefaultsKey.lookGlassTint.rawValue == "conduit.look.glassTint")
    }

    // MARK: Slider

    @Test func moreTintIsNeverMoreSeeThrough() {
        for colors in Self.samples {
            let recipes = Self.steps.map { GlassRecipe(colors: colors, tint: $0, backdrop: .measured) }
            for (clearer, fuller) in zip(recipes, recipes.dropFirst()) {
                #expect(clearer.window <= fuller.window)
                #expect(clearer.card <= fuller.card)
                #expect(clearer.inner <= fuller.inner)
                #expect(clearer.floating <= fuller.floating)
                #expect(clearer.primaryFill <= fuller.primaryFill)
                #expect(clearer.errorFill <= fuller.errorFill)
                #expect(clearer.glassColor < fuller.glassColor)
            }
        }
    }

    @Test func theSliderShowsOnEverySurface() throws {
        let colors = try #require(Self.samples.first)
        let clear = GlassRecipe(colors: colors, tint: 0, backdrop: .measured)
        let tinted = GlassRecipe(colors: colors, tint: 1, backdrop: .measured)
        // Clear really is: most of what shows is the glass.
        #expect(clear.window < 0.3)
        #expect(clear.card < 0.4)
        #expect(clear.floating < 0.7)
        #expect(tinted.window - clear.window > 0.6)
        #expect(tinted.card - clear.card > 0.4)
        #expect(tinted.floating - clear.floating > 0.25)
        #expect(clear.glassColor == 0)
        // Even the tinted end is glass, not the Pixel look.
        for value in [tinted.window, tinted.card, tinted.inner, tinted.floating] { #expect(value < 1) }
    }

    @Test func aTintOutsideTheSliderIsClamped() throws {
        let colors = try #require(Self.samples.first)
        #expect(GlassRecipe(colors: colors, tint: -1) == GlassRecipe(colors: colors, tint: 0))
        #expect(GlassRecipe(colors: colors, tint: 2) == GlassRecipe(colors: colors, tint: 1))
    }

    /// Nothing was measured before macOS 26, so a pure white desktop may shine through there.
    @Test func anUnmeasuredSystemStaysMoreSolid() {
        for colors in Self.samples {
            for tint in Self.steps {
                let known = GlassRecipe(colors: colors, tint: tint, backdrop: .measured)
                let unknown = GlassRecipe(colors: colors, tint: tint, backdrop: .unknown)
                #expect(known.window <= unknown.window)
                #expect(known.floating <= unknown.floating)
            }
        }
    }

    // MARK: Readable text

    /// Text on the window, on a card, on a surface inside a card and on a floating bar or toast, with
    /// the worst thing behind the window, for the app's own colours.
    @Test func textKeepsItsContrastAtEveryStep() {
        for colors in Self.samples {
            for tint in Self.steps { expectReadable(colors, tint) }
        }
    }

    @Test func textKeepsItsContrastInEveryBundledTheme() throws {
        let url = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Conduit/Resources/Themes/terminal-themes.json")
        let json = try #require(JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any])
        let entries = try #require(json["themes"] as? [[String: Any]])
        #expect(entries.count > 800)
        for entry in entries {
            let name = try #require(entry["n"] as? String)
            let palette = try #require(entry["p"] as? [String]).compactMap { ThemeRGB(hex: $0) }
            let theme = TerminalTheme(name: name, background: try #require(ThemeRGB(hex: "\(entry["bg"]!)")),
                                      foreground: try #require(ThemeRGB(hex: "\(entry["fg"]!)")), ansi: palette)
            let colors = GlassColors(roles: ThemeRoleMapper.roles(for: theme, accent: .auto))
            for tint in [0, 0.5, 1] { expectReadable(colors, tint, name) }
        }
    }

    /// Now Playing's ambient picture takes the blurred desktop's place; it keeps to these two limits.
    @Test func textKeepsItsContrastOverTheAmbientPicture() {
        for colors in Self.samples {
            let limit = ThemeRGB.encoded(colors.isDark ? ArtPixels.darkCeiling : ArtPixels.lightFloor)
            let picture = ThemeRGB(r: limit, g: limit, b: limit)
            for tint in Self.steps {
                let recipe = GlassRecipe(colors: colors, tint: tint, isOverPicture: true, backdrop: .measured)
                #expect(recipe.card == GlassRecipe(colors: colors, tint: tint, backdrop: .measured).card)
                let behind = picture.mixed(with: colors.isDark ? .white : .black, GlassRecipe.glassLift)
                let backgrounds = [picture] + colors.containers.map { behind.mixed(with: $0, recipe.card) }
                let least = recipe.pageText.all.flatMap { text in backgrounds.map { text.contrast(with: $0) } }.min() ?? 0
                #expect(least >= 4.45, "\(colors.isDark) at \(tint)")
            }
        }
    }

    /// The app's own colours are readable as they are: glass must not repaint the main text.
    @Test func mainTextKeepsItsColour() {
        for colors in Self.samples {
            for tint in Self.steps {
                let recipe = GlassRecipe(colors: colors, tint: tint)
                for text in [recipe.pageText, recipe.floatingText] {
                    #expect(text.onSurface == colors.onSurface)
                    #expect(text.onSurfaceVariant == colors.onSurfaceVariant)
                }
            }
        }
    }

    /// One check per theme and step: the text that misses its contrast by most, and where.
    private func expectReadable(_ colors: GlassColors, _ tint: Double, _ name: String = "own colours") {
        for backdrop in [GlassBackdrop.measured, .unknown] { expectReadable(colors, tint, name, backdrop) }
    }

    private func expectReadable(_ colors: GlassColors, _ tint: Double, _ name: String, _ backdrop: GlassBackdrop) {
        let recipe = GlassRecipe(colors: colors, tint: tint, backdrop: backdrop)
        let best: ThemeRGB = colors.isDark ? .white : .black
        var worst = (margin: Double.infinity, place: "")
        func note(_ margin: Double, _ place: String) { if margin < worst.margin { worst = (margin, place) } }
        func check(_ texts: [ThemeRGB], on background: ThemeRGB, solid: ThemeRGB, _ place: String) {
            // A theme with a mid-grey background cannot do better than white or black on it.
            let wanted = min(4.5, best.contrast(with: solid))
            for text in texts { note(text.contrast(with: background) - wanted, place) }
        }
        let harmless: ThemeRGB = colors.isDark ? .black : .white
        for (desktop, content) in [(backdrop.window.worst(isDark: colors.isDark), backdrop.floating.worst(isDark: colors.isDark)),
                                   (harmless, harmless)] {
            let window = desktop.mixed(with: colors.surface, recipe.window)
            check(recipe.pageText.all, on: window, solid: colors.surface, "window")
            let behind = window.mixed(with: best, GlassRecipe.glassLift)
            for card in colors.containers {
                let onCard = behind.mixed(with: card, recipe.card)
                check(recipe.pageText.all, on: onCard, solid: card, "card")
                for inside in colors.containers {
                    check(recipe.pageText.all, on: onCard.mixed(with: inside, recipe.inner), solid: inside, "inside a card")
                }
                check(recipe.floatingText.all, on: content.mixed(with: card, recipe.floating), solid: card, "floating")
            }
            for (pair, opacity) in [(colors.primaryFill, recipe.primaryFill), (colors.errorFill, recipe.errorFill)] {
                let wanted = min(4.5, pair.text.contrast(with: pair.fill))
                note(pair.text.contrast(with: content.mixed(with: pair.fill, opacity)) - wanted, "accent")
            }
        }
        #expect(worst.margin > -0.03, "\(name) at \(tint): \(worst.place)")
        for text in [recipe.pageText, recipe.floatingText] {
            #expect(text.onPrimary.contrast(with: text.primary) >= 4.4, "\(name) at \(tint)")
        }
    }

    /// The main button, a switch that is on and the chosen page: in the light theme they were the palest thing there.
    @Test func whatIsOnStandsOutInBothThemes() {
        for colors in Self.samples {
            for surface in colors.containers + [colors.surface] {
                #expect(colors.primaryFill.fill.contrast(with: surface) >= 3, "\(colors.isDark ? "dark" : "light")")
            }
            #expect(colors.primaryFill.text.contrast(with: colors.primaryFill.fill) >= 4.5)
        }
    }

    // MARK: Colours

    /// The app's standard dark theme, and Material-like light and dark themes in five hues.
    static let samples: [GlassColors] = {
        func rgb(_ hex: UInt32) -> ThemeRGB { ThemeRGB(rgb24: hex) }
        var out = [GlassColors(
            isDark: true, surface: rgb(0x111318),
            containers: [rgb(0x0C0E13), rgb(0x191C20), rgb(0x1E2025), rgb(0x23262C), rgb(0x2D3037)],
            onSurface: rgb(0xE2E2E9), onSurfaceVariant: rgb(0xC3C6D0), outline: rgb(0x8D9199),
            primary: rgb(0xD3E2FF), onPrimary: rgb(0x0A315B), error: rgb(0xFFB4AB),
            primaryFill: .init(fill: rgb(0xA8C7FA), text: rgb(0x062E6F)),
            errorFill: .init(fill: rgb(0x93000A), text: rgb(0xFFDAD6))
        )]
        for (hue, s) in [(217.0, 0.33), (117, 0.28), (23, 0.43), (262, 0.24), (220, 0.02)] {
            func c(_ saturation: Double, _ brightness: Double) -> ThemeRGB {
                ThemeRGB(hue: hue / 360, saturation: saturation, brightness: brightness)
            }
            let n = min(s * 0.28, 0.14)
            out.append(GlassColors(
                isDark: true, surface: c(n, 0.095), containers: [0.072, 0.125, 0.145, 0.172, 0.215].map { c(n, $0) },
                onSurface: c(n * 0.35, 0.91), onSurfaceVariant: c(n * 0.45, 0.78), outline: c(n * 0.4, 0.58),
                primary: c(s * 0.55, 0.99), onPrimary: c(s * 1.8, 0.28), error: rgb(0xFFB4AB),
                primaryFill: .init(fill: c(s, 0.96), text: c(min(s * 1.9, 0.92), 0.32)),
                errorFill: .init(fill: rgb(0x93000A), text: rgb(0xFFDAD6))
            ))
            let l = min(s * 0.85, 0.48)
            out.append(GlassColors(
                isDark: false, surface: c(n * 0.35, 0.975),
                containers: [.white] + [0.945, 0.922, 0.896, 0.865].map { c(n * 0.5, $0) },
                onSurface: c(n * 0.6, 0.13), onSurfaceVariant: c(n * 0.55, 0.32), outline: c(n * 0.4, 0.49),
                primary: c(min(l * 1.65, 0.78), 0.58).underWhite, onPrimary: .white, error: rgb(0xBA1A1A),
                primaryFill: .init(fill: c(min(l * 1.65, 0.78), 0.58).underWhite, text: .white),
                errorFill: .init(fill: rgb(0xFFDAD6), text: rgb(0x410002))
            ))
        }
        return out
    }()
}

extension GlassColors {
    init(roles r: ThemeRoles) {
        self.init(
            isDark: r.isDark, surface: r.surface,
            containers: [r.surfaceContainerLowest, r.surfaceContainerLow, r.surfaceContainer,
                         r.surfaceContainerHigh, r.surfaceContainerHighest],
            onSurface: r.onSurface, onSurfaceVariant: r.onSurfaceVariant, outline: r.outline,
            primary: r.primary, onPrimary: r.onPrimary, error: r.error,
            // As `PixelStrongFill`.
            primaryFill: r.isDark ? .init(fill: r.primaryContainer, text: r.onPrimaryContainer) : .init(fill: r.primary, text: r.onPrimary),
            errorFill: .init(fill: r.errorContainer, text: r.onErrorContainer)
        )
    }
}
