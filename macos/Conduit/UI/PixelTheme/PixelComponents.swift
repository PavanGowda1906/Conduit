import AppKit
import SwiftUI

// MARK: - Material 3 Expressive Motion

public enum PixelMotion {
    public static var reduceMotion: Bool {
        NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
    }

    public static var spatial: Animation {
        reduceMotion ? .easeOut(duration: 0.14) : .spring(response: 0.36, dampingFraction: 0.78)
    }

    public static var effects: Animation {
        reduceMotion ? .easeOut(duration: 0.12) : .spring(response: 0.24, dampingFraction: 0.96)
    }

    public static var bouncy: Animation {
        reduceMotion ? .easeOut(duration: 0.14) : .spring(response: 0.42, dampingFraction: 0.68)
    }
}

// MARK: - macOS 13-Compatible Uneven Corner Shape

public struct PixelUnevenRoundedRectangle: Shape {
    public var topLeading: CGFloat
    public var bottomLeading: CGFloat
    public var bottomTrailing: CGFloat
    public var topTrailing: CGFloat

    public init(topLeading: CGFloat, bottomLeading: CGFloat, bottomTrailing: CGFloat, topTrailing: CGFloat) {
        self.topLeading = topLeading
        self.bottomLeading = bottomLeading
        self.bottomTrailing = bottomTrailing
        self.topTrailing = topTrailing
    }

    public func path(in rect: CGRect) -> Path {
        let maxR = min(rect.width, rect.height) / 2.0
        let tl = min(max(topLeading, 0), maxR)
        let bl = min(max(bottomLeading, 0), maxR)
        let br = min(max(bottomTrailing, 0), maxR)
        let tr = min(max(topTrailing, 0), maxR)

        var path = Path()
        path.move(to: CGPoint(x: rect.minX + tl, y: rect.minY))
        path.addLine(to: CGPoint(x: rect.maxX - tr, y: rect.minY))
        path.addArc(
            center: CGPoint(x: rect.maxX - tr, y: rect.minY + tr),
            radius: tr,
            startAngle: .degrees(-90),
            endAngle: .degrees(0),
            clockwise: false
        )
        path.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY - br))
        path.addArc(
            center: CGPoint(x: rect.maxX - br, y: rect.maxY - br),
            radius: br,
            startAngle: .degrees(0),
            endAngle: .degrees(90),
            clockwise: false
        )
        path.addLine(to: CGPoint(x: rect.minX + bl, y: rect.maxY))
        path.addArc(
            center: CGPoint(x: rect.minX + bl, y: rect.maxY - bl),
            radius: bl,
            startAngle: .degrees(90),
            endAngle: .degrees(180),
            clockwise: false
        )
        path.addLine(to: CGPoint(x: rect.minX, y: rect.minY + tl))
        path.addArc(
            center: CGPoint(x: rect.minX + tl, y: rect.minY + tl),
            radius: tl,
            startAngle: .degrees(180),
            endAngle: .degrees(270),
            clockwise: false
        )
        path.closeSubpath()
        return path
    }
}

// MARK: - Tactile Button Styles

public struct PixelTactileButtonStyle: ButtonStyle {
    public var pressedScale: CGFloat = 0.97

    public init(pressedScale: CGFloat = 0.97) {
        self.pressedScale = pressedScale
    }

    public func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed && !PixelMotion.reduceMotion ? pressedScale : 1.0)
            .animation(PixelMotion.effects, value: configuration.isPressed)
    }
}

public struct PixelPillButton: View {
    public enum Role {
        case primary
        case tonal
        case surface
        case destructive
    }

    @Environment(\.pixelPalette) private var palette
    @Environment(\.isEnabled) private var isEnabled
    @State private var hovering = false

    public let title: String
    public let icon: String?
    public let role: Role
    public let height: CGFloat
    public let fillWidth: Bool
    public let action: () -> Void

    public init(
        _ title: String,
        icon: String? = nil,
        role: Role = .tonal,
        height: CGFloat = 38,
        fillWidth: Bool = false,
        action: @escaping () -> Void
    ) {
        self.title = title
        self.icon = icon
        self.role = role
        self.height = height
        self.fillWidth = fillWidth
        self.action = action
    }

