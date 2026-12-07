import ConduitHelpers
import Foundation

/// Wireless scrcpy over the encrypted ADB bridge (Slice 8.3).
///
/// Arming (cable required): turns the phone's switch on, reads `ro.serialno`, moves adbd to a
/// random port in 49152-65535 with `adb tcpip` (skipped when it already listens on one) and
/// tells the phone that port. Off the cable, on Wi-Fi: starts the loopback proxy, runs
/// `adb connect 127.0.0.1:<port>`, and only uses the device once `ro.serialno` matches the phone
/// that was armed. Disarming runs `adb usb` over USB or, cable-free, through the bridge itself.
///
/// Every `adb connect` this class makes is `adb disconnect`-ed on stop, mismatch, disarm, unpair
/// and quit, and a serial left behind by a crash is removed on the next launch.
///
/// The verified serial is also published to the Rust transport, so phone -> Mac clipboard sync
/// runs through the bridge off the cable. It is cleared before every `adb disconnect`.
@MainActor
final class WirelessScrcpyController: ObservableObject {
    enum Operation: Equatable {
        case enabling
        case arming
        case connecting
        case disarming

        var label: String {
            switch self {
            case .enabling: return "Turning on…"
            case .arming: return "Arming…"
            case .connecting: return "Connecting…"
            case .disarming: return "Disarming…"
            }
        }
    }

    @Published private(set) var info = AdbBridgeInfo(supported: false, enabled: false, armedPort: nil)
    /// `127.0.0.1:<port>` once connected and verified; scrcpy uses it while off the cable.
    @Published private(set) var bridgeSerial: String?
    @Published private(set) var busy: Operation?
    @Published private(set) var lastError: String?
    /// Something worth knowing that is not a failure (e.g. the port stays open until reboot).
    @Published private(set) var notice: String?
    @Published var idleAutoDisarm: IdleAutoDisarm = WirelessScrcpyController.loadIdleSetting() {
        didSet {
            UserDefaults.standard.set(idleAutoDisarm.rawValue, forKey: Keys.idleAutoDisarm)
            lastActivity = Date()
            onChange?()
        }
    }

    var onChange: (() -> Void)?
    /// True while something uses adb through the phone (any scrcpy window). A long mirror
    /// session raises no change events, so idle auto-disarm asks instead of only listening.
    var activityProbe: (() -> Bool)?

    private var client: ConduitClient?
    private var subscription: AdbBridgeSubscription?
    private var tunnelActive = false
    private var wifiHost: String?
    private var usbSerial: String?
    private var connectedHost: String?
    /// No automatic reconnect before this, after a failure.
    private var retryAfter = Date.distantPast
    private var lastActivity = Date()
    private var idleTask: Task<Void, Never>?
    /// Consecutive health checks that found the bridge device not in `device` state.
    private var healthFailures = 0
    private var healthCheckRunning = false

    private enum Keys {
        static let armedSerialNo = "conduit.wirelessScrcpy.armedSerialNo"
        static let armedPort = "conduit.wirelessScrcpy.armedPort"
        static let lastBridgeSerial = "conduit.wirelessScrcpy.lastBridgeSerial"
        static let idleAutoDisarm = "conduit.wirelessScrcpy.idleAutoDisarm"
    }

    private final class Listener: AdbBridgeListener, @unchecked Sendable {
        let forward: @Sendable (AdbBridgeInfo) -> Void
        init(_ forward: @escaping @Sendable (AdbBridgeInfo) -> Void) { self.forward = forward }
        func onAdbBridge(info: AdbBridgeInfo) { forward(info) }
    }

    init() {
        startIdleTimer()
    }

    // MARK: State for the UI and routing

    /// Connected and verified: `PhoneStreamRoute` may pick `.bridgeScrcpy`.
    var isReady: Bool { bridgeSerial != nil }
    var isArmed: Bool { info.armedPort != nil }
    var isEnabled: Bool { info.enabled }
    var usbAttached: Bool { usbSerial != nil }
    /// The phone's `sys.hello` has arrived, so "no bridge support" is a real answer.
    private var peerKnown: Bool { client?.peerInfo() != nil }

