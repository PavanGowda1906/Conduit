import AppKit
import ConduitHelpers
import QuartzCore
import SwiftUI

// Motion that never ends is drawn once and moved by Core Animation. A `TimelineView(.animation)` makes SwiftUI lay out the
// whole window at every step (HANDOFF 10.7zb).

// MARK: - Android 16 Squiggly Media Indicator

/// Squiggly media line: it travels while something plays, and goes flat on pause. Nothing moves while the window is hidden;
/// with Reduce Motion the wave stands still.
public struct PixelSquigglyProgress: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.pixelMotion) private var motion
    public let isPlaying: Bool
    /// Handed over as a value: a closure looks the same to SwiftUI while time goes by, and the line would stand still.
    public var progress: ProgressRun?
    /// The unplayed part; the palette's own colour when nil.
    public var trackColor: Color?
    public var playedColor: Color?
    public var isThumbLarge: Bool

    /// Room for the thumb at both ends of a line with progress.
    public static let inset: CGFloat = 7

    public init(isPlaying: Bool, progress: ProgressRun? = nil, trackColor: Color? = nil, playedColor: Color? = nil, isThumbLarge: Bool = false) {
        self.isPlaying = isPlaying
        self.progress = progress
        self.trackColor = trackColor
        self.playedColor = playedColor
        self.isThumbLarge = isThumbLarge
    }

    public var body: some View {
        let played = playedColor ?? palette.primaryContainer
        SquigglyLine(state: SquigglyLineView.State(
            isPlaying: isPlaying,
            moves: motion.allowsContinuousAnimation,
            progress: progress,
            played: NSColor(isPlaying || progress != nil ? played : trackColor ?? palette.outline).cgColor,
            track: NSColor(trackColor ?? palette.outlineVariant.opacity(0.6)).cgColor,
            thumb: NSColor(played).cgColor,
            thumbRadius: isThumbLarge ? Self.inset : 5
        ))
        .frame(height: 18)
    }
}

private struct SquigglyLine: NSViewRepresentable {
    let state: SquigglyLineView.State

    func makeNSView(context: Context) -> SquigglyLineView { SquigglyLineView() }
    func updateNSView(_ view: SquigglyLineView, context: Context) { view.show(state) }
}

private final class SquigglyLineView: NSView {
    struct State: Equatable {
        var isPlaying: Bool
        var moves: Bool
        var progress: ProgressRun?
        var played: CGColor
        var track: CGColor
        var thumb: CGColor
        var thumbRadius: CGFloat
    }

    private static let amplitude: CGFloat = 3.2
    private static let wavelength: CGFloat = 26
    /// Seconds for one wavelength.
    private static let period = 2 * Double.pi / 3.4
    private static let lineWidth: CGFloat = 3.5
    private static let settling = MotionTokens.slowEffects.settlingDuration
    private static let travelKey = "travel"

