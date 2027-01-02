import AppKit
import ConduitHelpers
import SwiftUI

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

/// Press compression on mouse-down (fast effects), springy rebound on release (fast spatial),
/// and an optional Force Touch micro-tap when the press begins. The button is also keyboard
/// focusable (Tab, arrows, Space / Return) with a PixelOS focus ring following `focusShape`.
public struct PixelTactileButtonStyle: PrimitiveButtonStyle {
    public var pressedScale: CGFloat = 0.97
    public var haptic: Bool = false
    public var focusShape: PixelFocusShape = .capsule

    public init(pressedScale: CGFloat = 0.97, haptic: Bool = false, focusShape: PixelFocusShape = .capsule) {
        self.pressedScale = pressedScale
        self.haptic = haptic
        self.focusShape = focusShape
    }

    public func makeBody(configuration: Configuration) -> some View {
        // Re-wraps the label so the press animation keeps native mouse handling; the outer
        // button's keyboard shortcut (if any) stays the only one.
        Button(role: configuration.role, action: configuration.trigger) { configuration.label }
            .buttonStyle(PixelTactilePressStyle(pressedScale: pressedScale, haptic: haptic))
            .keyboardShortcut(nil)
            .pixelKeyboardFocus(focusShape, action: configuration.trigger)
    }
}

/// The press feedback behind `PixelTactileButtonStyle`.
public struct PixelTactilePressStyle: ButtonStyle {
    public var pressedScale: CGFloat
    public var haptic: Bool

    public init(pressedScale: CGFloat, haptic: Bool) {
        self.pressedScale = pressedScale
        self.haptic = haptic
    }

    public func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed && !PixelMotion.reduceMotion ? pressedScale : 1.0)
            .animation(configuration.isPressed ? PixelMotion.fastEffects : PixelMotion.fastSpatial, value: configuration.isPressed)
            .onChange(of: configuration.isPressed) { pressed in
                if pressed && haptic { PixelHaptics.tap() }
            }
    }
}

// MARK: - Morphing Icon & Numeric Text

/// Material Symbol that cross-fades between its outlined and filled forms on fast effects.
public struct PixelMorphIcon: View {
    public let name: String
    public var size: CGFloat
    public var isFilled: Bool
    public var weight: Font.Weight

    public init(_ name: String, size: CGFloat = 20, isFilled: Bool, weight: Font.Weight = .regular) {
        self.name = name
        self.size = size
        self.isFilled = isFilled
        self.weight = weight
    }

    public var body: some View {
        ZStack {
            PixelIcon(name, size: size, isFilled: false, weight: weight)
                .opacity(isFilled ? 0 : 1)
            PixelIcon(name, size: size, isFilled: true, weight: weight)
                .opacity(isFilled ? 1 : 0)
                .scaleEffect(isFilled || PixelMotion.reduceMotion ? 1 : 0.86)
        }
        .animation(PixelMotion.fastEffects, value: isFilled)
    }
}

