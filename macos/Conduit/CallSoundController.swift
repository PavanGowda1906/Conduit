import AppKit
import AVFoundation
import ConduitHelpers

/// The sound of the running call on this Mac: records it, and lets the user talk through the Mac's microphone and
/// speakers. Nothing starts without a click, and everything ends with the call. The phone's own microphone is off only
/// while the Mac's really arrives there; the helper on the phone sees to that (`call-helper`).
@MainActor
final class CallSoundController: ObservableObject {
    @Published private(set) var sound = CallSound()
    @Published private(set) var status: ToastStatus?
    /// What the phone in use said last; nil: not asked yet.
    @Published private(set) var ability: CallSoundAbility?

    /// What this Mac listens with and plays on.
    let devices = CallDevices()
    /// Where recordings go: `Movies › Conduit`.
    var folderName: String { CallSound.name(of: folder(), home: FileManager.default.homeDirectoryForCurrentUser) }
    var folder: () -> URL = { FileManager.default.temporaryDirectory }
    /// To the phone's own buttons.
    var command: (CallCommand) -> Void = { _ in }
    var phoneButtons: () -> CallButtons? = { nil }
    var onSaved: (TransferReceipt) -> Void = { _ in }
    var onChange: () -> Void = {}

    private let flow = CallSoundFlow()
    private var link: CallSoundLink?
    private var linkSerial: String?
    private var isLinking = false
    private var recorder: CallRecorder?
    private var voice: CallVoice?
    private var isInCall = false
    private var asked: String?
    private var broken = 0
    private var unanswered = 0
    private var wasOnSpeaker = false
    private var wasMuted = false
    private var hasEnded = false
    private var patience: Task<Void, Never>?
    private var shownGone: String?

    /// Then the connection must stay as it is.
    var isOnBridge: Bool { link != nil && linkSerial == AdbTarget.shared.bridgeSerial }

    init() {
        devices.onChange = { [weak self] in self?.devicesChanged() }
    }

    // MARK: - The call

    /// After every change of the app's state. `phase` nil: the phone is not connected, which says nothing about the call.
    func callChanged(_ phase: CallMenu.Phase?) {
        guard let phase else { return }
        if phase == .idle {
            guard isInCall else { return }
            isInCall = false
            (asked, unanswered) = (nil, 0)
            // First everything stops, then the panel goes.
            end()
            (sound.canRecord, sound.canTalk) = (false, false)
        } else {
            isInCall = true
            if phase == .talking { check() }
        }
    }

    /// Asks the phone what it allows: once for each call and way to it, and for Settings.
    func check(again: Bool = false) {
        guard CallSound.isWanted() else { return offer() }
        devices.start()
        guard let serial = AdbTarget.shared.streamingSerial, let adb = TunnelModel.locateADB() else { return }
        guard asked != serial || again, link == nil, !isLinking else { return offer() }
        asked = serial
        Task {
            let answer = await CallSoundLink.ability(adb: adb, serial: serial)
            guard asked == serial else { return }
            if let answer { ability = answer } else {
                unanswered += 1
                if unanswered < 3 { asked = nil }
            }
            offer()
        }
    }

    private func offer() {
        let isOffered = isInCall && CallSound.isWanted()
        let (record, talk) = (isOffered && ability?.canRecord == true, isOffered && ability?.canTalk == true)
        guard sound.canRecord != record || sound.canTalk != talk else { return }
        (sound.canRecord, sound.canTalk) = (record, talk)
        onChange()
    }

    /// The switch in Settings, also in the middle of a call: off ends what runs, and the call goes on at the phone.
    func switched() {
        if !CallSound.isWanted() {
            talkOnPhone()
            stopRecording()
        }
        check(again: true)
    }

    // MARK: - Recording

    func record() {
        guard recorder == nil, !sound.isStarting, isInCall else { return }
        sound.isStarting = true
        set(.working("Starting the recording…"))
        let folder = folder()
        Task { [self] in
            let made = await Task.detached(priority: .userInitiated) { Self.open(in: folder) }.value
            guard sound.isStarting, isInCall else {
                if case .success(let r) = made { _ = await r.finish() }
                return
            }
            switch made {
            case .failure(let trouble):
                sound.isStarting = false
                set(.problem(trouble.text))
            case .success(let r):
                recorder = r
                flow.record(to: r) { [weak self] in Task { @MainActor in self?.recordingRuns(r) } }
                apply()
            }
        }
    }

