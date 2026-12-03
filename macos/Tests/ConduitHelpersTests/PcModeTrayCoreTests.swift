import ConduitHelpers
import Foundation
import Testing

@Suite struct NotificationUnreadTests {
    @Test func countsNotificationsNotSeenWhileThePopoverWasOpen() {
        var unread = NotificationUnread()
        #expect(unread.update(active: [:], viewing: false) == 0)
        #expect(unread.update(active: ["a": 100, "b": 200], viewing: false) == 2)
        // Opening the popover marks everything on screen as seen.
        #expect(unread.update(active: ["a": 100, "b": 200], viewing: true) == 0)
        #expect(unread.update(active: ["a": 100, "b": 200], viewing: false) == 0)
        #expect(unread.update(active: ["a": 100, "b": 200, "c": 300], viewing: false) == 1)
    }

    @Test func aNewerPostUnderTheSameKeyIsUnreadAgain() {
        var unread = NotificationUnread()
        _ = unread.update(active: ["chat": 100], viewing: true)
        #expect(unread.update(active: ["chat": 100], viewing: false) == 0)
        #expect(unread.update(active: ["chat": 250], viewing: false) == 1)
    }

    @Test func forgetsKeysThatAreGone() {
        var unread = NotificationUnread()
        _ = unread.update(active: ["a": 1, "b": 2], viewing: true)
        #expect(unread.seen.count == 2)
        #expect(unread.update(active: ["b": 2], viewing: false) == 0)
        #expect(unread.seen == ["b": 2])
        // The same key posted again after it was removed counts as new.
        #expect(unread.update(active: ["a": 1, "b": 2], viewing: false) == 1)
        unread.reset()
        #expect(unread.seen.isEmpty)
        #expect(unread.update(active: ["a": 1, "b": 2], viewing: false) == 2)
    }
}

@Suite struct PcModeTrayTextTests {
    @Test func badgeCapsAt99() {
        #expect(PcModeTrayText.badge(0) == nil)
        #expect(PcModeTrayText.badge(-1) == nil)
        #expect(PcModeTrayText.badge(3) == "3")
        #expect(PcModeTrayText.badge(99) == "99")
        #expect(PcModeTrayText.badge(100) == "99+")
    }

    @Test func statusLineLeavesUnknownPartsOut() {
        #expect(PcModeTrayText.statusLine(route: "USB", refreshRate: 60, batteryPercent: 82) == "USB · 60 Hz · 82%")
        #expect(PcModeTrayText.statusLine(route: "Wi-Fi", refreshRate: 60, batteryPercent: nil) == "Wi-Fi · 60 Hz")
        #expect(PcModeTrayText.statusLine(route: nil, refreshRate: nil, batteryPercent: 7) == "7%")
        #expect(PcModeTrayText.statusLine(route: "", refreshRate: 0, batteryPercent: 101) == "")
    }

    @Test func displayLine() {
        #expect(PcModeTrayText.displayLine(id: 42, width: 2928, height: 1744) == "Display #42 · 2928 × 1744")
    }

    @Test func batteryIcons() {
        #expect(PcModeTrayText.batteryIconName(percent: 82, charging: false) == "battery_5_bar")
        #expect(PcModeTrayText.batteryIconName(percent: 82, charging: true) == "battery_charging_full")
        #expect(PcModeTrayText.batteryIconName(percent: 100, charging: false) == "battery_full")
        #expect(PcModeTrayText.batteryIconName(percent: 95, charging: false) == "battery_full")
        #expect(PcModeTrayText.batteryIconName(percent: 94, charging: false) == "battery_6_bar")
        #expect(PcModeTrayText.batteryIconName(percent: 50, charging: false) == "battery_3_bar")
        #expect(PcModeTrayText.batteryIconName(percent: 6, charging: false) == "battery_0_bar")
        #expect(PcModeTrayText.batteryIconName(percent: 5, charging: false) == "battery_alert")
        #expect(PcModeTrayText.batteryIconName(percent: -3, charging: false) == "battery_alert")
        // Every name the tray can show must be in the bundled glyph table.
        let names = Set((0...100).map { PcModeTrayText.batteryIconName(percent: $0, charging: false) })
        #expect(names == ["battery_alert", "battery_0_bar", "battery_1_bar", "battery_2_bar", "battery_3_bar",
                          "battery_4_bar", "battery_5_bar", "battery_6_bar", "battery_full"])
    }

    @Test func volumeBar() {
        let v = MediaVolume(level: 7, min: 0, max: 15)
        #expect(abs(PcModeTrayText.volumeFraction(v) - 7.0 / 15.0) < 1e-9)
        #expect(PcModeTrayText.volumeLabel(v) == "7/15")
        #expect(PcModeTrayText.volumeFraction(MediaVolume(level: 0, min: 0, max: 0)) == 0)
        #expect(PcModeTrayText.volumeFraction(MediaVolume(level: 15, min: 0, max: 15)) == 1)
        #expect(PcModeTrayText.volumeFraction(MediaVolume(level: 3, min: 1, max: 5)) == 0.5)
    }

    @Test func steppingStaysInRange() {
        let v = MediaVolume(level: 7, min: 0, max: 15)
        #expect(PcModeTrayText.stepped(v, up: true) == MediaVolume(level: 8, min: 0, max: 15))
        #expect(PcModeTrayText.stepped(v, up: false) == MediaVolume(level: 6, min: 0, max: 15))
        #expect(PcModeTrayText.stepped(MediaVolume(level: 15, min: 0, max: 15), up: true).level == 15)
        #expect(PcModeTrayText.stepped(MediaVolume(level: 0, min: 0, max: 15), up: false).level == 0)
    }
}
