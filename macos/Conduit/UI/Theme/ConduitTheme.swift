import SwiftUI

/// Live resolved color palette injected from `ThemeStore` via `.environment(\.conduitPalette, ...)`.
struct ConduitPalette: Equatable, Sendable {
    var isLight: Bool
    var canvasBase: Color
    var surfaceDim: Color
    var surfaceSidebar: Color
    var surfaceContent: Color
    var surfaceContainer: Color
    var surfaceContainerHigh: Color
    var textPrimary: Color
    var textSecondary: Color
    var textTertiary: Color
    var textQuaternary: Color
    var borderHairline: Color
    var borderProminent: Color
    var cardBorderTop: Color
    var cardBorderBottom: Color
    var accent: Color
    var accentForeground: Color
    var accentSecondary: Color

    var cardHairlineGradient: LinearGradient {
        LinearGradient(colors: [cardBorderTop, cardBorderBottom], startPoint: .top, endPoint: .bottom)
    }

    static let tahoeDark = ConduitPalette(
        isLight: false,
        canvasBase: Color(hex: 0x141416),
        surfaceDim: Color(hex: 0x111113),
        surfaceSidebar: Color(hex: 0x18181A),
        surfaceContent: Color(hex: 0x1C1C1F),
        surfaceContainer: Color(hex: 0x232326),
        surfaceContainerHigh: Color(hex: 0x2C2C30),
        textPrimary: Color(hex: 0xF5F5F7),
        textSecondary: Color(hex: 0xA1A1A6),
        textTertiary: Color(hex: 0x86868B),
        textQuaternary: Color(hex: 0x636366),
        borderHairline: Color.white.opacity(0.08),
        borderProminent: Color.white.opacity(0.15),
        cardBorderTop: Color.white.opacity(0.14),
        cardBorderBottom: Color.white.opacity(0.05),
        accent: Color(hex: 0x0A84FF),
        accentForeground: .white,
        accentSecondary: Color(hex: 0x00F0FF)
    )
}

private struct ConduitPaletteKey: EnvironmentKey {
    static let defaultValue = ConduitPalette.tahoeDark
}

extension EnvironmentValues {
    var conduitPalette: ConduitPalette {
        get { self[ConduitPaletteKey.self] }
        set { self[ConduitPaletteKey.self] = newValue }
    }
}

/// Centralized design tokens and native Tahoe UI primitives translated from `macos/DESIGN.md`.
enum ConduitTheme {
    // MARK: - Static Fallback Tokens

    static let canvasBase = Color(hex: 0x141416)
    static let surfaceDim = Color(hex: 0x111113)
    static let surfaceLowest = Color(hex: 0x0C0C0E)
    static let surfaceSidebar = Color(hex: 0x18181A)
    static let surfaceContent = Color(hex: 0x1C1C1F)
    static let surfaceContainer = Color(hex: 0x232326)
    static let surfaceContainerHigh = Color(hex: 0x2C2C30)
    static let surfaceContainerHighest = Color(hex: 0x3A3A3E)

    static let textPrimary = Color(hex: 0xF5F5F7)
    static let textSecondary = Color(hex: 0xA1A1A6)
    static let textTertiary = Color(hex: 0x86868B)
    static let textQuaternary = Color(hex: 0x636366)

    static let borderHairline = Color.white.opacity(0.08)
    static let borderProminent = Color.white.opacity(0.15)
    static let borderAccentCyan = Color(hex: 0x00F0FF).opacity(0.32)

    // MARK: - Semantic Accents

    static let accentBlue = Color(hex: 0x0A84FF)
    static let accentTeal = Color(hex: 0x2997FF)
    static let accentCyan = Color(hex: 0x00F0FF)
    static let systemGreen = Color(hex: 0x30D158)
    static let systemOrange = Color(hex: 0xFF9F0A)
    static let systemRed = Color(hex: 0xFF453A)
    static let systemPurple = Color(hex: 0xBF5AF2)

    // MARK: - Radii & Spacing

    static let cardRadius: CGFloat = 12
    static let wellRadius: CGFloat = 8
    static let buttonRadius: CGFloat = 7
    static let controlHeight: CGFloat = 30
    static let compactControlHeight: CGFloat = 28
    static let barRadius: CGFloat = 3

    static let space2xs: CGFloat = 2
    static let spaceXs: CGFloat = 4
    static let spaceSm: CGFloat = 8
    static let spaceMd: CGFloat = 12
    static let spaceLg: CGFloat = 16
    static let spaceXl: CGFloat = 20
    static let space2xl: CGFloat = 24

