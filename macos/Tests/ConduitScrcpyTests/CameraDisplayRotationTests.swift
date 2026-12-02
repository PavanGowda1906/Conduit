import ConduitScrcpy
import XCTest

final class CameraDisplayRotationTests: XCTestCase {
    func testQuadrantSnapping() {
        XCTAssertEqual(CameraDisplayRotation.quadrant(0), 0)
        XCTAssertEqual(CameraDisplayRotation.quadrant(44), 0)
        XCTAssertEqual(CameraDisplayRotation.quadrant(45), 90)
        XCTAssertEqual(CameraDisplayRotation.quadrant(80), 90)
        XCTAssertEqual(CameraDisplayRotation.quadrant(134), 90)
        XCTAssertEqual(CameraDisplayRotation.quadrant(135), 180)
        XCTAssertEqual(CameraDisplayRotation.quadrant(359), 0)
        XCTAssertEqual(CameraDisplayRotation.quadrant(400), 0)
    }

    func testBackCameraFollowsPhysicalRotation() {
        let cases: [(UInt16, UInt16, Int)] = [
            (0, 0, 0), (0, 90, 1), (0, 180, 2), (0, 270, 3),
            (90, 0, 3), (90, 90, 0), (90, 180, 1), (90, 270, 2),
            (180, 0, 2), (180, 90, 3), (180, 180, 0), (180, 270, 1),
            (270, 0, 1), (270, 90, 2), (270, 180, 3), (270, 270, 0),
        ]
        for (launch, current, expected) in cases {
            XCTAssertEqual(
                CameraDisplayRotation.targetSteps(isFront: false, launchDegrees: launch, currentDegrees: current),
                expected,
                "launch \(launch), current \(current)"
            )
        }
    }

    func testFrontCameraMirrorsRotation() {
        let cases: [(UInt16, UInt16, Int)] = [
            (0, 0, 0), (0, 90, 3), (0, 180, 2), (0, 270, 1),
            (90, 0, 1), (90, 90, 0), (90, 180, 3), (90, 270, 2),
            (180, 0, 2), (180, 90, 1), (180, 180, 0), (180, 270, 3),
            (270, 0, 3), (270, 90, 2), (270, 180, 1), (270, 270, 0),
        ]
        for (launch, current, expected) in cases {
            XCTAssertEqual(
                CameraDisplayRotation.targetSteps(isFront: true, launchDegrees: launch, currentDegrees: current),
                expected,
                "launch \(launch), current \(current)"
            )
        }
    }

    func testOffQuadrantAnglesSnapBeforeComparing() {
        // 80° snaps to 90°, 359° snaps to 0°: one quarter-turn counterclockwise.
        XCTAssertEqual(
            CameraDisplayRotation.targetSteps(isFront: false, launchDegrees: 80, currentDegrees: 359),
            3
        )
    }

    func testDeltaUsesShortestPath() {
        XCTAssertEqual(CameraDisplayRotation.deltaSteps(from: 0, to: 0), 0)
        XCTAssertEqual(CameraDisplayRotation.deltaSteps(from: 0, to: 1), 1)
        XCTAssertEqual(CameraDisplayRotation.deltaSteps(from: 0, to: 2), 2)
        XCTAssertEqual(CameraDisplayRotation.deltaSteps(from: 0, to: 3), -1)
        XCTAssertEqual(CameraDisplayRotation.deltaSteps(from: 3, to: 0), 1)
        XCTAssertEqual(CameraDisplayRotation.deltaSteps(from: 2, to: 0), 2)
        XCTAssertEqual(CameraDisplayRotation.deltaSteps(from: 1, to: 3), 2)
    }
}
