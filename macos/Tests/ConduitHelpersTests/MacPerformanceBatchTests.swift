import AppKit
import CryptoKit
import Foundation
import Testing
@testable import ConduitHelpers

// HANDOFF Tasks 11-13 and senior review R-05, R-30, R-31, R-32, R-34, R-36, R-39, R-41, R-42,
// R-43, R-44, R-45. Pure pieces only: no Keychain, no adb, no network.

// MARK: - R-42 latest load wins

@Suite struct LatestRequestTests {
    @Test func aReplacedLoadsFailureIsStale() {
        var loads = LatestRequest()
        let first = loads.begin()
        let second = loads.begin()
        // The first load's error arrives after the second started (and cleared the error).
        #expect(!loads.isCurrent(first))
        #expect(loads.isCurrent(second))
    }

    @Test func invalidateMakesEveryLoadStale() {
        var loads = LatestRequest()
        let token = loads.begin()
        loads.invalidate()
        #expect(!loads.isCurrent(token))
    }
}

// MARK: - R-41 keep the last good answer

@Suite struct LastKnownTests {
    @Test func aFailedRefreshKeepsTheLastGoodValue() {
        var perms = LastKnown<String>()
        perms.succeeded("notification access: not granted")
        perms.failed("Phone did not answer")
        #expect(perms.value == "notification access: not granted")
        #expect(perms.error == "Phone did not answer")
        perms.succeeded("granted")
        #expect(perms.value == "granted")
        #expect(perms.error == nil)
    }

    @Test func aFailureWithNothingKnownStaysEmpty() {
        var perms = LastKnown<Int>()
        perms.failed("Phone not connected")
        #expect(perms.value == nil)
        #expect(perms.error != nil)
        perms.reset()
        #expect(perms == LastKnown<Int>())
    }
}

// MARK: - R-32 one cancellable serial queue

@MainActor
@Suite struct SerialTaskQueueTests {
    @Test func jobsRunInEnqueueOrder() async {
        let queue = SerialTaskQueue()
        var order: [Int] = []
        for i in 0..<5 {
            queue.enqueue {
                await Task.yield()
                order.append(i)
            }
        }
        await queue.waitUntilIdle()
        #expect(order == [0, 1, 2, 3, 4])
    }

    @Test func cancelAllDropsQueuedJobsAndReportsThem() async {
        let queue = SerialTaskQueue()
        var ran: [Int] = []
        var dropped: [Int] = []
        var firstSawCancel = false
        queue.enqueue({
            try? await Task.sleep(for: .milliseconds(50))
            firstSawCancel = Task.isCancelled
            ran.append(0)
        }, onDrop: { dropped.append(0) })
        // Let the first job start (it is now the running one, not a queued one).
        try? await Task.sleep(for: .milliseconds(10))
        for i in 1...3 {
            queue.enqueue({ ran.append(i) }, onDrop: { dropped.append(i) })
        }
        #expect(queue.queuedCount == 3)
        queue.cancelAll()
        // Every queued completion settles at once, in order, so no busy flag sticks.
        #expect(dropped == [1, 2, 3])
        try? await Task.sleep(for: .milliseconds(120))
        #expect(firstSawCancel)
        #expect(ran == [0])
    }

    @Test func aCancelledQueueRefusesNewWork() {
        let queue = SerialTaskQueue()
        queue.cancelAll()
        var dropped = false
        var ran = false
        queue.enqueue({ ran = true }, onDrop: { dropped = true })
        #expect(dropped)
        #expect(!ran)
        #expect(queue.isCancelled)
    }
}

// MARK: - R-36 launch deadline

@Suite struct LaunchDeadlineTests {
    @Test func firesOnlyForTheLaunchStillWaiting() {
        #expect(LaunchDeadline.hasExpired(stillLaunching: true, launchToken: 3, currentToken: 3))
        // The display line arrived (phase moved on) or a newer launch replaced it.
        #expect(!LaunchDeadline.hasExpired(stillLaunching: false, launchToken: 3, currentToken: 3))
        #expect(!LaunchDeadline.hasExpired(stillLaunching: true, launchToken: 3, currentToken: 4))
        #expect(LaunchDeadline.pcModeDisplay == .seconds(15))
    }
}

// MARK: - R-31 restore outcome

