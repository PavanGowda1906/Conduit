import ConduitHelpers
import Foundation
import os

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
            case .arming: return "Turning on…"
            case .connecting: return "Connecting…"
            case .disarming: return "Turning off…"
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
    private var subscription: FfiSubscription?
    private var tunnelActive = false
    private var wifiHost: String?
    private var usbSerial: String?
    private var connectedHost: String?
    /// The Mac interface the phone session runs over, now and when the bridge was started.
    private var via: String?
    private var connectedVia: String?
    /// The Mac interface the running bridge goes over.
    var bridgeInterface: String? { bridgeSerial == nil ? nil : connectedVia }
    /// No automatic reconnect before this, after a failure.
    private var retryAfter = Date.distantPast
    private var lastActivity = Date()
    private var idleTask: Task<Void, Never>?
    /// Consecutive health checks that found the bridge device not in `device` state.
    private var healthFailures = 0
    private var healthCheckRunning = false

    /// Content-free: states, ports and outcomes, never a serial or anything from the phone.
    private static let log = Logger(subsystem: "com.conduit.mac", category: "wirelessScrcpy")

    private enum Keys {
        static let armedSerialNo = DefaultsKey.wirelessArmedSerialNo.rawValue
        static let armedPort = DefaultsKey.wirelessArmedPort.rawValue
        static let lastBridgeSerial = DefaultsKey.wirelessLastBridgeSerial.rawValue
        static let idleAutoDisarm = DefaultsKey.wirelessIdleAutoDisarm.rawValue
        static let autoArm = DefaultsKey.wirelessAutoArm.rawValue
        static let portPersistent = DefaultsKey.wirelessPortPersistent.rawValue
        static let userDisarmed = DefaultsKey.wirelessUserDisarmed.rawValue
    }

    /// The USB serial auto-arm last tried (once per plug-in); cleared on unplug.
    private var autoArmTriedSerial: String?
    /// Arming by itself found a window of the phone open and goes on once none is.
    private var armsOnceClosed = false
    /// A cable-free re-arm was tried on this connection; its bridge connect decides whether the
    /// persisted port really holds.
    private var cableFreeRearmTried = false
    private var cableFreeRearmPending = false
    /// Re-arm over Wireless debugging (10.7e): the running Bonjour search and the last attempt.
    private var wirelessDebuggingSearch: Task<Void, Never>?
    private var wirelessDebuggingNextTry = Date.distantPast
    /// Searches in a row that found no Wireless debugging service (drives the backoff).
    private var wirelessDebuggingMisses = 0
    /// A Wireless debugging re-arm told the phone 5555; the next bridge connect confirms it.
    private var wirelessRearmPending = false
    /// This phone was paired since the last arm, so its serial is unknown: its open port was tried on this connection.
    private var openPortTried = false
    /// The serial came from Wireless debugging and the encrypted bridge has not confirmed it yet.
    private var serialUnconfirmed = false
    /// The phone's own kill switch refused on this connection: not asked again by itself.
    private var phoneSwitchRefused = false
    /// Bridge connects that failed in a row while armed (adbd may have moved off the port).
    private var bridgeConnectFailures = 0

    init() {
        startIdleTimer()
    }

    // MARK: State for the UI and routing

    /// Connected and verified: `PhoneStreamRoute` may pick `.bridgeScrcpy`.
    var isReady: Bool { bridgeSerial != nil }
    var isArmed: Bool { info.armedPort != nil }
    var isEnabled: Bool { info.enabled }
    /// The phone's `sys.hello` has arrived, so "no bridge support" is a real answer. From the
    /// session snapshot (R-02), through `update`.
    private var peerKnown = false
    private var phoneSdk: Int?

    /// What can be done now, and how the menu and Settings say it.
    var status: WirelessScrcpyStatus {
        var s = WirelessScrcpyStatus()
        s.busy = busy?.label
        s.tunnelActive = tunnelActive
        s.supported = info.supported
        s.peerKnown = peerKnown
        s.enabled = info.enabled
        s.armedPort = info.armedPort
        s.bridgeReady = isReady
        s.usbAttached = usbSerial != nil
        s.rememberedPort = armedPort
        s.onWifi = wifiHost != nil
        s.knownPhone = armedSerialNo != nil
        s.userDisarmed = userDisarmed
        s.cableOnly = phoneSdk.map { $0 < 30 } ?? false
        return s
    }

    var needsRearm: Bool { status.needsRearm }
    var canArm: Bool { status.canArm }
    var canArmOverWifi: Bool { status.armsOverWifi }

    var statusIsPositive: Bool { bridgeSerial != nil || isArmed }

    /// Why Mirror, Camera, PC Mode and App Windows are off on Wi-Fi right now, and what brings
    /// them back: shown instead of the old encrypted H.264 fallback.
    var routeHint: String {
        if busy == .arming || busy == .connecting || busy == .enabling { return "Turning on Screen over Wi-Fi…" }
        if !info.supported { return peerKnown ? "Update Conduit on the phone to use its screen over Wi-Fi" : "Waiting for the phone…" }
        if !info.enabled {
            if !autoArm { return "Turn on Screen over Wi-Fi in Settings" }
            if phoneSwitchRefused { return "Turn on Screen over Wi-Fi in the Conduit app on the phone" }
            return canArmOverWifi && !status.cableOnly
                ? "Turning on Screen over Wi-Fi: keep Wireless debugging on in the phone's Developer options"
                : "Plug the phone in once to use its screen over Wi-Fi"
        }
        if isArmed { return "Connecting to the phone's screen over Wi-Fi…" }
        if canArmOverWifi {
            return userDisarmed && !needsRearm
                ? "Screen over Wi-Fi is off: turn it on in Settings"
                : "Turning on Screen over Wi-Fi: keep Wireless debugging on in the phone's Developer options"
        }
        if needsRearm { return "Your phone restarted: plug it in for a few seconds to turn Screen over Wi-Fi on again" }
        return "Plug the phone in once to use its screen over Wi-Fi"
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
        // R-03: an ordered stream drained by one main-actor task.
        subscription = FfiSubscription(
            FfiStream<AdbBridgeInfo>(),
            subscribe: { newClient.subscribeAdbBridge(listener: $0).cancel },
            handle: { [weak self] event in self?.received(event) }
        )
    }

    /// The client was shut down (R-01): its bridge is gone with it. `bridgeSerial` stays set so
    /// the next `attach` (or `forgetPairing`) still removes the adb entry it left behind.
    func detach() {
        subscription?.cancel()
        subscription = nil
        client = nil
    }

    /// Tunnel state from `TunnelModel`: `wifiHost` is nil unless the route is Wi-Fi/LAN.
    func update(tunnelActive: Bool, wifiHost: String?, via: String?, usbSerial: String?, peerKnown: Bool, phoneSdk: Int?) {
        let changed = tunnelActive != self.tunnelActive || wifiHost != self.wifiHost || usbSerial != self.usbSerial
            || peerKnown != self.peerKnown || phoneSdk != self.phoneSdk
        self.tunnelActive = tunnelActive
        self.peerKnown = peerKnown
        self.phoneSdk = phoneSdk
        self.wifiHost = wifiHost
        self.via = via
        self.usbSerial = usbSerial
        autoArmTriedSerial = WirelessScrcpy.autoArmGuard(tried: autoArmTriedSerial, usbSerial: usbSerial, busy: busy != nil)
        if !tunnelActive {
            cableFreeRearmTried = false
            openPortTried = false
            phoneSwitchRefused = false
            // A new connection (e.g. after a phone restart) searches again right away.
            wirelessDebuggingMisses = 0
            wirelessDebuggingNextTry = .distantPast
        }
        if changed {
            if let client { info = client.adbBridgeInfo() }
            onChange?()
        }
        autoArmIfNeeded()
        reconcile()
    }

    /// Zero-touch arming: plugging the phone in arms adbd on the shared port (once per plug-in),
    /// and on Wi-Fi a port this Mac saw made persistent is re-armed with no cable after a reboot.
    private func autoArmIfNeeded() {
        guard busy == nil, !leaving else { return }
        if armsOnceClosed, activityProbe?() != true {
            armsOnceClosed = false
            autoArmTriedSerial = nil
        }
        if WirelessScrcpy.shouldAutoArm(autoArm: autoArm, tunnelActive: tunnelActive, supported: info.supported,
                                        usbSerial: usbSerial, alreadyTriedThisPlug: autoArmTriedSerial == usbSerial,
                                        enabled: info.enabled, armedPort: info.armedPort) {
            autoArmTriedSerial = usbSerial
            Self.log.info("auto-arm: start (enabled \(self.info.enabled, privacy: .public), armed \(self.info.armedPort.map(String.init) ?? "none", privacy: .public))")
            arm(byItself: true)
            return
        }
        if WirelessScrcpy.shouldRearmWithoutCable(autoArm: autoArm, tunnelActive: tunnelActive, onWifi: wifiHost != nil,
                                                  supported: info.supported, enabled: info.enabled,
                                                  armedPort: info.armedPort, knownPhone: armedSerialNo != nil,
                                                  persistent: portPersistent, alreadyTriedThisConnection: cableFreeRearmTried) {
            cableFreeRearmTried = true
            Self.log.info("re-arm without cable: start")
            perform(.arming, quiet: true) { [self] client in
                info = try await client.adbBridgeArm(port: WirelessScrcpy.sharedPort)
                cableFreeRearmPending = true
                armedPort = WirelessScrcpy.sharedPort
            }
            return
        }
        if WirelessScrcpy.shouldRearmViaWirelessDebugging(
            autoArm: autoArm, tunnelActive: tunnelActive, onWifi: wifiHost != nil, supported: info.supported,
            enabled: info.enabled, armedPort: info.armedPort,
            // Armed, but by nobody this Mac knows (it quit while learning the serial): no bridge can use that either.
            bridgeBroken: bridgeSerial == nil
                && (armedSerialNo == nil || bridgeConnectFailures >= WirelessScrcpy.bridgeBrokenAfterFailures),
            switchRefused: phoneSwitchRefused, macArmed: armedPort != nil, userDisarmed: userDisarmed, usbPresent: usbSerial != nil,
            searching: wirelessDebuggingSearch != nil, nextTryAt: wirelessDebuggingNextTry, now: Date()) {
            armOverWirelessDebugging(explicit: false)
        }
    }

    /// Finds the phone's Wireless debugging service, then arms through it. `explicit`: the user
    /// asked (Arm, or the switch turned on with no cable), so a miss is reported instead of
    /// waiting quietly for the next try.
    ///
    /// A phone paired since the last arm has no known serial. Its open port is tried first, through the
    /// encrypted link; then its Wireless debugging at the address of that link.
    private func armOverWirelessDebugging(explicit: Bool) {
        guard wirelessDebuggingSearch == nil, busy == nil, let client, let host = wifiHost else { return }
        let serial = armedSerialNo
        if serial == nil, !openPortTried {
            openPortTried = true
            armNewPhoneOnOpenPort(host: host, explicit: explicit)
            return
        }
        wirelessDebuggingNextTry = Date().addingTimeInterval(60)
        Self.log.info("re-arm over Wireless debugging: searching (\(explicit ? "user" : "auto", privacy: .public))")
        if explicit {
            busy = .arming
            lastError = nil
            notice = nil
            onChange?()
        }
        wirelessDebuggingSearch = Task { [weak self] in
            let found = await AdbTlsLocator.find(serial: serial, host: host)
            guard let self else { return }
            self.wirelessDebuggingSearch = nil
            if explicit { self.busy = nil }
            // Unpaired, another phone or another network meanwhile: what was found is not for this one.
            guard self.client === client, self.wifiHost == host, self.armedSerialNo == serial, !self.leaving else {
                self.wirelessDebuggingNextTry = .distantPast
                self.onChange?()
                return
            }
            guard let found else {
                self.wirelessDebuggingMisses += 1
                self.wirelessDebuggingNextTry = Date().addingTimeInterval(
                    WirelessScrcpy.wirelessDebuggingBackoff(misses: self.wirelessDebuggingMisses))
                Self.log.info("re-arm over Wireless debugging: phone not advertising yet")
                if explicit, serial == nil {
                    self.lastError = self.status.cableOnly ? "The phone's adb port is closed. Plug the phone in for a few seconds to turn this on."
                        : "Conduit didn't find the phone's Wireless debugging. \(WirelessScrcpyStatus.withoutTheCable)"
                } else if explicit {
                    // adbd usually still listens on the shared 5555 (only a reboot or `adb usb` closes
                    // it): ask the phone to forward there and let the bridge connect verify it
                    // (`ro.serialno`). A failed connect disarms again and says so.
                    Self.log.info("arm: Wireless debugging not found, trying the open port")
                    self.perform(.arming) { [self] client in
                        try await turnOnPhoneSwitch(client)
                        info = try await client.adbBridgeArm(port: WirelessScrcpy.sharedPort)
                        armedPort = WirelessScrcpy.sharedPort
                        userDisarmed = false
                        autoArm = true
                        wirelessRearmPending = true
                        retryAfter = .distantPast
                    }
                    return
                }
                self.onChange?()
                return
            }
            self.wirelessDebuggingMisses = 0
            self.perform(.arming, quiet: !explicit) { [self] client in
                try await rearmViaWirelessDebugging(client, host: found.host, port: found.port, serial: found.serial)
            }
        }
    }

    /// The phone's switch, off after every new pairing. Its own kill switch still refuses (409); that is
    /// reported and not retried on this connection.
    private func turnOnPhoneSwitch(_ client: ConduitClient) async throws {
        guard !info.enabled else { return }
        do {
            info = try await client.adbBridgeSetEnabled(enabled: true)
        } catch ConduitError.Remote(let status) where status == 409 {
            phoneSwitchRefused = true
            throw ConduitError.Remote(status: status)
        }
    }

    /// A phone paired since the last arm: adbd usually still listens on the shared port (only a restart of the
    /// phone or `adb usb` closes it). What answers through the encrypted link is the paired phone's own adbd,
    /// so its serial is read there. A closed port goes on to Wireless debugging.
    private func armNewPhoneOnOpenPort(host: String, explicit: Bool) {
        Self.log.info("arm after a new pairing: trying the open port (\(explicit ? "user" : "auto", privacy: .public))")
        perform(.arming, quiet: !explicit) { [self] client in
            try await turnOnPhoneSwitch(client)
            info = try await client.adbBridgeArm(port: WirelessScrcpy.sharedPort)
            do {
                try await connectBridge(client, host: host, newPhone: true)
            } catch {
                Self.log.info("arm after a new pairing: the open port didn't answer")
                info = (try? await client.adbBridgeDisarm()) ?? info
                return
            }
            armedPort = WirelessScrcpy.sharedPort
            userDisarmed = false
            autoArm = true
            notice = "On, no cable needed."
        } then: { [self] in
            if bridgeSerial == nil { armOverWirelessDebugging(explicit: explicit) }
        }
    }

    /// After a phone restart: connect to the phone's Wireless debugging (paired once, TLS), check it
    /// is the phone this Mac armed, move adbd to the shared port if needed, tell the phone, and
    /// disconnect again. The bridge connect that follows verifies the result.
    private func rearmViaWirelessDebugging(_ client: ConduitClient, host: String, port: UInt16, serial expected: String) async throws {
        let target = "\(host):\(port)"
        let isNewPhone = armedSerialNo == nil
        do {
            let r = await AdbRunner.run(["connect", target], timeout: 10)
            if case .failed(let why) = WirelessScrcpy.parseConnect(r?.output ?? "") {
                throw Failure("Couldn't reach the phone's Wireless debugging: \(why)")
            }
            var state: String?
            for _ in 0..<15 {
                state = WirelessScrcpy.parseState(await adbOutput(["-s", target, "get-state"], timeout: 3))
                if state == "device" || state == "unauthorized" { break }
                try await Task.sleep(for: .milliseconds(400))
            }
            guard state == "device" else {
                throw Failure("The phone hasn't paired this Mac for Wireless debugging. Pair it once in Developer options › Wireless debugging.")
            }
            guard WirelessScrcpy.parseSerialNo(await adbOutput(["-s", target, "shell", "getprop", "ro.serialno"])) == expected else {
                throw Failure("A different device answered on Wireless debugging, so Conduit left it alone.")
            }
            if isNewPhone, !(await hasConduit(target)) {
                throw Failure("The device on Wireless debugging doesn't have Conduit, so it was left alone.")
            }
            // Only now: the phone trusts this Mac's adb.
            try await turnOnPhoneSwitch(client)
            let current = WirelessScrcpy.parseTcpPort(await adbOutput(["-s", target, "shell", "getprop", "service.adb.tcp.port"]))
            if current != WirelessScrcpy.sharedPort {
                // Restarts adbd: this Wireless debugging connection ends here, 5555 opens.
                _ = await AdbRunner.run(["-s", target, "tcpip", String(WirelessScrcpy.sharedPort)], timeout: 15)
                try await Task.sleep(for: .seconds(2))
            }
            info = try await retrying { try await client.adbBridgeArm(port: WirelessScrcpy.sharedPort) }
            serialUnconfirmed = isNewPhone
            armedSerialNo = expected
            armedPort = WirelessScrcpy.sharedPort
            userDisarmed = false
            autoArm = true
            wirelessRearmPending = true
            retryAfter = .distantPast
            lastActivity = Date()
            Self.log.info("re-arm over Wireless debugging: done (\(current == WirelessScrcpy.sharedPort ? "reused" : "moved", privacy: .public))")
            notice = isNewPhone
                ? "On, no cable needed."
                : "The phone restarted. Screen over Wi-Fi is on again, no cable needed."
        } catch {
            _ = await AdbRunner.run(["disconnect", target], timeout: 5)
            // Something is wrong on the phone (not paired, not trusted): wait 10 min, not 1.
            wirelessDebuggingNextTry = Date().addingTimeInterval(600)
            throw error
        }
        _ = await AdbRunner.run(["disconnect", target], timeout: 5)
    }

    /// From scrcpy's change hook: any open window counts as activity for idle auto-disarm.
    func scrcpyActivity(_ active: Bool) {
        if active { lastActivity = Date() }
    }

    private func received(_ info: AdbBridgeInfo) {
        guard info != self.info else { return }
        self.info = info
        autoArmIfNeeded()
        reconcile()
        onChange?()
    }

    // MARK: Actions

    /// The Settings switch. On: the phone switch, then arming when plugged in. Off: disarm
    /// (`adb usb`) and the phone switch off.
    func setEnabled(_ on: Bool) {
        autoArm = on
        if on {
            userDisarmed = false
            perform(.enabling) { [self] client in
                info = try await client.adbBridgeSetEnabled(enabled: true)
                lastActivity = Date()
            } then: { [self] in
                // With the cable: over USB. Without: over Wireless debugging on this network.
                if usbSerial != nil || canArmOverWifi { arm() }
            }
        } else {
            disarm(turnOff: true)
        }
    }

    /// Arm Wireless scrcpy: via USB when plugged in, otherwise over Wireless debugging.
    func arm(byItself: Bool = false) {
        guard canArm else { return }
        armsOnceClosed = false
        userDisarmed = false
        openPortTried = false
        guard let usb = usbSerial else {
            wirelessDebuggingMisses = 0
            armOverWirelessDebugging(explicit: true)
            return
        }
        perform(.arming) { [self] client in
            info = try await client.adbBridgeSetEnabled(enabled: true)
            guard let serialNo = WirelessScrcpy.parseSerialNo(await adbOutput(["-s", usb, "shell", "getprop", "ro.serialno"])) else {
                throw Failure("Couldn't read the phone's serial number over USB.")
            }
            let current = WirelessScrcpy.parseTcpPort(await adbOutput(["-s", usb, "shell", "getprop", "service.adb.tcp.port"]))
            let plan = WirelessScrcpy.armPlan(currentTcpPort: current)
            if WirelessScrcpy.armWaits(plan, byItself: byItself, windowOpen: activityProbe?() == true) {
                Self.log.info("auto-arm: waits, a window of the phone is open")
                armsOnceClosed = true
                return
            }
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
            // Best effort: with `persist.adb.tcp.port` set, adbd listens on the shared port again
            // after a reboot, so this Mac can re-arm with no cable. Read back; never assumed.
            _ = await adbOutput(["-s", usb, "shell", "setprop", "persist.adb.tcp.port", String(WirelessScrcpy.sharedPort)])
            let persisted = WirelessScrcpy.persistedPortHolds(
                await adbOutput(["-s", usb, "shell", "getprop", "persist.adb.tcp.port"]))
            portPersistent = persisted
            Self.log.info("arm: done on \(port, privacy: .public) (\(plan == .reuse(port) ? "reused" : "moved", privacy: .public)), persisted \(persisted, privacy: .public)")
            armedSerialNo = serialNo
            armedPort = port
            autoArm = true
            lastActivity = Date()
            notice = persisted
                ? "On, through adb port \(port), which Shizuku uses too. It comes back after a phone restart, so no cable is needed again."
                : "On, through adb port \(port), which Shizuku uses too. You can unplug the cable. After a phone restart, plug in once."
        }
    }

    /// Disarm: `adb usb` over USB, or cable-free through the bridge, then the phone forgets the
    /// port. With `turnOff` the phone switch goes off too.
    func disarm(turnOff: Bool = false) {
        guard busy == nil, client != nil else { return }
        // Pressed Disarm: stays disarmed until Arm or the switch. Turned off: the switch says so.
        userDisarmed = !turnOff
        // Still on the cable: that is no new plug-in, so it must not arm again by itself.
        autoArmTriedSerial = usbSerial
        armsOnceClosed = false
        perform(.disarming) { [self] client in
            var closed = false
            let shared = !WirelessScrcpy.disarmClosesPort(info.armedPort ?? armedPort)
            if turnOff, portPersistent, let target = usbSerial ?? bridgeSerial {
                // Turned off: adbd no longer opens the port by itself at boot.
                _ = await adbOutput(["-s", target, "shell", "setprop", "persist.adb.tcp.port", "0"])
                portPersistent = false
            }
            // The shared port stays open for Shizuku: only the phone's forwarding stops.
            if !shared, let target = usbSerial ?? bridgeSerial {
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
            if shared {
                notice = "The phone stopped forwarding. adb stays on port \(WirelessScrcpy.sharedPort) for Shizuku."
            } else if !closed {
                notice = "The phone stopped forwarding, but its adb port stays open until the phone restarts or you turn this off with the cable plugged in."
            }
        }
    }

    /// Unpair on the Mac: drop the bridge and forget what was armed.
    func forgetPairing() {
        let owner = client
        let persistedVia = portPersistent ? (usbSerial ?? bridgeSerial) : nil
        portPersistent = false
        Task { [self] in
            // Unpaired: adbd should not reopen the port at every boot for a Mac that is gone.
            if let target = persistedVia {
                _ = await adbOutput(["-s", target, "shell", "setprop", "persist.adb.tcp.port", "0"])
            }
            await teardownBridge(owner: owner)
        }
        armedSerialNo = nil
        serialUnconfirmed = false
        armedPort = nil
        userDisarmed = false
        info = AdbBridgeInfo(supported: false, enabled: false, armedPort: nil)
        onChange?()
    }

    /// Set while phones are switched: nothing may reach for the phone that is being left.
    private var leaving = false
    /// The phone's own serial, read through its verified bridge.
    var onSerialReported: ((String) -> Void)?

    /// Another phone is about to be used: closes the bridge and hands over what belongs to this
    /// one. Unlike `forgetPairing` nothing changes on the phone. Nil while an operation will not end.
    func leavePhone() async -> WirelessArm? {
        leaving = true
        for _ in 0..<150 where busy != nil { try? await Task.sleep(for: .milliseconds(100)) }
        guard busy == nil else {
            leaving = false
            return nil
        }
        await teardownBridge()
        return WirelessArm(serialNo: armedSerialNo, port: armedPort, userDisarmed: userDisarmed,
                           portPersistent: portPersistent)
    }

    /// The phone in use changed (or stayed, when switching failed): `arm` is what is known about it.
    func enterPhone(_ arm: WirelessArm?) {
        armedSerialNo = arm?.serialNo
        armedPort = arm?.port
        userDisarmed = arm?.userDisarmed ?? false
        portPersistent = arm?.portPersistent ?? false
        info = client?.adbBridgeInfo() ?? AdbBridgeInfo(supported: false, enabled: false, armedPort: nil)
        autoArmTriedSerial = nil
        cableFreeRearmTried = false
        cableFreeRearmPending = false
        wirelessRearmPending = false
        openPortTried = false
        serialUnconfirmed = false
        phoneSwitchRefused = false
        bridgeConnectFailures = 0
        retryAfter = .distantPast
        wirelessDebuggingMisses = 0
        wirelessDebuggingNextTry = .distantPast
        leaving = false
        onChange?()
        reconcile()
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
        guard busy == nil, !leaving else { return }
        let wanted = tunnelActive && wifiHost != nil && usbSerial == nil && info.supported
            && info.enabled && info.armedPort != nil && armedSerialNo != nil
        if bridgeSerial != nil {
            // The session moved to another network of this Mac (Wi-Fi to cable): the bridge
            // follows once no phone window or sound runs through it.
            let moved = via != nil && via != connectedVia && activityProbe?() != true
            if !wanted || wifiHost != connectedHost || moved {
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

    /// `newPhone`: no serial is known yet, so the one that answers through the encrypted link is learned.
    private func connectBridge(_ client: ConduitClient, host: String, newPhone: Bool = false) async throws {
        let startedVia = via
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
            if newPhone, armedSerialNo == nil, self.client === client, let serialNo, await hasConduit(serial) {
                armedSerialNo = serialNo
            }
            guard let expected = armedSerialNo, serialNo == expected else {
                throw Failure("A different device answered through the bridge, so Conduit disconnected it.")
            }
        } catch {
            _ = await AdbRunner.run(["disconnect", serial], timeout: 5)
            client.stopAdbBridge()
            Self.lastBridgeSerial = nil
            if newPhone { throw error }
            retryAfter = Date().addingTimeInterval(30)
            if cableFreeRearmPending {
                // adbd did not come back on the persisted port: stop trying until the next plug-in.
                cableFreeRearmPending = false
                portPersistent = false
                wirelessDebuggingNextTry = Date().addingTimeInterval(600)
                info = (try? await client.adbBridgeDisarm()) ?? info
                armedPort = nil
                throw Failure("Turning it on again after the phone restarted didn't work. Plug the phone in for a few seconds.")
            }
            bridgeConnectFailures += 1
            if wirelessRearmPending {
                // Keep this Mac's intent (armedPort): it tries again over Wireless debugging in 10 min.
                wirelessRearmPending = false
                wirelessDebuggingNextTry = Date().addingTimeInterval(600)
                info = (try? await client.adbBridgeDisarm()) ?? info
                if serialUnconfirmed {
                    serialUnconfirmed = false
                    armedSerialNo = nil
                    armedPort = nil
                }
                throw Failure("That didn't work over Wi-Fi: the phone's adb port is closed (it closes at every phone restart). Plug the phone in for a few seconds to turn this on.")
            }
            throw error
        }
        cableFreeRearmPending = false
        wirelessRearmPending = false
        serialUnconfirmed = false
        bridgeConnectFailures = 0
        Self.log.info("bridge: connected and verified")
        if let armedSerialNo { onSerialReported?(armedSerialNo) }
        bridgeSerial = serial
        connectedHost = host
        connectedVia = startedVia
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
                self?.autoArmIfNeeded()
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
                Self.log.notice("\(op.label, privacy: .public) failed: \(Self.message(for: error), privacy: .public)")
            }
            guard let self else { return }
            if let fresh = self.client { self.info = fresh.adbBridgeInfo() }
            self.onChange?()
            self.reconcile()
        }
    }

    private func hasConduit(_ serial: String) async -> Bool {
        WirelessScrcpy.isInstalled(await adbOutput(["-s", serial, "shell", "pm", "path", PhoneSetup.package]))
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
            case .Remote(let status) where status == 409: return "Screen over Wi-Fi is turned off on the phone. Turn it on in the Conduit app on the phone."
            case .Remote(let status) where status == 404: return "Update Conduit on the phone to use this."
            case .Remote(let status) where status == 503: return "The phone can't do this right now."
            case .Remote(let status): return "The phone answered with status \(status)."
            case .InvalidArgument(let reason): return "Invalid setting: \(reason)."
            default: return "That didn't work: \(e.localizedDescription)"
            }
        }
        return error.localizedDescription
    }

    // MARK: Persistence (non-secret: a port number and a hardware serial)

    /// The phone's own serial number, known once it was armed from here.
    private(set) var armedSerialNo: String? {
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

    /// The user wants Wireless scrcpy (default on): plug-ins arm it by themselves.
    private var autoArm: Bool {
        get { UserDefaults.standard.object(forKey: Keys.autoArm) as? Bool ?? true }
        set { UserDefaults.standard.set(newValue, forKey: Keys.autoArm) }
    }

    /// The user's own Disarm (or idle auto-disarm): no automatic arming over Wi-Fi until Arm or
    /// the switch says otherwise. A plug-in still arms (the cable is the user's gesture).
    private var userDisarmed: Bool {
        get { UserDefaults.standard.bool(forKey: Keys.userDisarmed) }
        set { UserDefaults.standard.set(newValue, forKey: Keys.userDisarmed) }
    }

    private var portPersistent: Bool {
        get { UserDefaults.standard.bool(forKey: Keys.portPersistent) }
        set { UserDefaults.standard.set(newValue, forKey: Keys.portPersistent) }
    }

    private static var lastBridgeSerial: String? {
        get { UserDefaults.standard.string(forKey: Keys.lastBridgeSerial) }
        set { UserDefaults.standard.set(newValue, forKey: Keys.lastBridgeSerial) }
    }

    private static func loadIdleSetting() -> IdleAutoDisarm {
        UserDefaults.standard.string(forKey: Keys.idleAutoDisarm).flatMap(IdleAutoDisarm.init(rawValue:)) ?? .off
    }
}
