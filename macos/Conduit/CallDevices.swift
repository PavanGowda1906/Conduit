import CoreAudio
import ConduitHelpers
import Foundation

/// The microphones and speakers of this Mac, and the ones the user wants for calls. Asks macOS alone: whatever other sound programs are installed only
/// adds to the list.
@MainActor
final class CallDevices: ObservableObject {
    @Published private(set) var microphones = CallDevices.saved(.callMicrophone)
    @Published private(set) var speakers = CallDevices.saved(.callSpeakers)
    /// A choice, a device that came or went, or another one in macOS.
    var onChange: () -> Void = {}

    private var list: SoundDeviceList?

    /// What a call is to use. Those that aren't there are left to macOS.
    var wanted: CallVoice.Devices { .init(microphone: microphones.used?.id, speakers: speakers.used?.id) }

    /// During a call, when a chosen one isn't there.
    var goneLine: String? { speakers.goneLine("plays on") ?? microphones.goneLine("listens with") }

    /// From here on the lists are right. The first time has to be before a call uses the microphone (`SoundDevice.isMicrophone`).
    func start() {
        guard list == nil else { return }
        let list = SoundDeviceList { [weak self] found in Task { @MainActor in self?.found(found) } }
        self.list = list
        list.start()
    }

    func listen(with device: SoundDevice?) {
        microphones.wanted = device
        keep(device, .callMicrophone)
    }

    func play(on device: SoundDevice?) {
        speakers.wanted = device
        keep(device, .callSpeakers)
    }

    /// Once told, FineTune no longer follows macOS for Conduit, so from then on it hears of that too.
    func tellFineTune() {
        let key = DefaultsKey.callSpeakersTold.rawValue
        guard speakers.wanted != nil || UserDefaults.standard.bool(forKey: key), let device = speakers.used ?? speakers.usual else { return }
        UserDefaults.standard.set(true, forKey: key)
        FineTune.play(on: device)
    }

    private func keep(_ device: SoundDevice?, _ key: DefaultsKey) {
        UserDefaults.standard.set(device?.saved, forKey: key.rawValue)
        onChange()
    }

    private static func saved(_ key: DefaultsKey) -> SoundDeviceChoice {
        SoundDeviceChoice(wanted: SoundDevice(saved: UserDefaults.standard.stringArray(forKey: key.rawValue)))
    }

    private func found(_ found: SoundDeviceList.Found) {
        let before = (microphones, speakers)
        (microphones.all, microphones.usual) = (found.microphones, found.usualMicrophone)
        (speakers.all, speakers.usual) = (found.speakers, found.usualSpeakers)
        if before != (microphones, speakers) { onChange() }
    }
}

/// Reads the devices from Core Audio on a queue of its own, now and whenever they change.
final class SoundDeviceList: @unchecked Sendable {
    struct Found: Equatable, Sendable {
        var microphones: [SoundDevice] = []
        var speakers: [SoundDevice] = []
        var usualMicrophone: SoundDevice?
        var usualSpeakers: SoundDevice?
    }

    private let queue = DispatchQueue(label: "conduit.call.devices", qos: .utility)
    private let onFound: @Sendable (Found) -> Void
    // On `queue`.
    private var last: Found?
    private var isWaiting = false
    /// Devices that could listen when they were first seen.
    private var listeners: Set<String> = []
    private var seen: Set<String> = []

    init(onFound: @escaping @Sendable (Found) -> Void) { self.onFound = onFound }

    /// For as long as the app runs.
    func start() {
        queue.async { [self] in
            for selector in [kAudioHardwarePropertyDevices, kAudioHardwarePropertyDefaultInputDevice, kAudioHardwarePropertyDefaultOutputDevice] {
                var address = CoreAudioDevice.address(selector)
                AudioObjectAddPropertyListenerBlock(AudioObjectID(kAudioObjectSystemObject), &address, queue) { [weak self] _, _ in self?.changed() }
            }
            read()
        }
    }

    /// One headset is several changes.
    private func changed() {
        guard !isWaiting else { return }
        isWaiting = true
        queue.asyncAfter(deadline: .now() + 0.2) { [self] in
            isWaiting = false
            read()
        }
    }

    private func read() {
        var found = Found()
        let usual = (CoreAudioDevice.usual(isInput: true), CoreAudioDevice.usual(isInput: false))
        for device in CoreAudioDevice.all() where !device.isHidden {
            guard let id = device.uid, let name = device.name else { continue }
            let known = SoundDevice(id: id, name: name, isOwn: device.isOwn)
            let inputs = device.streamKinds(isInput: true), outputs = device.streamKinds(isInput: false)
            if seen.insert(id).inserted, !inputs.isEmpty, outputs.isEmpty || !CallVoice.hasListened { listeners.insert(id) }
            if SoundDevice.isMicrophone(inputs: inputs, outputs: outputs, wasOne: listeners.contains(id)) {
                found.microphones.append(known)
                if device == usual.0 { found.usualMicrophone = known }
            }
            if !outputs.isEmpty {
                found.speakers.append(known)
                if device == usual.1 { found.usualSpeakers = known }
            }
        }
        guard found != last else { return }
        last = found
        onFound(found)
    }
}