@Suite struct SettingsRestoreOutcomeTests {
    @Test func outcomesFromWhatTheRestoreSaw() {
        #expect(SettingsRestoreOutcome.make(phoneReached: false, displayStillOff: false, settingsLeft: 0) == .unreachable)
        #expect(SettingsRestoreOutcome.make(phoneReached: true, displayStillOff: false, settingsLeft: 0) == .clean)
        #expect(SettingsRestoreOutcome.make(phoneReached: true, displayStillOff: true, settingsLeft: 0)
            == .partial(displayStillOff: true, settingsLeft: 0))
        #expect(SettingsRestoreOutcome.make(phoneReached: true, displayStillOff: false, settingsLeft: 2)
            == .partial(displayStillOff: false, settingsLeft: 2))
    }

    @Test func onlyACleanRestoreIsSilent() {
        #expect(SettingsRestoreOutcome.clean.message == nil)
        #expect(SettingsRestoreOutcome.clean.isClean)
        let unplugged = SettingsRestoreOutcome.unreachable.message ?? ""
        #expect(unplugged.contains("Reconnect"))
        let partial = SettingsRestoreOutcome.partial(displayStillOff: true, settingsLeft: 1).message ?? ""
        #expect(partial.contains("screen may still be off"))
        #expect(partial.contains("1 setting was not put back"))
    }
}

// MARK: - R-30 checked task snapshot

@Suite struct CheckedTaskSnapshotTests {
    @Test func aGoodSnapshotParsesLikeBefore() throws {
        let text = try Fixture.text("pc-mode-snapshot.txt")
        #expect(try PhoneTaskSnapshot.parseChecked(text) == PhoneTaskSnapshot.parse(text))
    }

    @Test func anEmptyStackListHalfIsAFailedPollNotNoWindows() throws {
        let text = try Fixture.text("pc-mode-snapshot.txt")
        let marker = try #require(text.range(of: PhoneTaskSnapshot.marker))
        let secondHalfOnly = String(text[marker.lowerBound...])
        // The old parser said "no windows", which emptied the taskbar and started a repair.
        #expect(PhoneTaskSnapshot.parse(secondHalfOnly).isEmpty)
        #expect(throws: PhoneTaskSnapshot.ParseError.noRootTasks) { try PhoneTaskSnapshot.parseChecked(secondHalfOnly) }
    }

    @Test func aMissingMarkerIsAFailedPoll() throws {
        let stackOnly = try Fixture.text("stack-list-1.txt")
        #expect(throws: PhoneTaskSnapshot.ParseError.markerMissing) { try PhoneTaskSnapshot.parseChecked(stackOnly) }
    }

    @Test func rootTasksAreCounted() throws {
        #expect(PhoneTaskParser.rootTaskCount(stackList: try Fixture.text("stack-list-1.txt")) > 0)
        #expect(PhoneTaskParser.rootTaskCount(stackList: "RootTask id=x displayId=3\n") == 0)
        #expect(PhoneTaskParser.rootTaskCount(stackList: "") == 0)
    }
}

// MARK: - R-34 hotspot guard independent of the tunnel route

@Suite struct PhoneHotspotGuardTests {
    @Test func theGatewayAmongThePhonesAddressesMeansHotspotEvenOverUsb() {
        // Tunnel on USB (no Wi-Fi route host), the Mac's Wi-Fi gateway is the phone's ap0.
        #expect(LanEndpointHelpers.macIsOnPhoneHotspot(wifiGateway: "192.168.43.1",
                                                       phoneHosts: ["192.168.43.1", "192.168.1.23"],
                                                       routeHost: nil, lastKnownHost: nil))
        // Shared Wi-Fi: the gateway is the router, not the phone.
        #expect(!LanEndpointHelpers.macIsOnPhoneHotspot(wifiGateway: "192.168.1.1", phoneHosts: ["192.168.1.23"],
                                                        routeHost: "192.168.1.23", lastKnownHost: "192.168.1.23"))
    }

    @Test func fallsBackToTheRouteAndLastHostWithoutSysLan() {
        #expect(LanEndpointHelpers.macIsOnPhoneHotspot(wifiGateway: "192.168.43.1", phoneHosts: [],
                                                       routeHost: "192.168.43.1", lastKnownHost: nil))
        #expect(LanEndpointHelpers.macIsOnPhoneHotspot(wifiGateway: "192.168.43.1", phoneHosts: [],
                                                       routeHost: nil, lastKnownHost: "192.168.43.1"))
        #expect(!LanEndpointHelpers.macIsOnPhoneHotspot(wifiGateway: nil, phoneHosts: ["192.168.50.1"],
                                                        routeHost: nil, lastKnownHost: nil))
    }

    @Test func confirmationOverUsbOnTheHotspot() {
        // R-34: USB tunnel, Mac on the hotspot: Wi-Fi either way and airplane on must ask.
        #expect(PhoneSystemToggle.wifi.needsLinkConfirmation(turningOn: true, phoneHotspot: true, wirelessSession: false))
        #expect(PhoneSystemToggle.wifi.needsLinkConfirmation(turningOn: false, phoneHotspot: true, wirelessSession: false))
        #expect(PhoneSystemToggle.airplane.needsLinkConfirmation(turningOn: true, phoneHotspot: true, wirelessSession: false))
        // USB tunnel on a router network: nothing to protect.
        #expect(!PhoneSystemToggle.wifi.needsLinkConfirmation(turningOn: false, phoneHotspot: false, wirelessSession: false))
        // Wireless session on a router: Wi-Fi off still asks, Bluetooth never does.
        #expect(PhoneSystemToggle.wifi.needsLinkConfirmation(turningOn: false, phoneHotspot: false, wirelessSession: true))
        #expect(!PhoneSystemToggle.bluetooth.needsLinkConfirmation(turningOn: false, phoneHotspot: true, wirelessSession: true))
    }
}