    private struct Trouble: Error { let text: String }

    nonisolated private static func open(in folder: URL) -> Result<CallRecorder, Trouble> {
        switch CameraRecordingController.prepareFile(in: folder, fileExtension: "m4a", prefix: "Conduit-Call-") {
        case .failure(let text): return .failure(Trouble(text: text))
        case .success(let url):
            do { return .success(try CallRecorder(url)) } catch { return .failure(Trouble(text: "Could not write to \(folder.lastPathComponent)")) }
        }
    }

    private func recordingRuns(_ r: CallRecorder) {
        guard recorder === r, sound.recordingSince == nil else { return }
        (sound.recordingSince, sound.isStarting) = (Date(), false)
        set(nil)
        Task {
            try? await Task.sleep(for: .seconds(6))
            if recorder === r, await r.isSilent(), recorder === r { set(.problem("No sound of the call has come from the phone yet")) }
        }
    }

    func stopRecording(_ why: String? = nil) {
        guard sound.isRecording else { return }
        let r = recorder
        recorder = nil
        (sound.recordingSince, sound.isStarting) = (nil, false)
        flow.record(to: nil)
        set(why.map { .problem($0) })
        apply()
        if let r { Task { await save(r, isExplained: why != nil) } }
    }

    /// `isExplained`: the call says already why there is no file.
    private func save(_ r: CallRecorder, isExplained: Bool) async {
        let take = await r.finish()
        guard take.isGood || !isExplained else { return }
        onSaved(take.isGood ? TransferReceipt(files: [take.url], total: 1, failure: nil, canOpen: true)
            : TransferReceipt(files: [], total: 1, failure: CallSound.noSound, canOpen: false))
    }

    // MARK: - Talking through this Mac

    func talkHere() {
        guard sound.place == .phone, isInCall else { return }
        sound.place = .moving
        set(.working("Moving the call to this Mac…"))
        Task { [self] in
            guard await Self.mayUseMicrophone() else {
                sound.place = .phone
                set(.problem(CallSound.microphoneRefused))
                if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone") { NSWorkspace.shared.open(url) }
                return
            }
            guard sound.place == .moving, isInCall else { return }
            let phone = phoneButtons()
            // Muted stays muted, wherever the call goes.
            wasMuted = phone?.isMuted ?? false
            sound.isMuted = wasMuted
            // Its loudspeaker beside the Mac's would come back through the Mac's microphone.
            if phone?.place == .speaker, let quiet = phone?.places.first(where: { $0 != .speaker }) {
                wasOnSpeaker = true
                command(.route(to: quiet.route))
            }
            let voice = CallVoice(onVoice: { [flow] in flow.spoken($0) }, onTrouble: { [weak self] trouble in
                Task { @MainActor in self?.voiceFailed(trouble) }
            }, onStart: { [weak self] in
                Task { @MainActor in await self?.tellFineTune() }
            })
            self.voice = voice
            flow.talk(through: voice, isMuted: sound.isMuted)
            voice.start(with: devices.wanted)
            apply()
            patience = Task {
                try? await Task.sleep(for: .seconds(12))
                if !Task.isCancelled, sound.place == .moving { talkOnPhone(CallSound.noWay) }
            }
        }
    }

    func talkOnPhone(_ why: String? = nil) {
        guard sound.place != .phone else { return }
        patience?.cancel()
        // What the phone shows and does must be what the user chose last, here or there.
        if sound.isMuted || wasMuted, isInCall { command(.mute(on: sound.isMuted)) }
        wasMuted = false
        sound.place = .phone
        voice?.stop()
        voice = nil
        flow.talk(through: nil, isMuted: false)
        if wasOnSpeaker, isInCall { command(.route(to: .speaker)) }
        wasOnSpeaker = false
        set(why.map { .problem($0) })
        apply()
        sound.isMuted = false
    }

