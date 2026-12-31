import Foundation

/// One number of a person in the phone's contacts. Memory only.
public struct ContactMatch: Equatable, Sendable, Identifiable, CustomStringConvertible {
    public let name: String
    public let kind: String
    public let isFavourite: Bool
    public let number: PhoneNumber

    /// Nil: nothing that can be called from here.
    public init?(name: String, number: String, kind: String, isFavourite: Bool) {
        // The way some countries write a number looks like a date.
        guard !name.isEmpty, let number = PhoneNumber(number) ?? PhoneNumber(number.filter { "+0123456789".contains($0) }) else { return nil }
        (self.name, self.kind, self.isFavourite, self.number) = (name, kind, isFavourite, number)
    }

    public var id: String { name + "\u{1F}" + number.dial }
    public var line: String { kind.isEmpty ? number.shown : "\(kind) · \(number.shown)" }
    /// So that no log line can carry a name or a number.
    public var description: String { "ContactMatch(…)" }
}

/// Finding people by name in "Call a number": the phone looks, a moment after the last key, and sends the few that fit.
/// Return first picks somebody, and only then calls. `contact_search.rs` in the Linux app does the same.
public struct ContactSearch: Equatable, Sendable {
    public enum Answer: Equatable, Sendable {
        case people([ContactMatch])
        /// The user hasn't switched it on, on the phone.
        case notAllowed
        /// The app on the phone doesn't know this yet.
        case tooOld
        case failed
    }

    public enum Enter: Equatable, Sendable { case pick(ContactMatch), call, nothing }

    /// After the last key.
    public static let pause = 0.25
    public static let limit: UInt8 = 20
    /// For the answer on the phone.
    public static let patience = 60.0

    public private(set) var answer: Answer?
    public private(set) var selected: Int?
    public private(set) var picked: ContactMatch?
    /// What the phone was asked for last, and what `answer` belongs to.
    public private(set) var asked: String?
    private var answered: String?

    public init() {}

    public var people: [ContactMatch] { if case .people(let p)? = answer { return p } else { return [] } }

    /// What to ask the phone now that `text` is in the field; nil: nothing new.
    public mutating func typed(_ text: String) -> String? {
        if let picked, picked.number.shown == text { return nil }
        picked = nil
        let query = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard query != asked else { return nil }
        asked = query
        return answer == .notAllowed || answer == .tooOld ? nil : query
    }

    /// Only the newest question counts.
    public mutating func answered(_ answer: Answer, for query: String) {
        guard query == asked, picked == nil else { return }
        (self.answer, answered) = (answer, query)
        // Return calls a number that was typed in full. Somebody it also fits has to be chosen.
        selected = people.isEmpty || query.isEmpty || PhoneNumber(query) != nil ? nil : 0
    }

    public mutating func move(by step: Int) {
        guard !people.isEmpty else { return }
        picked = nil
        selected = min(max((selected ?? (step > 0 ? -1 : people.count)) + step, 0), people.count - 1)
    }

    /// Return, with `text` in the field.
    public func enter(_ text: String) -> Enter {
        if picked == nil, let selected, people.indices.contains(selected) {
            // Not somebody from the list before the last key.
            return answered == asked ? .pick(people[selected]) : .nothing
        }
        return PhoneNumber(text) == nil ? .nothing : .call
    }

    /// Its number belongs in the field then.
    public mutating func pick(_ person: ContactMatch) {
        picked = person
        selected = people.firstIndex(of: person)
    }

    /// Who has the number that is about to be called.
    public func name(of number: PhoneNumber) -> String? {
        if let picked, picked.number.dial == number.dial { return picked.name }
        let names = Set(people.filter { $0.number.dial == number.dial }.map(\.name))
        return names.count == 1 ? names.first : nil
    }

    // MARK: Words

    /// In place of the list.
    public func hint(_ text: String) -> String? {
        switch answer {
        case .tooOld: return "To find people by name, update Conduit on your phone."
        case .failed: return PhoneNumber(text) == nil ? "The phone didn't answer. You can type the number." : nil
        case .people(let p) where p.isEmpty:
            return text.trimmingCharacters(in: .whitespaces).isEmpty ? "Type a name or a number" : PhoneNumber(text) == nil ? "Nobody found" : nil
        default: return nil
        }
    }

    public static let field = "Name or number"
    public static let allowTitle = "Find people by name"
    public static let allowDetail = "Your phone asks you first. It then sends only the few that fit, and nothing is saved here."
    public static let allow = "Allow on the phone"
    public static let asking = "Answer the question on your phone"
    public static let byHand = "On the phone, open Conduit › Settings › Calls and turn on “Contacts for calls”"
}