// MARK: - R-45 / Task 12 clipboard

@Suite struct ClipboardSyncTests {
    @Test func thePollerRunsOnlyWhileItCanSend() {
        #expect(ClipboardSync.pollerShouldRun(autoSyncEnabled: true, connected: true))
        #expect(!ClipboardSync.pollerShouldRun(autoSyncEnabled: true, connected: false))
        #expect(!ClipboardSync.pollerShouldRun(autoSyncEnabled: false, connected: true))
    }

    @Test func textAndPngAreHashedAsIs() throws {
        let text = try #require(ClipboardSync.encode(.text("hello")))
        #expect(text.payload == .text("hello"))
        #expect(text.digest == SHA256.hash(data: Data("hello".utf8)))
        let png = Data([0x89, 0x50, 0x4E, 0x47])
        let image = try #require(ClipboardSync.encode(.png(png)))
        #expect(image.payload == .image(mime: "image/png", data: png))
    }

    @Test func tiffIsConvertedToPng() throws {
        let rep = try #require(NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 4, pixelsHigh: 4, bitsPerSample: 8,
                                                samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                                colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0))
        let tiff = try #require(rep.tiffRepresentation)
        let encoded = try #require(ClipboardSync.encode(.tiff(tiff)))
        guard case .image(let mime, let data) = encoded.payload else {
            Issue.record("not an image")
            return
        }
        #expect(mime == "image/png")
        #expect(Array(data.prefix(4)) == [0x89, 0x50, 0x4E, 0x47])
        #expect(ClipboardSync.encode(.tiff(Data([1, 2, 3]))) == nil)
    }

    @Test func aChangedPasteboardOrADuplicateIsNotSent() {
        let digest = SHA256.hash(data: Data("a".utf8))
        #expect(ClipboardSync.shouldSend(readAtChangeCount: 5, changeCountNow: 5, connected: true, digest: digest, last: nil))
        // The user copied again while the encode ran.
        #expect(!ClipboardSync.shouldSend(readAtChangeCount: 5, changeCountNow: 6, connected: true, digest: digest, last: nil))
        #expect(!ClipboardSync.shouldSend(readAtChangeCount: 5, changeCountNow: 5, connected: false, digest: digest, last: nil))
        let again = ClipboardSync.shouldSend(readAtChangeCount: 5, changeCountNow: 5, connected: true, digest: digest, last: .init(digest: digest))
        #expect(!again)
    }

    /// The phone's clipboard may have changed since without a word: the same text copied again must go over again.
    @Test func theSameTextGoesOverAgainLater() {
        let digest = SHA256.hash(data: Data("a".utf8)), other = SHA256.hash(data: Data("b".utf8))
        let sent = ContinuousClock.now
        func sends(_ digest: SHA256.Digest, after seconds: Double) -> Bool {
            ClipboardSync.shouldSend(readAtChangeCount: 5, changeCountNow: 5, connected: true, digest: digest,
                                     last: .init(digest: SHA256.hash(data: Data("a".utf8)), at: sent), now: sent + .seconds(seconds))
        }
        #expect(!sends(digest, after: 0.5) && !sends(digest, after: 4.9), "a clipboard manager writes a copy again")
        #expect(sends(digest, after: 5) && sends(digest, after: 600))
        #expect(sends(other, after: 0.5))
    }
}

// MARK: - Task 13 session key cache

@Suite struct SessionKeyCacheTests {
    private struct Secret: Sendable, Equatable { var key: Data }

