import AppKit
import ConduitHelpers
import SwiftUI

/// The measures every card in a corner of the screen shares.
enum ToastMetrics {
    static let width: CGFloat = 392
    static let radius: CGFloat = 24
    static let padding: CGFloat = 14
    static let icon: CGFloat = 42
    static let gap: CGFloat = 12
}

/// The one look of alerts, calls, shared things and new pictures: colours of the theme on the panel's one surface.
private struct ToastChrome: ViewModifier {
    @ObservedObject private var theme = PixelThemeStore.shared
    @ObservedObject private var look = LookStore.shared
    @ObservedObject private var fonts = InterfaceFontStore.shared
    @Environment(\.colorScheme) private var colorScheme

    func body(content: Content) -> some View {
        let solid = theme.palette(forSystemColorScheme: colorScheme)
        let glass = look.glass(for: solid)
        let palette = (glass?.solid ?? solid).typeface(fonts.choice)
        content
            .environment(\.pixelPalette, palette)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            .background {
                if glass == nil { solid.surfaceContainer.opacity(0.97) } else { PanelGlassTint(theme: solid) }
            }
            .overlay {
                // Sets the card off from a dark window behind it. Glass has an edge of its own.
                if glass == nil {
                    RoundedRectangle(cornerRadius: ToastMetrics.radius)
                        .strokeBorder(palette.onSurface.opacity(palette.isDark ? 0.10 : 0.08), lineWidth: 1)
                }
            }
    }
}

extension View {
    func toastChrome() -> some View { modifier(ToastChrome()) }
}

/// What a card is about, 42 points at its left.
struct ToastIcon: View {
    enum Kind {
        /// `isCovered`: its text is not shown here.
        case app(NSImage, isCovered: Bool)
        /// The sender, with the app in the corner.
        case sender(NSImage, app: NSImage?)
        case initial(String)
        case symbol(String, Tone)
    }

    enum Tone { case accent, neutral, good, bad }

    @Environment(\.pixelPalette) private var palette
    let kind: Kind

    var body: some View {
        Group {
            switch kind {
            case .app(let image, let isCovered):
                Image(nsImage: image)
                    .resizable()
                    .interpolation(.high)
                    .clipShape(RoundedRectangle(cornerRadius: 11, style: .continuous))
                    .overlay(alignment: .bottomTrailing) { if isCovered { lock } }
            case .sender(let image, let app):
                Image(nsImage: image)
                    .resizable()
                    .interpolation(.high)
                    .clipShape(Circle())
                    .overlay(alignment: .bottomTrailing) { if let app { badge(app) } }
            case .initial(let letter):
                tile(palette.accent.opacity(0.18)) {
                    Text(letter)
                        .font(PixelFonts.uiFont(size: letter.count > 1 ? 16 : 20, weight: .bold))
                        .foregroundStyle(palette.accent)
                }
            case .symbol(let name, let tone):
                tile(fill(tone)) {
                    PixelIcon(name, size: 22, isFilled: true).foregroundStyle(ink(tone))
                }
            }
        }
        .frame(width: ToastMetrics.icon, height: ToastMetrics.icon)
        .accessibilityHidden(true)
    }

    private func badge(_ app: NSImage) -> some View {
        Image(nsImage: app)
            .resizable()
            .interpolation(.high)
            .clipShape(RoundedRectangle(cornerRadius: 5, style: .continuous))
            .frame(width: 18, height: 18)
            .padding(1.5)
            .background(palette.surfaceContainer, in: RoundedRectangle(cornerRadius: 6.5, style: .continuous))
            .offset(x: 5, y: 5)
    }

    private var lock: some View {
        PixelIcon("lock", size: 11, isFilled: true)
            .foregroundStyle(palette.onSurface)
            .frame(width: 19, height: 19)
            .background(palette.surfaceContainerHighest, in: Circle())
            .overlay(Circle().strokeBorder(palette.surfaceContainer, lineWidth: 2))
            .offset(x: 5, y: 5)
    }

    private func tile<V: View>(_ fill: Color, @ViewBuilder _ content: () -> V) -> some View {
        RoundedRectangle(cornerRadius: 13, style: .continuous)
            .fill(fill)
            .overlay(content: content)
    }

    private func fill(_ tone: Tone) -> Color {
        switch tone {
        case .accent: return palette.accent.opacity(0.18)
        case .neutral: return palette.onSurface.opacity(0.09)
        case .good: return ToastButton.good
        case .bad: return palette.errorContainer
        }
    }

    private func ink(_ tone: Tone) -> Color {
        switch tone {
        case .accent: return palette.accent
        case .neutral: return palette.onSurfaceVariant
        case .good: return .white
        case .bad: return palette.onErrorContainer
        }
    }
}

/// Icon, a small first line, title and text; whatever else the card has stands under the text.
struct ToastCard<Extra: View>: View {
    @Environment(\.pixelPalette) private var palette

    let icon: ToastIcon.Kind
    var caption: String?
    var time: String?
    let title: String
    var titleLines = 2
    let text: String
    var textLines = 4
    let isHovered: Bool
    /// Nil: it can't be hidden now.
    let onClose: (() -> Void)?
    @ViewBuilder let extra: Extra

