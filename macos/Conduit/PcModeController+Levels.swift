import ConduitHelpers

/// Absolute volume and brightness for the level shortcuts, each followed by what the phone has then.
extension PcModeController {
    private func levelSerial() throws -> String {
        guard let serial = sessionSerial else { throw PhoneShellError.failed("PC Mode is not running") }
        return serial
    }

    /// `cmd audio` first: OriginOS ignores `media_session --set`. Older Android versions only know that one,
    /// and some say nothing at all about a command they lack.
    func setVolume(to level: Int) async throws -> MediaVolume? {
        let serial = try levelSerial()
        do {
            _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.setMediaVolume(level), timeout: 3)
            if let now = await volumeLevel(), now.level == level { return now }
        } catch let error as PhoneShellError where error.isUnknownCommand {}
        _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.setMediaVolumeLegacy(level), timeout: 3)
        return await volumeLevel()
    }

    /// The brightness of the phone's own screen; nil when it can't be read.
    func brightnessLevel() async -> PhoneLevel? {
        guard let serial = sessionSerial,
              let out = try? await PhoneShell.run(serial: serial, PhoneShellCommand.brightnessGet, timeout: 3) else { return nil }
        return PhoneBrightness.parse(out)
    }

    func setBrightness(to level: Int) async throws {
        let serial = try levelSerial()
        // Noted before the first change, so it comes back also after a crash or a pulled cable.
        if !adaptiveNoted {
            try await freeform.noteAdaptiveBrightness(serial: serial)
            adaptiveNoted = true
        }
        let out = try await PhoneShell.run(serial: serial, PhoneShellCommand.setBrightness(level), timeout: 6)
        // Somebody switched it on again on the phone meanwhile.
        if PhoneShellCommand.adaptiveWasOn(out) { try await freeform.markAdaptiveBrightnessOff(serial: serial) }
    }
}
