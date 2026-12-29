import XCTest
@testable import ConduitHelpers

final class ThemeEngineTests: XCTestCase {
    private func parse(_ text: String, name: String = "Test") throws -> TerminalThemeParser.Result {
        try TerminalThemeParser.parse(data: Data(text.utf8), fallbackName: name)
    }

    // MARK: Colors

    func testHexParsingForms() {
        XCTAssertEqual(ThemeRGB(hex: "#1e1e2e")?.hex, "#1E1E2E")
        XCTAssertEqual(ThemeRGB(hex: "1E1E2E")?.hex, "#1E1E2E")
        XCTAssertEqual(ThemeRGB(hex: "0x1d1f21")?.hex, "#1D1F21")
        XCTAssertEqual(ThemeRGB(hex: "'#abc'")?.hex, "#AABBCC")
        XCTAssertEqual(ThemeRGB(hex: "#11223344")?.hex, "#112233")
        XCTAssertEqual(ThemeRGB(hex: "rgb:ff/80/00")?.hex, "#FF8000")
        XCTAssertNil(ThemeRGB(hex: "base00"))
        XCTAssertNil(ThemeRGB(hex: "#12345"))
        XCTAssertNil(ThemeRGB(hex: "none"))
    }

    func testContrastAndEnsuringContrast() {
        XCTAssertEqual(ThemeRGB.black.contrast(with: .white), 21, accuracy: 0.01)
        let bg = ThemeRGB(hex: "#282828")!
        let dim = ThemeRGB(hex: "#3c3836")!
        XCTAssertLessThan(dim.contrast(with: bg), 3)
        XCTAssertGreaterThanOrEqual(dim.ensuringContrast(4.5, against: bg).contrast(with: bg), 4.5)
        let c = ThemeRGB(hue: 0.6, saturation: 0.5, brightness: 0.8)
        XCTAssertEqual(c.hsb.hue, 0.6, accuracy: 0.01)
        XCTAssertEqual(c.hsb.saturation, 0.5, accuracy: 0.01)
    }

    // MARK: Parsers

    func testGhosttyTheme() throws {
        var text = "background = 1e1e2e\nforeground = #cdd6f4\ncursor-color = #f5e0dc\nselection-background = #585b70\n"
        for i in 0..<16 { text += "palette = \(i)=#\(String(format: "%02x", i))0000\n" }
        let r = try parse(text, name: "Catppuccin Mocha")
        XCTAssertEqual(r.format, .ghostty)
        XCTAssertEqual(r.theme.name, "Catppuccin Mocha")
        XCTAssertEqual(r.theme.background.hex, "#1E1E2E")
        XCTAssertEqual(r.theme.cursor?.hex, "#F5E0DC")
        XCTAssertEqual(r.theme.selectionBackground?.hex, "#585B70")
        XCTAssertEqual(r.theme.ansi.count, 16)
        XCTAssertEqual(r.theme.ansi[15].hex, "#0F0000")
        XCTAssertTrue(r.theme.isDark)
    }

    func testKittyTheme() throws {
        var text = "# vim:ft=kitty\nbackground #fbf1c7\nforeground   #3c3836\ncursor #3c3836  # comment\nselection_background #ebdbb2\n"
        for i in 0..<16 { text += "color\(i) #\(String(format: "%02x", i * 10))1010\n" }
        let r = try parse(text)
        XCTAssertEqual(r.format, .kitty)
        XCTAssertEqual(r.theme.background.hex, "#FBF1C7")
        XCTAssertEqual(r.theme.cursor?.hex, "#3C3836")
        XCTAssertEqual(r.theme.ansi[3].hex, "#1E1010")
        XCTAssertFalse(r.theme.isDark)
    }

    func testAlacrittyToml() throws {
        let text = """
        [colors.primary]
        background = '#1d1f21' # dark
        foreground = "#c5c8c6"

        [colors.cursor]
        cursor = "#ffffff"

        [colors.selection]
        background = "#373b41"

        [colors.normal]
        black = "#1d1f21"
        red = "#cc6666"
        green = "#b5bd68"
        yellow = "#f0c674"
        blue = "#81a2be"
        magenta = "#b294bb"
        cyan = "#8abeb7"
        white = "#c5c8c6"

        [colors.bright]
        black = "#666666"
        red = "#d54e53"
        green = "#b9ca4a"
        yellow = "#e7c547"
        blue = "#7aa6da"
        magenta = "#c397d8"
        cyan = "#70c0b1"
        white = "#eaeaea"
        """
        let r = try parse(text)
        XCTAssertEqual(r.format, .alacritty)
        XCTAssertEqual(r.theme.background.hex, "#1D1F21")
        XCTAssertEqual(r.theme.selectionBackground?.hex, "#373B41")
        XCTAssertEqual(r.theme.cursor?.hex, "#FFFFFF")
        XCTAssertEqual(r.theme.ansi[4].hex, "#81A2BE")
        XCTAssertEqual(r.theme.ansi[12].hex, "#7AA6DA")
    }

