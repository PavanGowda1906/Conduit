import Foundation

/// Parses common open-source Linux & editor color themes (Catppuccin, Gruvbox, Nord, Dracula,
/// Tokyo Night, VS Code JSON, Base16 YAML/JSON, Kitty/Ghostty/Alacritty TOML/conf, Xresources)
/// into a `ThemeStore.ThemePreset`. Pure local parsing; bounded input size, zero network calls.
enum ThemeImporter {
    enum ImportError: Error, LocalizedError {
        case fileTooLarge
        case unreadable
        case noColorsFound

        var errorDescription: String? {
            switch self {
            case .fileTooLarge: return "Theme file is larger than 512 KB."
            case .unreadable: return "Could not read theme file as UTF-8 text."
            case .noColorsFound: return "No recognizable theme colors (background / accent / palette) were found."
            }
        }
    }

    static let maxBytes = 512 * 1024

    static func parseFile(at url: URL) throws -> ThemeStore.ThemePreset {
        let attrs = try FileManager.default.attributesOfItem(atPath: url.path)
        if let size = attrs[.size] as? NSNumber, size.intValue > maxBytes {
            throw ImportError.fileTooLarge
        }
        let data = try Data(contentsOf: url)
        guard data.count <= maxBytes else { throw ImportError.fileTooLarge }
        guard let text = String(data: data, encoding: .utf8) else { throw ImportError.unreadable }
        let fallbackName = url.deletingPathExtension().lastPathComponent
        return try parse(text: text, fallbackName: fallbackName)
    }

    static func parse(text: String, fallbackName: String = "Imported Theme") throws -> ThemeStore.ThemePreset {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed.utf8.count <= maxBytes else {
            throw ImportError.noColorsFound
        }

        // 1. Try Conduit native JSON format first
        if let data = trimmed.data(using: .utf8),
           let native = try? JSONDecoder().decode(ThemeStore.ThemePreset.self, from: data) {
            return native
        }

        // 2. Try VS Code / generic JSON dictionary
        if trimmed.hasPrefix("{"),
           let data = trimmed.data(using: .utf8),
           let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            if let parsed = parseJSONObject(obj, fallbackName: fallbackName) {
                return parsed
            }
        }

