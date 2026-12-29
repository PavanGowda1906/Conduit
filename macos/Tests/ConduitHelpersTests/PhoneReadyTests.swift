import Testing
@testable import ConduitHelpers

/// The card after a pairing. `phone_ready.rs` has the same tests.
@Suite struct PhoneReadyTests {
    private func all(sdk: Int, xiaomi: Bool = false, except: Set<PhoneSetup.Grant> = []) -> [PhoneSetup.Grant: Bool] {
        Dictionary(uniqueKeysWithValues: PhoneSetup.needed(sdk: sdk, xiaomi: xiaomi).map { ($0, !except.contains($0)) })
    }

    private func mark(_ card: PhoneReady, _ title: String) -> PhoneReady.Mark? { card.lines.first { $0.title == title }?.mark }

    @Test func everyGrantBelongsToAFeatureAndHasAWayOut() {
        for grant in PhoneSetup.Grant.allCases {
            #expect(!PhoneReady.feature(of: grant).isEmpty)
            let missing = PhoneReady(phone: "X", granted: [grant: false]).lines[0]
            #expect(!missing.detail.isEmpty && (missing.mark == .yourYes) == grant.needsExplicitConsent, "\(grant)")
            #expect((PhoneReady.onAccessPage(grant) == nil) != (PhoneReady.elsewhere(grant) == nil), "\(grant)")
        }
    }

    @Test func aPhoneWithEverythingIsReady() {
        let card = PhoneReady(phone: "V2437", granted: all(sdk: 36))
        #expect(card.title == "Everything is set up" && card.button == nil && card.isDone && card.toDo.isEmpty)
        #expect(card.lines.count == 7 && card.lines.allSatisfy { $0.mark == .ready })
    }

    @Test func rightAfterPairingOnlyAYesIsLeft() {
        let granted = all(sdk: 36, except: [.screenCaptureNoPrompt, .conduitInput])
        let card = PhoneReady(phone: "", granted: granted)
        #expect(card.title == "Your phone is ready" && card.button == "Allow" && !card.isDone)
        // The camera is a question of its own.
        let both = PhoneReady(phone: "", granted: all(sdk: 36, except: [.screenCaptureNoPrompt, .conduitInput, .camera]))
        #expect(both.lines[1].title == "Phone camera" && both.lines[1].mark == .yourYes && both.button == "Allow both")
        #expect(both.lines[1].detail.contains("the phone's camera") && both.detail.hasPrefix("Two questions"))
        #expect(card.lines[0].title == "Screen and control" && card.lines[0].mark == .yourYes)
        // Said yes, and the phone refused all the same: the same question again would lead nowhere.
        let refused = PhoneReady(phone: "", granted: granted, asked: true)
        #expect(mark(refused, "Screen and control") == .onPhone && refused.button == "Try again")
    }

    /// The card was taller than the window: it lists only what needs an answer, and the rest in one line.
    @Test func onlyWhatNeedsAnAnswerIsListed() {
        let camera = PhoneReady(phone: "X", granted: all(sdk: 36, except: [.camera]), calls: true, staysAllowed: false)
        #expect(camera.open.map(\.title) == ["Phone camera", StaysAllowed.title] && camera.lines.count == 9)
        #expect(camera.works == "Works already: alerts, files, reconnecting, screen, Wi-Fi, Bluetooth, calls")
        let refused = PhoneReady(phone: "X", granted: all(sdk: 29, except: [.notificationAccess]), calls: false)
        #expect(refused.open.map(\.title) == ["Phone alerts"], "calls that are off are no homework")
        let done = PhoneReady(phone: "X", granted: all(sdk: 36), kind: PhoneKind("vivo\n\n\n\n\n"), calls: true, staysAllowed: false)
        #expect(done.isDone && done.open.map(\.title) == [StaysAllowed.title] && done.lines.count == 10, "an offer nobody sees is none")
        let taken = PhoneReady(phone: "X", granted: all(sdk: 36), kind: PhoneKind("vivo\n\n\n\n\n"), calls: true, staysAllowed: true)
        #expect(taken.isDone && taken.open.isEmpty && taken.lines.count == 10, "one row, and all of it a click away")
        // What came of a click is never hidden.
        #expect(PhoneReady(phone: "X", granted: all(sdk: 36), staysAllowed: false, staysTrouble: .refused).open.count == 1)
        let unknown = PhoneReady(phone: "X", granted: [:])
        #expect(unknown.open == unknown.lines && unknown.works == nil)
    }

