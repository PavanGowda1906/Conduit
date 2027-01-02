import AppKit
import ConduitHelpers
import QuartzCore
import SwiftUI

// MARK: - Material 3 Expressive Spring Tokens

/// Material 3 Expressive motion scheme as SwiftUI springs (`mass: 1`, `c = 2 * zeta * sqrt(k)`).
/// Springs are integrated per display frame by SwiftUI, so they run at whatever rate the window's
/// screen drives (60 / 120 / 144 / 240 Hz) with no frame-count assumptions.
///
/// Spatial tokens (movement, morphs, layout glides) overshoot slightly. Effects tokens (color,
/// tonal fill, opacity) are critically damped. With Reduce Motion on, spatial tokens fall back
/// to their critically damped variant so nothing bounces.
public enum PixelMotion {
    /// Continuous `TimelineView(.animation)` loops (squiggle, wave) redraw at most 30 times a
    /// second instead of every display refresh (HANDOFF Task 12): 120 Hz panels halve to a quarter.
    public static let timelineMinimumInterval: Double = MotionMath.timelineMinimumInterval
    public static var reduceMotion: Bool {
        NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
    }

    /// Tile press/morph, switch thumb stretch, filter chips, pill expansion.
    public static var fastSpatial: Animation { spatial(MotionTokens.fastSpatial) }
    /// Floating nav pill glide, alert card insertion/recoil, FAB menu expand.
    public static var defaultSpatial: Animation { spatial(MotionTokens.defaultSpatial) }
    /// Tab content transitions, modal sheets, Transfer History drawer.
    public static var slowSpatial: Animation { spatial(MotionTokens.slowSpatial) }

    /// Hover tonal overlays, outlined <-> filled icon swaps.
    public static var fastEffects: Animation { animation(MotionTokens.fastEffects) }
    /// Active tile fills, Monet theme transitions, Privacy Blur crossfade.
    public static var defaultEffects: Animation { animation(MotionTokens.defaultEffects) }
    /// Media Player blurred album-art scrim crossfades.
    public static var slowEffects: Animation { animation(MotionTokens.slowEffects) }

    /// Spatial token, critically damped when Reduce Motion is on.
    public static func spatial(_ token: MotionSpringToken) -> Animation {
        animation(reduceMotion ? token.criticallyDamped : token)
    }

    /// Something small that appears in its place; only a fade with Reduce Motion on.
    public static func pop(_ scale: CGFloat, anchor: UnitPoint = .center) -> AnyTransition {
        reduceMotion ? .opacity : .scale(scale: scale, anchor: anchor).combined(with: .opacity)
    }

    public static func animation(_ token: MotionSpringToken) -> Animation {
        .interpolatingSpring(mass: token.mass, stiffness: token.stiffness, damping: token.damping)
    }

    /// The spring that should drive AppKit `CASpringAnimation`s for `token` right now.
    public static func resolvedToken(_ token: MotionSpringToken) -> MotionSpringToken {
        reduceMotion ? token.criticallyDamped : token
    }
}

// MARK: - Haptics

@MainActor
public enum PixelHaptics {
    /// Force Touch micro-tap. A no-op on hardware without a Force Touch trackpad.
    public static func tap() {
        NSHapticFeedbackManager.defaultPerformer.perform(.alignment, performanceTime: .now)
    }
}

// MARK: - Display refresh, Reduce Motion & window visibility

/// Tracks one window's live screen refresh rate, the system Reduce Motion setting,
/// and whether the window is actually on screen. Continuous animations pause when it is not.
@MainActor
public final class DisplayRefreshObserver: ObservableObject {
    public static let shared = DisplayRefreshObserver()

    /// `NSScreen.maximumFramesPerSecond` of the screen hosting the window.
    @Published public private(set) var maximumFramesPerSecond: Int
    @Published public private(set) var reduceMotion: Bool
    /// False when the window is closed, miniaturized, or fully occluded.
    @Published public private(set) var isWindowVisible: Bool = false

