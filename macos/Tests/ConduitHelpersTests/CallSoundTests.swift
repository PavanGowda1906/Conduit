import ConduitHelpers
import Foundation
import Testing

@Suite struct CallSoundTests {
    private let start = Data("conduit-call 1\n".utf8)

    @Test func theHelpersCommands() {
        let c = CallSoundCommand(id: 0xabc)
        #expect(c.file == "/data/local/tmp/conduit-call-00000abc.jar")
        #expect(c.can == "CLASSPATH=/data/local/tmp/conduit-call-00000abc.jar app_process / io.conduit.call.Main can")
        // Without the trap the phone's microphone would stay off after the cable is pulled.
        #expect(c.run == "trap '' HUP; CLASSPATH=/data/local/tmp/conduit-call-00000abc.jar exec app_process / io.conduit.call.Main run id=00000abc")
        #expect(CallSoundCommand(id: .max).id == "ffffffff")
    }

    @Test func whatThePhoneAllows() throws {
        let all = try #require(CallSoundAbility("WARNING: linker\nconduit-call sdk=36 take=1 talk=1\r\n"))
        #expect(all.canRecord && all.canTalk && all.sdk == 36)
        #expect(all.line.contains("Record") && all.line.contains("Talk on this Mac"))
        #expect(try #require(CallSoundAbility("conduit-call sdk=30 take=1 talk=0")).line.contains("needs Android 13"))
        #expect(try #require(CallSoundAbility("conduit-call sdk=34 take=1 talk=0")).line.contains("lets no computer talk"))
        #expect(try #require(CallSoundAbility("conduit-call sdk=28 take=0 talk=0")).line.contains("needs Android 11"))
        #expect(try #require(CallSoundAbility("conduit-call sdk=36 take=0 talk=0")).line.contains("to itself"))
        for wrong in ["", "Killed", "conduit-call", "conduit-call sdk=x take=1 talk=1", "Error conduit-call sdk=36 take=1 talk=1"] {
            #expect(CallSoundAbility(wrong) == nil)
        }
    }

    @Test func recordsArriveInAnyPieces() {
        let whole = Data("linker says\n".utf8) + start + Data([UInt8(ascii: "B"), 0, 4, 1, 0, 0xff, 0xff])
            + Data([UInt8(ascii: "N"), 0, 1, 1]) + Data([UInt8(ascii: "O"), 0, 2, 0, 0x80]) + Data([UInt8(ascii: "N"), 0, 1, 99])
        let wanted: [CallSoundReader.Record] = [.both([1, -1]), .news(.microphoneOff), .other([.min])]
        for size in 1...whole.count {
            var reader = CallSoundReader()
            var got: [CallSoundReader.Record] = []
            for i in stride(from: 0, to: whole.count, by: size) { got += reader.feed(Data(whole[i..<min(i + size, whole.count)])) ?? [] }
            #expect(got == wanted)
        }
    }

    @Test func whatIsNoRecordEndsIt() {
        for wrong in [[UInt8(ascii: "X"), 0, 0], [UInt8(ascii: "B"), 0, 1, 1], [UInt8(ascii: "B"), 0xff, 0], [UInt8(ascii: "N"), 0, 2, 1, 1]] {
            var reader = CallSoundReader()
            #expect(reader.feed(start + Data(wrong)) == nil)
        }
        var other = CallSoundReader()
        #expect(other.feed(Data(count: 1000)) == [])
        #expect(other.feed(Data(count: 65536)) == nil)
    }

    @Test func recordsToThePhone() {
        #expect(Array(CallSoundWriter.mode(.talk)) == [77, 0, 1, 2])
        #expect(Array(CallSoundWriter.quiet(true)) == [81, 0, 1, 1])
        #expect(Array(CallSoundWriter.voice([1, -2])) == [86, 0, 4, 1, 0, 0xfe, 0xff])
        #expect(CallSoundWriter.voice([Int16](repeating: 0, count: 5000)).count == 3843)
    }

    @Test func soundWaitsForALittleInHand() {
        var q = SoundQueue(start: 4, limit: 10)
        q.put([1, 2, 3])
        #expect(q.take(2) == [0, 0])
        q.put([4])
        #expect(q.take(3) == [1, 2, 3])
        // Dry: it gathers again.
        #expect(q.take(3) == [4, 0, 0])
        q.put([5])
        #expect(q.take(1) == [0])
        q.put([6, 7, 8])
        #expect(q.take(4) == [5, 6, 7, 8])
    }

    @Test func whatPiledUpIsLeftOut() {
        var q = SoundQueue(start: 4, limit: 10)
        q.put([1, 2, 3, 4, 5, 6, 7, 8, 9, 10])
        q.put([11, 12])
        #expect(q.take(4) == [9, 10, 11, 12])
        q.put(Array(1...40))
        #expect(q.count == 10)
        #expect(q.take(10) == Array(31...40))
        q.put([1, 2, 3, 4])
        q.clear()
        #expect(q.count == 0 && q.take(2) == [0, 0])
    }

    @Test func bothVoicesInOneFile() {
        #expect(SoundQueue.mix([1, .max, .min], [2, 5, -5]) == [3, .max, .min])
    }

    @Test func buttonsWhileTheMacHasTheCall() throws {
        let phone = CallButtons(canMute: false, canHold: true, canKeypad: true, isMuted: true, place: .speaker, places: [.earpiece, .speaker])
        var s = CallSound()
        #expect(s.buttons(phone) == phone)
        #expect(!s.isActive)
        s.place = .mac
        let b = try #require(s.buttons(phone))
        // The phone's own microphone is off now; that is not the user being muted.
        #expect(b.canMute && !b.isMuted && b.canHold && b.canKeypad && b.places.isEmpty && b.place == nil)
        s.isMuted = true
        #expect(s.buttons(phone)?.isMuted == true)
        #expect(s.buttons(nil) == CallButtons(canMute: true, isMuted: true), "an older phone app: the microphone is still the Mac's")
        #expect(s.isActive)
    }

    @Test func aRunningRecordingShows() {
        var s = CallSound()
        let now = Date()
        #expect(s.recorded(now: now) == nil)
        s.isStarting = true
        #expect(s.isActive && s.recorded(now: now) == nil)
        s.recordingSince = now.addingTimeInterval(-102)
        #expect(s.recorded(now: now) == "1:42")
    }

    @Test func isOfferedUntilTheUserTurnsItOff() throws {
        let suite = "conduit.tests.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        #expect(CallSound.isWanted(in: defaults))
        defaults.set(false, forKey: DefaultsKey.callSound.rawValue)
        #expect(!CallSound.isWanted(in: defaults) && CallMenu.isWanted(in: defaults), "calls still show")
        defaults.set(true, forKey: DefaultsKey.callSound.rawValue)
        #expect(CallSound.isWanted(in: defaults))
    }

    @Test func saysWhereARecordingGoes() {
        let home = URL(fileURLWithPath: "/Users/ana")
        #expect(CallSound.name(of: home.appendingPathComponent("Movies/Conduit"), home: home) == "Movies › Conduit")
        #expect(CallSound.name(of: URL(fileURLWithPath: "/Volumes/Disk/a/b"), home: home) == "a › b")
        #expect(CallSound.name(of: URL(fileURLWithPath: "/Users/anabel/x"), home: home) == "anabel › x")
        #expect(CallSound.name(of: home, home: home) == "Users › ana")
        #expect(CallSound.question(folder: "Movies › Conduit").contains("on this Mac, in Movies › Conduit."))
    }
}