    /// This Mac armed the phone before, the switch is still on, but the phone no longer has a
    /// port: it restarted (adbd's TCP port does not survive a reboot) or adb was reset.
    var needsRearm: Bool { tunnelActive && info.supported && info.enabled && !isArmed && armedPort != nil }

    /// The phone forwards nothing, but adbd may still listen on the port this Mac armed (the
    /// switch was turned off on the phone). Only `adb usb` or a reboot closes it.
    var portMayBeOpen: Bool { !isArmed && !info.enabled && armedPort != nil }

    var canToggle: Bool { tunnelActive && info.supported && busy == nil }
    var canArm: Bool { tunnelActive && info.supported && usbSerial != nil && busy == nil }
    /// Disarm through the phone's armed port, or with the cable when a port may be left open.
    var canDisarm: Bool {
        tunnelActive && info.supported && busy == nil && (isArmed || (portMayBeOpen && usbSerial != nil))
    }

    /// Short chip text.
    var statusLabel: String {
        if let busy { return busy.label }
        if !tunnelActive { return "Phone offline" }
        if !info.supported { return peerKnown ? "Update phone app" : "Checking phone…" }
        if bridgeSerial != nil { return "Connected · encrypted" }
        if !info.enabled { return portMayBeOpen ? "Off on phone" : "Off" }
        if let port = info.armedPort { return "Armed · port \(port)" }
        if needsRearm { return usbSerial != nil ? "Ready to re-arm" : "Re-arm needed" }
        return usbSerial != nil ? "Ready to arm" : "Needs cable once"
    }

    var statusIsPositive: Bool { bridgeSerial != nil || isArmed }

    /// One sentence on what happens next.
    var statusDetail: String {
        if !tunnelActive { return "Connect your phone to set up Wireless scrcpy." }
        if !info.supported {
            return peerKnown ? "Update Conduit on the phone to use stock scrcpy over Wi-Fi." : "Waiting for the phone to say hello…"
        }
        if bridgeSerial != nil {
            return "Mirror, PC Mode, App Windows and Camera run through the encrypted bridge."
        }
        if !info.enabled {
            if portMayBeOpen {
                return usbSerial != nil
                    ? "Turned off on the phone. Tap Disarm to close the phone's adb port now."
                    : "Turned off on the phone. Its adb port stays open until you plug in and disarm, or the phone restarts."
            }
            return "Stock scrcpy over Wi-Fi, end-to-end encrypted. Needs the cable once to arm."
        }
        if needsRearm {
            return usbSerial != nil
                ? "The phone restarted, so its adb port closed. Tap Arm via USB to re-arm."
                : "The phone restarted, so its adb port closed. Plug in once to re-arm. Until then Mirror and Camera use the encrypted Wi-Fi stream."
        }
        if isArmed {
            return usbSerial != nil
                ? "Armed. Unplug the cable and scrcpy continues over encrypted Wi-Fi."
                : "Armed. Waiting for the phone on Wi-Fi…"
        }
        return usbSerial != nil
            ? "Plugged in: tap Arm via USB."
            : "Plug the phone in once to arm. After a phone restart, arm again."
    }

    // MARK: Inputs

    func attach(_ newClient: ConduitClient) {
        if client !== newClient, bridgeSerial != nil {
            // The old client's bridge dies with it; drop the adb entry it leaves behind. Stop
            // only the old client's proxy, never the new one's (F-25).
            let old = client
            Task { await teardownBridge(owner: old) }
        }
        subscription?.cancel()
        client = newClient
        subscription = newClient.subscribeAdbBridge(listener: Listener { [weak self] info in
            Task { @MainActor in self?.received(info) }
        })
    }

    /// The client was shut down (R-01): its bridge is gone with it. `bridgeSerial` stays set so
    /// the next `attach` (or `forgetPairing`) still removes the adb entry it left behind.
    func detach() {
        subscription?.cancel()
        subscription = nil
        client = nil
    }