extension View {
    /// Rolling `.numericText()` digits animated on the default spatial spring whenever `value` changes.
    public func pixelNumericTransition<V: Equatable>(value: V) -> some View {
        contentTransition(.numericText())
            .animation(PixelMotion.defaultSpatial, value: value)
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
                        .id(icon)
                        .transition(PixelMotion.pop(0.5))
                }
                Text(title)
                    .font(PixelTypography.labelLarge)
                    .lineLimit(1)
            }
            .foregroundStyle(foregroundColor)
            .padding(.horizontal, 16)
            .frame(maxWidth: fillWidth ? .infinity : nil)
            .frame(height: height)
            .background {
                PixelSurfaceFill(backgroundColor, in: Capsule(), tone: tone, isControl: isEnabled)
                    .animation(PixelMotion.fastEffects, value: hovering)
            }
            .opacity(isEnabled || isGrey ? 1.0 : 0.45)
        }
        .buttonStyle(PixelTactileButtonStyle())
        .onHover { hovering = $0 }
    }

    /// The page's main button, while it can't be used: faded colour would still draw the eye, and its words would not be readable.
    private var isGrey: Bool { role == .primary && !isEnabled }

    private var tone: PixelSurfaceTone {
        if isGrey { return .neutral }
        switch role {
        case .primary: return .primary
        case .tonal, .surface: return .neutral
        case .destructive: return .error
        }
    }

    private var backgroundColor: Color {
        if isGrey { return palette.onSurface.opacity(0.10) }
        switch role {
        case .primary:
            return hovering && isEnabled ? palette.strong.hover : palette.strong.color
        case .tonal:
            return hovering && isEnabled ? palette.surfaceContainerHighest : palette.surfaceContainerHigh
        case .surface:
            return hovering && isEnabled ? palette.surfaceContainerHigh : palette.surfaceContainerLow
        case .destructive:
            return palette.errorContainer.opacity(hovering && isEnabled ? 0.9 : 1.0)
        }
    }

    private var foregroundColor: Color {
        if isGrey { return palette.onSurfaceVariant }
        switch role {
        case .primary: return palette.strong.text
        case .tonal, .surface: return palette.onSurface
        case .destructive: return palette.onErrorContainer
        }
    }
}

// MARK: - Android 16 Quick Settings Tile

/// Quick Settings tile: 0.96 press compression, fast-spatial rebound, 28pt stadium (off) <-> 20pt
/// squircle (on) corner morph, outlined <-> filled icon swap, default-effects tonal fill, haptic tap.
public struct PixelQuickTile: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.pixelGlass) private var glass
    @Environment(\.isEnabled) private var isEnabled
    @State private var hovering = false

    public let title: String
    public let subtitle: String
    public let icon: String
    public let isActive: Bool
    /// It waits for something: the icon steps back, the words stay readable and a click still works.
    public let isWaiting: Bool
    /// Kept free at its end, for a button over it.
    public let endRoom: CGFloat
    public let action: () -> Void

    public init(
        title: String,
        subtitle: String,
        icon: String,
        isActive: Bool,
        isWaiting: Bool = false,
        endRoom: CGFloat = 0,
        action: @escaping () -> Void
    ) {
        self.title = title
        self.subtitle = subtitle
        self.icon = icon
        self.isActive = isActive
        self.isWaiting = isWaiting
        self.endRoom = endRoom
        self.action = action
    }

    public var body: some View {
        Button {
            PixelHaptics.tap()
            action()
        } label: {
            HStack(spacing: 12) {
                ZStack {
                    Circle()
                        .fill(isActive ? palette.strong.text.opacity(0.14) : palette.surfaceContainerLow)
                        .frame(width: 40, height: 40)
                    PixelMorphIcon(icon, size: 20, isFilled: isActive, weight: .medium)
                        .foregroundStyle(isActive ? palette.strong.text : palette.onSurfaceVariant)
                }
                .opacity(isWaiting || !isEnabled ? 0.45 : 1)

                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(isActive ? palette.strong.text : isWaiting || !isEnabled ? palette.onSurfaceVariant : palette.onSurface)
                        .lineLimit(1)
                    Text(subtitle)
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(isActive ? palette.strong.text : palette.onSurfaceVariant)
                        .lineLimit(1)
                }

                Spacer(minLength: 0)
            }
            .animation(PixelMotion.defaultEffects, value: isActive)
            .padding(.trailing, endRoom)
            .padding(.horizontal, 14)
            .frame(height: 68)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background {
                if glass == nil {
                    // Tonal fill animates on effects springs; the clip shape morphs on fast spatial.
                    Rectangle()
                        .fill(tileBackground)
                        .animation(PixelMotion.fastEffects, value: hovering)
                        .animation(PixelMotion.defaultEffects, value: isActive)
                        .clipShape(RoundedRectangle(cornerRadius: isActive ? 20 : 28, style: .continuous))
                        .animation(PixelMotion.fastSpatial, value: isActive)
                } else {
                    // Glass takes the shape itself: a clip would cut off its edge.
                    PixelSurfaceFill(tileBackground, in: RoundedRectangle(cornerRadius: isActive ? 20 : 28, style: .continuous),
                                     tone: isActive ? .primary : .neutral, isControl: isEnabled)
                        .animation(PixelMotion.fastEffects, value: hovering)
                        .animation(PixelMotion.fastSpatial, value: isActive)
                }
            }
            .contentShape(RoundedRectangle(cornerRadius: isActive ? 20 : 28, style: .continuous))
        }
        .buttonStyle(PixelTactileButtonStyle(pressedScale: 0.96, focusShape: .rounded(isActive ? 20 : 28)))
        .onHover { hovering = $0 }
        .help(subtitle)
        .accessibilityLabel(title)
        .accessibilityValue(subtitle)
        .accessibilityAddTraits(isActive ? .isSelected : [])
    }

    private var tileBackground: Color {
        if isActive {
            return hovering && isEnabled ? palette.strong.hover : palette.strong.color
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
        .modifier(GroupGlass())
    }
}