    // MARK: - Typography

    static let windowTitle = Font.system(size: 13, weight: .semibold)
    static let headlineLg = Font.system(size: 22, weight: .bold)
    static let headlineMd = Font.system(size: 17, weight: .semibold)
    static let headlineSm = Font.system(size: 14.5, weight: .semibold)
    static let sectionHeader = Font.system(size: 10.5, weight: .semibold)
    static let bodyDefault = Font.system(size: 13, weight: .regular)
    static let bodyMedium = Font.system(size: 13, weight: .medium)
    static let bodySubtext = Font.system(size: 12, weight: .regular)
    static let labelCaption = Font.system(size: 11, weight: .medium)
    static let metricMono = Font.system(size: 12, weight: .medium, design: .monospaced)
    static let metricMonoLg = Font.system(size: 28, weight: .semibold, design: .monospaced)
}

extension Color {
    init(hex: UInt32, opacity: Double = 1.0) {
        let r = Double((hex >> 16) & 0xFF) / 255.0
        let g = Double((hex >> 8) & 0xFF) / 255.0
        let b = Double(hex & 0xFF) / 255.0
        self.init(.sRGB, red: r, green: g, blue: b, opacity: opacity)
    }
}

// MARK: - Canvas Background

/// Live theme-driven substrate responding to `ThemeStore`.
struct ConduitCanvasBackground: View {
    @EnvironmentObject private var theme: ThemeStore

    var body: some View {
        ZStack {
            theme.baseCanvasColor
            ForEach(theme.nodes) { node in
                let rotated = rotatedUnitPoint(x: node.x, y: node.y, angleDeg: theme.spreadAngle)
                RadialGradient(
                    colors: [
                        node.color.opacity(theme.effectiveGlowOpacity),
                        node.color.opacity(theme.effectiveGlowOpacity * 0.25),
                        Color.clear,
                    ],
                    center: rotated,
                    startRadius: 20,
                    endRadius: 560
                )
            }
        }
        .ignoresSafeArea()
    }

    private func rotatedUnitPoint(x: Double, y: Double, angleDeg: Double) -> UnitPoint {
        let rad = (angleDeg - 35.0) * .pi / 180.0
        let cx = x - 0.5
        let cy = y - 0.5
        let rx = cx * cos(rad) - cy * sin(rad) + 0.5
        let ry = cx * sin(rad) + cy * cos(rad) + 0.5
        return UnitPoint(x: min(max(rx, 0), 1), y: min(max(ry, 0), 1))
    }
}

// MARK: - Responsive Flow Layout

/// Wraps pills or action buttons onto additional lines without pushing `NavigationSplitView` columns wider.
struct FlowRowLayout: Layout {
    var spacing: CGFloat = 8
    var rowSpacing: CGFloat = 8

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let maxWidth = proposal.width ?? .infinity
        var x: CGFloat = 0
        var y: CGFloat = 0
        var rowHeight: CGFloat = 0
        var usedWidth: CGFloat = 0

        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if x > 0 && x + size.width > maxWidth {
                usedWidth = max(usedWidth, x - spacing)
                x = 0
                y += rowHeight + rowSpacing
                rowHeight = 0
            }
            x += size.width + spacing
            rowHeight = max(rowHeight, size.height)
        }
        usedWidth = max(usedWidth, max(0, x - spacing))
        let totalWidth = proposal.width ?? usedWidth
        return CGSize(width: totalWidth, height: y + rowHeight)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX
        var y = bounds.minY
        var rowHeight: CGFloat = 0

        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if x > bounds.minX && x + size.width > bounds.maxX {
                x = bounds.minX
                y += rowHeight + rowSpacing
                rowHeight = 0
            }
            subview.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(size))
            x += size.width + spacing
            rowHeight = max(rowHeight, size.height)
        }
    }
}

// MARK: - Grouped Bento Card & Inset Well

/// Primary content surface with theme-reactive fill and crisp top-lit hairline stroke.
struct ConduitCard<Content: View>: View {
    @Environment(\.conduitPalette) private var palette
    var borderColor: Color? = nil
    var padding: CGFloat = ConduitTheme.spaceLg
    var background: Color? = nil
    @ViewBuilder let content: () -> Content

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: ConduitTheme.cardRadius, style: .continuous)
        let fill = background ?? palette.surfaceContent.opacity(0.90)
        content()
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(shape.fill(fill))
            .overlay {
                if let borderColor {
                    shape.strokeBorder(borderColor, lineWidth: 1)
                } else {
                    shape.strokeBorder(palette.cardHairlineGradient, lineWidth: 1)
                }
            }
            .shadow(color: Color.black.opacity(palette.isLight ? 0.08 : 0.24), radius: 8, x: 0, y: 3)
    }
}

