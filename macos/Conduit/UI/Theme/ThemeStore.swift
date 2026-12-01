import SwiftUI

/// Full live workspace theme state: base/surface/sidebar/text/accent colors, Zen-style
/// gradient nodes, built-in open-source Linux/editor presets (Catppuccin, Gruvbox, Nord,
/// Dracula, Tokyo Night, Rosé Pine), and custom imported themes.
/// Persists strictly in `UserDefaults` (zero network, zero telemetry).
@MainActor
final class ThemeStore: ObservableObject {
    enum Mode: String, Codable, CaseIterable, Identifiable {
        case vibrant
        case balanced
        case deep

        var id: String { rawValue }

        var icon: String {
            switch self {
            case .vibrant: return "sparkles"
            case .balanced: return "sun.max.fill"
            case .deep: return "moon.stars.fill"
            }
        }

        var label: String {
            switch self {
            case .vibrant: return "Vibrant"
            case .balanced: return "Balanced"
            case .deep: return "Deep"
            }
        }
    }

    struct Node: Codable, Equatable, Identifiable {
        var id: UUID
        var x: Double
        var y: Double
        var hex: UInt32

        var color: Color { Color(hex: hex) }
    }

    struct ThemePreset: Codable, Equatable, Identifiable {
        var id: String
        var name: String
        var isBuiltIn: Bool
        var mode: Mode
        var baseHex: UInt32
        var sidebarHex: UInt32
        var surfaceHex: UInt32
        var textHex: UInt32
        var accentHex: UInt32
        var nodes: [Node]
        var intensity: Double
        var spreadAngle: Double
    }

    struct StateSnapshot: Codable, Equatable {
        var activePresetID: String?
        var activePresetName: String
        var mode: Mode
        var baseHex: UInt32
        var sidebarHex: UInt32
        var surfaceHex: UInt32
        var textHex: UInt32
        var accentHex: UInt32
        var nodes: [Node]
        var intensity: Double
        var spreadAngle: Double
    }

    static let gradientSwatches: [UInt32] = [
        0x0A84FF, // Tahoe Blue
        0x00F0FF, // Electric Cyan
        0x30D158, // Emerald
        0xFFD60A, // Solar Gold
        0xFF9F0A, // Amber
        0xFF453A, // Coral Red
        0xFF375F, // Rose
        0xBF5AF2, // Orchid Purple
        0x5E5CE6, // Indigo
        0xF5F5F7, // Silver White
    ]

    static let accentSwatches: [UInt32] = [
        0x0A84FF, // Tahoe Blue
        0x00F0FF, // Cyan
        0x30D158, // Green
        0xFE8019, // Gruvbox Orange
        0xCBA6F7, // Catppuccin Mauve
        0x88C0D0, // Nord Frost
        0xFF79C6, // Dracula Pink
        0x7AA2F7, // Tokyo Blue
        0xEBBCBA, // Rosé Pine
        0xFF453A, // Red
    ]

    // MARK: - Curated Open-Source Theme Presets

