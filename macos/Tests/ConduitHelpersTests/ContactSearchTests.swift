import ConduitHelpers
import Testing

@Suite struct ContactSearchTests {
    private func one(_ name: String, _ number: String, _ kind: String = "") -> ContactMatch {
        ContactMatch(name: name, number: number, kind: kind, isFavourite: false)!
    }

    @Test func somebodyWhoCantBeCalledFromHereIsNotListed() {
        #expect(ContactMatch(name: "Voicemail", number: "*86", kind: "", isFavourite: false) == nil)
        #expect(ContactMatch(name: "", number: "555 0102", kind: "", isFavourite: false) == nil)
        #expect(one("Ana", "+34 600 000 001", "Mobile").line == "Mobile · +34 600 000 001")
        #expect(one("Ana", "12-34-5678").number.dial == "12345678", "written like a date")
        #expect(!"\(one("Ana", "555 0102"))".contains("Ana"))
    }

    @Test func onlyTheNewestAnswerCounts() {
        var s = ContactSearch()
        #expect(s.typed("") == "", "the favourites")
        #expect(s.typed("a") == "a")
        #expect(s.typed("an ") == "an")
        #expect(s.typed("an") == nil, "asked already")
        s.answered(.people([one("Abe", "555 0101")]), for: "a")
        #expect(s.people.isEmpty)
        s.answered(.people([one("Ana", "555 0102")]), for: "an")
        #expect(s.people.count == 1 && s.selected == 0)
    }

    @Test func returnPicksFirstAndOnlyThenCalls() {
        var s = ContactSearch()
        let (ana, ben) = (one("Ana", "555 0102"), one("Anan", "555 0103"))
        _ = s.typed("an")
        #expect(s.enter("an") == .nothing, "nobody is there yet")
        s.answered(.people([ana, ben]), for: "an")
        s.move(by: 1)
        #expect(s.enter("an") == .pick(ben))
        _ = s.typed("ana")
        #expect(s.enter("ana") == .nothing, "the list is from before the last key")
        s.answered(.people([ana]), for: "ana")
        s.pick(ana)
        #expect(s.typed(ana.number.shown) == nil, "its own number is in the field")
        #expect(s.enter(ana.number.shown) == .call)
        #expect(s.name(of: ana.number) == "Ana")
        #expect(s.typed("555 01") == "555 01" && s.picked == nil)
    }

    @Test func aTypedNumberIsCalledAsBefore() {
        var s = ContactSearch()
        _ = s.typed("5550102")
        #expect(s.enter("5550102") == .call, "without waiting for the phone")
        s.answered(.people([one("Ana", "555 0102 33")]), for: "5550102")
        #expect(s.selected == nil && s.enter("5550102") == .call)
        s.move(by: 1)
        #expect(s.enter("5550102") == .pick(s.people[0]))
    }

    @Test func theArrowsStayInTheList() {
        var s = ContactSearch()
        s.move(by: 1)
        #expect(s.selected == nil)
        _ = s.typed("")
        s.answered(.people([one("Ana", "555 0102"), one("Ben", "555 0103")]), for: "")
        #expect(s.selected == nil, "favourites: nobody is chosen by opening the window")
        s.move(by: -1)
        #expect(s.selected == 1)
        s.move(by: 1)
        #expect(s.selected == 1)
    }

    @Test func aPhoneThatMayNotOrCanNotIsAskedOnce() {
        for answer in [ContactSearch.Answer.notAllowed, .tooOld] {
            var s = ContactSearch()
            _ = s.typed("")
            s.answered(answer, for: "")
            #expect(s.typed("an") == nil && s.asked == "an")
            #expect(s.enter("5550102") == .call)
        }
    }

    @Test func twoPeopleWithOneNumberAreNotMixedUp() {
        var s = ContactSearch()
        _ = s.typed("555")
        s.answered(.people([one("Ana", "555 0102"), one("Ben", "555 0102")]), for: "555")
        #expect(s.name(of: PhoneNumber("5550102")!) == nil)
        s.pick(s.people[1])
        #expect(s.name(of: PhoneNumber("5550102")!) == "Ben")
    }

    @Test func aCallKnowsWhomItGoesTo() {
        var call = OwnCall()
        call.start(PhoneNumber("5550102")!, name: "Ana")
        #expect(call.who == "Ana")
        call.start(PhoneNumber("5550102")!)
        #expect(call.who == "5550102")
    }
}