    /// Tunnel state from `TunnelModel`: `wifiHost` is nil unless the route is Wi-Fi/LAN.
    func update(tunnelActive: Bool, wifiHost: String?, usbSerial: String?) {
        let changed = tunnelActive != self.tunnelActive || wifiHost != self.wifiHost || usbSerial != self.usbSerial
        self.tunnelActive = tunnelActive
        self.wifiHost = wifiHost
        self.usbSerial = usbSerial
        if changed {
            if let client { info = client.adbBridgeInfo() }
            onChange?()
        }
        reconcile()
    }

    /// From scrcpy's change hook: any open window counts as activity for idle auto-disarm.
    func scrcpyActivity(_ active: Bool) {
        if active { lastActivity = Date() }
    }

    private func received(_ info: AdbBridgeInfo) {
        guard info != self.info else { return }
        self.info = info
        reconcile()
        onChange?()
    }

    // MARK: Actions

    /// The Settings switch. On: the phone switch, then arming when plugged in. Off: disarm
    /// (`adb usb`) and the phone switch off.
    func setEnabled(_ on: Bool) {
        if on {
            perform(.enabling) { [self] client in
                info = try await client.adbBridgeSetEnabled(enabled: true)
                lastActivity = Date()
            } then: { [self] in
                if usbSerial != nil { arm() }
            }
        } else {
            disarm(turnOff: true)
        }
    }

    /// Arm Wireless scrcpy via USB.
    func arm() {
        guard canArm, let usb = usbSerial else { return }
        perform(.arming) { [self] client in
            info = try await client.adbBridgeSetEnabled(enabled: true)
            guard let serialNo = WirelessScrcpy.parseSerialNo(await adbOutput(["-s", usb, "shell", "getprop", "ro.serialno"])) else {
                throw Failure("Couldn't read the phone's serial number over USB.")
            }
            let current = WirelessScrcpy.parseTcpPort(await adbOutput(["-s", usb, "shell", "getprop", "service.adb.tcp.port"]))
            let plan = WirelessScrcpy.armPlan(currentTcpPort: current, freshPort: WirelessScrcpy.randomArmedPort())
            let port: UInt16
            switch plan {
            case .reuse(let p): port = p
            case .rearm(let p): port = p
            }
            // Tell the phone first: restarting adbd below can drop a USB control tunnel.
            info = try await client.adbBridgeArm(port: port)
            if case .rearm = plan {
                let r = await AdbRunner.run(["-s", usb, "tcpip", String(port)], timeout: 15)
                guard r?.succeeded == true else {
                    _ = try? await client.adbBridgeDisarm()
                    throw Failure("adb couldn't move the phone to port \(port).")
                }
                try await waitForUsbDevice(usb)
                let now = WirelessScrcpy.parseTcpPort(await adbOutput(["-s", usb, "shell", "getprop", "service.adb.tcp.port"]))
                guard now == port else {
                    _ = try? await client.adbBridgeDisarm()
                    throw Failure("The phone's adb didn't switch to port \(port).")
                }
            }
            armedSerialNo = serialNo
            armedPort = port
            lastActivity = Date()
            notice = "Armed on port \(port). Unplug the cable to keep using scrcpy over encrypted Wi-Fi."
        }
    }

    /// Disarm: `adb usb` over USB, or cable-free through the bridge, then the phone forgets the
    /// port. With `turnOff` the phone switch goes off too.
    func disarm(turnOff: Bool = false) {
        perform(.disarming) { [self] client in
            var closed = false
            if let target = usbSerial ?? bridgeSerial {
                let viaUsb = target == usbSerial
                let r = await AdbRunner.run(["-s", target, "usb"], timeout: 10)
                closed = r.map { WirelessScrcpy.didRestartInUsbMode($0.output) } ?? false
                if closed && viaUsb {
                    try? await waitForUsbDevice(target)
                }
            }
            await teardownBridge()
            info = try await retrying { try await client.adbBridgeDisarm() }
            if turnOff {
                info = try await retrying { try await client.adbBridgeSetEnabled(enabled: false) }
            }
            armedPort = nil
            if !closed {
                notice = "The phone stopped forwarding, but its adb port stays open until the phone restarts or you disarm with the cable plugged in."
            }
        }
    }

