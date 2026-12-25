import AppKit
import ConduitHelpers
import os

/// The paired phone controls this Mac: pointer, keyboard, media keys, lock, and a view of the main screen.
///
/// Off until the user allows this phone in Settings. Everything comes through the encrypted, authenticated
/// session with the paired phone; nothing listens on a network. While the phone controls the Mac a pill says
/// so; its Stop holds until the phone opens its Remote PC screen again.
///
/// Privacy: keystrokes never reach a log.
@MainActor
final class RemotePcController: ObservableObject {
    /// The phone's Remote PC screen is open and its input is applied.
    @Published private(set) var controlling = false
    /// macOS lets Conduit move the pointer and type (Accessibility).
    @Published private(set) var canControl = false
    /// macOS lets Conduit see the screen (Screen Recording).
    @Published private(set) var canShow = false
    /// macOS was asked for Screen Recording since Conduit started: it may take effect only after a restart.
    @Published private(set) var askedToShow = false
    @Published private var allowed: RemotePcAllowed

    private static let log = Logger(subsystem: "com.conduit.mac", category: "remotePc")

    /// Peer id of the phone in use, every paired phone's, and the name to show.
    private let peer: () -> String?
    private let paired: () -> [String]
    private let phoneName: () -> String

    private let applier = RemotePcApplier()
    private lazy var panel = RemotePcPanel { [weak self] in self?.stopHere() }
    private var client: ConduitClient?
    private var subscription: FfiSubscription?
    private var active = false
    private var stoppedHere = false
    private var screen: RemotePcScreen?
    private var viewFailures = 0
    /// Counts the captures: the end of an old one says nothing about the running one.
    private var viewNumber = 0
    private var statusTask: Task<Void, Never>?
    private var lastRefusal = Date.distantPast
    private var watch: Task<Void, Never>?
    private var askedToControl = false

    init(peer: @escaping () -> String?, paired: @escaping () -> [String], phoneName: @escaping () -> String) {
        self.peer = peer
        self.paired = paired
        self.phoneName = phoneName
        allowed = RemotePcAllowed(UserDefaults.standard.stringArray(forKey: DefaultsKey.remotePcAllowed.rawValue) ?? [])
        refreshPermissions()
    }

    // MARK: Settings

    var isAllowed: Bool { allowed.contains(peer()) }

    func setAllowed(_ on: Bool) {
        guard let id = peer() else { return }
        allowed = allowed.keeping(paired()).setting(id, on)
        UserDefaults.standard.set(allowed.peers, forKey: DefaultsKey.remotePcAllowed.rawValue)
        refreshPermissions()
        if !on { endControl() }
        sendStatus()
    }

    func refreshPermissions() {
        let (control, show) = (CGPreflightPostEventAccess() || AXIsProcessTrusted(), CGPreflightScreenCaptureAccess())
        guard control != canControl || show != canShow else { return }
        canControl = control
        canShow = show
        sendStatus()
    }

    /// Puts Conduit in macOS's Accessibility list, switched off, and opens that list.
    /// (`CGRequestPostEventAccess` may leave no entry there: nothing for the user to switch on.)
    func requestControl() {
        let prompt = "AXTrustedCheckOptionPrompt" // kAXTrustedCheckOptionPrompt, a global var Swift 6 refuses
        _ = AXIsProcessTrustedWithOptions([prompt: !askedToControl] as CFDictionary)
        if askedToControl { Self.openPrivacy("Privacy_Accessibility") }
        askedToControl = true
        watchPermissions()
    }

    func requestShow() {
        if askedToShow { Self.openPrivacy("Privacy_ScreenCapture") } else { CGRequestScreenCaptureAccess() }
        askedToShow = true
        watchPermissions()
    }

    private static func openPrivacy(_ pane: String) {
        guard let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?\(pane)") else { return }
        NSWorkspace.shared.open(url)
    }

    /// The user is in System Settings now: notice the switch without a click here.
    private func watchPermissions() {
        watch?.cancel()
        watch = Task { [weak self] in
            for _ in 0..<180 {
                try? await Task.sleep(for: .seconds(1))
                guard !Task.isCancelled, let self else { return }
                self.refreshPermissions()
                if self.canControl && self.canShow { return }
            }
        }
    }

    // MARK: Session

    func attach(_ client: ConduitClient) {
        detach()
        self.client = client
        let feed = Feed(applier: applier)
        subscription = FfiSubscription(feed.controls, subscribe: { _ in
            let s = client.subscribeRemotePcMessages(listener: feed)
            return { s.cancel() }
        }, handle: { [weak self] in self?.handle($0) })
    }