    func testAlacrittyYamlAndDottedToml() throws {
        let yaml = """
        colors:
          primary:
            background: '0x002b36'
            foreground: '0x839496'
          normal:
            black:   '0x073642'
            red:     '0xdc322f'
            green:   '0x859900'
            yellow:  '0xb58900'
            blue:    '0x268bd2'
            magenta: '0xd33682'
            cyan:    '0x2aa198'
            white:   '0xeee8d5'
        """
        let y = try parse(yaml)
        XCTAssertEqual(y.theme.background.hex, "#002B36")
        XCTAssertEqual(y.theme.ansi[1].hex, "#DC322F")
        XCTAssertEqual(y.theme.ansi[9].hex, "#DC322F", "bright repeats normal when absent")

        let dotted = "colors.primary.background = \"#101010\"\ncolors.primary.foreground = \"#efefef\"\n"
        let d = try parse(dotted)
        XCTAssertEqual(d.theme.background.hex, "#101010")
        XCTAssertEqual(d.theme.foreground.hex, "#EFEFEF")
    }

    func testPywalJson() throws {
        var colors: [String: String] = [:]
        for i in 0..<16 { colors["color\(i)"] = String(format: "#%02x%02x%02x", i, i * 2, i * 3) }
        let json: [String: Any] = [
            "wallpaper": "/home/me/wall.png",
            "special": ["background": "#0b0d10", "foreground": "#c4c6c8", "cursor": "#c4c6c8"],
            "colors": colors,
        ]
        let data = try JSONSerialization.data(withJSONObject: json)
        let r = try TerminalThemeParser.parse(data: data, fallbackName: "pywal")
        XCTAssertEqual(r.format, .pywal)
        XCTAssertEqual(r.theme.background.hex, "#0B0D10")
        XCTAssertEqual(r.theme.ansi[5].hex, "#050A0F")
    }

    func testBase16Yaml() throws {
        let text = """
        scheme: "Gruvbox dark, medium"
        author: "Dawid Kurek"
        base00: "282828"
        base01: "3c3836"
        base02: "504945"
        base03: "665c54"
        base04: "bdae93"
        base05: "d5c4a1"
        base06: "ebdbb2"
        base07: "fbf1c7"
        base08: "fb4934"
        base09: "fe8019"
        base0A: "fabd2f"
        base0B: "b8bb26"
        base0C: "8ec07c"
        base0D: "83a598"
        base0E: "d3869b"
        base0F: "d65d0e"
        """
        let r = try parse(text)
        XCTAssertEqual(r.format, .base16)
        XCTAssertEqual(r.theme.name, "Gruvbox dark, medium")
        XCTAssertEqual(r.theme.background.hex, "#282828")
        XCTAssertEqual(r.theme.foreground.hex, "#D5C4A1")
        XCTAssertEqual(r.theme.ansi[4].hex, "#83A598")
        XCTAssertEqual(r.theme.ansi[1].hex, "#FB4934")
        XCTAssertEqual(r.theme.ansi[8].hex, "#665C54")

        let tinted = "system: \"base16\"\nname: \"Nested\"\npalette:\n  base00: \"#111111\"\n  base05: \"#eeeeee\"\n  base0D: \"#3366ff\"\n"
        let t = try parse(tinted)
        XCTAssertEqual(t.theme.name, "Nested")
        XCTAssertEqual(t.theme.ansi[4].hex, "#3366FF")
    }

    func testXresourcesWithDefines() throws {
        let text = """
        ! pywal
        #define base00 #1a1b26
        *.background: base00
        *.foreground: #c0caf5
        URxvt*cursorColor: #c0caf5
        *color0:  #15161e
        *.color1: rgb:f7/76/8e
        *color2:  #9ece6a
        *color3:  #e0af68
        *color4:  #7aa2f7
        *color5:  #bb9af7
        *color6:  #7dcfff
        *color7:  #a9b1d6
        """
        let r = try parse(text)
        XCTAssertEqual(r.format, .xresources)
        XCTAssertEqual(r.theme.background.hex, "#1A1B26")
        XCTAssertEqual(r.theme.ansi[1].hex, "#F7768E")
        XCTAssertEqual(r.theme.cursor?.hex, "#C0CAF5")
    }