    private static func makeCache() -> SessionKeyCache<Secret> {
        SessionKeyCache<Secret>(wipe: { $0.key.resetBytes(in: 0..<$0.key.count) })
    }

    @Test func theStoreIsReadOnce() {
        let cache = Self.makeCache()
        var reads = 0
        for _ in 0..<5 {
            let v = cache.value { reads += 1; return Secret(key: Data(repeating: 7, count: 32)) }
            #expect(v?.key.count == 32)
        }
        #expect(reads == 1)
        #expect(cache.loads == 1)
        #expect(cache.cached != nil)
    }

    @Test func notPairedIsCachedButAnErrorIsNot() throws {
        let cache = Self.makeCache()
        struct Boom: Error {}
        #expect(throws: Boom.self) { try cache.value { throw Boom() } }
        #expect(!cache.isKnown)
        #expect(cache.value { nil } == nil)
        #expect(cache.isKnown)
        var asked = false
        #expect(cache.value { asked = true; return Secret(key: Data([1])) } == nil)
        #expect(!asked)
    }

    @Test func storeReplacesAndClearWipes() {
        var wiped: [Data] = []
        let cache = SessionKeyCache<Secret>(wipe: { s in
            s.key.resetBytes(in: 0..<s.key.count)
            wiped.append(s.key)
        })
        _ = cache.value { Secret(key: Data(repeating: 0xAA, count: 16)) }
        cache.store(Secret(key: Data(repeating: 0xBB, count: 16)))
        #expect(cache.cached?.key == Data(repeating: 0xBB, count: 16))
        cache.clear()
        #expect(cache.cached == nil)
        #expect(cache.isKnown)
        // Both the replaced key and the unpaired key were overwritten with zeros.
        #expect(wiped == [Data(count: 16), Data(count: 16)])
        var asked = false
        _ = cache.value { asked = true; return nil }
        #expect(!asked, "an unpaired Mac does not read the Keychain again")
    }

    /// Legacy migration saves from inside the load: no deadlock, and the stored value wins.
    @Test func aLoaderThatStoresDoesNotDeadlock() {
        let cache = Self.makeCache()
        let v = cache.value {
            cache.store(Secret(key: Data([9])))
            return Secret(key: Data([9]))
        }
        #expect(v?.key == Data([9]))
        #expect(cache.cached?.key == Data([9]))
        // `cached` is readable while a load is in flight (it never waits on the Keychain).
        let other = Self.makeCache()
        _ = other.value {
            #expect(other.cached == nil)
            return nil
        }
    }

    @Test func invalidateAsksAgain() {
        let cache = Self.makeCache()
        _ = cache.value { Secret(key: Data([1])) }
        cache.invalidate()
        _ = cache.value { Secret(key: Data([2])) }
        #expect(cache.loads == 2)
        #expect(cache.cached?.key == Data([2]))
    }
}

// MARK: - Task 12 / R-43 caches

@Suite struct ViewCacheTests {
    @Test func memoizedRecomputesOnlyOnANewKey() {
        let cache = Memoized<Int, [Int]>()
        var calls = 0
        let a = cache.value(for: 1) { calls += 1; return [3, 1, 2].sorted() }
        let b = cache.value(for: 1) { calls += 1; return [] }
        #expect(a == [1, 2, 3])
        #expect(b == [1, 2, 3])
        _ = cache.value(for: 2) { calls += 1; return [] }
        #expect(calls == 2)
        #expect(cache.computeCount == 2)
        cache.invalidate()
        _ = cache.value(for: 2) { calls += 1; return [] }
        #expect(calls == 3)
    }

    @Test func searchDebounceAndMatching() {
        #expect(SearchDebounce.delay(for: "") == .zero)
        #expect(SearchDebounce.delay(for: "sp") == SearchDebounce.interval)
        let terms = SearchDebounce.terms("  Spot  mus ")
        #expect(terms == ["spot", "mus"])
        #expect(SearchDebounce.matches(terms: terms, fields: ["Spotify", "com.spotify.music"]))
        #expect(!SearchDebounce.matches(terms: ["camera"], fields: ["Spotify", "com.spotify.music"]))
        #expect(SearchDebounce.matches(terms: [], fields: ["anything"]))
        #expect(SearchDebounce.matches(terms: SearchDebounce.terms("cafe"), fields: ["Café"]))
    }