/// One glass behind a whole group; its rows are tints on it.
private struct GroupGlass: ViewModifier {
    @Environment(\.pixelGlass) private var glass
    @Environment(\.pixelSurfacePlace) private var place

    func body(content: Content) -> some View {
        content
            .environment(\.pixelSurfacePlace, glass == nil ? place : .inside)
            .background { PixelGlassBacking(shape: RoundedRectangle(cornerRadius: 24, style: .continuous)) }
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
            .pixelSurface(
                hovering && useHighestOnHover ? hovered : resting,
                in: PixelUnevenRoundedRectangle(
                    topLeading: topR,
                    bottomLeading: botR,
                    bottomTrailing: botR,
                    topTrailing: topR
                )
            )
            .onHover { hovering = $0 }
            .animation(PixelMotion.fastEffects, value: hovering)
    }
}

// MARK: - M3 Expressive Switch

public struct PixelSwitch: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.pixelGlass) private var glass
    @Environment(\.isEnabled) private var isEnabled
    /// What it switches, for VoiceOver.
    private let name: String
    @Binding public var isOn: Bool
    @State private var isPressed = false

    public init(_ name: String, isOn: Binding<Bool>) {
        self.name = name
        self._isOn = isOn
    }

    public var body: some View {
        let thumbWidth: CGFloat = isPressed ? 28 : (isOn ? 24 : 20)
        let thumbHeight: CGFloat = isOn ? 24 : 20

        Button {
            PixelHaptics.tap()
            withAnimation(PixelMotion.fastSpatial) {
                isOn.toggle()
            }
        } label: {
            ZStack(alignment: isOn ? .trailing : .leading) {
                Capsule()
                    .fill(isOn ? palette.strong.color : palette.outline)
                    // Off, only its edge sets it off from the card.
                    .overlay { Capsule().fill(isOn ? palette.strong.color : palette.surfaceContainerHighest).padding(2) }
                    .frame(width: 52, height: 32)

                ZStack {
                    Capsule()
                        .fill(isOn ? palette.strong.text : palette.outline)
                        .frame(width: thumbWidth, height: thumbHeight)

                    if isOn {
                        PixelIcon("check", size: 14, isFilled: false, weight: .bold)
                            .foregroundStyle(palette.strong.color)
                            .transition(.opacity)
                    }
                }
                .padding(.horizontal, isOn ? 4 : 6)
            }
            .opacity(isEnabled ? 1.0 : 0.45)
        }
        .buttonStyle(PixelPlainButtonStyle(focusShape: .capsule))
        .simultaneousGesture(
            DragGesture(minimumDistance: 0)
                .onChanged { _ in if !isPressed { isPressed = true } }
                .onEnded { _ in isPressed = false }
        )
        .animation(PixelMotion.fastSpatial, value: isOn)
        .animation(PixelMotion.fastSpatial, value: isPressed)
        .accessibilityLabel(name)
        .accessibilityValue(isOn ? "On" : "Off")
    }
}

// MARK: - M3 Expressive Thick Slider

