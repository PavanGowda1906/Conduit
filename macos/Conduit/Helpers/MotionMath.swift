import Foundation
import QuartzCore

/// One Material 3 Expressive spring token: unit mass, stiffness `k`, and damping ratio `zeta`.
/// The absolute damping coefficient is derived as `c = 2 * zeta * sqrt(k * m)`.
public struct MotionSpringToken: Sendable, Equatable {
    public let name: String
    public let stiffness: Double
    public let dampingRatio: Double
    public let mass: Double

    public init(name: String, stiffness: Double, dampingRatio: Double, mass: Double = 1.0) {
        self.name = name
        self.stiffness = stiffness
        self.dampingRatio = dampingRatio
        self.mass = mass
    }

    /// Absolute damping coefficient `c = 2 * zeta * sqrt(k * m)`.
    public var damping: Double {
        MotionMath.damping(stiffness: stiffness, dampingRatio: dampingRatio, mass: mass)
    }

    /// The same stiffness, critically damped (zeta = 1). Used when Reduce Motion is on.
    public var criticallyDamped: MotionSpringToken {
        MotionSpringToken(name: name + ".critical", stiffness: stiffness, dampingRatio: 1.0, mass: mass)
    }

    /// Time for the oscillation envelope to fall below `epsilon` of the initial displacement.
    public var settlingDuration: Double {
        MotionMath.settlingDuration(stiffness: stiffness, dampingRatio: dampingRatio, mass: mass)
    }
}

/// Material 3 Expressive motion scheme (spatial = movement with overshoot, effects = color/opacity, no overshoot).
public enum MotionTokens {
    public static let fastSpatial = MotionSpringToken(name: "fastSpatial", stiffness: 800, dampingRatio: 0.6)
    public static let defaultSpatial = MotionSpringToken(name: "defaultSpatial", stiffness: 380, dampingRatio: 0.8)
    public static let slowSpatial = MotionSpringToken(name: "slowSpatial", stiffness: 200, dampingRatio: 0.8)

    public static let fastEffects = MotionSpringToken(name: "fastEffects", stiffness: 3800, dampingRatio: 1.0)
    public static let defaultEffects = MotionSpringToken(name: "defaultEffects", stiffness: 1600, dampingRatio: 1.0)
    public static let slowEffects = MotionSpringToken(name: "slowEffects", stiffness: 800, dampingRatio: 1.0)

    public static let all: [MotionSpringToken] = [
        fastSpatial, defaultSpatial, slowSpatial, fastEffects, defaultEffects, slowEffects,
    ]
}

public enum MotionMath {
    /// `TimelineView(.animation(minimumInterval:))` for continuous decorative loops: 1/30 s.
    public static let timelineMinimumInterval: Double = 1.0 / 30.0
    /// Frame rate assumed when a screen reports 0 (unknown) or a nonsensical value.
    public static let fallbackFramesPerSecond = 60
    /// Lower bound requested for UI animations; never above what the display can do.
    public static let preferredMinimumFramesPerSecond = 60

    /// `c = 2 * zeta * sqrt(k * m)`.
    public static func damping(stiffness: Double, dampingRatio: Double, mass: Double = 1.0) -> Double {
        2.0 * dampingRatio * (max(stiffness, 0) * max(mass, 0)).squareRoot()
    }

    /// Envelope settling time to `epsilon` (default 0.1 %), in seconds. Works for any zeta > 0.
    public static func settlingDuration(
        stiffness: Double,
        dampingRatio: Double,
        mass: Double = 1.0,
        epsilon: Double = 0.001
    ) -> Double {
        guard stiffness > 0, mass > 0, dampingRatio > 0 else { return 0 }
        let omega = (stiffness / mass).squareRoot()
        // Critically / over-damped springs decay at roughly omega; under-damped at zeta * omega.
        let decay = dampingRatio >= 1 ? omega : dampingRatio * omega
        return -log(epsilon) / decay
    }

    /// Display refresh rate actually usable for animation. Never hardcodes 60: only falls back
    /// to it when the screen reports nothing.
    public static func sanitizedFramesPerSecond(_ maximumFramesPerSecond: Int) -> Int {
        maximumFramesPerSecond > 0 ? maximumFramesPerSecond : fallbackFramesPerSecond
    }

    /// `CAFrameRateRange(minimum: 60, maximum: maxFPS, preferred: maxFPS)`, with the minimum
    /// clamped so it never exceeds what the display supports (e.g. a 48 Hz panel).
    public static func frameRateRange(forMaximumFramesPerSecond maximumFramesPerSecond: Int) -> CAFrameRateRange {
        let maxFPS = Float(sanitizedFramesPerSecond(maximumFramesPerSecond))
        let minFPS = min(Float(preferredMinimumFramesPerSecond), maxFPS)
        return CAFrameRateRange(minimum: minFPS, maximum: maxFPS, preferred: maxFPS)
    }
}