    /// Unpair on the Mac: drop the bridge and forget what was armed.
    func forgetPairing() {
        let owner = client
        Task { await teardownBridge(owner: owner) }
        armedSerialNo = nil
        armedPort = nil
        info = AdbBridgeInfo(supported: false, enabled: false, armedPort: nil)
        onChange?()
    }

    /// Removes a bridge serial a previous run left in `adb devices` (crash, force quit).
    func cleanupStaleEntry() {
        guard let stale = Self.lastBridgeSerial, bridgeSerial == nil, WirelessScrcpy.isBridgeSerial(stale) else { return }
        Self.lastBridgeSerial = nil
        Task { _ = await AdbRunner.run(["disconnect", stale], timeout: 5) }
    }

    /// App termination: synchronous, short.
    func shutdownNow() {
        idleTask?.cancel()
        subscription?.cancel()
        try? client?.setAdbBridgeSerial(serial: nil)
        if let serial = bridgeSerial, let adb = TunnelModel.locateADB() {
            _ = AdbRunner.runBlocking(adbPath: adb, arguments: ["disconnect", serial], timeout: 1.5)
        }
        client?.stopAdbBridge()
        bridgeSerial = nil
        AdbTarget.shared.bridgeSerial = nil
        Self.lastBridgeSerial = nil
    }

    // MARK: Bridge lifecycle

    private func reconcile() {
        guard busy == nil else { return }
        let wanted = tunnelActive && wifiHost != nil && usbSerial == nil && info.supported
            && info.enabled && info.armedPort != nil && armedSerialNo != nil
        if bridgeSerial != nil {
            if !wanted || wifiHost != connectedHost {
                // teardownBridge holds `busy` and re-runs reconcile when it is done (F-25).
                Task { await teardownBridge() }
            }
            return
        }
        guard wanted, let host = wifiHost, Date() >= retryAfter else { return }
        perform(.connecting, quiet: true) { [self] client in
            try await connectBridge(client, host: host)
        }
    }

    private func connectBridge(_ client: ConduitClient, host: String) async throws {
        let port = try await client.startAdbBridge()
        let serial = WirelessScrcpy.bridgeSerial(localPort: port)
        Self.lastBridgeSerial = serial
        do {
            let r = await AdbRunner.run(["connect", serial], timeout: 10)
            if case .failed(let why) = WirelessScrcpy.parseConnect(r?.output ?? "") {
                throw Failure("adb couldn't connect through the bridge: \(why)")
            }
            var state: String?
            for _ in 0..<20 {
                state = WirelessScrcpy.parseState(await adbOutput(["-s", serial, "get-state"], timeout: 3))
                if state == "device" || state == "unauthorized" { break }
                try await Task.sleep(for: .milliseconds(400))
            }
            if state == "unauthorized" {
                throw Failure("The phone asked to allow USB debugging for this Mac. Allow it, then try again.")
            }
            guard state == "device" else { throw Failure("The phone's adb didn't answer through the bridge.") }
            let serialNo = WirelessScrcpy.parseSerialNo(await adbOutput(["-s", serial, "shell", "getprop", "ro.serialno"]))
            guard let expected = armedSerialNo, serialNo == expected else {
                throw Failure("A different device answered through the bridge, so Conduit disconnected it.")
            }
        } catch {
            _ = await AdbRunner.run(["disconnect", serial], timeout: 5)
            client.stopAdbBridge()
            Self.lastBridgeSerial = nil
            retryAfter = Date().addingTimeInterval(30)
            throw error
        }
        bridgeSerial = serial
        connectedHost = host
        AdbTarget.shared.bridgeSerial = serial
        // Cable-free phone -> Mac clipboard sync runs through the verified bridge.
        try? client.setAdbBridgeSerial(serial: serial)
        healthFailures = 0
        lastActivity = Date()
        retryAfter = .distantPast
    }