public struct PixelSlider: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.pixelGlass) private var glass
    @Environment(\.isEnabled) private var isEnabled

    @Binding public var value: Double
    public let range: ClosedRange<Double>
    public var step: Double? = nil
    public var stopCount: Int = 0
    /// For VoiceOver: what it sets, and the value as it is shown (nil: percent).
    let name: String
    let spoken: String?

    public init(_ name: String, value: Binding<Double>, in range: ClosedRange<Double>, step: Double? = nil, stopCount: Int = 0,
                spoken: String? = nil) {
        self.name = name
        self.spoken = spoken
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
                    .fill(palette.strong.color)
                    .frame(width: max(thumbX + 2, 16), height: 16)

                // Stop dots
                if stopCount > 1 {
                    ForEach(0..<stopCount, id: \.self) { i in
                        let dotFrac = Double(i) / Double(stopCount - 1)
                        let dotX = 8 + dotFrac * max(width - 16, 1)
                        Circle()
                            .fill(dotFrac <= fraction ? palette.strong.text.opacity(0.45) : palette.outline.opacity(0.55))
                            .frame(width: 4, height: 4)
                            .position(x: dotX, y: geo.size.height / 2)
                    }
                }

                // Vertical pill handle with gap collar (never see-through: it hides the track)
                Capsule()
                    .fill(glass?.theme.surfaceContainer ?? palette.surfaceContainer)
                    .frame(width: 12, height: 28)
                    .position(x: thumbX, y: geo.size.height / 2)

                Capsule()
                    .fill(palette.strong.color)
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
        .pixelKeyboardFocus(.capsule, onHorizontalMove: { right in stepByKeyboard(up: right) })
        .accessibilityElement()
        .accessibilityLabel(name)
        .accessibilityValue(spoken ?? "\(Int(((value - range.lowerBound) / max(range.upperBound - range.lowerBound, 0.0001) * 100).rounded())) percent")
        .accessibilityAdjustableAction { stepByKeyboard(up: $0 == .increment) }
    }

    /// Left / Right: one `step` (or a twentieth of the range without one).
    private func stepByKeyboard(up: Bool) {
        guard isEnabled else { return }
        let span = range.upperBound - range.lowerBound
        let delta = (step.map { $0 > 0 ? $0 : span / 20 } ?? span / 20) * (up ? 1 : -1)
        value = min(max(value + delta, range.lowerBound), range.upperBound)
    }
}

// MARK: - Android 16 Squiggly Media Indicator