    static let builtInPresets: [ThemePreset] = [
        ThemePreset(
            id: "tahoe-dark",
            name: "Tahoe Dark",
            isBuiltIn: true,
            mode: .deep,
            baseHex: 0x141416,
            sidebarHex: 0x18181A,
            surfaceHex: 0x1C1C1F,
            textHex: 0xF5F5F7,
            accentHex: 0x0A84FF,
            nodes: [
                Node(id: UUID(uuidString: "00000000-0000-0000-0000-000000000001")!, x: 0.22, y: 0.18, hex: 0x0A84FF),
                Node(id: UUID(uuidString: "00000000-0000-0000-0000-000000000002")!, x: 0.82, y: 0.24, hex: 0x00F0FF),
            ],
            intensity: 0.35,
            spreadAngle: 35.0
        ),
        ThemePreset(
            id: "catppuccin-mocha",
            name: "Catppuccin Mocha",
            isBuiltIn: true,
            mode: .balanced,
            baseHex: 0x1E1E2E,
            sidebarHex: 0x181825,
            surfaceHex: 0x262637,
            textHex: 0xCDD6F4,
            accentHex: 0xCBA6F7,
            nodes: [
                Node(id: UUID(uuidString: "00000000-0000-0000-0000-000000000101")!, x: 0.20, y: 0.16, hex: 0xCBA6F7),
                Node(id: UUID(uuidString: "00000000-0000-0000-0000-000000000102")!, x: 0.84, y: 0.28, hex: 0x89B4FA),
            ],
            intensity: 0.42,
            spreadAngle: 40.0
        ),
        ThemePreset(
            id: "catppuccin-macchiato",
            name: "Catppuccin Macchiato",
            isBuiltIn: true,
            mode: .balanced,
            baseHex: 0x24273A,
            sidebarHex: 0x1E2030,
            surfaceHex: 0x2E3248,
            textHex: 0xCAD3F5,
            accentHex: 0x8AADF4,
            nodes: [
                Node(id: UUID(uuidString: "00000000-0000-0000-0000-000000000201")!, x: 0.22, y: 0.20, hex: 0x8AADF4),
                Node(id: UUID(uuidString: "00000000-0000-0000-0000-000000000202")!, x: 0.80, y: 0.26, hex: 0xF5BDE6),
            ],
            intensity: 0.38,
            spreadAngle: 25.0
        ),
        ThemePreset(
            id: "gruvbox-dark",
            name: "Gruvbox Dark",
            isBuiltIn: true,
            mode: .deep,
            baseHex: 0x282828,
            sidebarHex: 0x1D2021,
            surfaceHex: 0x32302F,
            textHex: 0xEBDBB2,
            accentHex: 0xFE8019,
            nodes: [
                Node(id: UUID(uuidString: "00000000-0000-0000-0000-000000000301")!, x: 0.20, y: 0.18, hex: 0xFE8019),
                Node(id: UUID(uuidString: "00000000-0000-0000-0000-000000000302")!, x: 0.82, y: 0.30, hex: 0xFABD2F),
            ],
            intensity: 0.34,
            spreadAngle: 45.0
        ),
        ThemePreset(
            id: "nord",
            name: "Nord",
            isBuiltIn: true,
            mode: .balanced,
            baseHex: 0x2E3440,
            sidebarHex: 0x242933,
            surfaceHex: 0x3B4252,
            textHex: 0xECEFF4,
            accentHex: 0x88C0D0,
            nodes: [
                Node(id: UUID(uuidString: "00000000-0000-0000-0000-000000000401")!, x: 0.22, y: 0.16, hex: 0x88C0D0),
                Node(id: UUID(uuidString: "00000000-0000-0000-0000-000000000402")!, x: 0.78, y: 0.26, hex: 0x81A1C1),
            ],
            intensity: 0.36,
            spreadAngle: 30.0
        ),
        ThemePreset(
            id: "dracula",
            name: "Dracula",
            isBuiltIn: true,
            mode: .vibrant,
            baseHex: 0x282A36,
            sidebarHex: 0x21222C,
            surfaceHex: 0x343746,
            textHex: 0xF8F8F2,
            accentHex: 0xBD93F9,
            nodes: [
                Node(id: UUID(uuidString: "00000000-0000-0000-0000-000000000501")!, x: 0.20, y: 0.18, hex: 0xBD93F9),
                Node(id: UUID(uuidString: "00000000-0000-0000-0000-000000000502")!, x: 0.82, y: 0.24, hex: 0xFF79C6),
            ],
            intensity: 0.40,
            spreadAngle: 38.0
        ),
        ThemePreset(
            id: "tokyo-night",
            name: "Tokyo Night",
            isBuiltIn: true,
            mode: .vibrant,
            baseHex: 0x1A1B26,
            sidebarHex: 0x16161E,
            surfaceHex: 0x24283B,
            textHex: 0xC0CAF5,
            accentHex: 0x7AA2F7,
            nodes: [
                Node(id: UUID(uuidString: "00000000-0000-0000-0000-000000000601")!, x: 0.20, y: 0.18, hex: 0x7AA2F7),
                Node(id: UUID(uuidString: "00000000-0000-0000-0000-000000000602")!, x: 0.82, y: 0.26, hex: 0xBB9AF7),
            ],
            intensity: 0.42,
            spreadAngle: 35.0
        ),
        ThemePreset(
            id: "rose-pine",
            name: "Rosé Pine",
            isBuiltIn: true,
            mode: .balanced,
            baseHex: 0x191724,
            sidebarHex: 0x15131F,
            surfaceHex: 0x26233A,
            textHex: 0xE0DEF4,
            accentHex: 0xEBBCBA,
            nodes: [
                Node(id: UUID(uuidString: "00000000-0000-0000-0000-000000000701")!, x: 0.22, y: 0.18, hex: 0xEBBCBA),
                Node(id: UUID(uuidString: "00000000-0000-0000-0000-000000000702")!, x: 0.82, y: 0.26, hex: 0xC4A7E7),
            ],
            intensity: 0.36,
            spreadAngle: 32.0
        ),
    ]

