import AppKit
import SwiftUI
import UniformTypeIdentifiers

/// Interactive Zen-Browser-inspired theme studio popover with:
/// 1) **Studio**: Intensity mode (`Vibrant`, `Balanced`, `Deep`), 2D gradient pad with draggable
///    nodes, dedicated **Accent Color** picker/swatches, surface/canvas tint pickers, intensity
///    slider, and rotary angle knob.
/// 2) **Themes & Import**: Curated open-source themes (Catppuccin, Gruvbox, Nord, Dracula,
///    Tokyo Night, Rosé Pine) + local file & paste importer for Linux/editor themes (JSON,
///    TOML, Kitty, Ghostty, Alacritty, Base16, Xresources) + JSON export.
struct ThemeEditorView: View {
    @EnvironmentObject private var theme: ThemeStore
    @Environment(\.conduitPalette) private var palette

    enum Tab: String, CaseIterable {
        case studio = "Studio"
        case presets = "Themes & Import"
    }

    @State private var activeTab: Tab = .studio
    @State private var swatchOffset = 0
    @State private var showPasteImporter = false
    @State private var pasteName = ""
    @State private var pasteContent = ""
    @State private var importError: String?
    @State private var exportNotice: String?

    private let swatchesPerPage = 7

    private var visibleGradientSwatches: [UInt32] {
        let all = ThemeStore.gradientSwatches
        let start = min(max(swatchOffset, 0), max(0, all.count - swatchesPerPage))
        let end = min(start + swatchesPerPage, all.count)
        return Array(all[start..<end])
    }

    var body: some View {
        VStack(spacing: 12) {
            Picker("Tab", selection: $activeTab) {
                ForEach(Tab.allCases, id: \.self) { Text($0.rawValue) }
            }
            .labelsHidden()
            .pickerStyle(.segmented)

            if activeTab == .studio {
                studioTab
            } else {
                presetsTab
            }
        }
        .padding(14)
        .frame(width: 312)
        .background(palette.surfaceContent)
        .preferredColorScheme(palette.isLight ? .light : .dark)
    }

    // MARK: - Studio Tab

    @ViewBuilder
    private var studioTab: some View {
        VStack(spacing: 12) {
            modeBar
            gradientPad
            gradientNodeSwatches
            Divider().overlay(palette.borderHairline)
            accentAndSurfaceSection
            Divider().overlay(palette.borderHairline)
            bottomControls
        }
    }

    @ViewBuilder
    private var modeBar: some View {
        HStack(spacing: 6) {
            ForEach(ThemeStore.Mode.allCases) { mode in
                let selected = theme.mode == mode
                Button {
                    theme.mode = mode
                } label: {
                    Image(systemName: mode.icon)
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(selected ? palette.accentForeground : palette.textSecondary)
                        .frame(width: 34, height: 28)
                        .background(
                            selected ? palette.accent : palette.textPrimary.opacity(0.06),
                            in: RoundedRectangle(cornerRadius: 7, style: .continuous)
                        )
                }
                .buttonStyle(.plain)
                .help("\(mode.label) glow intensity")
            }

            Spacer()

            Text(theme.activePresetName)
                .font(ConduitTheme.labelCaption)
                .foregroundStyle(palette.textTertiary)
                .lineLimit(1)

            Button {
                theme.resetToDefault()
            } label: {
                Image(systemName: "arrow.counterclockwise")
                    .font(.system(size: 11.5, weight: .semibold))
                    .foregroundStyle(palette.textSecondary)
                    .frame(width: 28, height: 28)
                    .background(palette.textPrimary.opacity(0.06), in: RoundedRectangle(cornerRadius: 7, style: .continuous))
            }
            .buttonStyle(.plain)
            .help("Reset to Tahoe Dark")
        }
    }