    private weak var window: NSWindow?
    private var windowObservers: [NSObjectProtocol] = []
    private var globalObservers: [NSObjectProtocol] = []

    /// `shared` follows the Workspace window; any other window makes its own.
    init() {
        maximumFramesPerSecond = MotionMath.sanitizedFramesPerSecond(NSScreen.main?.maximumFramesPerSecond ?? 0)
        reduceMotion = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion

        let workspaceCenter = NSWorkspace.shared.notificationCenter
        globalObservers.append(workspaceCenter.addObserver(
            forName: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.refreshReduceMotion() }
        })
        globalObservers.append(NotificationCenter.default.addObserver(
            forName: NSApplication.didChangeScreenParametersNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.refreshScreen() }
        })
    }

    /// Current frame-rate request for AppKit `CAAnimation`s on the Workspace window's screen.
    public var frameRateRange: CAFrameRateRange {
        MotionMath.frameRateRange(forMaximumFramesPerSecond: maximumFramesPerSecond)
    }

    /// Starts following `window` (screen changes, close, miniaturize, occlusion).
    public func attach(to window: NSWindow) {
        guard self.window !== window else { return }
        windowObservers.forEach { NotificationCenter.default.removeObserver($0) }
        windowObservers.removeAll()
        self.window = window

        let names: [Notification.Name] = [
            NSWindow.didChangeScreenNotification,
            NSWindow.didChangeOcclusionStateNotification,
            NSWindow.didMiniaturizeNotification,
            NSWindow.didDeminiaturizeNotification,
            NSWindow.didBecomeKeyNotification,
        ]
        for name in names {
            windowObservers.append(NotificationCenter.default.addObserver(
                forName: name,
                object: window,
                queue: .main
            ) { [weak self] _ in
                MainActor.assumeIsolated {
                    self?.refreshScreen()
                    self?.refreshVisibility()
                }
            })
        }
        windowObservers.append(NotificationCenter.default.addObserver(
            forName: NSWindow.willCloseNotification,
            object: window,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.setVisible(false) }
        })
        refreshScreen()
        refreshVisibility()
    }

    /// Re-evaluates visibility right after the window is ordered front.
    public func windowDidShow() {
        refreshScreen()
        refreshVisibility()
    }

    private func refreshReduceMotion() {
        let value = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        if value != reduceMotion { reduceMotion = value }
    }

    private func refreshScreen() {
        let screen = window?.screen ?? NSScreen.main
        let fps = MotionMath.sanitizedFramesPerSecond(screen?.maximumFramesPerSecond ?? 0)
        if fps != maximumFramesPerSecond { maximumFramesPerSecond = fps }
    }

    private func refreshVisibility() {
        guard let window else {
            setVisible(false)
            return
        }
        setVisible(window.isVisible && !window.isMiniaturized && window.occlusionState.contains(.visible))
    }

    private func setVisible(_ visible: Bool) {
        if visible != isWindowVisible { isWindowVisible = visible }
    }
}

/// Snapshot of motion conditions passed down the SwiftUI tree so leaf views can gate
/// `TimelineView`s without observing the whole store.
public struct PixelMotionContext: Equatable, Sendable {
    public var isWindowVisible: Bool
    public var reduceMotion: Bool

    public init(isWindowVisible: Bool, reduceMotion: Bool) {
        self.isWindowVisible = isWindowVisible
        self.reduceMotion = reduceMotion
    }

    /// Whether continuous (time-driven) animation may run at all.
    public var allowsContinuousAnimation: Bool { isWindowVisible && !reduceMotion }
}

private struct PixelMotionContextKey: EnvironmentKey {
    static let defaultValue = PixelMotionContext(isWindowVisible: true, reduceMotion: false)
}

extension EnvironmentValues {
    public var pixelMotion: PixelMotionContext {
        get { self[PixelMotionContextKey.self] }
        set { self[PixelMotionContextKey.self] = newValue }
    }
}

