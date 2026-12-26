import Testing
@testable import ConduitHelpers

/// A phone that does not let adb create mouse, keyboard or controller devices ends scrcpy's session.
@Suite struct GameModeNoticeTests {
    /// The first line of the server's stack trace (`UhidManager.open`).
    @Test func theRefusalIsToldFromOtherErrors() {
        #expect(ScrcpyNotice.parse(line: "java.io.IOException: android.system.ErrnoException: open failed: EACCES (Permission denied)")
            == .devicesRefused)
        #expect(ScrcpyNotice.parse(line: "java.io.IOException: android.system.ErrnoException: open failed: ENOENT (No such file or directory)")
            == .devicesRefused)
        for line in ["[server] ERROR: Controller error",
                     // The link went away.
                     "java.io.IOException: android.system.ErrnoException: write failed: EPIPE (Broken pipe)",
                     "java.io.FileNotFoundException: /x: open failed: EACCES (Permission denied)",
                     "Caused by: android.system.ErrnoException: open failed: EACCES (Permission denied)"] {
            #expect(ScrcpyNotice.parse(line: line) == nil, "\(line)")
        }
    }
}