        // 3. Key-value / TOML / Kitty / Ghostty / Alacritty / Base16 YAML / Xresources
        return try parseKeyValueLines(trimmed, fallbackName: fallbackName)
    }

    // MARK: - JSON (VS Code / Base16 / Generic)

    private static func parseJSONObject(_ obj: [String: Any], fallbackName: String) -> ThemeStore.ThemePreset? {
        let name = (obj["name"] as? String ?? obj["scheme"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedName = (name?.isEmpty == false) ? name! : fallbackName

        var map: [String: UInt32] = [:]

        if let colors = obj["colors"] as? [String: Any] {
            for (k, v) in colors {
                if let s = v as? String, let hex = parseHex(s) {
                    map[k.lowercased()] = hex
                }
            }
        }
        if let palette = obj["palette"] as? [String: Any] {
            for (k, v) in palette {
                if let s = v as? String, let hex = parseHex(s) {
                    map[k.lowercased()] = hex
                }
            }
        }
        for (k, v) in obj {
            if let s = v as? String, let hex = parseHex(s) {
                map[k.lowercased()] = hex
            }
        }

        let bg = firstValue(in: map, keys: ["editor.background", "background", "base00", "base"])
        let fg = firstValue(in: map, keys: ["editor.foreground", "foreground", "base05", "text"])
        let sidebar = firstValue(in: map, keys: ["sidebar.background", "mantle", "crust", "base01"])
        let surface = firstValue(in: map, keys: ["editorwidget.background", "panel.background", "surface", "surface0", "base02"])
        let accent = firstValue(in: map, keys: [
            "button.background", "focusborder", "textlink.foreground", "accent",
            "blue", "mauve", "orange", "base0d", "color4",
        ])
        let secondary = firstValue(in: map, keys: [
            "terminal.ansicyan", "terminal.ansimagenta", "teal", "sapphire", "base0c", "color6",
        ])

        guard let baseHex = bg ?? sidebar ?? surface else { return nil }
        return buildPreset(
            name: resolvedName,
            baseHex: baseHex,
            sidebarHex: sidebar,
            surfaceHex: surface,
            textHex: fg,
            accentHex: accent,
            secondaryHex: secondary
        )
    }

    // MARK: - Key-Value / TOML / Conf / YAML / Xresources

    private static func parseKeyValueLines(_ text: String, fallbackName: String) throws -> ThemeStore.ThemePreset {
        var name = fallbackName
        var map: [String: UInt32] = [:]
        var allFoundHexes: [UInt32] = []

        for rawLine in text.split(whereSeparator: \.isNewline) {
            let line = rawLine.trimmingCharacters(in: .whitespaces)
            if line.isEmpty || line.hasPrefix("#") || line.hasPrefix("//") || line.hasPrefix("!") || line.hasPrefix(";") {
                continue
            }
            // Strip inline comments only outside hex `#RRGGBB`
            if let eqOrColon = line.firstIndex(where: { $0 == "=" || $0 == ":" }) ?? line.firstIndex(of: " ") {
                let rawKey = String(line[..<eqOrColon]).trimmingCharacters(in: CharacterSet(charactersIn: " \"'*.\t"))
                let restIdx = line.index(after: eqOrColon)
                let rawVal = String(line[restIdx...]).trimmingCharacters(in: CharacterSet(charactersIn: " \"'\t,"))
                let key = rawKey.lowercased()

                if (key == "name" || key == "scheme" || key == "theme") && !rawVal.isEmpty && parseHex(rawVal) == nil {
                    name = rawVal
                    continue
                }
                if let hex = firstHexIn(rawVal) {
                    map[key] = hex
                    allFoundHexes.append(hex)
                }
            } else if let hex = firstHexIn(line) {
                allFoundHexes.append(hex)
            }
        }

        let bg = firstValue(in: map, keys: ["background", "base", "base00", "bg", "primary.background"])
        let sidebar = firstValue(in: map, keys: ["mantle", "crust", "base01", "dim"])
        let surface = firstValue(in: map, keys: ["surface", "surface0", "surface1", "base02", "selection_background"])
        let fg = firstValue(in: map, keys: ["foreground", "text", "fg", "base05", "primary.foreground"])
        let accent = firstValue(in: map, keys: [
            "accent", "cursor", "selection_background", "blue", "color4", "color12",
            "base0d", "cyan", "color6", "magenta", "color5", "orange", "color3",
        ])
        let secondary = firstValue(in: map, keys: [
            "color6", "color14", "teal", "color5", "color2", "base0c",
        ])

        guard let baseHex = bg ?? sidebar ?? surface ?? allFoundHexes.first else {
            throw ImportError.noColorsFound
        }
        return buildPreset(
            name: name,
            baseHex: baseHex,
            sidebarHex: sidebar,
            surfaceHex: surface,
            textHex: fg,
            accentHex: accent ?? (allFoundHexes.count > 2 ? allFoundHexes[2] : nil),
            secondaryHex: secondary ?? (allFoundHexes.count > 3 ? allFoundHexes[3] : nil)
        )
    }

    // MARK: - Derivation & Hex Utilities

    private static func buildPreset(
        name: String,
        baseHex: UInt32,
        sidebarHex: UInt32?,
        surfaceHex: UInt32?,
        textHex: UInt32?,
        accentHex: UInt32?,
        secondaryHex: UInt32?
    ) -> ThemeStore.ThemePreset {
        let isLight = luminance(baseHex) > 0.52
        let resolvedSidebar = sidebarHex ?? shiftLuminance(baseHex, delta: isLight ? -0.04 : -0.02)
        let resolvedSurface = surfaceHex ?? shiftLuminance(baseHex, delta: isLight ? -0.06 : 0.05)
        let resolvedText = textHex ?? (isLight ? 0x1D1D1F : 0xF5F5F7)
        let resolvedAccent = accentHex ?? 0x0A84FF
        let resolvedSecondary = secondaryHex ?? resolvedAccent

        return ThemeStore.ThemePreset(
            id: "custom-\(UUID().uuidString)",
            name: name,
            isBuiltIn: false,
            mode: isLight ? .balanced : .deep,
            baseHex: baseHex,
            sidebarHex: resolvedSidebar,
            surfaceHex: resolvedSurface,
            textHex: resolvedText,
            accentHex: resolvedAccent,
            nodes: [
                ThemeStore.Node(id: UUID(), x: 0.20, y: 0.18, hex: resolvedAccent),
                ThemeStore.Node(id: UUID(), x: 0.82, y: 0.24, hex: resolvedSecondary),
            ],
            intensity: isLight ? 0.22 : 0.34,
            spreadAngle: 35.0
        )
    }

    private static func firstValue(in map: [String: UInt32], keys: [String]) -> UInt32? {
        for key in keys {
            if let value = map[key] { return value }
        }
        return nil
    }

    static func firstHexIn(_ string: String) -> UInt32? {
        // Match #RRGGBB, #RRGGBBAA, 0xRRGGBB
        let patterns = [
            "#[0-9A-Fa-f]{6,8}",
            "0[xX][0-9A-Fa-f]{6}",
        ]
        for pattern in patterns {
            if let range = string.range(of: pattern, options: .regularExpression) {
                if let hex = parseHex(String(string[range])) {
                    return hex
                }
            }
        }
        return nil
    }

    static func parseHex(_ raw: String) -> UInt32? {
        var s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if s.hasPrefix("#") { s.removeFirst() }
        else if s.lowercased().hasPrefix("0x") { s.removeFirst(2) }
        else { return nil }

        if s.count == 8 {
            s = String(s.prefix(6)) // Drop alpha channel
        }
        guard s.count == 6, let val = UInt32(s, radix: 16) else { return nil }
        return val
    }

    static func luminance(_ hex: UInt32) -> Double {
        let r = Double((hex >> 16) & 0xFF) / 255.0
        let g = Double((hex >> 8) & 0xFF) / 255.0
        let b = Double(hex & 0xFF) / 255.0
        return 0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    static func shiftLuminance(_ hex: UInt32, delta: Double) -> UInt32 {
        let r = min(max(Double((hex >> 16) & 0xFF) / 255.0 + delta, 0), 1)
        let g = min(max(Double((hex >> 8) & 0xFF) / 255.0 + delta, 0), 1)
        let b = min(max(Double(hex & 0xFF) / 255.0 + delta, 0), 1)
        return (UInt32(round(r * 255)) << 16) | (UInt32(round(g * 255)) << 8) | UInt32(round(b * 255))
    }
}