    @ViewBuilder
    private var gradientPad: some View {
        let padShape = RoundedRectangle(cornerRadius: 12, style: .continuous)
        GeometryReader { geo in
            ZStack {
                theme.baseCanvasColor

                ForEach(theme.nodes) { node in
                    let rotated = rotatedPoint(x: node.x, y: node.y, angleDeg: theme.spreadAngle)
                    RadialGradient(
                        colors: [
                            node.color.opacity(min(0.85, 0.35 + theme.intensity * 0.5)),
                            node.color.opacity(0.08),
                            Color.clear,
                        ],
                        center: UnitPoint(x: rotated.x, y: rotated.y),
                        startRadius: 4,
                        endRadius: 145
                    )
                }

                DotGridOverlay()
                    .opacity(palette.isLight ? 0.25 : 0.32)

                ForEach(theme.nodes) { node in
                    let isSelected = node.id == theme.selectedNodeID
                    Circle()
                        .fill(node.color)
                        .frame(width: isSelected ? 22 : 16, height: isSelected ? 22 : 16)
                        .overlay(
                            Circle()
                                .strokeBorder(Color.white, lineWidth: isSelected ? 2.5 : 1.5)
                        )
                        .shadow(color: Color.black.opacity(0.45), radius: 4, y: 2)
                        .position(
                            x: node.x * geo.size.width,
                            y: node.y * geo.size.height
                        )
                        .gesture(
                            DragGesture(minimumDistance: 0)
                                .onChanged { value in
                                    theme.selectedNodeID = node.id
                                    let nx = value.location.x / max(geo.size.width, 1)
                                    let ny = value.location.y / max(geo.size.height, 1)
                                    theme.updateSelectedNodePosition(x: nx, y: ny)
                                }
                        )
                }

                VStack {
                    Spacer()
                    HStack(spacing: 16) {
                        Button {
                            theme.addNode()
                        } label: {
                            Image(systemName: "plus")
                                .font(.system(size: 13, weight: .semibold))
                        }
                        .disabled(theme.nodes.count >= 3)
                        .opacity(theme.nodes.count >= 3 ? 0.35 : 0.95)
                        .help("Add gradient node (max 3)")

                        Button {
                            theme.removeSelectedNode()
                        } label: {
                            Image(systemName: "minus")
                                .font(.system(size: 13, weight: .semibold))
                        }
                        .disabled(theme.nodes.count <= 1)
                        .opacity(theme.nodes.count <= 1 ? 0.35 : 0.95)
                        .help("Remove selected node")

                        Button {
                            theme.randomizeHarmony()
                        } label: {
                            Image(systemName: "circle.hexagongrid")
                                .font(.system(size: 12.5, weight: .semibold))
                        }
                        .opacity(0.95)
                        .help("Cycle color harmony")
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(.white)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 6)
                    .background(Color.black.opacity(0.36), in: Capsule())
                    .overlay(Capsule().strokeBorder(Color.white.opacity(0.16), lineWidth: 0.75))
                    .padding(.bottom, 10)
                }
            }
            .clipShape(padShape)
            .overlay(padShape.strokeBorder(palette.borderProminent, lineWidth: 1))
        }
        .frame(height: 176)
    }

    @ViewBuilder
    private var gradientNodeSwatches: some View {
        let selectedHex = theme.nodes[safe: theme.selectedNodeIndex]?.hex
        VStack(alignment: .leading, spacing: 6) {
            Text("NODE COLOR")
                .font(.system(size: 9.5, weight: .semibold))
                .tracking(0.8)
                .foregroundStyle(palette.textTertiary)

            HStack(spacing: 6) {
                Button {
                    swatchOffset = max(0, swatchOffset - 1)
                } label: {
                    Image(systemName: "chevron.left")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(palette.textSecondary)
                        .frame(width: 18, height: 22)
                }
                .buttonStyle(.plain)
                .disabled(swatchOffset == 0)
                .opacity(swatchOffset == 0 ? 0.35 : 1)

                ForEach(visibleGradientSwatches, id: \.self) { hex in
                    let isSelected = selectedHex == hex
                    Button {
                        theme.updateSelectedNodeColor(hex: hex)
                    } label: {
                        Circle()
                            .fill(Color(hex: hex))
                            .frame(width: 19, height: 19)
                            .overlay(
                                Circle()
                                    .strokeBorder(isSelected ? palette.textPrimary : palette.borderProminent, lineWidth: isSelected ? 2 : 0.75)
                            )
                    }
                    .buttonStyle(.plain)
                }

                ColorPicker("", selection: nodeColorBinding, supportsOpacity: false)
                    .labelsHidden()
                    .frame(width: 22, height: 22)
                    .help("Custom node color")

                Spacer(minLength: 0)

                Button {
                    swatchOffset = min(max(0, ThemeStore.gradientSwatches.count - swatchesPerPage), swatchOffset + 1)
                } label: {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(palette.textSecondary)
                        .frame(width: 18, height: 22)
                }
                .buttonStyle(.plain)
                .disabled(swatchOffset >= max(0, ThemeStore.gradientSwatches.count - swatchesPerPage))
                .opacity(swatchOffset >= max(0, ThemeStore.gradientSwatches.count - swatchesPerPage) ? 0.35 : 1)
            }
        }
    }

