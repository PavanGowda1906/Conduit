import Foundation

/// A terminal-style color scheme: background, foreground and the 16 ANSI colors. This is the
/// common shape of Ghostty, kitty, Alacritty, pywal, base16, Xresources, iTerm2 and Windows
/// Terminal themes, so any of them can drive the app palette.
public struct TerminalTheme: Hashable, Sendable, Codable {
    public var name: String
    public var background: ThemeRGB
    public var foreground: ThemeRGB
    public var cursor: ThemeRGB?
    public var selectionBackground: ThemeRGB?
    /// Exactly 16 colors: 0–7 normal (black, red, green, yellow, blue, magenta, cyan, white), 8–15 bright.
    public var ansi: [ThemeRGB]

    public init(
        name: String,
        background: ThemeRGB,
        foreground: ThemeRGB,
        cursor: ThemeRGB? = nil,
        selectionBackground: ThemeRGB? = nil,
        ansi: [ThemeRGB]
    ) {
        self.name = name
        self.background = background
        self.foreground = foreground
        self.cursor = cursor
        self.selectionBackground = selectionBackground
        self.ansi = TerminalTheme.normalizedAnsi(ansi, background: background, foreground: foreground)
    }

    public var isDark: Bool { background.isDark }

    /// Pads or trims to 16 colors. Missing normal colors are blended from xterm defaults toward
    /// the theme's own background/foreground; missing bright colors repeat the normal ones.
    static func normalizedAnsi(_ colors: [ThemeRGB], background: ThemeRGB, foreground: ThemeRGB) -> [ThemeRGB] {
        filledAnsi(colors.prefix(16).map { Optional($0) }, background: background, foreground: foreground)
    }

    /// Fills gaps slot by slot: normal colors from defaults, bright colors from their normal twin.
    static func filledAnsi(_ partial: [ThemeRGB?], background: ThemeRGB, foreground: ThemeRGB) -> [ThemeRGB] {
        let defaults: [UInt32] = [0x000000, 0xCD3131, 0x0DBC79, 0xE5E510, 0x2472C8, 0xBC3FBC, 0x11A8CD, 0xE5E5E5]
        var out: [ThemeRGB] = []
        for i in 0..<16 {
            if i < partial.count, let c = partial[i] {
                out.append(c)
            } else if i >= 8 {
                out.append(out[i - 8])
            } else if i == 0 {
                out.append(background.mixed(with: .black, 0.2))
            } else if i == 7 {
                out.append(foreground)
            } else {
                out.append(ThemeRGB(rgb24: defaults[i]))
            }
        }
        return out
    }
}

/// Theme file formats the parser understands.
public enum TerminalThemeFormat: String, Sendable, CaseIterable {
    case ghostty = "Ghostty"
    case kitty = "kitty"
    case alacritty = "Alacritty"
    case pywal = "pywal"
    case base16 = "base16"
    case xresources = "Xresources"
    case iterm = "iTerm2"
    case windowsTerminal = "Windows Terminal"
    case generic = "Key/value"

    /// File extensions offered in the import panel.
    public static let importExtensions = ["", "conf", "toml", "yml", "yaml", "json", "itermcolors", "xresources", "theme", "colors", "txt"]
}

public enum TerminalThemeParseError: Error, Equatable, LocalizedError, Sendable {
    case empty
    case tooLarge
    case missingColors(String)

    public var errorDescription: String? {
        switch self {
        case .empty: return "The file is empty."
        case .tooLarge: return "The file is too large to be a color theme."
        case .missingColors(let detail): return "No usable colors found (\(detail))."
        }
    }
}

public enum TerminalThemeParser {
    /// Theme files are tiny; anything bigger is rejected before parsing.
    public static let maxBytes = 512 * 1024

    public struct Result: Sendable {
        public let theme: TerminalTheme
        public let format: TerminalThemeFormat
    }

