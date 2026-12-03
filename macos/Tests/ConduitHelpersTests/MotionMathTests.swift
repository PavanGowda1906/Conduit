import QuartzCore
import XCTest
@testable import ConduitHelpers

final class MotionMathTests: XCTestCase {
    /// `c = 2 * zeta * sqrt(k)` for every Material 3 Expressive token, against the spec values.
    func testSpringDampingMatchesMaterialTokens() {
        let expected: [(MotionSpringToken, stiffness: Double, zeta: Double, damping: Double)] = [
            (MotionTokens.fastSpatial, 800, 0.6, 33.9),
            (MotionTokens.defaultSpatial, 380, 0.8, 31.2),
            (MotionTokens.slowSpatial, 200, 0.8, 22.6),
            (MotionTokens.fastEffects, 3800, 1.0, 123.3),
            (MotionTokens.defaultEffects, 1600, 1.0, 80.0),
            (MotionTokens.slowEffects, 800, 1.0, 56.6),
        ]
        for (token, k, zeta, c) in expected {
            XCTAssertEqual(token.mass, 1.0, token.name)
            XCTAssertEqual(token.stiffness, k, token.name)
            XCTAssertEqual(token.dampingRatio, zeta, token.name)
            XCTAssertEqual(token.damping, 2 * zeta * k.squareRoot(), accuracy: 1e-9, token.name)
            XCTAssertEqual(token.damping, c, accuracy: 0.05, token.name)
        }
        XCTAssertEqual(MotionTokens.all.count, 6)
    }

    func testDampingFormulaAndCriticalVariant() {
        XCTAssertEqual(MotionMath.damping(stiffness: 100, dampingRatio: 1), 20, accuracy: 1e-12)
        XCTAssertEqual(MotionMath.damping(stiffness: 400, dampingRatio: 0.5, mass: 4), 40, accuracy: 1e-12)
        XCTAssertEqual(MotionMath.damping(stiffness: -5, dampingRatio: 1), 0)

        // Reduce Motion downgrade: same stiffness, zeta = 1 (no overshoot).
        let critical = MotionTokens.fastSpatial.criticallyDamped
        XCTAssertEqual(critical.stiffness, 800)
        XCTAssertEqual(critical.dampingRatio, 1.0)
        XCTAssertEqual(critical.damping, 2 * 800.0.squareRoot(), accuracy: 1e-9)
    }

    func testSettlingDurationIsFiniteAndOrdered() {
        for token in MotionTokens.all {
            XCTAssertGreaterThan(token.settlingDuration, 0, token.name)
            XCTAssertLessThan(token.settlingDuration, 2, token.name)
        }
        // Faster tokens settle sooner within each family.
        XCTAssertLessThan(MotionTokens.fastEffects.settlingDuration, MotionTokens.defaultEffects.settlingDuration)
        XCTAssertLessThan(MotionTokens.defaultEffects.settlingDuration, MotionTokens.slowEffects.settlingDuration)
        XCTAssertLessThan(MotionTokens.defaultSpatial.settlingDuration, MotionTokens.slowSpatial.settlingDuration)
        XCTAssertEqual(MotionMath.settlingDuration(stiffness: 0, dampingRatio: 1), 0)
    }

    /// `CAFrameRateRange(minimum: 60, maximum: maxFPS, preferred: maxFPS)` across real displays.
    func testFrameRateRangeTracksDisplayRefreshRate() {
        for hz in [60, 120, 144, 240] {
            let range = MotionMath.frameRateRange(forMaximumFramesPerSecond: hz)
            XCTAssertEqual(range.minimum, 60, "\(hz) Hz")
            XCTAssertEqual(range.maximum, Float(hz), "\(hz) Hz")
            XCTAssertEqual(range.preferred, Float(hz), "\(hz) Hz")
            XCTAssertLessThanOrEqual(range.minimum, range.maximum, "\(hz) Hz")
        }
    }

    func testFrameRateRangeClampsLowAndUnknownDisplays() {
        // A 48 Hz panel: minimum never exceeds what the display can do.
        let low = MotionMath.frameRateRange(forMaximumFramesPerSecond: 48)
        XCTAssertEqual(low.minimum, 48)
        XCTAssertEqual(low.maximum, 48)
        XCTAssertEqual(low.preferred, 48)

        // Unknown (0) or invalid values fall back instead of producing an empty range.
        for bogus in [0, -1] {
            let range = MotionMath.frameRateRange(forMaximumFramesPerSecond: bogus)
            XCTAssertEqual(range.minimum, 60)
            XCTAssertEqual(range.maximum, 60)
            XCTAssertEqual(range.preferred, 60)
        }
        XCTAssertEqual(MotionMath.sanitizedFramesPerSecond(165), 165)
    }
}