    @ViewBuilder
    private var accentAndSurfaceSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("ACCENT COLOR")
                    .font(.system(size: 9.5, weight: .semibold))
                    .tracking(0.8)
                    .foregroundStyle(palette.textTertiary)
                Spacer()
                ColorPicker("", selection: accentColorBinding, supportsOpacity: false)
                    .labelsHidden()
                    .frame(width: 22, height: 20)
                    .help("Custom accent color")
            }

            HStack(spacing: 6) {
                ForEach(ThemeStore.accentSwatches.prefix(9), id: \.self) { hex in
                    let selected = theme.accentHex == hex
                    Button {
                        theme.setAccentColor(hex: hex)
                    } label: {
                        Circle()
                            .fill(Color(hex: hex))
                            .frame(width: 19, height: 19)
                            .overlay(
                                Circle()
                                    .strokeBorder(selected ? palette.textPrimary : palette.borderProminent, lineWidth: selected ? 2 : 0.75)
                            )
                    }
                    .buttonStyle(.plain)
                }
                Spacer(minLength: 0)
            }

            HStack(spacing: 12) {
                HStack(spacing: 6) {
                    Text("Canvas")
                        .font(ConduitTheme.labelCaption)
                        .foregroundStyle(palette.textSecondary)
                    ColorPicker("", selection: baseColorBinding, supportsOpacity: false)
                        .labelsHidden()
                }
                HStack(spacing: 6) {
                    Text("Cards")
                        .font(ConduitTheme.labelCaption)
                        .foregroundStyle(palette.textSecondary)
                    ColorPicker("", selection: surfaceColorBinding, supportsOpacity: false)
                        .labelsHidden()
                }
                Spacer()
            }
            .padding(.top, 2)
        }
    }

    @ViewBuilder
    private var bottomControls: some View {
        HStack(spacing: 14) {
            VStack(alignment: .leading, spacing: 3) {
                HStack {
                    Text("Glow Intensity")
                        .font(ConduitTheme.labelCaption)
                        .foregroundStyle(palette.textSecondary)
                    Spacer()
                    Text("\(Int(round(theme.intensity * 100)))%")
                        .font(ConduitTheme.metricMono)
                        .foregroundStyle(palette.textPrimary)
                        .monospacedDigit()
                }
                Slider(value: $theme.intensity, in: 0.05...1.0)
                    .tint(palette.accent)
            }

            RotaryAngleKnob(angle: $theme.spreadAngle, surface: palette.surfaceContainerHigh, border: palette.borderProminent)
                .help("Rotate gradient spread (\(Int(theme.spreadAngle))°)")
        }
    }

    // MARK: - Presets & Import Tab

    @ViewBuilder
    private var presetsTab: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let importError {
                ConduitBanner(message: importError, tone: .error, actionTitle: "Dismiss") {
                    self.importError = nil
                }
            }
            if let exportNotice {
                ConduitBanner(message: exportNotice, tone: .info, actionTitle: "OK") {
                    self.exportNotice = nil
                }
            }

            ScrollView {
                VStack(spacing: 6) {
                    ForEach(theme.allPresets) { preset in
                        presetRow(preset)
                    }
                }
            }
            .frame(height: showPasteImporter ? 140 : 256)

            if showPasteImporter {
                VStack(alignment: .leading, spacing: 6) {
                    TextField("Theme name (optional)", text: $pasteName)
                        .textFieldStyle(.roundedBorder)
                        .font(ConduitTheme.bodySubtext)
                    TextEditor(text: $pasteContent)
                        .font(.system(size: 11, design: .monospaced))
                        .frame(height: 82)
                        .padding(4)
                        .background(palette.surfaceDim, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).strokeBorder(palette.borderHairline, lineWidth: 0.75))
                    HStack {
                        Button("Cancel") {
                            showPasteImporter = false
                            pasteContent = ""
                        }
                        .buttonStyle(ConduitButtonStyle(variant: .subtle, compact: true))
                        Spacer()
                        Button("Import Pasted") {
                            importPastedTheme()
                        }
                        .buttonStyle(ConduitButtonStyle(variant: .primary, compact: true))
                        .disabled(pasteContent.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    }
                }
            }

            Divider().overlay(palette.borderHairline)

            HStack(spacing: 8) {
                Button {
                    importFromFile()
                } label: {
                    Label("Import File…", systemImage: "folder.badge.plus")
                }
                .buttonStyle(ConduitButtonStyle(variant: .primary, compact: true))
                .help("Import Catppuccin/Gruvbox/Alacritty/Kitty/Ghostty/VSCode/Base16/JSON theme file")

                Button {
                    showPasteImporter.toggle()
                    importError = nil
                } label: {
                    Label("Paste", systemImage: "doc.on.clipboard")
                }
                .buttonStyle(ConduitButtonStyle(variant: .secondary, compact: true))

                Spacer()

                Button {
                    copyExportedJSON()
                } label: {
                    Image(systemName: "square.and.arrow.up")
                }
                .buttonStyle(ConduitButtonStyle(variant: .subtle, compact: true, iconOnly: true))
                .help("Copy current theme as JSON")
            }
        }
    }

    @ViewBuilder
    private func presetRow(_ preset: ThemeStore.ThemePreset) -> some View {
        let isActive = theme.activePresetID == preset.id
        Button {
            theme.applyPreset(preset)
        } label: {
            HStack(spacing: 10) {
                HStack(spacing: 3) {
                    swatchDot(preset.baseHex)
                    swatchDot(preset.surfaceHex)
                    swatchDot(preset.textHex)
                    swatchDot(preset.accentHex)
                }

                Text(preset.name)
                    .font(ConduitTheme.bodySubtext.weight(isActive ? .semibold : .medium))
                    .foregroundStyle(palette.textPrimary)
                    .lineLimit(1)

                Spacer()

                if !preset.isBuiltIn {
                    Button {
                        theme.deleteCustomPreset(id: preset.id)
                    } label: {
                        Image(systemName: "trash")
                            .font(.system(size: 10.5))
                            .foregroundStyle(palette.textTertiary)
                    }
                    .buttonStyle(.plain)
                    .help("Remove imported theme")
                }

                if isActive {
                    Image(systemName: "checkmark.circle.fill")
                        .font(.system(size: 13))
                        .foregroundStyle(palette.accent)
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .background(
                isActive ? palette.accent.opacity(0.14) : palette.surfaceDim.opacity(0.65),
                in: RoundedRectangle(cornerRadius: 8, style: .continuous)
            )
            .overlay(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .strokeBorder(isActive ? palette.accent.opacity(0.45) : palette.borderHairline, lineWidth: 0.75)
            )
            .contentShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
        }
        .buttonStyle(.plain)
    }

    @ViewBuilder
    private func swatchDot(_ hex: UInt32) -> some View {
        Circle()
            .fill(Color(hex: hex))
            .frame(width: 11, height: 11)
            .overlay(Circle().strokeBorder(palette.borderProminent, lineWidth: 0.5))
    }

    // MARK: - Bindings & Actions

    private var nodeColorBinding: Binding<Color> {
        Binding(
            get: { theme.nodes[safe: theme.selectedNodeIndex]?.color ?? palette.accent },
            set: { newColor in
                if let hex = newColor.toHexUInt32() {
                    theme.updateSelectedNodeColor(hex: hex)
                }
            }
        )
    }

    private var accentColorBinding: Binding<Color> {
        Binding(
            get: { Color(hex: theme.accentHex) },
            set: { newColor in
                if let hex = newColor.toHexUInt32() {
                    theme.setAccentColor(hex: hex)
                }
            }
        )
    }

    private var baseColorBinding: Binding<Color> {
        Binding(
            get: { Color(hex: theme.baseHex) },
            set: { newColor in
                if let hex = newColor.toHexUInt32() {
                    theme.setBaseColor(hex: hex)
                }
            }
        )
    }

    private var surfaceColorBinding: Binding<Color> {
        Binding(
            get: { Color(hex: theme.surfaceHex) },
            set: { newColor in
                if let hex = newColor.toHexUInt32() {
                    theme.setSurfaceColor(hex: hex)
                }
            }
        )
    }

    private func importFromFile() {
        importError = nil
        exportNotice = nil
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = false
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowedContentTypes = [.json, .plainText, .yaml, .sourceCode]
        panel.message = "Select an open-source theme (.json, .toml, .conf, .yaml, .Xresources)"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            let preset = try ThemeImporter.parseFile(at: url)
            theme.saveImportedPreset(preset)
        } catch {
            importError = error.localizedDescription
        }
    }

    private func importPastedTheme() {
        importError = nil
        exportNotice = nil
        let name = pasteName.trimmingCharacters(in: .whitespacesAndNewlines)
        do {
            let preset = try ThemeImporter.parse(
                text: pasteContent,
                fallbackName: name.isEmpty ? "Imported Theme" : name
            )
            theme.saveImportedPreset(preset)
            pasteName = ""
            pasteContent = ""
            showPasteImporter = false
        } catch {
            importError = error.localizedDescription
        }
    }

    private func copyExportedJSON() {
        let json = theme.exportCurrentAsJSON()
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(json, forType: .string)
        exportNotice = "Theme JSON copied to clipboard"
    }

    private func rotatedPoint(x: Double, y: Double, angleDeg: Double) -> (x: Double, y: Double) {
        let rad = (angleDeg - 35.0) * .pi / 180.0
        let cx = x - 0.5
        let cy = y - 0.5
        let rx = cx * cos(rad) - cy * sin(rad) + 0.5
        let ry = cx * sin(rad) + cy * cos(rad) + 0.5
        return (min(max(rx, 0), 1), min(max(ry, 0), 1))
    }
}

