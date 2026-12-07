import ConduitHelpers
import Foundation

/// The phone's flashlight without a camera session (`camera.torch`: `CameraManager.setTorchMode`
/// on the phone). Used by the Mirror tab's Torch tile while no camera preview runs; a running
/// camera drives its own torch (see `AppEnvironment.toggleTorch`). The phone turns a flashlight
/// it switched on for this Mac off again when the session ends.
@MainActor
final class PhoneFlashlightController: ObservableObject {
    @Published private(set) var isOn = false
    /// nil until the phone has answered once.
    @Published private(set) var available: Bool?
    @Published private(set) var isBusy = false
    /// Why the last request failed, phrased for the tile.
    @Published private(set) var problem: String?

    private var client: ConduitClient?
    private var connected = false
    /// Only the newest request may update the state.
    private var generation = 0
    /// Relights the flashlight after a brief drop (unplugging the cable ends the USB session,
    /// and the phone switches that session's light off).
    private var restore = FlashlightRestore()

    func attach(_ client: ConduitClient) {
        self.client = client
    }

    /// The client was shut down (R-01): cancel its subscriptions and let go of it.
    func detach() {
        client = nil
    }

    func connectionChanged(active: Bool) {
        guard active != connected else { return }
        connected = active
        generation &+= 1
        isBusy = false
        if active {
            if restore.reconnected(), !cameraRunning {
                set(true)
            } else {
                refresh()
            }
        } else {
            // The phone switches it off when the session ends; remember it was on.
            restore.disconnected(wasOn: isOn)
            isOn = false
            problem = nil
        }
    }

    /// Reads the state (it can also change from the phone's own Quick Settings).
    func refresh() {
        guard let client, connected else { return }
        generation &+= 1
        let gen = generation
        Task { [weak self] in
            let result = await Self.run { try await client.getPhoneTorch() }
            self?.apply(result, generation: gen)
        }
    }

    func set(_ on: Bool) {
        if !on { restore.cancel() }
        guard let client, connected else {
            problem = "Connect your phone to use the flashlight"
            return
        }
        generation &+= 1
        let gen = generation
        isBusy = true
        problem = nil
        Task { [weak self] in
            let result = await Self.run { try await client.setPhoneTorch(on: on) }
            self?.apply(result, generation: gen)
        }
    }

    func toggle() { set(!isOn) }

    /// The phone switched the flashlight off with the old session (it does that for every
    /// session that ends): light it again on the new one if it was on.
    func sessionReplaced() {
        if isOn && !cameraRunning { set(true) } else { refresh() }
    }

    private var cameraRunning = false

    /// Any camera preview (scrcpy or wireless) started or stopped. Opening the lens turns the
    /// flashlight off on the phone; once the lens is free again, read the real state back.
    func cameraRunningChanged(_ running: Bool) {
        guard running != cameraRunning else { return }
        cameraRunning = running
        if running { handedToCamera() } else { refresh() }
    }

    /// A camera preview is opening the lens: the phone turns the flashlight off for it.
    func handedToCamera() {
        restore.cancel()
        generation &+= 1
        isOn = false
        isBusy = false
    }

    private func apply(_ result: Result<PhoneTorchState, Error>, generation gen: Int) {
        guard gen == generation else { return }
        isBusy = false
        switch result {
        case .success(let state):
            available = state.available
            isOn = state.on
            problem = state.available ? nil : "This phone has no flash"
        case .failure(let error):
            problem = Self.message(for: error)
            if case ConduitError.Remote(status: 503) = error { available = false }
        }
    }

    private nonisolated static func run(
        _ call: @escaping @Sendable () async throws -> PhoneTorchState
    ) async -> Result<PhoneTorchState, Error> {
        do {
            return .success(try await Task.detached(priority: .userInitiated) { try await call() }.value)
        } catch {
            return .failure(error)
        }
    }

    private static func message(for error: Error) -> String {
        guard let e = error as? ConduitError else { return "Flashlight unavailable" }
        switch e {
        case .NotConnected: return "Connect your phone to use the flashlight"
        case .Timeout: return "The phone did not answer"
        case .Remote(let status):
            switch status {
            case 404: return "Update the Conduit phone app to use the flashlight"
            case 409: return "Another app on the phone is using the camera"
            case 403: return "The camera is disabled on the phone"
            case 503: return "This phone has no flash"
            default: return "Flashlight unavailable (phone error \(status))"
            }
        default: return "Flashlight unavailable"
        }
    }
}
