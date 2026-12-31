import ConduitHelpers
import Foundation

/// Starts a phone call for a number typed on this Mac, or for somebody in the phone's contacts. The phone dials; from then on it is a call like any other.
@MainActor
final class CallStarter: ObservableObject {
    @Published private(set) var own = OwnCall()
    @Published private(set) var status: ToastStatus?
    /// What the window for it starts with.
    @Published var text = ""
    @Published private(set) var search = ContactSearch()
    /// Asks the phone who fits; an empty text means its favourites.
    var find: (String) async -> ContactSearch.Answer = { _ in .failed }
    /// How the phone's call stands; nil: it does not say.
    var phase: () -> CallMenu.Phase? = { nil }
    /// The phone tells about its calls, and they show here.
    var showsCalls: () -> Bool = { false }
    var onChange: () -> Void = {}
    private var waiting: Task<Void, Never>?
    private var looking: Task<Void, Never>?
    private var asking: Task<Void, Never>?
    private var phone: String?

    var isBusy: Bool { own.isStarting }

    func call(_ number: PhoneNumber) {
        guard !isBusy else { return }
        guard phase() ?? .idle == .idle else { return status = .problem(OwnCall.inCall) }
        guard let serial = AdbTarget.shared.streamingSerial else { return status = .problem(OwnCall.noWay) }
        waiting?.cancel()
        own.start(number, name: search.name(of: number))
        status = .working("Calling \(own.who ?? number.shown)…")
        waiting = Task {
            do {
                _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.call(number), timeout: 10)
            } catch {
                guard !Task.isCancelled else { return }
                return fail((error as? PhoneShellError)?.isUnresolved == true ? OwnCall.noPhone : OwnCall.refused)
            }
            guard showsCalls() else {
                own.giveUp()
                return status = .done(OwnCall.onPhone)
            }
            try? await Task.sleep(for: .seconds(OwnCall.patience))
            guard !Task.isCancelled, own.isStarting else { return }
            own.late()
            status = .problem(OwnCall.slow)
            try? await Task.sleep(for: .seconds(OwnCall.longPatience - OwnCall.patience))
            if !Task.isCancelled { own.giveUp() }
        }
    }

    // MARK: People

    /// After every change of `text`, and when the window opens.
    func typed() {
        forgetStatus()
        guard let query = search.typed(text) else { return }
        looking?.cancel()
        looking = Task {
            var query = query
            if !query.isEmpty { try? await Task.sleep(for: .seconds(ContactSearch.pause)) }
            while !Task.isCancelled {
                let answer = await find(query)
                guard !Task.isCancelled else { return }
                let wasClosed = search.answer == .notAllowed
                if answer == .notAllowed || wasClosed && answer == .failed {
                    // The phone's user may allow it at any moment, also without being asked from here.
                    if !wasClosed { search.answered(answer, for: query) }
                    try? await Task.sleep(for: .seconds(1.5))
                } else if !wasClosed || query == search.asked {
                    if wasClosed { forgetStatus() }
                    return search.answered(answer, for: query)
                }
                // Something else may have been typed meanwhile.
                query = search.asked ?? query
            }
        }
    }

    /// Only fills in the number.
    func pick(_ person: ContactMatch) {
        guard !isBusy else { return }
        looking?.cancel()
        search.pick(person)
        text = person.number.shown
    }

    func move(by step: Int) { search.move(by: step) }

    /// The phone shows its own question; nothing is allowed from here. Until it is answered, `typed` goes on looking.
    func askPhoneForContacts() {
        guard !isBusy else { return }
        guard let serial = AdbTarget.shared.streamingSerial else { return status = .problem(ContactSearch.byHand) }
        asking?.cancel()
        status = .working(ContactSearch.asking)
        asking = Task {
            if (try? await PhoneShell.run(serial: serial, PhoneShellCommand.askForContacts(), timeout: 10)) != nil {
                try? await Task.sleep(for: .seconds(ContactSearch.patience))
            }
            if !Task.isCancelled, !isBusy, search.answer == .notAllowed { status = .problem(ContactSearch.byHand) }
        }
    }

    /// The window is closed: nobody's name stays here.
    func forgetPeople() {
        looking?.cancel()
        asking?.cancel()
        search = ContactSearch()
    }

    /// After every news of the phone's call.
    func follow(_ phase: CallMenu.Phase?, isIncoming: Bool) {
        let before = own
        var next = own
        next.phone(phase, isIncoming: isIncoming)
        guard next != before else { return }
        own = next
        if next.isUp {
            waiting?.cancel()
            (status, text) = (nil, "")
        }
    }

    /// The call goes with its phone. Says nothing new most of the time.
    func phoneInUse(_ peerId: String?) {
        guard peerId != phone else { return }
        phone = peerId
        waiting?.cancel()
        (own, status) = (OwnCall(), nil)
        forgetPeople()
    }

    func forgetStatus() { if !isBusy { status = nil } }

    private func fail(_ why: String) {
        own.giveUp()
        status = .problem(why)
        onChange()
    }
}