    public var body: some View {
        Button(action: action) {
            HStack(spacing: 7) {
                if let icon {
                    PixelIcon(icon, size: 16, isFilled: role == .primary, weight: .medium)
                }
                Text(title)
                    .font(PixelTypography.labelLarge)
                    .lineLimit(1)
            }
            .foregroundStyle(foregroundColor)
            .padding(.horizontal, 16)
            .frame(maxWidth: fillWidth ? .infinity : nil)
            .frame(height: height)
            .background(backgroundColor, in: Capsule())
            .opacity(isEnabled ? 1.0 : 0.45)
        }
        .buttonStyle(PixelTactileButtonStyle())
        .onHover { hovering = $0 }
    }

    private var backgroundColor: Color {
        switch role {
        case .primary:
            return hovering && isEnabled ? palette.primary : palette.primaryContainer
        case .tonal:
            return hovering && isEnabled ? palette.surfaceContainerHighest : palette.surfaceContainerHigh
        case .surface:
            return hovering && isEnabled ? palette.surfaceContainerHigh : palette.surfaceContainerLow
        case .destructive:
            return palette.errorContainer.opacity(hovering && isEnabled ? 0.9 : 1.0)
        }
    }

    private var foregroundColor: Color {
        switch role {
        case .primary: return palette.onPrimaryContainer
        case .tonal, .surface: return palette.onSurface
        case .destructive: return palette.onErrorContainer
        }
    }
}

// MARK: - Android 16 Quick Settings Tile

public struct PixelQuickTile: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.isEnabled) private var isEnabled
    @State private var hovering = false

    public let title: String
    public let subtitle: String
    public let icon: String
    public let isActive: Bool
    public let action: () -> Void

    public init(
        title: String,
        subtitle: String,
        icon: String,
        isActive: Bool,
        action: @escaping () -> Void
    ) {
        self.title = title
        self.subtitle = subtitle
        self.icon = icon
        self.isActive = isActive
        self.action = action
    }

    public var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                ZStack {
                    Circle()
                        .fill(isActive ? palette.onPrimaryContainer.opacity(0.14) : palette.surfaceContainerLow)
                        .frame(width: 40, height: 40)
                    PixelIcon(icon, size: 20, isFilled: isActive, weight: .medium)
                        .foregroundStyle(isActive ? palette.onPrimaryContainer : palette.onSurfaceVariant)
                }

                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(isActive ? palette.onPrimaryContainer : palette.onSurface)
                        .lineLimit(1)
                    Text(subtitle)
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(isActive ? palette.onPrimaryContainer.opacity(0.82) : palette.onSurfaceVariant)
                        .lineLimit(1)
                }

                Spacer(minLength: 0)
            }
            .padding(.horizontal, 14)
            .frame(height: 68)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                tileBackground,
                in: RoundedRectangle(cornerRadius: isActive ? 20 : 28, style: .continuous)
            )
            .opacity(isEnabled ? 1.0 : 0.45)
        }
        .buttonStyle(PixelTactileButtonStyle(pressedScale: 0.97))
        .onHover { hovering = $0 }
        .animation(PixelMotion.spatial, value: isActive)
    }

    private var tileBackground: Color {
        if isActive {
            return hovering && isEnabled ? palette.primary : palette.primaryContainer
        }
        return hovering && isEnabled ? palette.surfaceContainerHighest : palette.surfaceContainerHigh
    }
}

// MARK: - Segmented Group & Row (Android 16 Grouped Stack)

public enum PixelSegmentPosition: Sendable {
    case single
    case first
    case middle
    case last

    public static func position(index: Int, count: Int) -> PixelSegmentPosition {
        if count <= 1 { return .single }
        if index == 0 { return .first }
        if index >= count - 1 { return .last }
        return .middle
    }
}

public struct PixelSegmentedGroup<Content: View>: View {
    private let content: Content

    public init(@ViewBuilder content: () -> Content) {
        self.content = content()
    }

    public var body: some View {
        VStack(spacing: 2) {
            content
        }
    }
}

public struct PixelGroupRow<Content: View>: View {
    @Environment(\.pixelPalette) private var palette
    @State private var hovering = false

    public let position: PixelSegmentPosition
    public var useHighestOnHover: Bool
    public var baseColor: Color?
    public var paddingInsets: EdgeInsets
    private let content: Content

    public init(
        position: PixelSegmentPosition = .single,
        useHighestOnHover: Bool = false,
        baseColor: Color? = nil,
        padding: EdgeInsets = EdgeInsets(top: 14, leading: 16, bottom: 14, trailing: 16),
        @ViewBuilder content: () -> Content
    ) {
        self.position = position
        self.useHighestOnHover = useHighestOnHover
        self.baseColor = baseColor
        self.paddingInsets = padding
        self.content = content()
    }

