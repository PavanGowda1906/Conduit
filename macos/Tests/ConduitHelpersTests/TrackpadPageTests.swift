import ConduitHelpers
import Testing

@Suite struct TrackpadPageTests {
    @Test func whatThePhoneSaysCounts() {
        #expect(TrackpadPage.text(answer: "Physical size: 1080x2408\nPhysical density: 440\n") == "393 1080\n")
        #expect(TrackpadPage.text(answer: "Physical size: 1080x2408\nPhysical density: 440\nOverride density: 396\n") == "436 1080\n",
                "bigger text and icons")
        #expect(TrackpadPage.text(answer: "Physical size: 1440x3200\nOverride size: 1080x2400\nPhysical density: 560\nOverride density: 420\n")
            == "411 1080\n", "a lower resolution than the screen has")
        #expect(TrackpadPage.text(answer: "Physical size: 2560x1600\r\nPhysical density: 320\r\n") == "800 1600\n", "a tablet, lying")
    }

    @Test func noAnswerIsNone() {
        for answer in ["", "error: closed", "Physical size: 1080x2408", "Physical density: 440", "Physical size: 1080x2408\nPhysical density: 0"] {
            #expect(TrackpadPage.text(answer: answer) == nil)
        }
    }

    @Test func aDisplayOfItsOwn() {
        #expect(TrackpadPage.text(width: 1920, height: 1080, dpi: 160) == "1080 1080\n")
        #expect(TrackpadPage.text(width: 1920, height: 1080, dpi: 0) == nil)
    }
}