/// A device in Core Audio, for as long as it is there. Asks another process, so never on the main thread.
struct CoreAudioDevice: Equatable {
    let id: AudioDeviceID

    static func address(_ selector: AudioObjectPropertySelector, _ scope: AudioObjectPropertyScope = kAudioObjectPropertyScopeGlobal) -> AudioObjectPropertyAddress {
        AudioObjectPropertyAddress(mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain)
    }

    static func all() -> [CoreAudioDevice] { objects(AudioObjectID(kAudioObjectSystemObject), address(kAudioHardwarePropertyDevices)).map(CoreAudioDevice.init) }

    static func usual(isInput: Bool) -> CoreAudioDevice? {
        number(AudioObjectID(kAudioObjectSystemObject), isInput ? kAudioHardwarePropertyDefaultInputDevice : kAudioHardwarePropertyDefaultOutputDevice)
            .flatMap { $0 == kAudioObjectUnknown ? nil : CoreAudioDevice(id: $0) }
    }

    /// Nil: not connected.
    static func with(uid: String) -> CoreAudioDevice? {
        var address = address(kAudioHardwarePropertyTranslateUIDToDevice), uid = uid as CFString, device = AudioDeviceID(kAudioObjectUnknown)
        var size = UInt32(MemoryLayout<AudioDeviceID>.size)
        let status = withUnsafeMutablePointer(to: &uid) {
            AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &address, UInt32(MemoryLayout<CFString>.size), $0, &size, &device)
        }
        return status == noErr && device != kAudioObjectUnknown ? CoreAudioDevice(id: device) : nil
    }

    var uid: String? { Self.text(id, kAudioDevicePropertyDeviceUID) }
    var name: String? { Self.text(id, kAudioObjectPropertyName) }

    /// Hidden by its maker, or put together from others, by macOS for a program or by the user: the echo removal takes none of those.
    var isHidden: Bool {
        Self.number(id, kAudioDevicePropertyIsHidden) == 1
            || [kAudioDeviceTransportTypeAggregate, kAudioDeviceTransportTypeAutoAggregate].contains(Self.number(id, kAudioDevicePropertyTransportType) ?? 0)
    }

    /// The Mac's own microphone or speakers, and not what is plugged into its headphone socket.
    var isOwn: Bool {
        guard Self.number(id, kAudioDevicePropertyTransportType) == kAudioDeviceTransportTypeBuiltIn else { return false }
        return [(kAudioObjectPropertyScopeInput, UInt32(0x696D_6963)), (kAudioObjectPropertyScopeOutput, 0x6973_706B)].contains { scope, kind in
            Self.number(id, kAudioDevicePropertyDataSource, scope) == kind // 'imic', 'ispk'
        }
    }

    func streamKinds(isInput: Bool) -> [UInt32] {
        Self.objects(id, Self.address(kAudioDevicePropertyStreams, isInput ? kAudioObjectPropertyScopeInput : kAudioObjectPropertyScopeOutput))
            .map { Self.number($0, kAudioStreamPropertyTerminalType) ?? 0 }
    }

    private static func objects(_ of: AudioObjectID, _ address: AudioObjectPropertyAddress) -> [AudioObjectID] {
        var address = address, size: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(of, &address, 0, nil, &size) == noErr, size > 0 else { return [] }
        var ids = [AudioObjectID](repeating: 0, count: Int(size) / MemoryLayout<AudioObjectID>.size)
        guard AudioObjectGetPropertyData(of, &address, 0, nil, &size, &ids) == noErr else { return [] }
        return Array(ids.prefix(Int(size) / MemoryLayout<AudioObjectID>.size))
    }

    private static func number(_ of: AudioObjectID, _ selector: AudioObjectPropertySelector,
                               _ scope: AudioObjectPropertyScope = kAudioObjectPropertyScopeGlobal) -> UInt32? {
        var address = address(selector, scope), value: UInt32 = 0, size = UInt32(MemoryLayout<UInt32>.size)
        return AudioObjectGetPropertyData(of, &address, 0, nil, &size, &value) == noErr ? value : nil
    }

    private static func text(_ of: AudioObjectID, _ selector: AudioObjectPropertySelector) -> String? {
        var address = address(selector), value: Unmanaged<CFString>?, size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
        guard AudioObjectGetPropertyData(of, &address, 0, nil, &size, &value) == noErr else { return nil }
        return value?.takeRetainedValue() as String?
    }
}