    // MARK: - Published State

    @Published var activePresetID: String? { didSet { save() } }
    @Published var activePresetName: String { didSet { save() } }
    @Published var mode: Mode { didSet { save() } }
    @Published var baseHex: UInt32 { didSet { save() } }
    @Published var sidebarHex: UInt32 { didSet { save() } }
    @Published var surfaceHex: UInt32 { didSet { save() } }
    @Published var textHex: UInt32 { didSet { save() } }
    @Published var accentHex: UInt32 { didSet { save() } }
    @Published var nodes: [Node] { didSet { save() } }
    @Published var selectedNodeID: UUID
    @Published var intensity: Double { didSet { save() } }
    @Published var spreadAngle: Double { didSet { save() } }
    @Published var customPresets: [ThemePreset] { didSet { saveCustomPresets() } }

    private static let stateKey = "conduit.workspaceTheme.v2"
    private static let customKey = "conduit.workspaceCustomThemes.v1"
    private let defaults = UserDefaults.standard
    private var suppressSave = false

    init() {
        let fallback = Self.builtInPresets[0]
        let loaded: StateSnapshot
        if let data = UserDefaults.standard.data(forKey: Self.stateKey),
           let decoded = try? JSONDecoder().decode(StateSnapshot.self, from: data),
           !decoded.nodes.isEmpty {
            loaded = decoded
        } else {
            loaded = StateSnapshot(
                activePresetID: fallback.id,
                activePresetName: fallback.name,
                mode: fallback.mode,
                baseHex: fallback.baseHex,
                sidebarHex: fallback.sidebarHex,
                surfaceHex: fallback.surfaceHex,
                textHex: fallback.textHex,
                accentHex: fallback.accentHex,
                nodes: fallback.nodes,
                intensity: fallback.intensity,
                spreadAngle: fallback.spreadAngle
            )
        }

        if let cData = UserDefaults.standard.data(forKey: Self.customKey),
           let cDecoded = try? JSONDecoder().decode([ThemePreset].self, from: cData) {
            self.customPresets = cDecoded
        } else {
            self.customPresets = []
        }

        self.activePresetID = loaded.activePresetID
        self.activePresetName = loaded.activePresetName
        self.mode = loaded.mode
        self.baseHex = loaded.baseHex
        self.sidebarHex = loaded.sidebarHex
        self.surfaceHex = loaded.surfaceHex
        self.textHex = loaded.textHex
        self.accentHex = loaded.accentHex
        self.nodes = loaded.nodes
        self.selectedNodeID = loaded.nodes[0].id
        self.intensity = loaded.intensity
        self.spreadAngle = loaded.spreadAngle
    }

    // MARK: - Computed Palette

    var allPresets: [ThemePreset] {
        Self.builtInPresets + customPresets
    }

    var primaryAccent: Color { Color(hex: accentHex) }
    var secondaryGlow: Color { nodes.dropFirst().first?.color ?? primaryAccent }

    var selectedNodeIndex: Int {
        nodes.firstIndex(where: { $0.id == selectedNodeID }) ?? 0
    }