    func detach() {
        subscription?.cancel()
        subscription = nil
        client = nil
        stoppedHere = false
        endControl()
    }

    func connectionChanged(active: Bool) {
        guard active != self.active else { return }
        self.active = active
        if active {
            sendStatus()
        } else {
            stoppedHere = false
            endControl()
        }
    }

    /// The phone's new session opens its screen again by itself; what the old one held is let go.
    func sessionReplaced() {
        endControl()
        sendStatus()
    }

    func shutdown() {
        screen?.stop()
        applier.shutdown()
    }

    // MARK: Messages

    fileprivate enum Control: Sendable {
        case open, close, viewStop, missed
        case viewStart(RemotePcScreen.Request)
        /// Input came while nothing may be applied.
        case refused
    }

    /// Input goes straight to the applier's queue; only the rest visits the main actor.
    private final class Feed: RemotePcListener, @unchecked Sendable {
        let controls = FfiStream<Control>()
        private let applier: RemotePcApplier

        init(applier: RemotePcApplier) { self.applier = applier }

        func onRemotePc(message: RemotePcMessage) {
            switch message {
            case .open: controls.yield(.open)
            case .close: controls.yield(.close)
            case .viewStart(let edge, let fps, let quality):
                controls.yield(.viewStart(.init(maxEdge: Int(edge), fps: Int(fps), quality: Int(quality))))
            case .viewStop: controls.yield(.viewStop)
            case .missed: controls.yield(.missed)
            case .input(let events):
                if !applier.apply(events.map(RemotePcPlanner.Input.init)) { controls.yield(.refused) }
            }
        }
    }

    private var mayApply: Bool { isAllowed && active && !stoppedHere }

    private func handle(_ c: Control) {
        switch c {
        case .open:
            stoppedHere = false
            refreshPermissions()
            if mayApply { beginControl() }
            sendStatus()
        case .close:
            endControl()
            sendStatus()
        case .viewStart(let request): if mayApply { startView(request) }
        case .viewStop: stopView()
        case .missed: applier.letGo()
        case .refused:
            if mayApply, !controlling {
                beginControl()
            } else if !controlling, Date().timeIntervalSince(lastRefusal) > 3 {
                lastRefusal = Date()
                sendStatus()
            }
        }
    }

    private func beginControl() {
        guard !controlling else { return }
        controlling = true
        applier.setOpen(canControl)
        panel.show(phone: phoneName())
        Self.log.info("control started")
    }

    private func endControl() {
        stopView()
        applier.setOpen(false)
        guard controlling else { return }
        controlling = false
        panel.hide()
        Self.log.info("control ended")
    }

    /// Stop on the pill.
    private func stopHere() {
        stoppedHere = true
        endControl()
        sendStatus()
    }

    private func sendStatus() {
        if controlling { applier.setOpen(canControl) }
        guard active, let client else { return }
        var s = RemotePcStatus.build(allowed: isAllowed, controlling: controlling, canControl: canControl, canShow: canShow)
        if stoppedHere, isAllowed {
            s.detail = "Stopped on the Mac. Close Remote PC on the phone and open it again to continue."
        }
        let status = RemotePcHostStatus(enabled: s.enabled, controlling: s.controlling, caps: s.caps, backend: s.backend, detail: s.detail)
        let before = statusTask
        // One after the other: the phone keeps the last one it gets.
        statusTask = Task { [weak self] in
            await before?.value
            guard let self, self.client === client else { return }
            try? await client.sendRemotePcStatus(status: status)
        }
    }

    // MARK: The screen

    private func startView(_ request: RemotePcScreen.Request) {
        stopView()
        guard canShow, let client else { return sendStatus() }
        viewNumber += 1
        let number = viewNumber
        let s = RemotePcScreen(client: client, request: request) { [weak self] end in
            Task { @MainActor [weak self] in
                guard let self, self.viewNumber == number else { return }
                self.viewEnded(end, request)
            }
        }
        screen = s
        s.start()
    }

    private func stopView() {
        screen?.stop()
        screen = nil
        viewFailures = 0
    }

    /// Another resolution or a closed lid ends the capture: start again a few times.
    private func viewEnded(_ end: RemotePcScreen.End, _ request: RemotePcScreen.Request) {
        guard screen != nil else { return }
        let failures = viewFailures + 1
        stopView()
        guard end == .failed, failures <= 3 else { return }
        Self.log.info("screen view stopped, starting it again")
        Task { [weak self] in
            try? await Task.sleep(for: .seconds(1))
            guard let self, self.controlling, self.screen == nil else { return }
            self.startView(request)
            self.viewFailures = failures
        }
    }
}