    func testWindowsTerminalAndITerm() throws {
        let wt: [String: Any] = [
            "name": "One Half Dark", "background": "#282C34", "foreground": "#DCDFE4", "cursorColor": "#A3B3CC",
            "black": "#282C34", "red": "#E06C75", "green": "#98C379", "yellow": "#E5C07B",
            "blue": "#61AFEF", "purple": "#C678DD", "cyan": "#56B6C2", "white": "#DCDFE4",
        ]
        let r = try TerminalThemeParser.parse(data: try JSONSerialization.data(withJSONObject: wt), fallbackName: "x")
        XCTAssertEqual(r.format, .windowsTerminal)
        XCTAssertEqual(r.theme.name, "One Half Dark")
        XCTAssertEqual(r.theme.ansi[5].hex, "#C678DD")

        func comp(_ r: Double, _ g: Double, _ b: Double) -> [String: Any] {
            ["Red Component": r, "Green Component": g, "Blue Component": b, "Color Space": "sRGB"]
        }
        var plist: [String: Any] = ["Background Color": comp(0, 0, 0), "Foreground Color": comp(1, 1, 1)]
        for i in 0..<16 { plist["Ansi \(i) Color"] = comp(Double(i) / 15, 0, 0) }
        let data = try PropertyListSerialization.data(fromPropertyList: plist, format: .xml, options: 0)
        let it = try TerminalThemeParser.parse(data: data, fallbackName: "Imported")
        XCTAssertEqual(it.format, .iterm)
        XCTAssertEqual(it.theme.name, "Imported")
        XCTAssertEqual(it.theme.ansi[15].hex, "#FF0000")
    }

    func testRejectsFilesWithoutColors() {
        XCTAssertThrowsError(try parse("")) { XCTAssertEqual($0 as? TerminalThemeParseError, .empty) }
        XCTAssertThrowsError(try parse("font-size = 13\nwindow-padding-x = 4\n"))
        XCTAssertThrowsError(try TerminalThemeParser.parse(data: Data(count: TerminalThemeParser.maxBytes + 1), fallbackName: "big")) {
            XCTAssertEqual($0 as? TerminalThemeParseError, .tooLarge)
        }
        // Background + foreground alone is enough; ANSI colors get filled in.
        let minimal = try? parse("background = #000000\nforeground = #ffffff\n")
        XCTAssertEqual(minimal?.theme.ansi.count, 16)
    }

    // MARK: Role mapping

    private func sampleTheme(bg: String, fg: String, blue: String) -> TerminalTheme {
        var ansi = (0..<16).map { _ in ThemeRGB(hex: "#888888")! }
        ansi[1] = ThemeRGB(hex: "#cc241d")!
        ansi[9] = ThemeRGB(hex: "#fb4934")!
        ansi[4] = ThemeRGB(hex: blue)!
        ansi[12] = ThemeRGB(hex: blue)!
        return TerminalTheme(name: "s", background: ThemeRGB(hex: bg)!, foreground: ThemeRGB(hex: fg)!, ansi: ansi)
    }

    func testTerminalRolesAreReadable() {
        for theme in [
            sampleTheme(bg: "#1e1e2e", fg: "#cdd6f4", blue: "#89b4fa"),
            sampleTheme(bg: "#fbf1c7", fg: "#3c3836", blue: "#076678"),
            sampleTheme(bg: "#282828", fg: "#ebdbb2", blue: "#458588"),
        ] {
            let roles = ThemeRoleMapper.roles(for: theme, accent: .auto)
            XCTAssertEqual(roles.isDark, theme.isDark)
            XCTAssertEqual(roles.surface, theme.background)
            XCTAssertGreaterThanOrEqual(roles.onSurface.contrast(with: roles.surface), 4.5)
            XCTAssertGreaterThanOrEqual(roles.onPrimaryContainer.contrast(with: roles.primaryContainer), 4.5)
            XCTAssertGreaterThanOrEqual(roles.onErrorContainer.contrast(with: roles.errorContainer), 4.5)
            XCTAssertGreaterThanOrEqual(roles.primary.contrast(with: roles.surface), 3.0)
            // Container ladder moves steadily from the surface toward the foreground.
            let ladder = [roles.surfaceContainerLow, roles.surfaceContainer, roles.surfaceContainerHigh, roles.surfaceContainerHighest]
            let distances = ladder.map { $0.contrast(with: roles.surface) }
            XCTAssertEqual(distances, distances.sorted())
        }
    }

