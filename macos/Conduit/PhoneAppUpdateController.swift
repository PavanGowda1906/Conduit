import ConduitHelpers
import Foundation
import os

/// Puts the phone app this Mac brings over an older one, on a click on Home (`PhoneAppUpdate`).
@MainActor
final class PhoneAppUpdateController: ObservableObject {
    @Published private(set) var state: PhoneAppUpdate = .none

    private static let log = Logger(subsystem: "com.conduit.mac", category: "phoneAppUpdate")
    private static let here = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
    /// How long a phone may take to connect again.
    private static let patience: Duration = .seconds(90)

    private let tunnel: TunnelModel
    private let pairing: PairingController
    private let autoConnect: AutoConnectController
    /// The phone `state` is about.
    private var phone: String?
    private var waiting: Task<Void, Never>?
    /// The phone whose old app was taken off: without one, `AdbTarget` doesn't know it until the new one is there.
    private var emptied: (serial: String, peerId: String)?

    init(tunnel: TunnelModel, pairing: PairingController, autoConnect: AutoConnectController) {
        self.tunnel = tunnel
        self.pairing = pairing
        self.autoConnect = autoConnect
    }

    /// Call on every change of the connection. Cheap.
    func look() {
        guard state != .replacing || waiting != nil else { return }
        // The new app has a new name for the phone; otherwise it is another phone.
        if phone != pairing.pairedPeerId {
            phone = pairing.pairedPeerId
            if !state.isBusy { set(.none) }
        }
        guard tunnel.state == .active, let version = tunnel.peer?.appVersion else { return }
        guard PhoneAppUpdate.isOlder(version, than: Self.here) else { return set(.none) }
        if state == .none, FirstStepsController.phoneApp != nil { set(.offer) }
    }

    func run(_ action: PhoneAppUpdate.Action) {
        guard !state.isBusy else { return }
        Task { await action == .update ? update() : replace() }
    }

    private func set(_ new: PhoneAppUpdate) {
        if !new.isBusy || new != state {
            waiting?.cancel()
            waiting = nil
        }
        if state != new { state = new }
    }

    /// The phone in use, over the cable or the encrypted way of Screen over Wi-Fi.
    private func update() async {
        guard let serial = AdbTarget.shared.streamingSerial else { return }
        set(.updating)
        if let problem = await install(on: serial, overWifi: serial != AdbTarget.shared.serial) { return set(problem) }
        waitForThePhone()
    }

    /// Its pairing goes with the old app, so the phone is paired again over the same cable, as the same phone.
    private func replace() async {
        guard let old = pairing.pairedPeerId,
              let serial = emptied.flatMap({ $0.peerId == old ? $0.serial : nil }) ?? AdbTarget.shared.serial else { return }
        set(.replacing)
        emptied = (serial, old)
        autoConnect.willReplace(serial: serial, peerId: old)
        // It may be gone already, after a try that broke off. Whether it is in the way, the install tells.
        _ = await AdbRunner.run(["-s", serial, "uninstall", PhoneAppCommands.companionPackage], timeout: 60)
        switch await install(on: serial, overWifi: false) {
        case .failed(let why): return set(.replaceFailed(why))
        case .some: return set(.replaceFailed("The old Conduit is still on the phone, maybe for a second user. Uninstall it there, then try again."))
        case nil: break
        }
        guard await autoConnect.pairReplaced(serial: serial) else {
            return set(.replaceFailed("The new Conduit is on the phone, but it isn't paired yet. Open it on the phone, then try again."))
        }
        emptied = nil
        phone = pairing.pairedPeerId
        waitForThePhone()
        look()
    }

    private func install(on serial: String, overWifi: Bool) async -> PhoneAppUpdate? {
        guard let apk = FirstStepsController.phoneApp, let args = try? PhoneAppCommands.install(apkPath: apk) else {
            return .failed("This copy of Conduit came without the phone app.")
        }
        let result = await AdbRunner.run(["-s", serial] + args, timeout: 300, outputLimit: 64 * 1024)
        Self.log.notice("phone app: adb status \(result?.status ?? -1, privacy: .public)")
        if let result, FirstSteps.wasRefused(result.output) {
            let said = PhoneKind.arguments(serial: serial)
            let kind = if let said { await AdbRunner.run(said, timeout: 10, outputLimit: 1024).flatMap { PhoneKind($0.output) } } else { PhoneKind?.none }
            return .failed(kind?.keepsAppsOut == true ? FirstSteps.switchStayedOff : PhoneMaker.refusedInstall(by: kind?.maker))
        }
        return PhoneAppUpdate.afterInstall(output: result?.output, succeeded: result?.succeeded ?? false,
                                           timedOut: result?.timedOut ?? false, overWifi: overWifi)
    }

    /// `look` ends this when the phone is back with the new app.
    private func waitForThePhone() {
        let busy = state
        waiting = Task { [weak self] in
            try? await Task.sleep(for: Self.patience)
            guard !Task.isCancelled, let self, self.state == busy else { return }
            self.set(.failed(PhoneAppUpdate.hasNotComeBack))
        }
    }
}