    var body: some View {
        HStack(alignment: .top, spacing: ToastMetrics.gap) {
            ToastIcon(kind: icon)
            VStack(alignment: .leading, spacing: 2) {
                if let caption {
                    ToastCaption(caption: caption, time: time)
                        .padding(.trailing, 28)
                }
                if !title.isEmpty {
                    Text(title)
                        .font(PixelFonts.uiFont(size: 14.5, weight: .semibold))
                        .foregroundStyle(palette.onSurface)
                        .lineLimit(titleLines)
                        .padding(.trailing, caption == nil ? 28 : 0)
                        .padding(.top, caption == nil ? 1 : 0)
                }
                if !text.isEmpty {
                    Text(text)
                        .font(PixelFonts.uiFont(size: 13, weight: .regular))
                        .foregroundStyle(palette.onSurfaceVariant)
                        .lineSpacing(1.5)
                        .lineLimit(textLines)
                        .padding(.top, 1)
                }
                extra
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(ToastMetrics.padding)
        .overlay(alignment: .topTrailing) {
            if let onClose { ToastCloseButton(isHovered: isHovered, action: onClose).padding(9) }
        }
        .frame(width: ToastMetrics.width)
        .fixedSize(horizontal: false, vertical: true)
    }
}

struct ToastCaption: View {
    @Environment(\.pixelPalette) private var palette
    let caption: String
    var time: String?

    var body: some View {
        HStack(spacing: 5) {
            Text(caption).lineLimit(1)
            if let time {
                Text("·").accessibilityHidden(true)
                Text(time).fixedSize()
            }
        }
        .font(PixelFonts.uiFont(size: 11.5, weight: .medium))
        .foregroundStyle(palette.onSurfaceVariant)
    }
}

/// Takes the card away here; the phone keeps what it has. Quiet until the pointer is on the card.
struct ToastCloseButton: View {
    @Environment(\.pixelPalette) private var palette
    var icon = "close"
    var label = "Hide this"
    let isHovered: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            PixelIcon(icon, size: icon == "close" ? 15 : 19, weight: .medium)
                .foregroundStyle(isHovered ? palette.onSurface : palette.onSurfaceVariant.opacity(0.75))
                .frame(width: 26, height: 26)
                .background(palette.onSurface.opacity(isHovered ? 0.12 : 0), in: Circle())
                .contentShape(Circle())
        }
        .buttonStyle(PixelPlainButtonStyle(focusShape: .circle))
        .animation(PixelMotion.fastEffects, value: isHovered)
        .help(label)
        .accessibilityLabel(label)
    }
}

struct ToastButton: View {
    enum Role { case primary, tonal, good, bad }

    static let good = Color(hex: 0x1B7F45)
    static let bad = Color(hex: 0xC5392F)

    @Environment(\.pixelPalette) private var palette
    @Environment(\.isEnabled) private var isEnabled
    @State private var hovering = false

    let title: String
    var icon: String?
    var role = Role.tonal
    var fillsWidth = false
    var height: CGFloat?
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                if let icon { PixelIcon(icon, size: 16, isFilled: true, weight: .medium) }
                Text(title)
                    .font(PixelFonts.uiFont(size: 12.5, weight: .semibold))
                    .lineLimit(1)
                    // Never cut: a row that is too long shows one button less.
                    .fixedSize(horizontal: !fillsWidth, vertical: false)
            }
            .foregroundStyle(ink)
            .padding(.horizontal, 12)
            .frame(maxWidth: fillsWidth ? .infinity : nil)
            .frame(height: height ?? (fillsWidth ? 36 : 30))
            .background(fill, in: Capsule())
            .contentShape(Capsule())
            .opacity(isEnabled ? 1 : 0.45)
        }
        .buttonStyle(PixelTactileButtonStyle())
        .onHover { hovering = $0 }
        .animation(PixelMotion.fastEffects, value: hovering)
    }

    private var fill: Color {
        let isHot = hovering && isEnabled
        switch role {
        case .primary: return isHot ? palette.strong.hover : palette.strong.color
        case .tonal: return palette.onSurface.opacity(isHot ? 0.17 : 0.10)
        case .good: return Self.good.opacity(isHot ? 0.88 : 1)
        case .bad: return Self.bad.opacity(isHot ? 0.88 : 1)
        }
    }

    private var ink: Color {
        switch role {
        case .primary: return palette.strong.text
        case .tonal: return palette.onSurface
        case .good, .bad: return .white
        }
    }
}

/// How the last click ended, or what is being waited for.
enum ToastStatus: Equatable {
    case working(String), done(String), problem(String)
}

struct ToastStatusLine: View {
    @Environment(\.pixelPalette) private var palette
    let status: ToastStatus
    /// A toast has little room.
    var lines = 2

    var body: some View {
        HStack(spacing: 6) {
            switch status {
            case .working(let text):
                ProgressView().controlSize(.mini)
                label(text, palette.onSurfaceVariant)
            case .done(let text):
                PixelIcon("check_circle", size: 15, isFilled: true).foregroundStyle(palette.accent)
                label(text, palette.onSurface)
            case .problem(let text):
                PixelIcon("error", size: 15, isFilled: true).foregroundStyle(palette.error)
                label(text, palette.onSurface)
            }
        }
    }

    private func label(_ text: String, _ color: Color) -> some View {
        Text(text)
            .font(PixelFonts.uiFont(size: 12, weight: .medium))
            .foregroundStyle(color)
            .lineLimit(lines)
    }
}