    var baseCanvasColor: Color {
        switch mode {
        case .vibrant: return Color(hex: ThemeImporter.shiftLuminance(baseHex, delta: isLight ? -0.01 : 0.01))
        case .balanced: return Color(hex: baseHex)
        case .deep: return Color(hex: ThemeImporter.shiftLuminance(baseHex, delta: isLight ? 0.01 : -0.02))
        }
    }

    var isLight: Bool {
        ThemeImporter.luminance(baseHex) > 0.52
    }

    var effectiveGlowOpacity: Double {
        let modeMultiplier: Double
        switch mode {
        case .vibrant: modeMultiplier = 0.36
        case .balanced: modeMultiplier = 0.24
        case .deep: modeMultiplier = 0.14
        }
        return modeMultiplier * min(max(intensity, 0.05), 1.0)
    }

    var palette: ConduitPalette {
        let light = isLight
        let wellHex = ThemeImporter.shiftLuminance(baseHex, delta: light ? -0.03 : -0.025)
        let containerHex = ThemeImporter.shiftLuminance(surfaceHex, delta: light ? -0.03 : 0.04)
        let containerHighHex = ThemeImporter.shiftLuminance(surfaceHex, delta: light ? -0.06 : 0.08)

        let textPrimary = Color(hex: textHex)
        let textSecondary = Color(hex: textHex, opacity: light ? 0.72 : 0.68)
        let textTertiary = Color(hex: textHex, opacity: light ? 0.55 : 0.50)
        let textQuaternary = Color(hex: textHex, opacity: light ? 0.38 : 0.34)

        let borderColor = light ? Color.black.opacity(0.10) : Color.white.opacity(0.09)
        let borderProm = light ? Color.black.opacity(0.18) : Color.white.opacity(0.16)
        let topBorder = light ? Color.white.opacity(0.65) : Color.white.opacity(0.15)
        let bottomBorder = light ? Color.black.opacity(0.10) : Color.white.opacity(0.05)

        let accent = Color(hex: accentHex)
        let accentSecondary = Color(hex: ThemeImporter.shiftLuminance(accentHex, delta: light ? -0.10 : 0.14))
        let accentForeground: Color = ThemeImporter.luminance(accentHex) > 0.62 ? Color(hex: 0x111113) : .white

        return ConduitPalette(
            isLight: light,
            canvasBase: baseCanvasColor,
            surfaceDim: Color(hex: wellHex),
            surfaceSidebar: Color(hex: sidebarHex),
            surfaceContent: Color(hex: surfaceHex),
            surfaceContainer: Color(hex: containerHex),
            surfaceContainerHigh: Color(hex: containerHighHex),
            textPrimary: textPrimary,
            textSecondary: textSecondary,
            textTertiary: textTertiary,
            textQuaternary: textQuaternary,
            borderHairline: borderColor,
            borderProminent: borderProm,
            cardBorderTop: topBorder,
            cardBorderBottom: bottomBorder,
            accent: accent,
            accentForeground: accentForeground,
            accentSecondary: accentSecondary
        )
    }

    // MARK: - Mutations

    func applyPreset(_ preset: ThemePreset) {
        suppressSave = true
        activePresetID = preset.id
        activePresetName = preset.name
        mode = preset.mode
        baseHex = preset.baseHex
        sidebarHex = preset.sidebarHex
        surfaceHex = preset.surfaceHex
        textHex = preset.textHex
        accentHex = preset.accentHex
        nodes = preset.nodes.isEmpty ? Self.builtInPresets[0].nodes : preset.nodes
        selectedNodeID = nodes[0].id
        intensity = preset.intensity
        spreadAngle = preset.spreadAngle
        suppressSave = false
        save()
    }

    func saveImportedPreset(_ preset: ThemePreset) {
        if let idx = customPresets.firstIndex(where: { $0.id == preset.id }) {
            customPresets[idx] = preset
        } else {
            customPresets.insert(preset, at: 0)
        }
        applyPreset(preset)
    }