    public static func parse(data: Data, fallbackName: String) throws -> Result {
        guard !data.isEmpty else { throw TerminalThemeParseError.empty }
        guard data.count <= maxBytes else { throw TerminalThemeParseError.tooLarge }
        let text = String(decoding: data, as: UTF8.self)
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { throw TerminalThemeParseError.empty }

        if trimmed.hasPrefix("<?xml") || trimmed.hasPrefix("<plist") || trimmed.hasPrefix("<!DOCTYPE plist") {
            return try parseITerm(data: data, fallbackName: fallbackName)
        }
        if trimmed.hasPrefix("{"), let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            return try parseJSON(json, fallbackName: fallbackName)
        }
        return try parseLines(text, fallbackName: fallbackName)
    }

    // MARK: - JSON (pywal, Windows Terminal)

    private static func parseJSON(_ json: [String: Any], fallbackName: String) throws -> Result {
        func color(_ any: Any?) -> ThemeRGB? { (any as? String).flatMap(ThemeRGB.init(hex:)) }

        if let colors = json["colors"] as? [String: Any] {
            // pywal: {"special": {"background", "foreground", "cursor"}, "colors": {"color0" ...}}
            let special = json["special"] as? [String: Any] ?? [:]
            let ansi = (0..<16).compactMap { color(colors["color\($0)"]) }
            guard let bg = color(special["background"]) ?? ansi.first,
                  let fg = color(special["foreground"]) ?? (ansi.count > 7 ? ansi[7] : nil) else {
                throw TerminalThemeParseError.missingColors("pywal JSON without background/foreground")
            }
            let theme = TerminalTheme(name: fallbackName, background: bg, foreground: fg,
                                      cursor: color(special["cursor"]), ansi: ansi)
            return Result(theme: theme, format: .pywal)
        }

        // Windows Terminal scheme (optionally wrapped in {"schemes": [...]})
        var scheme = json
        if let schemes = json["schemes"] as? [[String: Any]], let first = schemes.first {
            scheme = first
        }
        let names = ["black", "red", "green", "yellow", "blue", "purple", "cyan", "white"]
        let normal = names.compactMap { color(scheme[$0]) }
        let bright = names.compactMap { color(scheme["bright" + $0.prefix(1).uppercased() + $0.dropFirst()]) }
        guard let bg = color(scheme["background"]), let fg = color(scheme["foreground"]) else {
            throw TerminalThemeParseError.missingColors("JSON without background/foreground")
        }
        let theme = TerminalTheme(
            name: (scheme["name"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? fallbackName,
            background: bg,
            foreground: fg,
            cursor: color(scheme["cursorColor"]),
            selectionBackground: color(scheme["selectionBackground"]),
            ansi: normal.count == 8 ? normal + (bright.count == 8 ? bright : []) : []
        )
        return Result(theme: theme, format: .windowsTerminal)
    }

    // MARK: - iTerm2 .itermcolors (XML plist)

    private static func parseITerm(data: Data, fallbackName: String) throws -> Result {
        guard let plist = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any] else {
            throw TerminalThemeParseError.missingColors("unreadable property list")
        }
        func color(_ key: String) -> ThemeRGB? {
            guard let dict = plist[key] as? [String: Any],
                  let r = (dict["Red Component"] as? NSNumber)?.doubleValue,
                  let g = (dict["Green Component"] as? NSNumber)?.doubleValue,
                  let b = (dict["Blue Component"] as? NSNumber)?.doubleValue else { return nil }
            return ThemeRGB(r: r, g: g, b: b)
        }
        let ansi = (0..<16).compactMap { color("Ansi \($0) Color") }
        guard let bg = color("Background Color"), let fg = color("Foreground Color") else {
            throw TerminalThemeParseError.missingColors("iTerm2 colors without background/foreground")
        }
        let theme = TerminalTheme(name: fallbackName, background: bg, foreground: fg,
                                  cursor: color("Cursor Color"), selectionBackground: color("Selection Color"),
                                  ansi: ansi.count == 16 ? ansi : [])
        return Result(theme: theme, format: .iterm)
    }

    // MARK: - Line formats (Ghostty, kitty, Alacritty TOML/YAML, base16, Xresources)

    private static let ansiNames = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"]

    private static func parseLines(_ text: String, fallbackName: String) throws -> Result {
        var bg: ThemeRGB?
        var fg: ThemeRGB?
        var cursor: ThemeRGB?
        var selection: ThemeRGB?
        var ansi = [ThemeRGB?](repeating: nil, count: 16)
        var base16: [Int: ThemeRGB] = [:]
        var name: String?
        var tomlSection = ""
        var yamlStack: [(indent: Int, key: String)] = []
        var format: TerminalThemeFormat?
        var macros: [String: String] = [:]

        func note(_ f: TerminalThemeFormat) {
            if format == nil { format = f }
        }

        for rawLine in text.components(separatedBy: .newlines) {
            let indent = rawLine.prefix { $0 == " " || $0 == "\t" }.count
            var line = rawLine.trimmingCharacters(in: .whitespaces)
            // Xresources `#define base00 #181818` macros (pywal / base16-xresources output).
            if line.hasPrefix("#define") {
                let parts = line.split(whereSeparator: { $0 == " " || $0 == "\t" })
                if parts.count >= 3 { macros[String(parts[1])] = String(parts[2]) }
                continue
            }
            if line.isEmpty || line.hasPrefix("#") || line.hasPrefix("!") || line.hasPrefix(";") || line.hasPrefix("//") {
                continue
            }
            if line.hasPrefix("[") && line.hasSuffix("]") {
                tomlSection = line.dropFirst().dropLast().trimmingCharacters(in: .whitespaces).lowercased()
                yamlStack.removeAll()
                note(.alacritty)
                continue
            }
            if line.hasPrefix("- ") { line = String(line.dropFirst(2)) }

            guard let (rawKey, rawValue, separator) = splitKeyValue(line) else { continue }
            var key = rawKey.trimmingCharacters(in: CharacterSet(charactersIn: "\"' ")).lowercased()
            var value = stripInlineComment(rawValue).trimmingCharacters(in: .whitespaces)
            if let macro = macros[value] { value = macro }

            // YAML nesting (Alacritty .yml, tinted-theming base16 `palette:` blocks).
            if separator == ":" {
                while let last = yamlStack.last, last.indent >= indent { yamlStack.removeLast() }
                if value.isEmpty {
                    yamlStack.append((indent, key))
                    continue
                }
            }

            // Dotted / starred keys: Xresources `*.color0`, `URxvt*background`, `XTerm.vt100.foreground`
            // and TOML dotted keys `colors.primary.background`. The prefix becomes part of the section.
            var keyPrefix = ""
            if let cut = key.lastIndex(where: { $0 == "*" || $0 == "." }) {
                let tail = String(key[key.index(after: cut)...])
                if !tail.isEmpty {
                    if key.contains("*") || separator == ":" { note(.xresources) }
                    keyPrefix = key[..<cut].replacingOccurrences(of: "*", with: ".")
                        .trimmingCharacters(in: CharacterSet(charactersIn: "."))
                    key = tail
                }
            }

            let section = ([tomlSection] + yamlStack.map(\.key) + [keyPrefix])
                .filter { !$0.isEmpty }
                .joined(separator: ".")

            if key == "name" || key == "scheme" || key == "scheme-name" {
                let v = value.trimmingCharacters(in: CharacterSet(charactersIn: "\"'"))
                if !v.isEmpty, ThemeRGB(hex: v) == nil { name = v }
                continue
            }

            // Ghostty `palette = N=#rrggbb`
            if key == "palette", let eq = value.firstIndex(of: "=") {
                if let i = Int(value[..<eq].trimmingCharacters(in: .whitespaces)), (0..<16).contains(i),
                   let c = ThemeRGB(hex: String(value[value.index(after: eq)...])) {
                    ansi[i] = c
                    note(.ghostty)
                }
                continue
            }

            guard let color = ThemeRGB(hex: firstToken(value)) else { continue }

            // base16 / base24: base00 … base0F
            if key.count == 6, key.hasPrefix("base"), let i = Int(key.dropFirst(4), radix: 16) {
                base16[i] = color
                note(.base16)
                continue
            }

            // kitty / Xresources / generic: color0 … color15
            if key.hasPrefix("color"), let i = Int(key.dropFirst(5)), (0..<16).contains(i) {
                ansi[i] = color
                note(separator == " " ? .kitty : .generic)
                continue
            }

            // Alacritty: [colors.normal] / [colors.bright] black = "#…"
            if let i = ansiNames.firstIndex(of: key) {
                if section.hasSuffix("bright") {
                    ansi[8 + i] = color
                    note(.alacritty)
                } else if section.hasSuffix("normal") {
                    ansi[i] = color
                    note(.alacritty)
                }
                continue
            }

            switch key {
            case "background":
                if section.hasSuffix("selection") { selection = color } else if !section.hasSuffix("cursor") { bg = color }
            case "foreground":
                if !section.hasSuffix("selection") && !section.hasSuffix("cursor") { fg = color }
            case "cursor", "cursor-color", "cursor_color", "cursorcolor":
                cursor = color
            case "selection-background", "selection_background", "selectionbackground":
                selection = color
            default:
                break
            }
        }

        // base16 → ANSI using the standard base16-shell mapping.
        if !base16.isEmpty {
            if bg == nil { bg = base16[0x00] }
            if fg == nil { fg = base16[0x05] }
            let map: [Int: Int] = [
                0: 0x00, 1: 0x08, 2: 0x0B, 3: 0x0A, 4: 0x0D, 5: 0x0E, 6: 0x0C, 7: 0x05,
                8: 0x03, 9: 0x08, 10: 0x0B, 11: 0x0A, 12: 0x0D, 13: 0x0E, 14: 0x0C, 15: 0x07,
            ]
            for (slot, base) in map where ansi[slot] == nil {
                ansi[slot] = base16[base]
            }
            // base24 adds distinct bright colors in base12…base17.
            let bright: [Int: Int] = [9: 0x12, 10: 0x14, 11: 0x13, 12: 0x16, 13: 0x17, 14: 0x15]
            for (slot, base) in bright { if let c = base16[base] { ansi[slot] = c } }
        }

        if bg == nil, let c0 = ansi[0] { bg = c0 }
        if fg == nil, let c7 = ansi[7] { fg = c7 }
        guard let background = bg, let foreground = fg else {
            throw TerminalThemeParseError.missingColors("expected background and foreground")
        }
        let filled = TerminalTheme.filledAnsi(ansi, background: background, foreground: foreground)
        let theme = TerminalTheme(
            name: name ?? fallbackName,
            background: background,
            foreground: foreground,
            cursor: cursor,
            selectionBackground: selection,
            ansi: filled
        )
        return Result(theme: theme, format: format ?? .generic)
    }

    /// Splits `key = value`, `key: value` or `key value`. Returns the separator used.
    private static func splitKeyValue(_ line: String) -> (String, String, Character)? {
        let eq = line.firstIndex(of: "=")
        let colon = line.firstIndex(of: ":")
        let space = line.firstIndex(where: { $0 == " " || $0 == "\t" })
        // Pick the earliest separator, but never split `rgb:..` values at their colon.
        var candidates: [(String.Index, Character)] = []
        if let eq { candidates.append((eq, "=")) }
        if let colon { candidates.append((colon, ":")) }
        guard let (idx, sep) = candidates.min(by: { $0.0 < $1.0 }) ?? space.map({ ($0, " ") }) else { return nil }
        if let space, space < idx {
            // `color0  #000000` (kitty) or `key = value` with spaces before `=`.
            let before = line[..<space]
            let rest = line[space...].trimmingCharacters(in: .whitespaces)
            if rest.hasPrefix("=") || rest.hasPrefix(":") {
                return (String(before), String(rest.dropFirst()), rest.first ?? sep)
            }
            return (String(before), rest, " ")
        }
        return (String(line[..<idx]), String(line[line.index(after: idx)...]), sep)
    }

    /// Drops ` # comment` after a quoted or bare value, keeping `#rrggbb` colors intact.
    private static func stripInlineComment(_ value: String) -> String {
        let v = value.trimmingCharacters(in: .whitespaces)
        guard let quote = v.first, quote == "\"" || quote == "'" else {
            if let r = v.range(of: " #") { return String(v[..<r.lowerBound]) }
            if let r = v.range(of: "\t#") { return String(v[..<r.lowerBound]) }
            return v
        }
        let body = v.dropFirst()
        if let end = body.firstIndex(of: quote) { return String(body[..<end]) }
        return v
    }

    private static func firstToken(_ value: String) -> String {
        let v = value.trimmingCharacters(in: CharacterSet(charactersIn: "\"' "))
        return String(v.split(whereSeparator: { $0 == " " || $0 == "\t" || $0 == "," }).first ?? Substring(v))
    }
}