    public var body: some View {
        let outer: CGFloat = 24
        let inner: CGFloat = 6
        let topR: CGFloat = (position == .single || position == .first) ? outer : inner
        let botR: CGFloat = (position == .single || position == .last) ? outer : inner
        let resting = baseColor ?? palette.surfaceContainerHigh
        let hovered = useHighestOnHover ? palette.surfaceContainerHighest : palette.surfaceContainerHighest.opacity(0.92)

        content
            .padding(paddingInsets)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                PixelUnevenRoundedRectangle(
                    topLeading: topR,
                    bottomLeading: botR,
                    bottomTrailing: botR,
                    topTrailing: topR
                )
                .fill(hovering && useHighestOnHover ? hovered : resting)
            )
            .onHover { hovering = $0 }
            .animation(PixelMotion.effects, value: hovering)
    }
}

// MARK: - M3 Expressive Switch

public struct PixelSwitch: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.isEnabled) private var isEnabled
    @Binding public var isOn: Bool
    @State private var isPressed = false

    public init(isOn: Binding<Bool>) {
        self._isOn = isOn
    }

    public var body: some View {
        let thumbWidth: CGFloat = isPressed ? 28 : (isOn ? 24 : 20)
        let thumbHeight: CGFloat = isOn ? 24 : 20

        Button {
            withAnimation(PixelMotion.bouncy) {
                isOn.toggle()
            }
        } label: {
            ZStack(alignment: isOn ? .trailing : .leading) {
                Capsule()
                    .fill(isOn ? palette.primaryContainer : palette.surfaceContainerHighest)
                    .frame(width: 52, height: 32)

                ZStack {
                    Capsule()
                        .fill(isOn ? palette.onPrimaryContainer : palette.outline)
                        .frame(width: thumbWidth, height: thumbHeight)

                    PixelIcon(isOn ? "check" : "close", size: 14, isFilled: false, weight: .bold)
                        .foregroundStyle(isOn ? palette.primaryContainer : palette.surfaceContainerHighest)
                }
                .padding(.horizontal, isOn ? 4 : 6)
            }
            .opacity(isEnabled ? 1.0 : 0.45)
        }
        .buttonStyle(.plain)
        .simultaneousGesture(
            DragGesture(minimumDistance: 0)
                .onChanged { _ in if !isPressed { isPressed = true } }
                .onEnded { _ in isPressed = false }
        )
        .animation(PixelMotion.bouncy, value: isOn)
        .animation(PixelMotion.effects, value: isPressed)
    }
}

// MARK: - M3 Expressive Thick Slider

public struct PixelSlider: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.isEnabled) private var isEnabled

    @Binding public var value: Double
    public let range: ClosedRange<Double>
    public var step: Double? = nil
    public var stopCount: Int = 0

    public init(value: Binding<Double>, in range: ClosedRange<Double>, step: Double? = nil, stopCount: Int = 0) {
        self._value = value
        self.range = range
        self.step = step
        self.stopCount = stopCount
    }

    public var body: some View {
        GeometryReader { geo in
            let width = max(geo.size.width, 1)
            let span = max(range.upperBound - range.lowerBound, 0.0001)
            let fraction = min(max((value - range.lowerBound) / span, 0), 1)
            let thumbX = 8 + fraction * max(width - 16, 1)

            ZStack(alignment: .leading) {
                // Full track
                Capsule()
                    .fill(palette.surfaceContainerHighest)
                    .frame(height: 16)

                // Active pill fill
                Capsule()
                    .fill(palette.primaryContainer)
                    .frame(width: max(thumbX + 2, 16), height: 16)

                // Stop dots
                if stopCount > 1 {
                    ForEach(0..<stopCount, id: \.self) { i in
                        let dotFrac = Double(i) / Double(stopCount - 1)
                        let dotX = 8 + dotFrac * max(width - 16, 1)
                        Circle()
                            .fill(dotFrac <= fraction ? palette.onPrimaryContainer.opacity(0.45) : palette.outline.opacity(0.55))
                            .frame(width: 4, height: 4)
                            .position(x: dotX, y: geo.size.height / 2)
                    }
                }

                // Vertical pill handle with gap collar
                Capsule()
                    .fill(palette.surfaceContainer)
                    .frame(width: 12, height: 28)
                    .position(x: thumbX, y: geo.size.height / 2)

                Capsule()
                    .fill(palette.primaryContainer)
                    .frame(width: 6, height: 28)
                    .position(x: thumbX, y: geo.size.height / 2)
            }
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 0)
                    .onChanged { drag in
                        guard isEnabled else { return }
                        let rawFrac = min(max((drag.location.x - 8) / max(width - 16, 1), 0), 1)
                        var next = range.lowerBound + rawFrac * span
                        if let step, step > 0 {
                            next = (round((next - range.lowerBound) / step) * step) + range.lowerBound
                        }
                        value = min(max(next, range.lowerBound), range.upperBound)
                    }
            )
            .opacity(isEnabled ? 1.0 : 0.45)
        }
        .frame(height: 30)
    }
}