    /// The Mac's old card said "You can unplug it" here.
    @Test func whatThePhoneRefusedSaysWhereToTap() {
        let card = PhoneReady(phone: "X", granted: all(sdk: 35, except: [.notificationAccess]))
        #expect(card.title == "X is paired. One thing is left" && card.button == "Try again")
        #expect(card.lines[0].detail == "On the phone, open Conduit › Setup and allow Notification access.")
        #expect(!card.detail.contains("unplug") && !card.detail.contains("Security settings"))
        let refused = all(sdk: 31, xiaomi: true, except: [.autostart, .batteryUnrestricted, .allFilesAccess])
        let xiaomi = PhoneReady(phone: "X", granted: refused)
        #expect(xiaomi.title == "X is paired. 2 things are left" && !xiaomi.detail.contains("Security settings"))
        func with(_ said: String) -> PhoneReady { PhoneReady(phone: "X", granted: refused, kind: PhoneKind(said)) }
        #expect(with("Xiaomi\nV140\n\n1\n0\n").detail.contains("Security settings"))
        #expect(!with("Xiaomi\nV140\n\n1\n1\n").detail.contains("A switch"), "it is on: something else is in the way")
        #expect(with("OPPO\n\n\n\n\n").detail.contains("Disable permission monitoring"))
        #expect(xiaomi.lines[1].detail.contains("allow Unrestricted battery.") && xiaomi.lines[1].detail.contains("switch on Autostart"))
    }

    /// Told once, with nothing refused too, and it is no homework.
    @Test func aBatterySaverIsMentionedAndNothingIsLeftToDo() {
        let card = PhoneReady(phone: "X", granted: all(sdk: 36), kind: PhoneKind("vivo\n\n\n\n\n"))
        #expect(card.title == "Everything is set up" && card.isDone && card.lines.last?.mark == .optional)
        #expect(card.lines.last?.detail.contains("Background power consumption management") == true)
        #expect(PhoneReady(phone: "X", granted: all(sdk: 36), kind: PhoneKind("Google\n\n\n\n\n")).lines.count == 7)
    }

    @Test func whatThisAndroidDoesNotHaveIsNotMentioned() {
        let card = PhoneReady(phone: "Old", granted: all(sdk: 29))
        #expect(mark(card, "Without the cable") == nil && mark(card, "Phone nearby") == nil && card.isDone)
        #expect(mark(card, "Files and photos") == .ready)
    }

    @Test func callsAreOfferedAndNeverNaggedAbout() {
        #expect(mark(PhoneReady(phone: "X", granted: all(sdk: 36)), "Calls") == nil)
        #expect(mark(PhoneReady(phone: "X", granted: all(sdk: 36), calls: true), "Calls") == .ready)
        let off = PhoneReady(phone: "X", granted: all(sdk: 36), calls: false)
        #expect(mark(off, "Calls") == .optional && off.isDone)
    }

    /// It lowers the phone's protection, so it is never part of the big button and never left to do.
    @Test func stayingAllowedIsAnOfferOfItsOwn() throws {
        func card(_ on: Bool?, _ trouble: StaysAllowed.Trouble? = nil, away: Bool = false, except: Set<PhoneSetup.Grant> = [], kind: PhoneKind? = nil) -> PhoneReady {
            PhoneReady(phone: "X", granted: all(sdk: 36, except: except), isAway: away, kind: kind, staysAllowed: on, staysTrouble: trouble)
        }
        #expect(mark(card(nil), StaysAllowed.title) == nil)
        let off = card(false), line = try #require(off.lines.first)
        #expect(line.title == StaysAllowed.title && line.mark == .optional && line.button == "Keep allowed")
        #expect(line.detail.contains("every computer this phone has allowed") && off.isDone && off.button == nil && off.title == "Everything is set up")
        let camera = card(false, except: [.camera])
        #expect(camera.button == "Allow" && camera.lines[1].title == StaysAllowed.title, "the yes to the camera is about the camera only")
        #expect(card(false, away: true).lines[0].button == nil)
        let on = try #require(card(true).lines.first)
        #expect(on.title == StaysAllowed.title, "it stays where the click was")
        #expect(on.mark == .ready && on.button == nil && on.detail.contains("Settings › Set up your phone"))
        let refused = try #require(card(false, .refused, kind: PhoneKind("Xiaomi\nV140\n\n1\n\n")).lines.first)
        #expect(refused.button == "Try again" && refused.detail.contains("Disable adb authorization timeout"))
        #expect(refused.detail.contains("Security settings") && card(false, .refused).isDone)
        #expect(card(false, .noAnswer).lines[0].detail.contains("did not answer") && card(false, .noAnswer).lines[0].button == "Try again")
    }

    /// Paired by QR code: nothing but a cable gets any further.
    @Test func aPhoneOutOfReachIsToldToBePluggedIn() {
        let card = PhoneReady(phone: "X", granted: [:])
        #expect(card.title == "X is paired" && card.button == nil && !card.isDone)
        #expect(card.lines.count == 1 && card.lines[0].detail.contains("Conduit › Setup"))
        #expect(card.detail.contains("USB cable") && card.toDo.count == 3)
        let away = PhoneReady(phone: "X", granted: all(sdk: 36, except: [.conduitInput]), isAway: true)
        #expect(away.detail.hasPrefix("Plug the phone in again") && away.button == nil && away.lines.count == 7)
        #expect(PhoneReady(phone: "X", granted: [:], isBusy: true).title.hasPrefix("Setting up"))
    }
}