/// Squiggly media line drawn in a GPU `Canvas`. The wave phase comes strictly from wall-clock
/// time (`TimelineView(.animation)` + `timeIntervalSinceReferenceDate`), so it moves at the same
/// speed on 60, 120, 144 or 240 Hz screens. On pause the amplitude decays to a flat line on a
/// critically damped curve, then the timeline pauses completely. The timeline is also paused
/// while the window is hidden, and oscillation freezes under Reduce Motion.
public struct PixelSquigglyProgress: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.pixelMotion) private var motion
    public let isPlaying: Bool
    public var progress: Double? = nil
    /// The unplayed part; the palette's own colour when nil.
    public var trackColor: Color? = nil
    public var playedColor: Color? = nil
    /// The progress at a moment, for one that moves on by itself; nil without a known length.
    public var progressAt: ((Date) -> Double?)?
    public var isThumbLarge = false

    /// Room for the thumb at both ends of a line with progress.
    public static let inset: CGFloat = 7

    @State private var amplitudeFrom: Double = 0
    @State private var amplitudeTarget: Double = 0
    @State private var amplitudeChangedAt: Date = .distantPast
    @State private var settling = false

    private static let playingAmplitude: Double = 3.2
    private static let wavelength: CGFloat = 26.0
    /// Radians per second of wave travel.
    private static let phaseSpeed: Double = 3.4
    private static let amplitudeToken = MotionTokens.slowEffects

    public init(isPlaying: Bool, progress: Double? = nil, trackColor: Color? = nil, playedColor: Color? = nil,
                progressAt: ((Date) -> Double?)? = nil, isThumbLarge: Bool = false) {
        self.isPlaying = isPlaying
        self.progress = progress
        self.trackColor = trackColor
        self.playedColor = playedColor
        self.progressAt = progressAt
        self.isThumbLarge = isThumbLarge
    }

    public var body: some View {
        let animating = motion.allowsContinuousAnimation && (isPlaying || settling)
        // Without the wave (Reduce Motion) the line still has to follow the track.
        let ticking = !animating && isPlaying && motion.isWindowVisible && progressAt != nil
        TimelineView(.animation(minimumInterval: ticking ? 1 : PixelMotion.timelineMinimumInterval, paused: !animating && !ticking)) { timeline in
            let now = timeline.date
            let amplitude = CGFloat(currentAmplitude(at: now))
            let phase = motion.allowsContinuousAnimation ? now.timeIntervalSinceReferenceDate * Self.phaseSpeed : 0
            let progress = progressAt?(now) ?? self.progress
            let played = playedColor ?? palette.primaryContainer
            let strokeColor = isPlaying || progress != nil ? played : (self.trackColor ?? palette.outline)
            let trackColor = self.trackColor ?? palette.outlineVariant.opacity(0.6)
            let thumbColor = played
            let thumbRadius: CGFloat = isThumbLarge ? Self.inset : 5

            Canvas { context, size in
                Self.draw(
                    in: &context,
                    size: size,
                    amplitude: amplitude,
                    phase: phase,
                    progress: progress,
                    strokeColor: strokeColor,
                    trackColor: trackColor,
                    thumbColor: thumbColor,
                    thumbRadius: thumbRadius
                )
            }
        }
        .frame(height: 18)
        .onAppear {
            let target = isPlaying ? Self.playingAmplitude : 0
            amplitudeFrom = target
            amplitudeTarget = target
            amplitudeChangedAt = .distantPast
        }
        .onChange(of: isPlaying) { playing in
            let now = Date()
            amplitudeFrom = currentAmplitude(at: now)
            amplitudeTarget = playing ? Self.playingAmplitude : 0
            amplitudeChangedAt = now
            settling = true
        }
        .task(id: amplitudeChangedAt) {
            // One-shot: stop the timeline once the amplitude has settled (no polling loop).
            let settle = Self.amplitudeToken.settlingDuration * 1.5
            try? await Task.sleep(nanoseconds: UInt64(settle * 1_000_000_000))
            if !Task.isCancelled { settling = false }
        }
    }

    private func currentAmplitude(at date: Date) -> Double {
        if motion.reduceMotion { return amplitudeTarget }
        return PixelWallClock.criticallyDamped(
            from: amplitudeFrom,
            to: amplitudeTarget,
            elapsed: date.timeIntervalSince(amplitudeChangedAt),
            token: Self.amplitudeToken
        )
    }

    private static func draw(
        in context: inout GraphicsContext,
        size: CGSize,
        amplitude: CGFloat,
        phase: Double,
        progress: Double?,
        strokeColor: Color,
        trackColor: Color,
        thumbColor: Color,
        thumbRadius: CGFloat
    ) {
        let midY = size.height / 2.0
        let inset = progress == nil ? 0 : Self.inset
        let activeRatio = CGFloat(min(max(progress ?? 1.0, 0.0), 1.0))
        let activeEndX = inset + max(size.width - 2 * inset, 0) * activeRatio
        let phaseValue = CGFloat(phase)

        // Unplayed flat track (only if a real progress ratio < 1.0 is supplied)
        if activeRatio < 0.999 {
            var rem = Path()
            rem.move(to: CGPoint(x: min(activeEndX + 4, size.width - inset), y: midY))
            rem.addLine(to: CGPoint(x: size.width - inset, y: midY))
            context.stroke(rem, with: .color(trackColor), style: StrokeStyle(lineWidth: 3.5, lineCap: .round))
        }

        func y(at x: CGFloat) -> CGFloat {
            midY + sin((x / wavelength) * .pi * 2.0 - phaseValue) * amplitude
        }

        var wave = Path()
        let step: CGFloat = 2.0
        var x = inset
        wave.move(to: CGPoint(x: x, y: y(at: x)))
        while x < activeEndX {
            x = min(x + step, activeEndX)
            wave.addLine(to: CGPoint(x: x, y: y(at: x)))
        }
        context.stroke(wave, with: .color(strokeColor), style: StrokeStyle(lineWidth: 3.5, lineCap: .round, lineJoin: .round))

        if progress != nil {
            let thumbY = y(at: activeEndX)
            let dotRect = CGRect(x: activeEndX - thumbRadius, y: thumbY - thumbRadius, width: 2 * thumbRadius, height: 2 * thumbRadius)
            context.fill(Path(ellipseIn: dotRect), with: .color(thumbColor))
        }
    }
}