    func deleteCustomPreset(id: String) {
        customPresets.removeAll { $0.id == id }
        if activePresetID == id {
            resetToDefault()
        }
    }

    func setAccentColor(hex: UInt32) {
        activePresetID = nil
        accentHex = hex
    }

    func setSurfaceColor(hex: UInt32) {
        activePresetID = nil
        surfaceHex = hex
    }

    func setBaseColor(hex: UInt32) {
        activePresetID = nil
        baseHex = hex
        sidebarHex = ThemeImporter.shiftLuminance(hex, delta: isLight ? -0.04 : -0.02)
        if isLight && ThemeImporter.luminance(textHex) > 0.55 {
            textHex = 0x1D1D1F
        } else if !isLight && ThemeImporter.luminance(textHex) < 0.45 {
            textHex = 0xF5F5F7
        }
    }

    func updateSelectedNodeColor(hex: UInt32) {
        activePresetID = nil
        let idx = selectedNodeIndex
        guard nodes.indices.contains(idx) else { return }
        nodes[idx].hex = hex
    }

    func updateSelectedNodePosition(x: Double, y: Double) {
        activePresetID = nil
        let idx = selectedNodeIndex
        guard nodes.indices.contains(idx) else { return }
        nodes[idx].x = min(max(x, 0.06), 0.94)
        nodes[idx].y = min(max(y, 0.06), 0.94)
    }

    func addNode() {
        guard nodes.count < 3 else { return }
        activePresetID = nil
        let nextHex = Self.gradientSwatches[(nodes.count * 3 + 2) % Self.gradientSwatches.count]
        let newNode = Node(
            id: UUID(),
            x: nodes.count == 1 ? 0.78 : 0.50,
            y: nodes.count == 1 ? 0.72 : 0.78,
            hex: nextHex
        )
        nodes.append(newNode)
        selectedNodeID = newNode.id
    }

    func removeSelectedNode() {
        guard nodes.count > 1 else { return }
        activePresetID = nil
        let idx = selectedNodeIndex
        nodes.remove(at: idx)
        selectedNodeID = nodes[min(idx, nodes.count - 1)].id
    }

    func randomizeHarmony() {
        activePresetID = nil
        let baseIdx = Int.random(in: 0..<Self.gradientSwatches.count)
        for i in nodes.indices {
            nodes[i].hex = Self.gradientSwatches[(baseIdx + i * 2) % Self.gradientSwatches.count]
        }
        accentHex = nodes[0].hex
    }

    func exportCurrentAsJSON() -> String {
        let preset = ThemePreset(
            id: activePresetID ?? "custom-\(UUID().uuidString)",
            name: activePresetName == "Tahoe Dark" && activePresetID == nil ? "Custom Conduit Theme" : activePresetName,
            isBuiltIn: false,
            mode: mode,
            baseHex: baseHex,
            sidebarHex: sidebarHex,
            surfaceHex: surfaceHex,
            textHex: textHex,
            accentHex: accentHex,
            nodes: nodes,
            intensity: intensity,
            spreadAngle: spreadAngle
        )
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        guard let data = try? encoder.encode(preset), let str = String(data: data, encoding: .utf8) else {
            return "{}"
        }
        return str
    }

    func resetToDefault() {
        applyPreset(Self.builtInPresets[0])
    }

    private func save() {
        guard !suppressSave else { return }
        let snap = StateSnapshot(
            activePresetID: activePresetID,
            activePresetName: activePresetName,
            mode: mode,
            baseHex: baseHex,
            sidebarHex: sidebarHex,
            surfaceHex: surfaceHex,
            textHex: textHex,
            accentHex: accentHex,
            nodes: nodes,
            intensity: intensity,
            spreadAngle: spreadAngle
        )
        if let data = try? JSONEncoder().encode(snap) {
            defaults.set(data, forKey: Self.stateKey)
        }
    }

    private func saveCustomPresets() {
        if let data = try? JSONEncoder().encode(customPresets) {
            defaults.set(data, forKey: Self.customKey)
        }
    }
}
