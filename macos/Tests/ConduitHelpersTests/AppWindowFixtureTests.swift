import ConduitHelpers
import Foundation
import Testing

/// Checkpoint 4, Task 12: a standalone App Window (Settings) on the V2437 with
/// `force_desktop_mode_on_external_displays=1`, captured before and after
/// `cmd window set-display-windowing-mode -d 202 1`. Each fixture is the scrcpy display line, the
/// `get-display-windowing-mode` reply, then the PC Mode poll output (`PhoneShellCommand.taskSnapshot`).
@Suite struct AppWindowFixtureTests {
    private struct Capture {
        let display: VirtualDisplayInfo
        let mode: TaskWindowingMode
        let settings: PhoneTask
    }

    private func capture(_ name: String) throws -> Capture {
        let lines = try Fixture.text(name).split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
        let display = try #require(VirtualDisplayInfo.parse(line: lines[0]))
        let reply = try #require(DisplayWindowingMode.parse(reply: lines[1]))
        #expect(reply.displayId == display.displayId)
        let snapshot = lines.dropFirst(2).joined(separator: "\n")
        let tasks = PhoneTaskSnapshot.parse(snapshot)
        let settings = try #require(tasks.first { $0.package == "com.android.settings" && $0.displayId == display.displayId })
        return Capture(display: display, mode: reply.mode, settings: settings)
    }

    @Test func appWindowDisplayIsPhoneSized() throws {
        let c = try capture("app-window-freeform.txt")
        #expect(c.display == VirtualDisplayInfo(width: 1080, height: 2408, dpi: 396, displayId: 202))
    }

    /// The bleed: the display defaults to freeform and the app opens as a small window in it.
    @Test func withoutTheFixTheAppIsAFreeformBox() throws {
        let c = try capture("app-window-freeform.txt")
        #expect(c.mode == .freeform)
        #expect(c.settings.windowingMode == .freeform)
        #expect(c.settings.bounds == PixelRect(left: 67, top: 67, right: 1013, bottom: 1131))
    }

    /// `AppWindowController` sends exactly this for the reported display id, then reads it back.
    @Test func fullscreenCommandTargetsTheReportedDisplay() throws {
        let c = try capture("app-window-freeform.txt")
        #expect(try PhoneShellCommand.setDisplayWindowingMode(display: c.display.displayId, .fullscreen)
            == ["cmd", "window", "set-display-windowing-mode", "-d", "202", "1"])
        #expect(try PhoneShellCommand.getDisplayWindowingMode(display: c.display.displayId)
            == ["cmd", "window", "get-display-windowing-mode", "-d", "202"])
    }

    /// After the fix the existing task switches to fullscreen and fills the display edge to edge.
    @Test func withTheFixTheAppFillsTheDisplay() throws {
        let before = try capture("app-window-freeform.txt")
        let after = try capture("app-window-fullscreen.txt")
        #expect(after.mode == .fullscreen)
        #expect(after.settings.taskId == before.settings.taskId)
        #expect(after.settings.windowingMode == .fullscreen)
        #expect(after.settings.bounds == PixelRect(left: 0, top: 0, right: after.display.width, bottom: after.display.height))
        #expect(after.settings.isVisible)
    }

    /// The App Window display never shows up as PC Mode windows.
    @Test func appWindowTasksStayOffOtherDisplays() throws {
        let tasks = PhoneTaskSnapshot.parse(try Fixture.text("app-window-fullscreen.txt")
            .split(separator: "\n", omittingEmptySubsequences: false).dropFirst(2).joined(separator: "\n"))
        #expect(PcModeTasks.windows(in: tasks, display: 176).isEmpty)
    }
}
