import ConduitHelpers
import ConduitScrcpy
import CoreAudio
import Foundation

/// Plays the phone's sound on this Mac: a scrcpy session with nothing but uncompressed sound, which
/// silences the phone's own speaker while it runs. Chosen on Home, or for a phone window over Wi-Fi.
@MainActor
final class PhoneSoundController: ObservableObject {
    @Published private(set) var output = PhoneSound.Output.phone
    /// Whether the Mac can be chosen: it takes adb, by USB or Wireless scrcpy.
    @Published private(set) var isAvailable = false
    /// A phone window that was opened with its own sound plays it here, whatever is chosen.
    @Published private(set) var isCarried = false
    /// Why the sound went back to the phone.
    private(set) var problem: String?

    var isReachable: () -> Bool = { false }
    /// What it takes, as Home says it; nil: it passes by itself.
    var whyNot: () -> String? = { nil }
    var onProblem: (() -> Void)?

    var hasItsOwnStream: Bool { sound.hasItsOwnStream(now) }

    private var now: PhoneSound.Now {
        PhoneSound.Now(isStreaming: isStarting || scrcpy.isRunning(.sound), isCarried: scrcpy.isPhoneSoundCarried,
                       isWanted: scrcpy.isPhoneSoundWanted,
                       isReachable: isReachable() && AdbTarget.shared.streamingSerial != nil)
    }

    private let scrcpy: ScrcpySessionManager
    private var sound = PhoneSound()
    private var isStarting = false
    private var startedAt = Date.distantPast
    private var retry: Task<Void, Never>?
    private var problemExpiry: Task<Void, Never>?

    init(scrcpy: ScrcpySessionManager) {
        self.scrcpy = scrcpy
    }

    func choose(_ output: PhoneSound.Output) {
        retry?.cancel()
        sound.choose(output)
        setProblem(nil)
        update()
    }

    /// After every change that may matter: sessions, the connection, the choice.
    func update() {
        let now = now
        switch sound.step(now, at: Date()) {
        case .none: break
        case .start: start()
        case .stop: scrcpy.stop(.sound)
        }
        let output = sound.output(now)
        if self.output != output { self.output = output }
        if isCarried != now.isCarried { isCarried = now.isCarried }
        if isAvailable != now.isReachable { isAvailable = now.isReachable }
    }

    func streamEnded(message: String?) {
        if let pause = sound.ended(after: Date().timeIntervalSince(startedAt), at: Date()) {
            retry?.cancel()
            retry = Task { [weak self] in
                try? await Task.sleep(nanoseconds: UInt64(pause * 1_000_000_000) + 10_000_000)
                if !Task.isCancelled { self?.update() }
            }
        } else {
            setProblem("The phone's sound could not play on this Mac" + (message.map { ": \($0)" } ?? ""))
        }
        update()
    }

    /// Starts and retries without a click, so it always names the phone: scrcpy without a serial takes
    /// whatever single device adb has.
    private func start() {
        guard let serial = AdbTarget.shared.streamingSerial else { return }
        isStarting = true
        startedAt = Date()
        Task {
            do {
                try await scrcpy.start(.sound, config: ScrcpyConfig(mode: .sound, serial: serial))
                isStarting = false
                update()
            } catch ScrcpySessionManager.LaunchError.alreadyRunning {
                // The last one is still on its way out. Its end comes back as an update.
                isStarting = false
            } catch {
                isStarting = false
                streamEnded(message: error.localizedDescription)
            }
        }
    }

    /// Shown for a while: that the sound is back on the phone can be seen on the button.
    private func setProblem(_ text: String?) {
        problemExpiry?.cancel()
        problemExpiry = text == nil ? nil : Task { [weak self] in
            try? await Task.sleep(nanoseconds: 10_000_000_000)
            if !Task.isCancelled { self?.setProblem(nil) }
        }
        guard problem != text else { return }
        problem = text
        onProblem?()
    }

    /// What this Mac plays through ("MacBook Air Speakers"). Asks another process, so not on the main thread.
    nonisolated static func macOutputName() -> String? {
        var address = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDefaultOutputDevice,
                                                 mScope: kAudioObjectPropertyScopeGlobal,
                                                 mElement: kAudioObjectPropertyElementMain)
        var device = AudioDeviceID(kAudioObjectUnknown)
        var size = UInt32(MemoryLayout<AudioDeviceID>.size)
        guard AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &size, &device) == noErr
        else { return nil }
        address.mSelector = kAudioObjectPropertyName
        var name: Unmanaged<CFString>?
        size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
        guard AudioObjectGetPropertyData(device, &address, 0, nil, &size, &name) == noErr else { return nil }
        return name?.takeRetainedValue() as String?
    }
}
