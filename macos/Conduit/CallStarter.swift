import ConduitHelpers
import Foundation

/// Starts a phone call for a number typed on this Mac. The phone dials; from then on it is a call like any other.
@MainActor
final class CallStarter: ObservableObject {
    @Published private(set) var own = OwnCall()
    @Published private(set) var status: ToastStatus?
    /// What the window for it starts with.
    @Published var text = ""
    /// How the phone's call stands; nil: it does not say.
    var phase: () -> CallMenu.Phase? = { nil }
    /// The phone tells about its calls, and they show here.
    var showsCalls: () -> Bool = { false }
    var onChange: () -> Void = {}
    private var waiting: Task<Void, Never>?
    private var phone: String?

    var isBusy: Bool { own.isStarting }

    func call(_ number: PhoneNumber) {
        guard !isBusy else { return }
        guard phase() ?? .idle == .idle else { return status = .problem(OwnCall.inCall) }
        guard let serial = AdbTarget.shared.streamingSerial else { return status = .problem(OwnCall.noWay) }
        waiting?.cancel()
        own.start(number)
        status = .working("Calling \(number.shown)…")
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
    }

    func forgetStatus() { if !isBusy { status = nil } }

    private func fail(_ why: String) {
        own.giveUp()
        status = .problem(why)
        onChange()
    }
}
