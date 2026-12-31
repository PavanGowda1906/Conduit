import AVFoundation
import ConduitHelpers

/// A `SoundQueue` between two threads.
final class SharedSound: @unchecked Sendable {
    private let lock = NSLock()
    private var queue: SoundQueue

    init(start: Int, limit: Int) { queue = SoundQueue(start: start, limit: limit) }

    func put(_ samples: [Int16]) { lock.withLock { queue.put(samples) } }
    func take(_ n: Int) -> [Int16] { lock.withLock { queue.take(n) } }
    func clear() { lock.withLock { queue.clear() } }

    func play(into out: UnsafeMutablePointer<Float>, count: Int) {
        lock.withLock { queue.take(count) { out[$0] = Float($1) / 32768 } }
    }
}

/// This Mac's microphone and speakers in a phone call. Both run in one engine with Apple's voice processing, which takes the
/// other person's voice, out of the speakers, off the microphone again: without it they would hear themselves.
/// Everything here is off the main thread; nothing is kept.
final class CallVoice: @unchecked Sendable {
    static let rate = 48000.0

    /// `device`: a chosen one did not start, and the call goes on with what macOS uses.
    enum Trouble: Error { case noMicrophone, engine, device }

    /// Core Audio's names for them; nil: the one macOS uses.
    struct Devices: Equatable, Sendable {
        var microphone: String?
        var speakers: String?
    }

    /// A call has had the microphone since the app started (`SoundDevice.isMicrophone`).
    static var hasListened: Bool { listened.isSet }
    private static let listened = Flag()

    /// The other side, on its way to the speakers: 40 ms in hand, never more than 200 behind.
    private let heard = SharedSound(start: 1920, limit: 9600)
    private let queue = DispatchQueue(label: "conduit.call.voice", qos: .userInteractive)
    private let onVoice: @Sendable ([Int16]) -> Void
    private let onTrouble: @Sendable (Trouble) -> Void
    private let onStart: @Sendable () -> Void

    // On `queue`.
    private var engine: AVAudioEngine?
    private var microphone: Microphone?
    private var timer: DispatchSourceTimer?
    private var watch: NSObjectProtocol?
    private var restarts = 0
    private var failures = 0
    private var isOn = false
    private var wanted = Devices()
    /// What the engine was started with, and when.
    private var opened: Pair?
    private var openedAt = Date.distantPast
    private var gap: DispatchSourceTimer?

    private struct Pair: Equatable { let microphone, speakers: CoreAudioDevice? }

    /// `onVoice`: 48000 samples a second, one channel, a few milliseconds at a time. `onStart`: each time the devices have started.
    init(onVoice: @escaping @Sendable ([Int16]) -> Void, onTrouble: @escaping @Sendable (Trouble) -> Void, onStart: @escaping @Sendable () -> Void) {
        (self.onVoice, self.onTrouble, self.onStart) = (onVoice, onTrouble, onStart)
    }

    func start(with devices: Devices) {
        queue.async {
            (self.wanted, self.restarts, self.failures, self.isOn) = (devices, 0, 0, true)
            self.open()
        }
    }

    /// Also in the middle of a call. The same again looks whether everything is as it should be.
    func use(_ devices: Devices) {
        queue.async {
            self.wanted = devices
            self.check()
        }
    }

    func stop() {
        queue.async {
            self.isOn = false
            self.shut()
            self.closeGap()
            self.heard.clear()
        }
    }

    func play(_ samples: [Int16]) { heard.put(samples) }

    private func open() {
        if engine != nil { bridgeGap() }
        shut()
        do {
            try run()
            failures = 0
        } catch {
            shut()
            failures += 1
            // Right after a device came or went macOS may refuse all of them for a moment.
            if failures == 2, wanted != Devices() {
                wanted = Devices()
                onTrouble(.device)
            } else if failures > 3 {
                return giveUp(error as? Trouble ?? .engine)
            }
            queue.asyncAfter(deadline: .now() + 0.7) { if self.isOn, self.engine == nil { self.open() } }
        }
    }

    private func giveUp(_ trouble: Trouble) {
        isOn = false
        shut()
        closeGap()
        onTrouble(trouble)
    }

    /// Opening other devices takes a second or two. Without a sound from here the phone would turn its own microphone on meanwhile, so it gets silence,
    /// but not for longer than that can take.
    private func bridgeGap() {
        closeGap()
        let end = Date().addingTimeInterval(5), silence = [Int16](repeating: 0, count: 960)
        let timer = DispatchSource.makeTimerSource(queue: .global(qos: .userInteractive))
        timer.schedule(deadline: .now(), repeating: .milliseconds(20), leeway: .milliseconds(1))
        timer.setEventHandler { [onVoice] in if Date() < end { onVoice(silence) } }
        timer.resume()
        gap = timer
    }

    private func closeGap() {
        gap?.cancel()
        gap = nil
    }

    private func target() -> Pair {
        Pair(microphone: wanted.microphone.flatMap(CoreAudioDevice.with(uid:)) ?? .usual(isInput: true),
             speakers: wanted.speakers.flatMap(CoreAudioDevice.with(uid:)) ?? .usual(isInput: false))
    }

    /// The voice processing has the microphone as its input 1 and the speakers as its output 0, and takes two devices that have nothing to do with each other.
    private static func give(_ unit: AudioUnit?, _ pair: Pair) throws {
        for (element, device) in [(AudioUnitElement(1), pair.microphone), (0, pair.speakers)] {
            guard let unit, var id = device?.id, AudioUnitSetProperty(unit, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global, element, &id,
                                                                      UInt32(MemoryLayout<AudioDeviceID>.size)) == noErr else { throw Trouble.device }
        }
    }