// MARK: - Android 16 Squiggly Media Indicator

public struct PixelSquigglyProgress: View {
    @Environment(\.pixelPalette) private var palette
    public let isPlaying: Bool
    public var progress: Double? = nil

    @State private var waveAmplitude: CGFloat = 0

    public init(isPlaying: Bool, progress: Double? = nil) {
        self.isPlaying = isPlaying
        self.progress = progress
    }

    public var body: some View {
        TimelineView(.animation(minimumInterval: 1.0 / 60.0, paused: !isPlaying || PixelMotion.reduceMotion)) { timeline in
            let phase = isPlaying && !PixelMotion.reduceMotion
                ? timeline.date.timeIntervalSinceReferenceDate * 3.4
                : 0.0

            Canvas { context, size in
                let midY = size.height / 2.0
                let activeRatio = CGFloat(min(max(progress ?? 1.0, 0.0), 1.0))
                let activeEndX = max(min(size.width * activeRatio, size.width), 0)

                // Unplayed flat track (only if a real progress ratio < 1.0 is supplied)
                if activeRatio < 0.999 {
                    var rem = Path()
                    rem.move(to: CGPoint(x: activeEndX + 4, y: midY))
                    rem.addLine(to: CGPoint(x: size.width, y: midY))
                    context.stroke(
                        rem,
                        with: .color(palette.outlineVariant.opacity(0.6)),
                        style: StrokeStyle(lineWidth: 3.5, lineCap: .round)
                    )
                }

                // Active wave (flattens cleanly when paused)
                var wave = Path()
                let step: CGFloat = 2.0
                let wavelength: CGFloat = 26.0
                var x: CGFloat = 0
                while x <= activeEndX {
                    let angle = (x / wavelength) * .pi * 2.0 - phase
                    let y = midY + sin(angle) * waveAmplitude
                    if x == 0 {
                        wave.move(to: CGPoint(x: x, y: y))
                    } else {
                        wave.addLine(to: CGPoint(x: x, y: y))
                    }
                    x += step
                }
                if x - step < activeEndX {
                    let angle = (activeEndX / wavelength) * .pi * 2.0 - phase
                    wave.addLine(to: CGPoint(x: activeEndX, y: midY + sin(angle) * waveAmplitude))
                }

                context.stroke(
                    wave,
                    with: .color(isPlaying ? palette.primaryContainer : palette.outline),
                    style: StrokeStyle(lineWidth: 3.5, lineCap: .round, lineJoin: .round)
                )

                if progress != nil {
                    let thumbY = midY + sin((activeEndX / wavelength) * .pi * 2.0 - phase) * waveAmplitude
                    let dotRect = CGRect(x: activeEndX - 5, y: thumbY - 5, width: 10, height: 10)
                    context.fill(Path(ellipseIn: dotRect), with: .color(palette.primaryContainer))
                }
            }
        }
        .frame(height: 18)
        .onAppear {
            waveAmplitude = isPlaying ? 3.2 : 0.0
        }
        .onChange(of: isPlaying) { playing in
            withAnimation(PixelMotion.effects) {
                waveAmplitude = playing ? 3.2 : 0.0
            }
        }
    }
}

// MARK: - Filter Chip & Squircle FAB