// MARK: - Selection Glide (matchedGeometryEffect scope)

/// Shared namespace that lets single-select chips glide one highlight between them.
public struct PixelGlideGroup {
    public let namespace: Namespace.ID
    public let id: String
}

private struct PixelGlideGroupKey: EnvironmentKey {
    static var defaultValue: PixelGlideGroup? { nil }
}

extension EnvironmentValues {
    public var pixelGlideGroup: PixelGlideGroup? {
        get { self[PixelGlideGroupKey.self] }
        set { self[PixelGlideGroupKey.self] = newValue }
    }
}

/// Wrap a row of single-select `PixelFilterChip`s so the selected pill glides between them.
public struct PixelGlideScope<Content: View>: View {
    @Namespace private var namespace
    private let id: String
    private let content: Content

    public init(_ id: String, @ViewBuilder content: () -> Content) {
        self.id = id
        self.content = content()
    }

    public var body: some View {
        content.environment(\.pixelGlideGroup, PixelGlideGroup(namespace: namespace, id: id))
    }
}

// MARK: - Connected Segmented Buttons

public struct PixelSegment<Value: Hashable>: Identifiable {
    public let value: Value
    public let title: String
    public var id: Value { value }

    public init(_ value: Value, _ title: String) {
        self.value = value
        self.title = title
    }
}

/// M3 Expressive connected segmented control: the selected pill glides between segments
/// (`matchedGeometryEffect` on fast spatial) and an inline checkmark springs in.
public struct PixelSegmentedButtons<Value: Hashable>: View {
    @Environment(\.pixelPalette) private var palette
    @Namespace private var namespace

    private let segments: [PixelSegment<Value>]
    @Binding private var selection: Value
    private let fillWidth: Bool
    private let height: CGFloat
    private let trackColor: Color?
    private let showsCheckmark: Bool

    public init(
        _ segments: [PixelSegment<Value>],
        selection: Binding<Value>,
        fillWidth: Bool = true,
        height: CGFloat = 36,
        trackColor: Color? = nil,
        showsCheckmark: Bool = true
    ) {
        self.segments = segments
        self._selection = selection
        self.fillWidth = fillWidth
        self.height = height
        self.trackColor = trackColor
        self.showsCheckmark = showsCheckmark
    }

    public var body: some View {
        HStack(spacing: 4) {
            ForEach(segments) { segment in
                let active = selection == segment.value
                Button {
                    guard !active else { return }
                    PixelHaptics.tap()
                    withAnimation(PixelMotion.fastSpatial) {
                        selection = segment.value
                    }
                } label: {
                    HStack(spacing: 5) {
                        if active && showsCheckmark {
                            PixelIcon("check", size: 14, weight: .bold)
                                .transition(PixelMotion.pop(0.3, anchor: .trailing))
                        }
                        Text(segment.title)
                            .font(PixelTypography.labelMedium)
                            .lineLimit(1)
                            // A compact control keeps its natural width: neighbours wrap instead
                            // of the label truncating ("Wi-Fi O…").
                            .fixedSize(horizontal: !fillWidth, vertical: false)
                    }
                    .foregroundStyle(active ? palette.strong.text : palette.onSurfaceVariant)
                    .padding(.horizontal, fillWidth ? 8 : 14)
                    .frame(maxWidth: fillWidth ? .infinity : nil)
                    .frame(height: height)
                    .background {
                        if active {
                            Capsule()
                                .fill(palette.strong.color)
                                .matchedGeometryEffect(id: "segment", in: namespace)
                        }
                    }
                    .contentShape(Capsule())
                }
                .buttonStyle(PixelTactileButtonStyle())
                .accessibilityAddTraits(active ? .isSelected : [])
            }
        }
        .padding(4)
        .pixelSurface(trackColor ?? palette.surfaceContainer, in: Capsule())
        .fixedSize(horizontal: !fillWidth, vertical: false)
        .animation(PixelMotion.fastSpatial, value: selection)
    }
}

