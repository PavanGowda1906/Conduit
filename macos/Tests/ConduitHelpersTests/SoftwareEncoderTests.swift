import Foundation
import Testing
@testable import ConduitHelpers

@Suite struct SoftwareEncoderTests {
    /// Android 11 on an Exynos 7870 (scrcpy 5.0.1).
    private let android11 = """
    [server] INFO: List of video encoders:
        --video-codec=h264 --video-encoder=OMX.Exynos.AVC.Encoder         (hw) [vendor]
        --video-codec=h264 --video-encoder=OMX.google.h264.encoder        (hybrid)
        --video-codec=h265 --video-encoder=OMX.Exynos.HEVC.Encoder        (hw) [vendor]
        --video-codec=vp8 --video-encoder=OMX.google.vp8.encoder          (hybrid)
    """

    @Test func picksAndroidsOwnH264Encoder() {
        #expect(SoftwareEncoder.pick(fromListing: android11) == "OMX.google.h264.encoder")
        let newer = """
            --video-codec=h264 --video-encoder=c2.qti.avc.encoder             (hw) [vendor]
            --video-codec=h264 --video-encoder=OMX.google.h264.encoder        (sw) (alias for c2.android.avc.encoder)
            --video-codec=h264 --video-encoder=c2.android.avc.encoder         (sw)
        """
        #expect(SoftwareEncoder.pick(fromListing: newer) == "c2.android.avc.encoder")
        #expect(SoftwareEncoder.pick(fromListing: "--video-codec=h264 --video-encoder=c2.qti.avc.encoder (hw)") == nil)
        #expect(SoftwareEncoder.pick(fromListing: "--video-codec=h265 --video-encoder=c2.android.hevc.encoder (sw)") == nil)
        #expect(SoftwareEncoder.pick(fromListing: "--video-codec=h264 --video-encoder=OMX.google.$(id) (sw)") == nil)
        #expect(SoftwareEncoder.pick(fromListing: "") == nil)
    }

    @Test func theServersEncoderErrorIsNoticed() {
        #expect(ScrcpyNotice.parse(line: "[server] ERROR: Capture/encoding error: java.lang.IllegalStateException: null") == .encoderFailed)
        #expect(ScrcpyNotice.parse(line: "[server] ERROR: Could not invoke method") == nil)
        #expect(ScrcpyNotice.parse(line: "[server] INFO: Retrying with -m1600...") == nil)
    }

    @Test func aMissingSoundEncoderIsNoticed() {
        #expect(ScrcpyNotice.parse(line: "java.lang.IllegalArgumentException: Failed to initialize audio/opus, error 0xfffffffe")
            == .soundEncoderMissing)
        #expect(ScrcpyNotice.parse(line: "java.lang.IllegalArgumentException: Failed to initialize video/avc, error 0xfffffffe") == nil)
    }

    /// Only these say that a remembered encoder is no good. Any other failed start keeps it: trying the
    /// broken one again costs seconds and restarts the phone's media service. Linux: `blames_the_encoder`.
    @Test func aMissingEncoderIsToldFromOtherFailures() {
        for line in ["Video encoder 'OMX.google.h264.encoder' for h264 not found",
                     "Video encoder type for \"c2.android.avc.encoder\" (video/avc) does not match codec type (video/hevc)",
                     "Could not create video encoder 'OMX.google.h264.encoder' for h264"] {
            #expect(ScrcpyNotice.parse(line: "[server] ERROR: " + line) == .encoderMissing)
        }
        for line in ["ERROR: Server connection failed", "Aborted ", "[server] ERROR: Audio encoder 'x' for opus not found",
                     "[server] INFO: Video encoder 'x' for h264 not found"] {
            #expect(ScrcpyNotice.parse(line: line) == nil)
        }
    }

    /// One failure is normal: scrcpy then asks for a size the encoder can do. Twice right after the
    /// start means the encoder itself is broken.
    @Test func onlyRepeatedFailuresRightAfterTheStartCount() {
        func falls(_ n: Int, _ s: TimeInterval, software: Bool = false, recording: Bool = false) -> Bool {
            SoftwareEncoder.shouldTakeOver(failures: n, secondsSinceStart: s, alreadyUsed: software, isRecording: recording)
        }
        #expect(!falls(1, 1))
        #expect(falls(2, 1))
        #expect(falls(3, 14))
        #expect(!falls(2, 60), "hours into a mirror it is something else")
        #expect(!falls(2, 1, software: true))
        #expect(!falls(2, 1, recording: true), "a second start would write over the recording")
    }

    @Test func isRememberedPerPhoneForAMonth() {
        var m = SoftwareEncoderMemory()
        let day: TimeInterval = 86_400
        let t = Date(timeIntervalSince1970: 1_000_000)
        m.remember("OMX.google.h264.encoder", for: "j6", at: t)
        #expect(m.name(for: "j6", at: t + day) == "OMX.google.h264.encoder")
        #expect(m.name(for: "vivo", at: t) == nil)
        // A system update may repair the encoder: it is tried again.
        #expect(m.name(for: "j6", at: t + 31 * day) == nil)
        #expect(m.name(for: "j6", at: t - day) == nil, "the clock went back")
        #expect(SoftwareEncoderMemory(data: m.data) == m)
        #expect(SoftwareEncoderMemory(data: Data("junk".utf8)) == SoftwareEncoderMemory())
        #expect(SoftwareEncoderMemory(data: nil) == SoftwareEncoderMemory())
        m.forget("j6")
        #expect(m == SoftwareEncoderMemory())
        m.remember("bad name;", for: "j6", at: t)
        #expect(m == SoftwareEncoderMemory())
    }
}