    /// `adb disconnect` first so adb never keeps an offline localhost entry, then stop the proxy.
    ///
    /// F-25: the teardown holds `busy = .disarming` (unless the caller's operation already holds
    /// it), so no `update()` can start a new bridge while `adb disconnect` runs, and it stops the
    /// proxy of the client it started with (`owner`), never one a reconnect created meanwhile.
    /// When it claimed `busy` it re-runs `reconcile()` afterwards, so a change that arrived during
    /// the teardown is acted on.
    private func teardownBridge(owner: ConduitClient?? = nil) async {
        let owner: ConduitClient? = owner ?? client
        guard let serial = bridgeSerial else {
            owner?.stopAdbBridge()
            return
        }
        let claimed = BusyClaim.claim(&busy, as: .disarming)
        bridgeSerial = nil
        connectedHost = nil
        AdbTarget.shared.bridgeSerial = nil
        // Stop the clipboard agent first, so it never outlives the adb device it runs on.
        try? owner?.setAdbBridgeSerial(serial: nil)
        onChange?()
        _ = await AdbRunner.run(["disconnect", serial], timeout: 5)
        // A bridge that came up meanwhile on the current client is not ours to stop; an old
        // client's proxy always is.
        if owner !== client || bridgeSerial == nil {
            owner?.stopAdbBridge()
            if Self.lastBridgeSerial == serial { Self.lastBridgeSerial = nil }
        }
        if claimed {
            busy = nil
            onChange?()
            reconcile()
        }
    }

    // MARK: Bridge health

    /// The phone restarts adbd when it locks off the cable with USB tethering as the default
    /// mode. adb then marks the bridge device offline; if its own retries give up, the device
    /// disappears while the proxy is still up. Re-attach (`adb connect` is a no-op when already
    /// connected) and re-verify; after three failed checks, rebuild the bridge from scratch.
    private func checkBridgeHealth() {
        guard let serial = bridgeSerial, busy == nil, !healthCheckRunning else { return }
        healthCheckRunning = true
        Task { [weak self] in
            defer { self?.healthCheckRunning = false }
            guard let self else { return }
            if await self.bridgeDeviceReady(serial) {
                self.healthFailures = 0
                return
            }
            _ = await AdbRunner.run(["connect", serial], timeout: 8)
            if await self.bridgeDeviceReady(serial), await self.bridgeVerified(serial) {
                self.healthFailures = 0
                return
            }
            self.healthFailures += 1
            guard self.healthFailures >= 3, self.bridgeSerial == serial else { return }
            self.healthFailures = 0
            await self.teardownBridge()
            self.reconcile()
        }
    }

    private func bridgeDeviceReady(_ serial: String) async -> Bool {
        WirelessScrcpy.parseState(await adbOutput(["-s", serial, "get-state"], timeout: 3)) == "device"
    }

    private func bridgeVerified(_ serial: String) async -> Bool {
        guard let expected = armedSerialNo else { return false }
        return WirelessScrcpy.parseSerialNo(await adbOutput(["-s", serial, "shell", "getprop", "ro.serialno"])) == expected
    }

    // MARK: Idle auto-disarm