/// Recessed inset container for payload previews, grouped controls, or table frames.
struct ConduitInsetWell<Content: View>: View {
    @Environment(\.conduitPalette) private var palette
    var padding: CGFloat = ConduitTheme.spaceMd
    @ViewBuilder let content: () -> Content

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: ConduitTheme.wellRadius, style: .continuous)
        content()
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(shape.fill(palette.surfaceDim.opacity(0.84)))
            .overlay(shape.strokeBorder(palette.borderHairline, lineWidth: 0.75))
    }
}

// MARK: - Section Headers

struct ConduitSectionLabel: View {
    @Environment(\.conduitPalette) private var palette
    let title: String

    var body: some View {
        Text(title.uppercased())
            .font(ConduitTheme.sectionHeader)
            .tracking(0.9)
            .foregroundStyle(palette.textTertiary)
    }
}

// MARK: - Status Pill

/// Compact capsule status indicator. Set `useGlass: true` ONLY on floating/non-toolbar chrome.
struct StatusPill: View {
    @Environment(\.conduitPalette) private var palette
    let text: String
    var dotColor: Color? = nil
    var icon: String? = nil
    var tint: Color? = nil
    var useGlass: Bool = false

    var body: some View {
        let effectiveTint = tint ?? palette.textSecondary
        HStack(spacing: 5) {
            if let dotColor {
                Circle()
                    .fill(dotColor)
                    .frame(width: 6, height: 6)
            } else if let icon {
                Image(systemName: icon)
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(effectiveTint)
            }
            Text(text)
                .font(ConduitTheme.labelCaption)
                .foregroundStyle(tint == nil ? palette.textSecondary : effectiveTint)
                .lineLimit(1)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 4)
        .fixedSize(horizontal: true, vertical: true)
        .modifier(PillSurfaceModifier(tint: effectiveTint, border: palette.borderProminent, useGlass: useGlass))
    }
}

private struct PillSurfaceModifier: ViewModifier {
    let tint: Color
    let border: Color
    let useGlass: Bool

    func body(content: Content) -> some View {
        if useGlass {
            if #available(macOS 26.0, *) {
                content
                    .glassEffect(.regular.tint(tint.opacity(0.14)), in: Capsule())
            } else {
                content
                    .background(.ultraThinMaterial, in: Capsule())
                    .overlay(Capsule().strokeBorder(border, lineWidth: 0.75))
            }
        } else {
            content
                .background(tint.opacity(0.12), in: Capsule())
                .overlay(Capsule().strokeBorder(tint.opacity(0.24), lineWidth: 0.75))
        }
    }
}

// MARK: - Glass & Native Action Buttons

/// Floating pill action button using macOS 26 Liquid Glass when available.
struct GlassActionButton: View {
    @Environment(\.conduitPalette) private var palette
    let title: String
    var icon: String? = nil
    var tint: Color? = nil
    var prominent: Bool = false
    var disabled: Bool = false
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                if let icon {
                    Image(systemName: icon)
                        .font(.system(size: 11, weight: .semibold))
                }
                if !title.isEmpty {
                    Text(title)
                        .font(ConduitTheme.labelCaption.weight(.semibold))
                }
            }
            .foregroundStyle(prominent ? palette.accentForeground : palette.textPrimary)
            .padding(.horizontal, title.isEmpty ? 9 : 12)
            .frame(height: ConduitTheme.controlHeight)
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .disabled(disabled)
        .opacity(disabled ? 0.45 : 1.0)
        .modifier(GlassActionSurfaceModifier(tint: tint ?? palette.accent, fallbackBg: palette.surfaceContainerHigh, fallbackBorder: palette.borderProminent, prominent: prominent))
    }
}

private struct GlassActionSurfaceModifier: ViewModifier {
    let tint: Color
    let fallbackBg: Color
    let fallbackBorder: Color
    let prominent: Bool