    @Test func loadStampSkipsARevisitInTheSameSession() {
        var stamp = LoadStamp<SessionPathKey>()
        let key = SessionPathKey(generation: 1, path: "/DCIM")
        #expect(stamp.isStale(for: key))
        stamp.markLoaded(key)
        #expect(!stamp.isStale(for: key))
        // Another folder, or the next session, loads again.
        #expect(stamp.isStale(for: SessionPathKey(generation: 1, path: "/Download")))
        #expect(stamp.isStale(for: SessionPathKey(generation: 2, path: "/DCIM")))
        stamp.invalidate()
        #expect(stamp.isStale(for: key))
    }

    @Test func timelinesRedrawAtMostThirtyTimesASecond() {
        #expect(abs(MotionMath.timelineMinimumInterval - 1.0 / 30.0) < 1e-12)
    }
}

// MARK: - Task 11 / R-44 / R-05 change routing

@Suite struct ChangeRoutingTests {
    @Test func batteryLevelsAndMediaStayInTheirOwnModels() {
        #expect(!TelemetryRouting.needsAppWideChange(.battery, batteryPresenceChanged: false))
        #expect(TelemetryRouting.needsAppWideChange(.battery, batteryPresenceChanged: true))
        #expect(!TelemetryRouting.needsAppWideChange(.media, batteryPresenceChanged: false))
        #expect(!TelemetryRouting.needsAppWideChange(.player, batteryPresenceChanged: false))
        for kind in [TelemetryRouting.Kind.snapshot, .call, .ring, .theme, .offline] {
            #expect(TelemetryRouting.needsAppWideChange(kind, batteryPresenceChanged: false))
        }
    }

    @Test func statusMenuIsRebuiltOnlyWhileOpen() {
        #expect(StatusMenuPolicy.rebuildOnStoreChange(menuOpen: true))
        #expect(!StatusMenuPolicy.rebuildOnStoreChange(menuOpen: false))
        #expect(StatusMenuPolicy.title(connected: true) == "Conduit ●")
        #expect(StatusMenuPolicy.title(connected: false) == "Conduit")
        #expect(StatusMenuPolicy.imageName(connected: true) == "MenuBarConnected")
        #expect(StatusMenuPolicy.imageName(connected: false) == "MenuBarDisconnected")
    }

    @Test func computedOnceUntilInvalidated() {
        let names = ComputedOnce<Set<String>> { ["en0"] }
        #expect(names.value == ["en0"])
        #expect(names.value == ["en0"])
        #expect(names.computeCount == 1)
        names.invalidate()
        _ = names.value
        #expect(names.computeCount == 2)
    }
}

// MARK: - R-39 toast lifetime

@Suite struct ToastLifetimeTests {
    @Test func dismissNotifiesOncePerShow() {
        var life = ToastLifetime()
        let first = life.dismiss()
        let second = life.dismiss()
        #expect(first)
        #expect(!second)
        life.shown()
        let afterShow = life.dismiss()
        #expect(afterShow)
    }

    @Test func timerHoldsWhileHoveredOrBusy() {
        #expect(ToastLifetime.timerMayRun(hovering: false, held: false))
        #expect(!ToastLifetime.timerMayRun(hovering: true, held: false))
        #expect(!ToastLifetime.timerMayRun(hovering: false, held: true))
    }
}

// MARK: - A2 workspace navigation outlives the view

@Suite struct WorkspaceNavigationTests {
    private enum Section: Equatable, Sendable { case home, files, apps, settings }

    @Test func aReopenStartsOnTheLastSectionAndTakesAPendingOne() {
        var nav = WorkspaceNavigation<Section>(initial: .home)
        nav.didShow(.apps)
        // Window closed; ⌘2 asks for Files before the new view exists.
        nav.request(.files)
        #expect(nav.currentSection == .apps)
        let pending = nav.takePendingSection()
        let again = nav.takePendingSection()
        #expect(pending == .files)
        #expect(again == nil)
        nav.didShow(.files)
        #expect(nav.currentSection == .files)
    }

    @Test func focusSearchIsKeptUntilTheRightFieldTakesIt() {
        var nav = WorkspaceNavigation<Section>(initial: .apps)
        #expect(nav.pendingFocusSearch == nil)
        nav.requestFocusSearch(in: .settings)
        #expect(nav.pendingFocusSearch == .settings)
        // Both windows may be open: the Workspace's field must not take Settings' request.
        let wrong = nav.takeFocusSearch(in: .workspace)
        let taken = nav.takeFocusSearch(in: .settings)
        let twice = nav.takeFocusSearch(in: .settings)
        #expect(!wrong)
        #expect(taken)
        #expect(!twice)
    }
}