// MARK: - AppKit panel springs (CASpringAnimation)

/// Native `CASpringAnimation` enter/exit for floating AppKit panels. Content scales and slides
/// on a spatial spring while the window (including its shadow) fades on an effects curve.
/// Frame rate follows the panel's own screen (`maximumFramesPerSecond`).
@MainActor
public enum PixelPanelMotion {
    /// Bumped by every enter/exit so a re-shown panel cancels a pending exit completion.
    private static var generations: [ObjectIdentifier: Int] = [:]

    @discardableResult
    private static func bumpGeneration(_ window: NSWindow) -> Int {
        let id = ObjectIdentifier(window)
        let next = (generations[id] ?? 0) + 1
        generations[id] = next
        return next
    }

    /// `offset` is in AppKit points with y up (positive = starts above its resting place).
    public static func springIn(
        _ window: NSWindow,
        offset: CGVector,
        scale: CGFloat = 0.96,
        spatial: MotionSpringToken = MotionTokens.defaultSpatial
    ) {
        bumpGeneration(window)
        guard let layer = contentLayer(of: window) else {
            window.alphaValue = 1
            return
        }
        let range = frameRateRange(for: window)
        let reduce = PixelMotion.reduceMotion
        let token = PixelMotion.resolvedToken(spatial)

        layer.removeAnimation(forKey: "pixel.panel.transform")
        if !reduce {
            let from = transform(for: layer, offset: offset, scale: scale)
            let spring = makeSpring(keyPath: "transform", token: token, range: range)
            spring.fromValue = NSValue(caTransform3D: from)
            spring.toValue = NSValue(caTransform3D: CATransform3DIdentity)
            layer.add(spring, forKey: "pixel.panel.transform")
        }

        window.alphaValue = 0
        NSAnimationContext.runAnimationGroup { ctx in
            ctx.duration = MotionTokens.defaultEffects.settlingDuration
            ctx.timingFunction = CAMediaTimingFunction(name: .easeOut)
            window.animator().alphaValue = 1
        }
    }

    /// Springs the content out, fades the window, then calls `completion` (typically `orderOut`).
    public static func springOut(
        _ window: NSWindow,
        offset: CGVector,
        scale: CGFloat = 0.96,
        spatial: MotionSpringToken = MotionTokens.fastSpatial,
        completion: @escaping @MainActor () -> Void
    ) {
        let generation = bumpGeneration(window)
        let id = ObjectIdentifier(window)
        let reduce = PixelMotion.reduceMotion
        if let layer = contentLayer(of: window), !reduce {
            let token = PixelMotion.resolvedToken(spatial).criticallyDamped
            let spring = makeSpring(keyPath: "transform", token: token, range: frameRateRange(for: window))
            spring.fromValue = NSValue(caTransform3D: CATransform3DIdentity)
            spring.toValue = NSValue(caTransform3D: transform(for: layer, offset: offset, scale: scale))
            spring.fillMode = .forwards
            spring.isRemovedOnCompletion = false
            layer.add(spring, forKey: "pixel.panel.transform")
        }

        NSAnimationContext.runAnimationGroup({ ctx in
            ctx.duration = MotionTokens.fastEffects.settlingDuration + 0.06
            ctx.timingFunction = CAMediaTimingFunction(name: .easeIn)
            window.animator().alphaValue = 0
        }, completionHandler: { [weak window] in
            MainActor.assumeIsolated {
                // A springIn started meanwhile: leave the panel on screen.
                guard generations[id] == generation else { return }
                generations[id] = nil
                if let layer = window?.contentView?.layer {
                    layer.removeAnimation(forKey: "pixel.panel.transform")
                }
                completion()
                window?.alphaValue = 1
            }
        })
    }

    /// Frame-rate request for the screen the window is on right now. Falls back to the
    /// Workspace window's live screen rate when the panel has no screen yet.
    public static func frameRateRange(for window: NSWindow?) -> CAFrameRateRange {
        guard let screen = window?.screen else {
            return DisplayRefreshObserver.shared.frameRateRange
        }
        return MotionMath.frameRateRange(forMaximumFramesPerSecond: screen.maximumFramesPerSecond)
    }

