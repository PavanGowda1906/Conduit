import AppKit
import ConduitHelpers

/// Several phones: the list every switcher shows, renaming, "Pair Again", and offering another phone (or
/// switching to it, when the user asked for that) while the one in use is gone. The rules are in
/// `PhoneSwitching`; pairing and switching themselves stay in `PairingController`.
@MainActor
final class PhoneSwitchController: ObservableObject {
    /// Settings: switch without asking when the phone in use is gone and another one is nearby.
    @Published var switchesAutomatically: Bool {
        didSet {
            guard switchesAutomatically != oldValue else { return }
            UserDefaults.standard.set(switchesAutomatically, forKey: DefaultsKey.switchPhoneAutomatically.rawValue)
        }
    }

    private let tunnel: TunnelModel
    private let pairing: PairingController
    private let lanDiscovery: LanDiscoveryController
    /// The phone that would be offered, and the wait before that.
    private var candidate: String?
    private var wait: Task<Void, Never>?
    /// Offered, or tried, since a phone was last connected: once is enough.
    private var tried: Set<String> = []
    private var hadSession = false
    private var toast: HandoffToastPanel?

    init(tunnel: TunnelModel, pairing: PairingController, lanDiscovery: LanDiscoveryController) {
        self.tunnel = tunnel
        self.pairing = pairing
        self.lanDiscovery = lanDiscovery
        switchesAutomatically = UserDefaults.standard.bool(forKey: DefaultsKey.switchPhoneAutomatically.rawValue)
    }

    // MARK: The list

    var phones: [PhoneEntry] {
        PhoneSwitching.entries(SessionSecretStore.roster, inUse: pairing.pairedPeerId,
                               nearby: lanDiscovery.nearbyPhones, cable: tunnel.cable)
    }

    var others: [PhoneEntry] { phones.filter { !$0.isInUse } }

    var link: PhoneLink {
        switch tunnel.state {
        case .active: return .active(badge: tunnel.routeBadge)
        case .disconnected: return .stopped
        default: return .trying(problem: tunnel.connectionProblem.flatMap(Self.inShort), hadSession: hadSession)
        }
    }

    /// The phone in use refused this Mac's key.
    var needsPairingAgain: Bool { tunnel.state != .active && tunnel.connectionProblem == .authRejected }

    func line(_ phone: PhoneEntry) -> String {
        PhoneSwitching.line(phone, link: link, rejected: needsPairingAgain, now: Date())
    }

    private static func inShort(_ problem: ConnectionProblem) -> String? {
        switch problem {
        case .pausedOnPhone: return "Paused on the phone"
        case .turnedOffOnPhone: return "Turned off on the phone"
        case .localNetworkBlocked: return "Blocked by macOS"
        case .connectionRefused: return "The phone refuses the connection"
        case .authRejected, .noLanAddress, .phoneUnreachable, .usbUnavailable, .other: return nil
        }
    }

    // MARK: Actions

    func use(_ peerId: String) {
        toast?.dismiss()
        Task { await pairing.switchPhone(to: peerId) }
    }

    /// The `n`th phone of the list (its number key). False: there is none.
    @discardableResult
    func use(number n: Int) -> Bool {
        switch PhoneSwitching.nth(n, of: phones) {
        case .phone(let peerId): use(peerId)
        case .alreadyInUse: break
        case .none: return false
        }
        return true
    }

    /// Opens the QR code. When the phone that scans it may be this one, the user is asked, and the new
    /// pairing takes the old one's place.
    func pairAgain(_ peerId: String) { pairing.presentQrPairing(again: peerId) }

    /// Asks for a name; an empty one goes back to the phone's own. Only this Mac knows it.
    func askRename(_ peerId: String) {
        guard let phone = phones.first(where: { $0.peerId == peerId }) else { return }
        if #available(macOS 14.0, *) { NSApp.activate() } else { NSApp.activate(ignoringOtherApps: true) }
        let alert = NSAlert()
        alert.messageText = "Rename Phone"
        alert.informativeText = "The name shows on this Mac only."
        alert.addButton(withTitle: "Rename")
        alert.addButton(withTitle: "Cancel")
        let input = NSTextField(frame: NSRect(x: 0, y: 0, width: 260, height: 24))
        input.stringValue = phone.name
        input.placeholderString = phone.ownName ?? phone.name
        input.setAccessibilityLabel("Name on this Mac")
        alert.accessoryView = input
        alert.window.initialFirstResponder = input
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        pairing.rename(peerId, to: input.stringValue)
    }

    func askUnpair(_ peerId: String) {
        guard let phone = phones.first(where: { $0.peerId == peerId }) else { return }
        if #available(macOS 14.0, *) { NSApp.activate() } else { NSApp.activate(ignoringOtherApps: true) }
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = "Unpair \(phone.name)?"
        alert.informativeText = phone.isInUse
            ? "Removes this phone's session key from Keychain and disconnects it. Other paired phones stay paired."
            : "Removes that phone's session key from Keychain. The phone in use stays connected."
        alert.addButton(withTitle: "Unpair")
        alert.addButton(withTitle: "Cancel")
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        pairing.unpair(peerId)
    }

    // MARK: Offering another phone

    /// Something about the connection, the cable or the phones nearby changed.
    func stateChanged() {
        if tunnel.state == .active {
            hadSession = true
            tried.removeAll()
            return stopWaiting()
        }
        if tunnel.state == .disconnected { hadSession = false }
        let next = pairing.phones.count > 1 ? offer()?.peerId : nil
        guard next != candidate else { return }
        stopWaiting()
        guard let next, !tried.contains(next) else { return }
        candidate = next
        wait = Task { [weak self] in
            try? await Task.sleep(for: .seconds(PhoneSwitching.offerAfter))
            guard !Task.isCancelled else { return }
            await self?.waited(for: next)
        }
    }

    private func offer() -> PhoneEntry? { 
        PhoneSwitching.offer(phones, link: link, isIdle: !pairing.isBusy, cable: tunnel.transportMode != .wifiOnly,
                             wifi: tunnel.transportMode != .usbOnly)
    }

    private func stopWaiting() {
        wait?.cancel()
        wait = nil
        candidate = nil
    }

    private func waited(for peerId: String) async {
        wait = nil
        candidate = nil
        guard let phone = offer(), phone.peerId == peerId, tried.insert(peerId).inserted else { return }
        let back = phones.first(where: \.isInUse)
        // Never ends anything on the phone in use without a question: then it is only offered.
        if switchesAutomatically, await pairing.switchPhone(to: peerId, quietly: true) {
            show(title: "Switched to \(phone.name)", detail: back.map { "\($0.name) is gone." } ?? "",
                 button: back.map { b in ("Go Back", { [weak self] in self?.use(b.peerId) }) }, seconds: 8)
        } else if tunnel.state != .active {
            show(title: phone.isOnCable ? "\(phone.name) is on the USB cable" : "\(phone.name) is nearby",
                 detail: back.map { "\($0.name) isn't answering." } ?? "",
                 button: ("Switch", { [weak self] in self?.use(peerId) }), seconds: 10)
        }
    }

    private func show(title: String, detail: String, button: (String, () -> Void)?, seconds: Double) {
        let panel = toast ?? HandoffToastPanel(icon: "smartphone", title: title, detail: detail)
        toast = panel
        panel.setContent(icon: "smartphone", title: title, detail: detail)
        panel.setButtons(button.map { b in
            [.init(title: b.0, style: .primary, handler: { [weak panel] in
                panel?.dismiss()
                b.1()
            })]
        } ?? [])
        panel.show(autoDismiss: seconds)
    }
}