    func mute(_ on: Bool) {
        guard sound.place != .phone else { return command(.mute(on: on)) }
        sound.isMuted = on
        flow.mute(on)
        link?.send(CallSoundWriter.quiet(on))
        onChange()
    }

    /// Another choice, or one that came or went, also in the middle of a call.
    private func devicesChanged() {
        guard voice != nil else { return }
        if sound.place == .mac { sayWhatIsGone() }
        devices.tellFineTune()
        Task {
            // It takes the order only while it hears Conduit, so before the devices start afresh.
            if FineTune.isRunning { try? await Task.sleep(for: .milliseconds(350)) }
            voice?.use(devices.wanted)
        }
    }

    /// For a moment: the menus show what is used anyway.
    private func sayWhatIsGone() {
        guard let line = devices.goneLine else {
            if let shownGone, status == .problem(shownGone) { set(nil) }
            return shownGone = nil
        }
        guard line != shownGone else { return }
        shownGone = line
        set(.problem(line))
        Task {
            try? await Task.sleep(for: .seconds(10))
            if status == .problem(line) { set(nil) }
        }
    }

    /// It takes a moment to notice that Conduit plays something, and only then takes an order for it. The second time is for a slow Mac.
    private func tellFineTune() async {
        for wait in [0.4, 1.6] {
            try? await Task.sleep(for: .seconds(wait))
            guard voice != nil else { return }
            devices.tellFineTune()
        }
    }

    private func voiceFailed(_ trouble: CallVoice.Trouble) {
        if trouble == .device { return set(.problem("The chosen microphone or speaker did not start, so the call uses what macOS uses")) }
        talkOnPhone(trouble == .noMicrophone ? "This Mac has no microphone to talk with" : "This Mac's microphone and speakers did not start")
    }

    private static func mayUseMicrophone() async -> Bool {
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized: return true
        case .notDetermined: return await AVCaptureDevice.requestAccess(for: .audio)
        default: return false
        }
    }

    // MARK: - The helper

    private var wanted: CallSoundWriter.Mode { sound.place != .phone ? .talk : recorder != nil ? .record : .rest }

    /// Makes the helper do what is wanted now, starts it for that, or lets it go.
    private func apply() {
        onChange()
        guard wanted != .rest else {
            flow.send(to: nil)
            // Muted stays muted also when this is the end of it.
            link?.send(CallSoundWriter.quiet(sound.isMuted))
            link?.send(CallSoundWriter.mode(.rest))
            link?.close()
            return (link, linkSerial, broken) = (nil, nil, 0)
        }
        if let link {
            // Before the mode: it decides what becomes of the phone's microphone.
            link.send(CallSoundWriter.quiet(sound.isMuted))
            return link.send(CallSoundWriter.mode(wanted))
        }
        guard !isLinking else { return }
        guard let serial = AdbTarget.shared.streamingSerial, let adb = TunnelModel.locateADB() else { return linkFailed() }
        (isLinking, hasEnded) = (true, false)
        let mark = UUID()
        current = mark
        Task { [self] in
            let made = await CallSoundLink.start(adb: adb, serial: serial, onRecord: { [weak self, flow] record in
                if case .news(let news) = record { Task { @MainActor in self?.heard(news, mark) } } else { flow.heard(record) }
            }, onEnd: { [weak self] in Task { @MainActor in self?.ended(mark) } })
            isLinking = false
            // Everything was called off meanwhile.
            guard wanted != .rest else { made?.close(); return }
            guard let made, !hasEnded else { return linkFailed() }
            (link, linkSerial) = (made, serial)
            flow.send(to: made)
            apply()
        }
    }

    /// The run whose news count.
    private var current = UUID()

    private func heard(_ news: CallSoundReader.News, _ mark: UUID) {
        guard mark == current else { return }
        switch news {
        case .microphoneOff:
            guard sound.place != .phone else { return }
            patience?.cancel()
            broken = 0
            sound.place = .mac
            set(nil)
            shownGone = nil
            sayWhatIsGone()
        case .microphoneOn:
            guard sound.place == .mac else { return }
            sound.place = .moving
            set(.problem(CallSound.waiting))
        case .cannotGive: talkOnPhone(CallSound.noWay)
        case .cannotTake:
            if sound.place != .phone { talkOnPhone(CallSound.noWay) }
            stopRecording(CallSound.noSound)
        case .callIsOver: end()
        }
    }

    /// The helper is gone. A connection that only blinked gets it back, and the recording goes on in its file.
    private func ended(_ mark: UUID) {
        guard mark == current else { return }
        hasEnded = true
        guard link != nil else { return }
        (link, linkSerial) = (nil, nil)
        flow.send(to: nil)
        linkFailed()
    }

    private func linkFailed() {
        guard wanted != .rest else { return }
        broken += 1
        guard broken <= 5, isInCall else {
            if sound.place != .phone { talkOnPhone(CallSound.lost) }
            return stopRecording(CallSound.lost)
        }
        if sound.place == .mac { sound.place = .moving }
        set(.working("Connecting to the phone again…"))
        Task {
            try? await Task.sleep(for: .seconds(1))
            if link == nil, wanted != .rest { apply() }
        }
    }

    /// After a call nobody is muted any more.
    private func end() {
        (sound.isMuted, wasMuted) = (false, false)
        talkOnPhone()
        stopRecording()
        patience?.cancel()
        set(nil)
    }

    /// Before the app quits: the file is closed, and the phone has its microphone back.
    func finishForTermination() async {
        let (r, l) = (recorder, link)
        recorder = nil
        sound = CallSound()
        flow.record(to: nil)
        flow.talk(through: nil, isMuted: false)
        voice?.stop()
        l?.close()
        if let r { _ = await r.finish() }
        for _ in 0..<20 where l?.hasLeft == false { try? await Task.sleep(for: .milliseconds(100)) }
    }

    func set(_ new: ToastStatus?) {
        if status != new { status = new }
        onChange()
    }
}