// MARK: - Filter Chip & Squircle FAB

public struct PixelFilterChip: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.pixelGlideGroup) private var glide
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
        Button {
            withAnimation(PixelMotion.fastSpatial) {
                action()
            }
        } label: {
            HStack(spacing: 6) {
                if isSelected && showCheckmarkWhenSelected {
                    PixelIcon("check", size: 15, isFilled: false, weight: .bold)
                        .foregroundStyle(palette.strong.text)
                        .transition(PixelMotion.pop(0.3, anchor: .leading))
                } else if let icon {
                    PixelMorphIcon(icon, size: 16, isFilled: isSelected, weight: .medium)
                        .foregroundStyle(isSelected ? palette.strong.text : palette.onSurfaceVariant)
                        .transition(PixelMotion.pop(0.3, anchor: .leading))
                }

                Text(title)
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(isSelected ? palette.strong.text : palette.onSurface)
                    .lineLimit(1)

                if let badge {
                    Text(badge)
                        .font(PixelTypography.numeric(11, weight: .semibold))
                        .foregroundStyle(isSelected ? palette.strong.text : palette.onSurfaceVariant)
                        .pixelNumericTransition(value: badge)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(
                            isSelected ? palette.strong.text.opacity(0.14) : palette.surfaceContainerHighest,
                            in: Capsule()
                        )
                }
            }
            .padding(.horizontal, 14)
            .frame(height: 36)
            .background {
                ZStack {
                    PixelSurfaceFill(restingBackground, in: Capsule(), isControl: isEnabled)
                        .animation(PixelMotion.fastEffects, value: hovering)
                    if isSelected {
                        selectedFill
                    }
                }
            }
            .contentShape(Capsule())
            .opacity(isEnabled ? 1.0 : 0.45)
        }
        .buttonStyle(PixelTactileButtonStyle())
        .onHover { hovering = $0 }
        .animation(PixelMotion.fastSpatial, value: isSelected)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }

    @ViewBuilder
    private var selectedFill: some View {
        let color = hovering && isEnabled ? palette.strong.hover : palette.strong.color
        if let glide {
            Capsule()
                .fill(color)
                .matchedGeometryEffect(id: glide.id, in: glide.namespace)
        } else {
            Capsule()
                .fill(color)
                .transition(.opacity)
        }
    }

    private var restingBackground: Color {
        hovering && isEnabled ? palette.surfaceContainerHigh : palette.surfaceContainer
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
            .pixelSurface(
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
    private let button: String?
    private let action: () -> Void

    /// `button`: what leads on from here, if anything does.
    public init(icon: String, title: String, message: String, button: String? = nil, action: @escaping () -> Void = {}) {
        self.icon = icon
        self.title = title
        self.message = message
        self.button = button
        self.action = action
    }

    public var body: some View {
        VStack(spacing: 12) {
            ZStack {
                Circle()
                    .fill(palette.surfaceContainerHigh)
                    .frame(width: 64, height: 64)
                PixelIcon(icon, size: 28, isFilled: false, weight: .regular)
                    .foregroundStyle(palette.accent)
            }
            Text(title)
                .font(PixelTypography.titleMedium)
                .foregroundStyle(palette.onSurface)
            Text(message)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurfaceVariant)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 340)
            if let button {
                PixelPillButton(button, role: .primary, action: action)
                    .padding(.top, 4)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .padding(32)
    }
}
