import ConduitHelpers
import Foundation

/// The phone app's Mirror, PC Mode and Camera tiles: tells the phone what runs and what could start here, and
/// presses the same buttons as Home when it asks. The phone only asks to be shown, so this needs no permission.
@MainActor
final class PhoneSurfacesController {
    private let state: () -> PhoneSurfacesState
    private let press: (PhoneSurface) -> Void
    private let switchCamera: (WirelessLens) -> Void

    private var client: ConduitClient?
    private var subscription: FfiSubscription?
    private var active = false
    private let ask = PhoneSurfaceAsk<PhoneSurface>()
    /// What the phone in this session knows.
    private var told: PhoneSurfacesState?
    /// Its app is older than this: it is not asked again in this session.
    private var tooOld = false
    private var sending: Task<Void, Never>?

    init(state: @escaping () -> PhoneSurfacesState, press: @escaping (PhoneSurface) -> Void,
         switchCamera: @escaping (WirelessLens) -> Void) {
        self.state = state
        self.press = press
        self.switchCamera = switchCamera
    }

    func attach(_ client: ConduitClient) {
        detach()
        self.client = client
        subscription = FfiSubscription(FfiStream<Request>(), subscribe: { stream in
            let s = client.subscribePhoneSurfaces(listener: Listener(stream))
            return { s.cancel() }
        }, handle: { [weak self] in self?.handle($0) })
    }

    func detach() {
        subscription?.cancel()
        subscription = nil
        client = nil
        forget()
    }

    func connectionChanged(active: Bool) {
        guard active != self.active else { return }
        self.active = active
        forget()
        changed()
    }

    /// The new session's phone side starts without it.
    func sessionReplaced() {
        forget()
        changed()
    }

    private func forget() {
        sending?.cancel()
        sending = nil
        told = nil
        tooOld = false
    }

    /// Something opened, closed or became possible. Cheap when nothing the phone shows is different.
    func changed() {
        guard active, !tooOld, sending == nil, let client else { return }
        let now = state()
        guard now != told else { return }
        sending = Task { [weak self] in
            let understood = try? await client.sendPhoneSurfaces(state: now)
            guard let self, !Task.isCancelled else { return }
            self.sending = nil
            switch understood {
            case true?:
                self.told = now
                self.changed() // what happened meanwhile
            case false?: self.tooOld = true
            case nil: break // the connection broke, or the phone was busy: the next change tries again
            }
        }
    }

    private func handle(_ r: Request) {
        switch r {
        case .show(let surface, let on):
            let now = state()
            guard ask.presses(surface, on: on, running: now.running.contains(surface),
                              can: now.can.contains(surface), now: Date()) else { return }
            press(surface)
        case .lens(let lens): switchCamera(lens)
        }
    }

    private enum Request: Sendable {
        case show(PhoneSurface, on: Bool)
        case lens(WirelessLens)
    }

    private final class Listener: PhoneSurfaceListener, @unchecked Sendable {
        private let stream: FfiStream<Request>
        init(_ stream: FfiStream<Request>) { self.stream = stream }
        func onSurfaceRequest(surface: PhoneSurface, on: Bool) { stream.yield(.show(surface, on: on)) }
        func onLensRequest(lens: WirelessLens) { stream.yield(.lens(lens)) }
    }
}
