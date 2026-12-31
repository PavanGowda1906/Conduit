import Testing
@testable import ConduitHelpers

@Suite struct PhoneNumberTests {
    @Test(arguments: [("+49 (0)30 123-456", "+4930123456"), ("(212) 555-0100", "2125550100"), ("01.23.45.67.89", "0123456789"),
                      ("tel:+15550100", "+15550100"), ("  98450 12345\n", "9845012345"), ("121", "121"), ("030/123456", "030123456"),
                      ("212.555.0100", "2125550100"), ("(0)30 123456", "030123456")])
    func isReadAsPeopleWriteIt(_ typed: String, _ dial: String) { #expect(PhoneNumber(typed)?.dial == dial) }

    @Test(arguments: ["", "12", "*#06#", "*21*0301234#", "#31#030123456", "030 12345x", "ring 0301234", "31.12.2026", "2026-12-31", "1/2/26", "192.168.1.20",
                      "1234567890123456", "+", "030+123", "٠٣٠١٢٣٤", "030;12345", "030,,1", "030 $(id)", "1.5"])
    func anythingElseIsNone(_ typed: String) { #expect(PhoneNumber(typed) == nil) }

    @Test func nothingButDigitsReachesThePhone() throws {
        let number = try #require(PhoneNumber("+1 (212) 555-0100"))
        #expect(PhoneShellCommand.call(number) == ["cmd", "activity", "start-activity", "-a", "android.intent.action.CALL", "-d", "tel:+12125550100"])
        #expect(number.shown == "+1 (212) 555-0100")
        #expect(PhoneShellOutput.isUnresolved("Error: Activity not started, unable to resolve Intent { act=android.intent.action.CALL }"))
    }

    @Test func aCallStartedHereLastsUntilThePhoneSaysItIsOver() throws {
        let number = try #require(PhoneNumber("0301234567"))
        var call = OwnCall()
        call.phone(.talking, isIncoming: false)
        #expect(call == OwnCall(), "started on the phone")
        call.start(number)
        call.phone(.idle, isIncoming: false)
        #expect(call.number == number && !call.isUp, "not yet")
        call.phone(.ringing, isIncoming: true)
        #expect(!call.isUp, "somebody else calls")
        call.phone(.talking, isIncoming: false)
        call.giveUp()
        call.phone(nil, isIncoming: false)
        #expect(call.isUp && call.number == number, "the connection blinks")
        call.phone(.idle, isIncoming: false)
        #expect(call == OwnCall())
        call.start(number)
        call.late()
        #expect(!call.isStarting, "another try is allowed")
        call.phone(.talking, isIncoming: false)
        #expect(call.isUp, "the phone had asked for the SIM card")
        call.start(number)
        call.giveUp()
        #expect(call == OwnCall())
    }
}