    /// Shows the wave up to the progress.
    private let shown = CALayer()
    private let wave = CAShapeLayer()
    private let rest = CAShapeLayer()
    private let thumb = CALayer()
    private var state: State?
    private var drawnWidth: CGFloat = -1

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        shown.masksToBounds = true
        shown.anchorPoint = .zero
        wave.anchorPoint = .zero
        for line in [wave, rest] {
            line.fillColor = nil
            line.lineWidth = Self.lineWidth
            line.lineCap = .round
            line.lineJoin = .round
        }
        shown.addSublayer(wave)
        [rest, shown, thumb].forEach { layer?.addSublayer($0) }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    /// The gestures are SwiftUI's.
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        let scale = window?.backingScaleFactor ?? 2
        [shown, wave, rest, thumb].forEach { $0.contentsScale = scale }
    }

    override func layout() {
        super.layout()
        guard let state, bounds.width != drawnWidth else { return }
        apply(state, before: nil)
    }

    func show(_ new: State) {
        guard new != state else { return }
        let before = state
        state = new
        if bounds.width > 0 { apply(new, before: before) }
    }

    private func apply(_ new: State, before: State?) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        wave.strokeColor = new.played
        rest.strokeColor = new.track
        thumb.backgroundColor = new.thumb

        let isNewSize = bounds.width != drawnWidth
        drawnWidth = bounds.width
        if isNewSize || before?.isPlaying != new.isPlaying {
            let path = wavePath(new.isPlaying ? Self.amplitude : 0)
            if !isNewSize, new.moves, let old = wave.presentation()?.path ?? wave.path {
                let change = CABasicAnimation(keyPath: "path")
                change.fromValue = old
                change.duration = Self.settling
                change.timingFunction = CAMediaTimingFunction(name: .easeOut)
                wave.add(change, forKey: "amplitude")
            }
            wave.path = path
        }
        place(new)
        travel(new)
    }

    private func wavePath(_ amplitude: CGFloat) -> CGPath {
        let path = CGMutablePath()
        // One wavelength more on the left: it travels to the right by exactly that.
        for step in 0...Int((bounds.width + 2 * Self.wavelength) / 2) {
            let x = CGFloat(step) * 2 - Self.wavelength
            let point = CGPoint(x: x, y: bounds.midY + sin(x / Self.wavelength * 2 * .pi) * amplitude)
            step == 0 ? path.move(to: point) : path.addLine(to: point)
        }
        return path
    }

    private func place(_ new: State) {
        let inset = new.progress == nil ? 0 : PixelSquigglyProgress.inset
        let length = max(bounds.width - 2 * inset, 0)
        func end(_ progress: Double?) -> CGFloat { inset + length * CGFloat(min(max(progress ?? 1, 0), 1)) }
        let now = Date()
        let from = end(new.progress?.value(at: now))
        // To the end of the track in one go: nothing has to come and move it on.
        let left = new.moves ? new.progress?.secondsLeft(at: now) : nil
        let to = left == nil ? from : end(1)
        /// The layers themselves stay where it is now: should an animation get lost, the line is late and not full.
        func slide(_ layer: CALayer, _ key: String, _ from: CGFloat, _ to: CGFloat) {
            guard let left, from != to else { return layer.removeAnimation(forKey: key) }
            let move = CABasicAnimation(keyPath: key)
            move.fromValue = from
            move.toValue = to
            move.duration = left
            move.fillMode = .forwards
            move.isRemovedOnCompletion = false
            move.preferredFrameRateRange = Self.calm
            layer.add(move, forKey: key)
        }

        wave.position = CGPoint(x: -inset, y: 0)
        shown.position = CGPoint(x: inset, y: 0)
        slide(shown, "bounds.size.width", from - inset, to - inset)
        shown.bounds = CGRect(x: 0, y: 0, width: from - inset, height: bounds.height)

        rest.frame = bounds
        let line = CGMutablePath()
        line.move(to: CGPoint(x: inset, y: bounds.midY))
        line.addLine(to: CGPoint(x: inset + length, y: bounds.midY))
        rest.path = line
        func start(_ x: CGFloat) -> CGFloat { length > 0 ? min((x + 4 - inset) / length, 1) : 1 }
        slide(rest, "strokeStart", start(from), start(to))
        rest.strokeStart = start(from)
        rest.isHidden = new.progress == nil || start(from) >= 1

        thumb.isHidden = new.progress == nil
        thumb.bounds = CGRect(x: 0, y: 0, width: 2 * new.thumbRadius, height: 2 * new.thumbRadius)
        thumb.cornerRadius = new.thumbRadius
        slide(thumb, "position.x", from, to)
        thumb.position = CGPoint(x: from, y: bounds.midY)
    }

    /// Slow enough that more pictures a second would not be seen.
    private static let calm = CAFrameRateRange(minimum: 24, maximum: 30, preferred: 30)

    private func travel(_ new: State) {
        if new.isPlaying, new.moves {
            guard wave.animation(forKey: Self.travelKey) == nil else { return }
            let move = CABasicAnimation(keyPath: "transform.translation.x")
            move.fromValue = 0
            move.toValue = Self.wavelength
            move.duration = Self.period
            move.repeatCount = .infinity
            move.isRemovedOnCompletion = false
            move.preferredFrameRateRange = Self.calm
            wave.add(move, forKey: Self.travelKey)
        } else if !new.moves {
            wave.removeAnimation(forKey: Self.travelKey)
        } else {
            // Paused: it goes flat first, and a flat line looks the same wherever it is.
            DispatchQueue.main.asyncAfter(deadline: .now() + Self.settling) { [weak self] in
                guard let self, self.state?.isPlaying == false else { return }
                self.wave.removeAnimation(forKey: Self.travelKey)
            }
        }
    }
}

// MARK: - Pulsing dot

/// Small status dot that breathes while `isPulsing`, unless the window is hidden or Reduce Motion is on.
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
        PulseDot(color: NSColor(color).cgColor, size: size, isRunning: isPulsing && motion.allowsContinuousAnimation)
            .frame(width: size * 2, height: size * 2)
            .accessibilityHidden(true)
    }
}

private struct PulseDot: NSViewRepresentable {
    let color: CGColor
    let size: CGFloat
    let isRunning: Bool

    func makeNSView(context: Context) -> PulseDotView { PulseDotView() }
    func updateNSView(_ view: PulseDotView, context: Context) { view.show(color, size: size, isRunning: isRunning) }
}

private final class PulseDotView: NSView {
    private let halo = CALayer()
    private let dot = CALayer()
    private var size: CGFloat = 0

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        layer?.addSublayer(halo)
        layer?.addSublayer(dot)
        halo.opacity = 0
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func layout() {
        super.layout()
        place()
    }

    func show(_ color: CGColor, size: CGFloat, isRunning: Bool) {
        self.size = size
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        halo.backgroundColor = color
        dot.backgroundColor = color
        CATransaction.commit()
        place()
        guard isRunning else { return halo.removeAnimation(forKey: "breath") }
        guard halo.animation(forKey: "breath") == nil else { return }
        let grow = CABasicAnimation(keyPath: "transform.scale")
        grow.fromValue = 1
        grow.toValue = 1.9
        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = 0.35
        fade.toValue = 0
        let breath = CAAnimationGroup()
        breath.animations = [grow, fade]
        breath.duration = 0.7
        breath.autoreverses = true
        breath.repeatCount = .infinity
        breath.isRemovedOnCompletion = false
        breath.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
        breath.preferredFrameRateRange = CAFrameRateRange(minimum: 24, maximum: 30, preferred: 30)
        halo.add(breath, forKey: "breath")
    }

    private func place() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for circle in [halo, dot] {
            circle.bounds = CGRect(x: 0, y: 0, width: size, height: size)
            circle.position = CGPoint(x: bounds.midX, y: bounds.midY)
            circle.cornerRadius = size / 2
        }
        CATransaction.commit()
    }
}
