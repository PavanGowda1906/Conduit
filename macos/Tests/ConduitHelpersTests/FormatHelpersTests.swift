import XCTest
@testable import ConduitHelpers

final class FormatHelpersTests: XCTestCase {
    func testFormatBytes() {
        XCTAssertEqual(FormatHelpers.formatBytes(0), "0 B")
        XCTAssertEqual(FormatHelpers.formatBytes(512), "512 B")
        XCTAssertEqual(FormatHelpers.formatBytes(1024), "1.0 KB")
        XCTAssertEqual(FormatHelpers.formatBytes(1536), "1.5 KB")
        XCTAssertEqual(FormatHelpers.formatBytes(102_400), "100 KB")
        XCTAssertEqual(FormatHelpers.formatBytes(1_048_576), "1.0 MB")
        XCTAssertEqual(FormatHelpers.formatBytes(5_242_880), "5.0 MB")
        XCTAssertEqual(FormatHelpers.formatBytes(1_073_741_824), "1.0 GB")
        XCTAssertEqual(FormatHelpers.formatBytes(128 * 1_073_741_824), "128 GB")
        XCTAssertEqual(FormatHelpers.formatBytes(2_199_023_255_552), "2.0 TB")
    }

    func testBreadcrumbs() {
        let root = FormatHelpers.breadcrumbs(for: "/")
        XCTAssertEqual(root.count, 1)
        XCTAssertEqual(root[0].label, "Phone")
        XCTAssertEqual(root[0].path, "/")

        let empty = FormatHelpers.breadcrumbs(for: "")
        XCTAssertEqual(empty.count, 1)
        XCTAssertEqual(empty[0].path, "/")

        let nested = FormatHelpers.breadcrumbs(for: "/DCIM/Camera/2026")
        XCTAssertEqual(nested.map(\.label), ["Phone", "DCIM", "Camera", "2026"])
        XCTAssertEqual(nested.map(\.path), ["/", "/DCIM", "/DCIM/Camera", "/DCIM/Camera/2026"])
    }

    func testParentPath() {
        XCTAssertEqual(FormatHelpers.parentPath(of: "/"), "/")
        XCTAssertEqual(FormatHelpers.parentPath(of: ""), "/")
        XCTAssertEqual(FormatHelpers.parentPath(of: "/DCIM"), "/")
        XCTAssertEqual(FormatHelpers.parentPath(of: "/DCIM/Camera"), "/DCIM")
        XCTAssertEqual(FormatHelpers.parentPath(of: "/DCIM/Camera/"), "/DCIM")
    }

    func testIsProtectedRoot() {
        XCTAssertTrue(FormatHelpers.isProtectedRoot("/"))
        XCTAssertTrue(FormatHelpers.isProtectedRoot(""))
        XCTAssertTrue(FormatHelpers.isProtectedRoot("/sdcard"))
        XCTAssertTrue(FormatHelpers.isProtectedRoot("/sdcard/"))
        XCTAssertTrue(FormatHelpers.isProtectedRoot("/storage"))
        XCTAssertTrue(FormatHelpers.isProtectedRoot("/storage/emulated/0"))
        XCTAssertFalse(FormatHelpers.isProtectedRoot("/DCIM"))
        XCTAssertFalse(FormatHelpers.isProtectedRoot("/sdcard/Download"))
    }

    func testFormatTemperature() {
        XCTAssertEqual(FormatHelpers.formatTemperature(345), "34.5°C")
        XCTAssertEqual(FormatHelpers.formatTemperature(0), "0.0°C")
        XCTAssertEqual(FormatHelpers.formatTemperature(-55), "-5.5°C")
    }

    func testStorageProgress() {
        XCTAssertEqual(FormatHelpers.storageProgress(used: 0, total: 0), 0)
        XCTAssertEqual(FormatHelpers.storageProgress(used: 50, total: 100), 0.5, accuracy: 0.0001)
        XCTAssertEqual(FormatHelpers.storageProgress(used: 150, total: 100), 1.0, accuracy: 0.0001)
    }
}