    func body(content: Content) -> some View {
        if #available(macOS 26.0, *) {
            if prominent {
                content
                    .glassEffect(.regular.tint(tint.opacity(0.75)).interactive(), in: Capsule())
            } else {
                content
                    .glassEffect(.regular.interactive(), in: Capsule())
            }
        } else {
            content
                .background(
                    prominent ? tint : fallbackBg.opacity(0.85),
                    in: Capsule()
                )
                .overlay(
                    Capsule()
                        .strokeBorder(
                            prominent ? tint.opacity(0.5) : fallbackBorder,
                            lineWidth: 0.75
                        )
                )
        }
    }
}

/// Groups adjacent Liquid Glass controls on macOS 26+ so their glass merges cleanly.
struct ConduitGlassGroup<Content: View>: View {
    var spacing: CGFloat = 8
    @ViewBuilder let content: () -> Content

    var body: some View {
        if #available(macOS 26.0, *) {
            GlassEffectContainer(spacing: spacing) {
                content()
            }
        } else {
            content()
        }
    }
}

/// Theme-aware flat push button style for controls inside content cards.
struct ConduitButtonStyle: ButtonStyle {
    enum Variant {
        case primary
        case secondary
        case destructive
        case subtle
    }

    var variant: Variant = .secondary
    var compact: Bool = false
    var iconOnly: Bool = false

    func makeBody(configuration: Configuration) -> some View {
        StyledButtonBody(configuration: configuration, variant: variant, compact: compact, iconOnly: iconOnly)
    }

    private struct StyledButtonBody: View {
        @Environment(\.isEnabled) private var isEnabled
        @Environment(\.conduitPalette) private var palette
        @State private var isHovered = false
        let configuration: Configuration
        let variant: Variant
        let compact: Bool
        let iconOnly: Bool

        var body: some View {
            let shape = RoundedRectangle(cornerRadius: ConduitTheme.buttonRadius, style: .continuous)
            let height = compact ? ConduitTheme.compactControlHeight : ConduitTheme.controlHeight
            configuration.label
                .labelStyle(.titleAndIcon)
                .font(.system(size: compact ? 11.5 : 12, weight: .medium))
                .lineLimit(1)
                .foregroundStyle(foregroundColor)
                .padding(.horizontal, iconOnly ? 0 : (compact ? 11 : 14))
                .frame(minWidth: iconOnly ? height : nil, minHeight: height)
                .background(backgroundColor(pressed: configuration.isPressed), in: shape)
                .overlay(shape.strokeBorder(borderColor, lineWidth: 0.75))
                .contentShape(shape)
                .opacity(isEnabled ? (configuration.isPressed ? 0.85 : 1.0) : 0.42)
                .onHover { isHovered = $0 }
        }

        private var foregroundColor: Color {
            switch variant {
            case .primary: return palette.accentForeground
            case .destructive: return ConduitTheme.systemRed
            case .secondary, .subtle: return palette.textPrimary
            }
        }

        private func backgroundColor(pressed: Bool) -> Color {
            switch variant {
            case .primary:
                return pressed ? palette.accent.opacity(0.84) : (isHovered && isEnabled ? palette.accent.opacity(0.92) : palette.accent)
            case .destructive:
                return pressed ? ConduitTheme.systemRed.opacity(0.26) : (isHovered && isEnabled ? ConduitTheme.systemRed.opacity(0.20) : ConduitTheme.systemRed.opacity(0.14))
            case .secondary:
                return pressed ? palette.textPrimary.opacity(0.15) : (isHovered && isEnabled ? palette.textPrimary.opacity(0.12) : palette.textPrimary.opacity(0.08))
            case .subtle:
                return pressed ? palette.textPrimary.opacity(0.12) : (isHovered && isEnabled ? palette.textPrimary.opacity(0.09) : palette.textPrimary.opacity(0.05))
            }
        }

        private var borderColor: Color {
            switch variant {
            case .primary: return palette.accentForeground.opacity(0.18)
            case .destructive: return ConduitTheme.systemRed.opacity(0.35)
            case .secondary: return palette.borderProminent
            case .subtle: return palette.borderHairline
            }
        }
    }
}

// MARK: - Search Field