    /// Every 15 s: retry a failed bridge connect once its backoff has passed, and check idle.
    private func startIdleTimer() {
        idleTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(15))
                self?.reconcile()
                self?.checkIdle()
                self?.checkBridgeHealth()
            }
        }
    }

    private func checkIdle() {
        guard idleAutoDisarm != .off, isArmed, busy == nil else { return }
        if activityProbe?() == true {
            lastActivity = Date()
            return
        }
        // Only when the port can actually be closed: over USB or through the bridge.
        guard usbSerial != nil || bridgeSerial != nil else { return }
        if idleAutoDisarm.isDue(lastActivity: lastActivity, now: Date()) {
            disarm()
        }
    }

    // MARK: Plumbing

    private struct Failure: Error, LocalizedError {
        let message: String
        init(_ message: String) { self.message = message }
        var errorDescription: String? { message }
    }

    /// Runs one operation at a time, then re-evaluates the bridge. `quiet` skips clearing
    /// messages, so a background reconnect never wipes what the user just read.
    private func perform(
        _ op: Operation,
        quiet: Bool = false,
        _ body: @escaping @MainActor (ConduitClient) async throws -> Void,
        then: (@MainActor () -> Void)? = nil
    ) {
        guard busy == nil, let client else { return }
        busy = op
        if !quiet {
            lastError = nil
            notice = nil
        }
        onChange?()
        Task { [weak self] in
            do {
                try await body(client)
                guard let self else { return }
                self.busy = nil
                then?()
            } catch {
                guard let self else { return }
                self.busy = nil
                self.lastError = Self.message(for: error)
            }
            guard let self else { return }
            if let fresh = self.client { self.info = fresh.adbBridgeInfo() }
            self.onChange?()
            self.reconcile()
        }
    }

    private func adbOutput(_ args: [String], timeout: TimeInterval = 8) async -> String {
        await AdbRunner.run(args, timeout: timeout)?.output ?? ""
    }

    /// `adb tcpip` / `adb usb` restart adbd: wait for the USB device to come back.
    private func waitForUsbDevice(_ serial: String) async throws {
        for _ in 0..<30 {
            try await Task.sleep(for: .milliseconds(500))
            if WirelessScrcpy.parseState(await adbOutput(["-s", serial, "get-state"], timeout: 3)) == "device" { return }
        }
        throw Failure("The phone didn't come back on USB after adb restarted.")
    }

    /// Control calls right after an adbd restart can race a USB tunnel reconnect.
    private func retrying<T>(_ call: () async throws -> T) async throws -> T {
        var last: Error?
        for attempt in 0..<4 {
            do {
                return try await call()
            } catch ConduitError.NotConnected, ConduitError.Timeout {
                last = ConduitError.NotConnected
                try? await Task.sleep(for: .milliseconds(750 * (attempt + 1)))
            }
        }
        throw last ?? ConduitError.NotConnected
    }

    private static func message(for error: Error) -> String {
        if let e = error as? ConduitError {
            switch e {
            case .NotConnected: return "The phone isn't connected."
            case .Timeout: return "The phone didn't answer in time."
            case .Remote(let status) where status == 409: return "Turn Wireless scrcpy on first."
            case .Remote(let status) where status == 404: return "Update Conduit on the phone to use Wireless scrcpy."
            case .Remote(let status) where status == 503: return "Wireless scrcpy isn't available on the phone."
            case .Remote(let status): return "The phone answered with status \(status)."
            case .InvalidArgument(let reason): return "Invalid setting: \(reason)."
            default: return "Wireless scrcpy failed: \(e.localizedDescription)"
            }
        }
        return error.localizedDescription
    }

    // MARK: Persistence (non-secret: a port number and a hardware serial)

    private var armedSerialNo: String? {
        get { UserDefaults.standard.string(forKey: Keys.armedSerialNo) }
        set { UserDefaults.standard.set(newValue, forKey: Keys.armedSerialNo) }
    }

    private var armedPort: UInt16? {
        get {
            let v = UserDefaults.standard.integer(forKey: Keys.armedPort)
            guard let p = UInt16(exactly: v), WirelessScrcpy.isValidArmedPort(p) else { return nil }
            return p
        }
        set {
            if let newValue { UserDefaults.standard.set(Int(newValue), forKey: Keys.armedPort) }
            else { UserDefaults.standard.removeObject(forKey: Keys.armedPort) }
        }
    }

    private static var lastBridgeSerial: String? {
        get { UserDefaults.standard.string(forKey: Keys.lastBridgeSerial) }
        set { UserDefaults.standard.set(newValue, forKey: Keys.lastBridgeSerial) }
    }

    private static func loadIdleSetting() -> IdleAutoDisarm {
        UserDefaults.standard.string(forKey: Keys.idleAutoDisarm).flatMap(IdleAutoDisarm.init(rawValue:)) ?? .off
    }
}