    public static func makeSpring(keyPath: String, token: MotionSpringToken, range: CAFrameRateRange) -> CASpringAnimation {
        let spring = CASpringAnimation(keyPath: keyPath)
        spring.mass = CGFloat(token.mass)
        spring.stiffness = CGFloat(token.stiffness)
        spring.damping = CGFloat(token.damping)
        spring.initialVelocity = 0
        spring.duration = spring.settlingDuration
        spring.preferredFrameRateRange = range
        return spring
    }

    private static func contentLayer(of window: NSWindow) -> CALayer? {
        guard let view = window.contentView else { return nil }
        view.wantsLayer = true
        return view.layer
    }

    /// Scale about the layer's visual center plus a translation, independent of `anchorPoint`.
    private static func transform(for layer: CALayer, offset: CGVector, scale: CGFloat) -> CATransform3D {
        let b = layer.bounds
        let pivot = CGPoint(x: b.width * layer.anchorPoint.x, y: b.height * layer.anchorPoint.y)
        let d = CGPoint(x: b.midX - pivot.x, y: b.midY - pivot.y)
        var t = CATransform3DMakeTranslation(d.x + offset.dx, d.y + offset.dy, 0)
        t = CATransform3DScale(t, scale, scale, 1)
        t = CATransform3DTranslate(t, -d.x, -d.y, 0)
        return t
    }
}

// MARK: - Wall-clock helpers for continuous animation

public enum PixelWallClock {
    /// Critically damped approach from `from` to `to`, evaluated purely from elapsed seconds.
    /// `x(t) = to + (from - to) * (1 + w t) e^(-w t)`, `w = sqrt(k)` for the given effects token.
    public static func criticallyDamped(
        from: Double,
        to: Double,
        elapsed: TimeInterval,
        token: MotionSpringToken = MotionTokens.slowEffects
    ) -> Double {
        guard elapsed > 0 else { return from }
        let w = (token.stiffness / token.mass).squareRoot()
        let wt = w * elapsed
        return to + (from - to) * (1 + wt) * exp(-wt)
    }
}

/// Small status dot that breathes while `isPulsing`. The pulse is computed from wall-clock time
/// inside a `TimelineView(.animation)`, which pauses when the window is hidden or Reduce Motion is on.
public struct PixelPulseDot: View {
    @Environment(\.pixelMotion) private var motion
    public let color: Color
    public var size: CGFloat
    public var isPulsing: Bool

    public init(color: Color, size: CGFloat = 8, isPulsing: Bool) {
        self.color = color
        self.size = size
        self.isPulsing = isPulsing
    }

    public var body: some View {
        let running = isPulsing && motion.allowsContinuousAnimation
        TimelineView(.animation(minimumInterval: PixelMotion.timelineMinimumInterval, paused: !running)) { timeline in
            Canvas { context, canvasSize in
                let t = timeline.date.timeIntervalSinceReferenceDate
                // 1.4 s breathing cycle; static ring when not running.
                let wave = running ? (sin(t * 2 * .pi / 1.4) + 1) / 2 : 0
                let center = CGPoint(x: canvasSize.width / 2, y: canvasSize.height / 2)
                let halo = size / 2 + CGFloat(wave) * size * 0.45
                if running {
                    let haloRect = CGRect(x: center.x - halo, y: center.y - halo, width: halo * 2, height: halo * 2)
                    context.fill(Path(ellipseIn: haloRect), with: .color(color.opacity(0.35 * (1 - wave))))
                }
                let r = size / 2
                context.fill(
                    Path(ellipseIn: CGRect(x: center.x - r, y: center.y - r, width: size, height: size)),
                    with: .color(color)
                )
            }
        }
        .frame(width: size * 2, height: size * 2)
        .accessibilityHidden(true)
    }
}