struct ConduitSearchField: View {
    @Environment(\.conduitPalette) private var palette
    let placeholder: String
    @Binding var text: String
    var minWidth: CGFloat = 120
    var maxWidth: CGFloat? = 250

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: ConduitTheme.buttonRadius, style: .continuous)
        HStack(spacing: 7) {
            Image(systemName: "magnifyingglass")
                .font(.system(size: 11.5, weight: .medium))
                .foregroundStyle(palette.textTertiary)
            TextField(placeholder, text: $text)
                .textFieldStyle(.plain)
                .font(ConduitTheme.bodySubtext)
                .foregroundStyle(palette.textPrimary)
            if !text.isEmpty {
                Button {
                    text = ""
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .font(.system(size: 11))
                        .foregroundStyle(palette.textTertiary)
                }
                .buttonStyle(.plain)
            }
        }
        .padding(.horizontal, 10)
        .frame(height: ConduitTheme.compactControlHeight)
        .frame(minWidth: minWidth, maxWidth: maxWidth)
        .background(palette.surfaceDim.opacity(0.9), in: shape)
        .overlay(shape.strokeBorder(palette.borderHairline, lineWidth: 0.75))
    }
}

// MARK: - Metric Progress Bar

struct MetricBar: View {
    @Environment(\.conduitPalette) private var palette
    let progress: Double
    var tint: Color? = nil
    var secondaryTint: Color? = nil
    var height: CGFloat = 7

    var body: some View {
        let start = tint ?? palette.accent
        let end = secondaryTint ?? palette.accentSecondary
        GeometryReader { geo in
            let clamped = min(max(progress, 0), 1)
            ZStack(alignment: .leading) {
                RoundedRectangle(cornerRadius: height / 2, style: .continuous)
                    .fill(palette.textPrimary.opacity(0.09))
                if clamped > 0 {
                    RoundedRectangle(cornerRadius: height / 2, style: .continuous)
                        .fill(
                            LinearGradient(
                                colors: [start, end],
                                startPoint: .leading,
                                endPoint: .trailing
                            )
                        )
                        .frame(width: max(height, geo.size.width * clamped))
                }
            }
        }
        .frame(height: height)
    }
}

// MARK: - Banners & Empty States

struct ConduitBanner: View {
    @Environment(\.conduitPalette) private var palette

    enum Tone {
        case warning
        case info
        case error

        func color(accent: Color) -> Color {
            switch self {
            case .warning: return ConduitTheme.systemOrange
            case .info: return accent
            case .error: return ConduitTheme.systemRed
            }
        }

        var defaultIcon: String {
            switch self {
            case .warning: return "exclamationmark.triangle.fill"
            case .info: return "info.circle.fill"
            case .error: return "xmark.octagon.fill"
            }
        }
    }

    let message: String
    var tone: Tone = .warning
    var icon: String? = nil
    var actionTitle: String? = nil
    var action: (() -> Void)? = nil

    var body: some View {
        let toneColor = tone.color(accent: palette.accent)
        let shape = RoundedRectangle(cornerRadius: ConduitTheme.wellRadius, style: .continuous)
        HStack(spacing: 10) {
            Image(systemName: icon ?? tone.defaultIcon)
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(toneColor)
            Text(message)
                .font(ConduitTheme.bodySubtext)
                .foregroundStyle(palette.textPrimary)
                .lineLimit(2)
                .fixedSize(horizontal: false, vertical: true)
            Spacer()
            if let actionTitle, let action {
                Button(actionTitle, action: action)
                    .buttonStyle(ConduitButtonStyle(variant: .secondary, compact: true))
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(shape.fill(toneColor.opacity(0.11)))
        .overlay(shape.strokeBorder(toneColor.opacity(0.28), lineWidth: 0.75))
    }
}

struct ConduitEmptyState: View {
    @Environment(\.conduitPalette) private var palette
    let icon: String
    let title: String
    let message: String
    var actionTitle: String? = nil
    var action: (() -> Void)? = nil

    var body: some View {
        VStack(spacing: 14) {
            ZStack {
                Circle()
                    .fill(palette.surfaceContainer.opacity(0.9))
                    .frame(width: 60, height: 60)
                Circle()
                    .strokeBorder(palette.borderProminent, lineWidth: 1)
                    .frame(width: 60, height: 60)
                Image(systemName: icon)
                    .font(.system(size: 24, weight: .medium))
                    .foregroundStyle(palette.textSecondary)
            }
            VStack(spacing: 6) {
                Text(title)
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(palette.textPrimary)
                Text(message)
                    .font(ConduitTheme.bodySubtext)
                    .lineSpacing(3)
                    .foregroundStyle(palette.textSecondary)
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: 340)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let actionTitle, let action {
                Button(actionTitle, action: action)
                    .buttonStyle(ConduitButtonStyle(variant: .primary))
                    .padding(.top, 2)
            }
        }
        .padding(28)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