    /// Every bundled Ghostty theme maps to readable roles and round-trips through the parser.
    func testAllBundledThemesAreReadable() throws {
        let url = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Conduit/Resources/Themes/terminal-themes.json")
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any])
        let entries = try XCTUnwrap(json["themes"] as? [[String: Any]])
        XCTAssertGreaterThan(entries.count, 800)
        for e in entries {
            let name = try XCTUnwrap(e["n"] as? String)
            var text = "background = \(e["bg"]!)\nforeground = \(e["fg"]!)\n"
            for (i, hex) in (e["p"] as! [String]).enumerated() { text += "palette = \(i)=#\(hex)\n" }
            let theme = try parse(text, name: name).theme
            XCTAssertEqual(theme.background.hex.lowercased(), "#" + (e["bg"] as! String), name)
            let roles = ThemeRoleMapper.roles(for: theme, accent: .auto)
            XCTAssertGreaterThanOrEqual(roles.onSurface.contrast(with: roles.surface), 4.5, name)
            XCTAssertGreaterThanOrEqual(roles.onPrimaryContainer.contrast(with: roles.primaryContainer), 4.4, name)
            XCTAssertGreaterThanOrEqual(roles.onErrorContainer.contrast(with: roles.errorContainer), 4.4, name)
            // What is on or chosen in a light theme.
            if !roles.isDark { XCTAssertGreaterThanOrEqual(roles.onPrimary.contrast(with: roles.primary), 4.4, name) }
        }
    }

    func testAccentChoice() {
        let theme = sampleTheme(bg: "#1e1e2e", fg: "#cdd6f4", blue: "#89b4fa")
        XCTAssertEqual(ThemeRoleMapper.roles(for: theme, accent: .auto).primaryContainer.hex, "#89B4FA")
        XCTAssertEqual(ThemeRoleMapper.roles(for: theme, accent: .red).primaryContainer.hex, "#FB4934",
                       "the brighter red reads better on a dark background")
        // A gray "blue" falls back to the most vivid readable hue.
        let gray = sampleTheme(bg: "#1e1e2e", fg: "#cdd6f4", blue: "#8a8a8a")
        XCTAssertNotEqual(ThemeRoleMapper.resolvedAccent(for: gray, choice: .auto).hex, "#8A8A8A")
    }

    func testPhonePaletteMapping() throws {
        let tones: (UInt32) -> [UInt32] = { base in
            // Light → dark ladder like Android's tonal palettes (tone 0 = white, 1000 = black).
            (0..<13).map { i in
                let v = UInt32(255 - min(255, i * 21))
                return (v << 16) | (v << 8) | min(255, v + base)
            }
        }
        let p = try XCTUnwrap(ThemeRoleMapper.TonalPalettes(
            accent1: tones(30), accent2: tones(10), accent3: tones(20), neutral1: tones(0), neutral2: tones(2)
        ))
        let dark = ThemeRoleMapper.roles(for: p, isDark: true)
        let light = ThemeRoleMapper.roles(for: p, isDark: false)
        XCTAssertTrue(dark.surface.isDark)
        XCTAssertFalse(light.surface.isDark)
        XCTAssertGreaterThanOrEqual(dark.onSurface.contrast(with: dark.surface), 4.5)
        XCTAssertGreaterThanOrEqual(light.onSurface.contrast(with: light.surface), 4.5)
        XCTAssertGreaterThanOrEqual(dark.onPrimaryContainer.contrast(with: dark.primaryContainer), 4.5)
        XCTAssertNil(ThemeRoleMapper.TonalPalettes(accent1: [1], accent2: [], accent3: [], neutral1: [], neutral2: []))
    }

    func testSeedExtraction() {
        // Solid saturated blue → blue hue; grayscale → nil.
        let blue = [UInt8](repeating: 0, count: 16 * 16 * 4).enumerated().map { i, _ -> UInt8 in
            switch i % 4 { case 0: return 40; case 1: return 90; case 2: return 200; default: return 255 }
        }
        let seed = MonetSeedExtractor.seed(rgbaPixels: blue)
        XCTAssertNotNil(seed)
        XCTAssertEqual(seed?.hue ?? 0, ThemeRGB(r: 40 / 255, g: 90 / 255, b: 200 / 255).hsb.hue, accuracy: 0.01)
        XCTAssertTrue((0.24...0.44).contains(seed?.saturation ?? 0))
        let gray = [UInt8](repeating: 128, count: 16 * 16 * 4)
        XCTAssertNil(MonetSeedExtractor.seed(rgbaPixels: gray))
    }
}