/// Where the sound goes, on the threads it comes on.
private final class CallSoundFlow: @unchecked Sendable {
    private let lock = NSLock()
    private var link: CallSoundLink?
    private var voice: CallVoice?
    private var recorder: CallRecorder?
    private var isMuted = false
    private var onFirst: (@Sendable () -> Void)?
    /// The Mac's microphone for the file, which goes by the other side's clock.
    private var mine = SoundQueue(start: 960, limit: 14400)

    func send(to link: CallSoundLink?) { lock.withLock { self.link = link } }

    func talk(through voice: CallVoice?, isMuted: Bool) {
        lock.withLock {
            (self.voice, self.isMuted) = (voice, isMuted)
            mine.clear()
        }
    }

    func mute(_ on: Bool) { lock.withLock { isMuted = on } }

    func record(to recorder: CallRecorder?, onFirst: (@Sendable () -> Void)? = nil) {
        lock.withLock {
            (self.recorder, self.onFirst) = (recorder, onFirst)
            mine.clear()
        }
    }

    func heard(_ record: CallSoundReader.Record) {
        let (samples, voice, recorder, first) = lock.withLock { () -> ([Int16], CallVoice?, CallRecorder?, (@Sendable () -> Void)?) in
            defer { onFirst = nil }
            switch record {
            case .both(let s): return (s, nil, self.recorder, onFirst)
            case .other(let s): return (s, self.voice, self.recorder, onFirst)
            case .news: return ([], nil, nil, nil)
            }
        }
        guard !samples.isEmpty else { return }
        voice?.play(samples)
        first?()
        guard let recorder else { return }
        if case .other = record {
            recorder.add(SoundQueue.mix(samples, lock.withLock { mine.take(samples.count) }))
        } else {
            recorder.add(samples)
        }
    }

    /// The Mac's microphone. While muted silence goes out: it says that the Mac is still there.
    func spoken(_ samples: [Int16]) {
        let (sound, link) = lock.withLock { () -> ([Int16], CallSoundLink?) in
            let sound = isMuted ? [Int16](repeating: 0, count: samples.count) : samples
            if recorder != nil { mine.put(sound) }
            return (sound, self.link)
        }
        guard let link else { return }
        for i in stride(from: 0, to: sound.count, by: 960) {
            link.send(CallSoundWriter.voice(Array(sound[i..<min(i + 960, sound.count)])), mayBeLost: true)
        }
    }
}