    private func run() throws {
        Self.listened.set()
        let pair = target()
        (opened, openedAt) = (pair, Date())
        let engine = AVAudioEngine()
        self.engine = engine
        let input = engine.inputNode
        // For both ends: the speakers are what it listens to.
        try input.setVoiceProcessingEnabled(true)
        if wanted != Devices() { try Self.give(input.audioUnit, pair) }
        // macOS turns other programs down during a call. With FineTune the call itself comes out of another program.
        if #available(macOS 14, *), FineTune.isRunning {
            input.voiceProcessingOtherAudioDuckingConfiguration = .init(enableAdvancedDucking: false, duckingLevel: .min)
        }
        guard input.outputFormat(forBus: 0).channelCount > 0 else { throw Trouble.noMicrophone }
        // The same rate at both ends, whatever the devices have: the processing starts with nothing else, and a Bluetooth microphone changes its own rate
        // a moment after it was opened.
        guard let voice = AVAudioFormat(standardFormatWithSampleRate: Self.rate, channels: 1),
              let speakers = AVAudioFormat(standardFormatWithSampleRate: Self.rate, channels: 2) else { throw Trouble.engine }
        let microphone = Microphone()
        self.microphone = microphone

        let sink = AVAudioSinkNode(receiverBlock: microphone.receive)
        engine.attach(sink)
        engine.connect(input, to: sink, format: voice)
        let source = AVAudioSourceNode(format: voice, renderBlock: Self.renderer(heard))
        engine.attach(source)
        engine.connect(source, to: engine.mainMixerNode, format: voice)
        engine.connect(engine.mainMixerNode, to: engine.outputNode, format: speakers)

        // Headphones in or out, another microphone.
        watch = NotificationCenter.default.addObserver(forName: .AVAudioEngineConfigurationChange, object: engine, queue: nil) { [weak self] _ in
            guard let self else { return }
            self.queue.asyncAfter(deadline: .now() + 0.2) { self.check() }
        }
        engine.prepare()
        try engine.start()

        let timer = DispatchSource.makeTimerSource(queue: queue)
        timer.schedule(deadline: .now(), repeating: .milliseconds(10), leeway: .milliseconds(1))
        timer.setEventHandler { [weak self, onVoice] in
            let samples = microphone.collect()
            guard !samples.isEmpty else { return }
            self?.closeGap()
            onVoice(samples)
        }
        timer.resume()
        self.timer = timer
        onStart()
    }

    /// Starts afresh if the engine has stopped, or if other devices are to be used now. macOS also stops it about a second after it was given a device; the
    /// same one goes on then. A new one instead would be the next such change.
    private func check() {
        guard let engine else { return }
        let isRight = opened == target()
        if isRight, engine.isRunning { return }
        if isRight, (try? engine.start()) != nil { return }
        if Date().timeIntervalSince(openedAt) > 10 { restarts = 0 }
        restarts += 1
        // A device that changes again and again is no microphone to talk with.
        guard restarts < 20 else { return giveUp(.engine) }
        open()
    }

    private func shut() {
        if let watch { NotificationCenter.default.removeObserver(watch) }
        timer?.cancel()
        engine?.stop()
        (watch, timer, engine, microphone) = (nil, nil, nil, nil)
    }

    /// Made outside the class's own context: Core Audio calls it on a thread of its own.
    private static func renderer(_ heard: SharedSound) -> AVAudioSourceNodeRenderBlock {
        { _, _, frames, list in
            for buffer in UnsafeMutableAudioBufferListPointer(list) {
                guard let out = buffer.mData?.assumingMemoryBound(to: Float.self) else { continue }
                heard.play(into: out, count: Int(frames))
            }
            return noErr
        }
    }

    /// Takes the microphone's sound from Core Audio's thread, and hands it out as the call wants it.
    private final class Microphone: @unchecked Sendable {
        private let lock = NSLock()
        /// Half a second.
        private var ring = [Float](repeating: 0, count: Int(CallVoice.rate / 2))
        private var first = 0
        private var count = 0

        var receive: AVAudioSinkNodeReceiverBlock {
            { [weak self] _, frames, list in
                guard let self, let sound = UnsafeMutableAudioBufferListPointer(UnsafeMutablePointer(mutating: list)).first,
                      let samples = sound.mData?.assumingMemoryBound(to: Float.self) else { return noErr }
                let step = max(1, Int(sound.mNumberChannels))
                self.lock.withLock {
                    for i in 0..<Int(frames) where self.count < self.ring.count {
                        self.ring[(self.first + self.count) % self.ring.count] = samples[i * step]
                        self.count += 1
                    }
                }
                return noErr
            }
        }

        func collect() -> [Int16] {
            lock.withLock {
                let samples = (0..<count).map { i in
                    let at = (first + i) % ring.count
                    defer { ring[at] = 0 }
                    return Int16(max(-1, min(1, ring[at])) * 32767)
                }
                (first, count) = ((first + count) % ring.count, 0)
                return samples
            }
        }
    }

    private final class Flag: @unchecked Sendable {
        private let lock = NSLock()
        private var value = false
        var isSet: Bool { lock.withLock { value } }
        func set() { lock.withLock { value = true } }
    }
}