public struct PixelFilterChip: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.isEnabled) private var isEnabled
    @State private var hovering = false

    public let title: String
    public var icon: String? = nil
    public var badge: String? = nil
    public let isSelected: Bool
    public var showCheckmarkWhenSelected: Bool = true
    public let action: () -> Void

    public init(
        _ title: String,
        icon: String? = nil,
        badge: String? = nil,
        isSelected: Bool,
        showCheckmarkWhenSelected: Bool = true,
        action: @escaping () -> Void
    ) {
        self.title = title
        self.icon = icon
        self.badge = badge
        self.isSelected = isSelected
        self.showCheckmarkWhenSelected = showCheckmarkWhenSelected
        self.action = action
    }

    public var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                if isSelected && showCheckmarkWhenSelected {
                    PixelIcon("check", size: 15, isFilled: false, weight: .bold)
                        .foregroundStyle(palette.onPrimaryContainer)
                } else if let icon {
                    PixelIcon(icon, size: 16, isFilled: isSelected, weight: .medium)
                        .foregroundStyle(isSelected ? palette.onPrimaryContainer : palette.onSurfaceVariant)
                }

                Text(title)
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(isSelected ? palette.onPrimaryContainer : palette.onSurface)
                    .lineLimit(1)

                if let badge {
                    Text(badge)
                        .font(PixelTypography.numeric(11, weight: .semibold))
                        .foregroundStyle(isSelected ? palette.onPrimaryContainer : palette.onSurfaceVariant)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(
                            isSelected ? palette.onPrimaryContainer.opacity(0.14) : palette.surfaceContainerHighest,
                            in: Capsule()
                        )
                }
            }
            .padding(.horizontal, 14)
            .frame(height: 36)
            .background(chipBackground, in: Capsule())
            .opacity(isEnabled ? 1.0 : 0.45)
        }
        .buttonStyle(PixelTactileButtonStyle())
        .onHover { hovering = $0 }
        .animation(PixelMotion.effects, value: isSelected)
    }

    private var chipBackground: Color {
        if isSelected {
            return hovering && isEnabled ? palette.primary : palette.primaryContainer
        }
        return hovering && isEnabled ? palette.surfaceContainerHigh : palette.surfaceContainer
    }
}

public struct PixelFAB: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.isEnabled) private var isEnabled
    @State private var hovering = false

    public let title: String?
    public let icon: String
    public var tonal: Bool = false
    public let action: () -> Void

    public init(title: String? = nil, icon: String, tonal: Bool = false, action: @escaping () -> Void) {
        self.title = title
        self.icon = icon
        self.tonal = tonal
        self.action = action
    }

    public var body: some View {
        Button(action: action) {
            HStack(spacing: 10) {
                PixelIcon(icon, size: 22, isFilled: !tonal, weight: .medium)
                if let title {
                    Text(title)
                        .font(PixelTypography.labelLarge)
                }
            }
            .foregroundStyle(tonal ? palette.onSurface : palette.onPrimaryContainer)
            .padding(.horizontal, title == nil ? 0 : 20)
            .frame(minWidth: 56, minHeight: 56)
            .background(
                bgColor,
                in: RoundedRectangle(cornerRadius: 16, style: .continuous)
            )
            .opacity(isEnabled ? 1.0 : 0.45)
        }
        .buttonStyle(PixelTactileButtonStyle(pressedScale: 0.96))
        .onHover { hovering = $0 }
    }

    private var bgColor: Color {
        if tonal {
            return hovering && isEnabled ? palette.surfaceContainerHighest : palette.surfaceContainerHigh
        }
        return hovering && isEnabled ? palette.primary : palette.primaryContainer
    }
}

// MARK: - Section Card & Empty State Helpers

public struct PixelCard<Content: View>: View {
    @Environment(\.pixelPalette) private var palette
    public var radius: CGFloat = 24
    public var padding: CGFloat = 20
    public var surfaceColor: Color? = nil
    private let content: Content

    public init(
        radius: CGFloat = 24,
        padding: CGFloat = 20,
        surfaceColor: Color? = nil,
        @ViewBuilder content: () -> Content
    ) {
        self.radius = radius
        self.padding = padding
        self.surfaceColor = surfaceColor
        self.content = content()
    }

    public var body: some View {
        content
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                surfaceColor ?? palette.surfaceContainerHigh,
                in: RoundedRectangle(cornerRadius: radius, style: .continuous)
            )
    }
}

public struct PixelEmptyState: View {
    @Environment(\.pixelPalette) private var palette
    public let icon: String
    public let title: String
    public let message: String

    public init(icon: String, title: String, message: String) {
        self.icon = icon
        self.title = title
        self.message = message
    }

    public var body: some View {
        VStack(spacing: 12) {
            ZStack {
                Circle()
                    .fill(palette.surfaceContainerHigh)
                    .frame(width: 64, height: 64)
                PixelIcon(icon, size: 28, isFilled: false, weight: .regular)
                    .foregroundStyle(palette.primaryContainer)
            }
            Text(title)
                .font(PixelTypography.titleMedium)
                .foregroundStyle(palette.onSurface)
            Text(message)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurfaceVariant)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 340)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .padding(32)
    }
}