// MARK: - Helpers

private struct DotGridOverlay: View {
    var body: some View {
        Canvas { context, size in
            let step: CGFloat = 14
            let cols = Int(size.width / step)
            let rows = Int(size.height / step)
            for r in 1..<rows {
                for c in 1..<cols {
                    let rect = CGRect(x: CGFloat(c) * step - 0.75, y: CGFloat(r) * step - 0.75, width: 1.5, height: 1.5)
                    context.fill(Path(ellipseIn: rect), with: .color(.white.opacity(0.45)))
                }
            }
        }
        .allowsHitTesting(false)
    }
}

private struct RotaryAngleKnob: View {
    @Binding var angle: Double
    let surface: Color
    let border: Color

    var body: some View {
        ZStack {
            ForEach(0..<12, id: \.self) { idx in
                let a = Double(idx) * 30.0 * .pi / 180.0
                Circle()
                    .fill(Color.white.opacity(0.28))
                    .frame(width: 2.5, height: 2.5)
                    .offset(x: cos(a) * 19, y: sin(a) * 19)
            }

            Circle()
                .fill(surface)
                .frame(width: 30, height: 30)
                .overlay(Circle().strokeBorder(border, lineWidth: 0.75))

            let rad = (angle - 90.0) * .pi / 180.0
            Circle()
                .fill(Color.white)
                .frame(width: 5, height: 5)
                .offset(x: cos(rad) * 9, y: sin(rad) * 9)
        }
        .frame(width: 42, height: 42)
        .contentShape(Circle())
        .gesture(
            DragGesture(minimumDistance: 0)
                .onChanged { value in
                    let dx = value.location.x - 21
                    let dy = value.location.y - 21
                    var deg = atan2(dy, dx) * 180.0 / .pi + 90.0
                    if deg < 0 { deg += 360.0 }
                    angle = deg
                }
        )
    }
}

private extension Array {
    subscript(safe index: Int) -> Element? {
        indices.contains(index) ? self[index] : nil
    }
}

private extension Color {
    func toHexUInt32() -> UInt32? {
        let ns = NSColor(self).usingColorSpace(.sRGB)
        guard let ns else { return nil }
        let r = UInt32(round(min(max(ns.redComponent, 0), 1) * 255))
        let g = UInt32(round(min(max(ns.greenComponent, 0), 1) * 255))
        let b = UInt32(round(min(max(ns.blueComponent, 0), 1) * 255))
        return (r << 16) | (g << 8) | b
    }
}
