import ConduitHelpers
import CoreBluetooth
import Foundation
import os

/// Finds the paired phone over Bluetooth LE and learns its current LAN addresses (anywhere-link
/// plan, Phase 1): the private version of vivo Office Kit's "BLE hands the Mac the phone's IP".
///
/// Runs only while the Mac is paired and the tunnel is not active, so the Bluetooth prompt and
/// the radio work appear only when Wi-Fi discovery has not found the phone. The phone's advert
/// carries a token that rotates every 15 minutes and only this pairing recognises
/// (`BleLink.matchesAdvert`); on a match the Mac connects, writes a fresh challenge and reads the
/// addresses sealed with the pairing key. Every byte of crypto is in Rust. The addresses go to
/// `LanDiscoveryController` as dial candidates; the v3 handshake still decides. Content-free
/// logging: outcomes and counts only, never addresses, tokens or keys.
@MainActor
final class BleLocator: NSObject {
    private static let log = Logger(subsystem: "com.conduit.mac", category: "ble")
    private static let exchangeTimeout: TimeInterval = 15
    /// One exchange per phone at most this often, so a phone in range is not kept busy. Doubles
    /// (up to 10 min) while answers bring nothing new: the phone is near but not reachable over IP
    /// (its Wi-Fi off, another network), and asking again only wakes its radio.
    private static let minInterval: TimeInterval = 60
    private static let maxInterval: TimeInterval = 600
    private var interval: TimeInterval = BleLocator.minInterval
    /// QR pairing (plan 1.3): keys from the QR's token, no Keychain, a short retry interval.
    private let fixedLink: BleLink?
    private let baseInterval: TimeInterval

    /// The paired finder (keys from the Keychain pairing), or, with `pairingLink`, the finder for
    /// a QR pairing in progress (keys from the QR token; retries every `retry` seconds).
    init(pairingLink: BleLink? = nil, retry: TimeInterval = BleLocator.minInterval) {
        fixedLink = pairingLink
        baseInterval = retry
        interval = retry
        link = pairingLink
        super.init()
    }
    private var lastAnswer: [LanEndpoint] = []

    /// Called on the main actor with the phone's addresses from one successful exchange.
    var onEndpoints: (([LanEndpointHelpers.EndpointCandidate]) -> Void)?

    private var central: CBCentralManager?
    private var link: BleLink?
    private var wanted = false
    private var lastExchange = Date.distantPast
    private var peripheral: CBPeripheral?
    private var challenge: BleChallenge?
    /// Further Conduit services on the same phone (an older phone app can run its paired beacon
    /// beside a pairing one): tried in turn when an answer does not open.
    private var moreServices: [CBService] = []
    private var timeout: Task<Void, Never>?
    /// A `String` (Sendable), so the nonisolated discovery callback can filter before the hop.
    nonisolated private static let serviceUUIDString = bleServiceUuid()
    private let serviceUUID = CBUUID(string: BleLocator.serviceUUIDString)
    private let charUUID = CBUUID(string: bleCandidatesCharUuid())

    /// Scan when `wanted` (paired, tunnel not active); stop otherwise. Cheap to call often.
    func setWanted(_ wanted: Bool) {
        guard wanted != self.wanted else { return }
        self.wanted = wanted
        if !wanted {
            // Connected (or not wanted): the next outage starts fresh.
            interval = baseInterval
            lastAnswer = []
        }
        if wanted {
            startIfPossible()
        } else {
            stop()
        }
    }

    /// The pairing changed or was removed: drop the keys (re-derived on the next scan).
    func pairingChanged() {
        guard fixedLink == nil else { return }
        link = nil
        stop()
        if wanted { startIfPossible() }
    }

    private func startIfPossible() {
        if link == nil {
            Task.detached(priority: .utility) { [weak self] in
                guard var creds = try? SessionSecretStore.loadCredentials().sessionKey else { return }
                let made = try? BleLink(secret: creds)
                creds.resetBytes(in: 0..<creds.count)
                await MainActor.run { [weak self] in
                    guard let self, let made else { return }
                    self.link = made
                    if self.wanted { self.startIfPossible() }
                }
            }
            return
        }
        // Creating the manager is what shows the one-time Bluetooth prompt.
        if central == nil {
            central = CBCentralManager(delegate: self, queue: nil, options: [CBCentralManagerOptionShowPowerAlertKey: false])
            return
        }
        scanIfReady()
    }

    private func scanIfReady() {
        guard wanted, let central, central.state == .poweredOn, peripheral == nil, !central.isScanning else { return }
        // No UUID filter: the phone's token is in its advert's service data, and a filter on the
        // UUID (which only its scan response lists) would wait for a scan response window.
        central.scanForPeripherals(withServices: nil, options: [CBCentralManagerScanOptionAllowDuplicatesKey: true])
        Self.log.info("scan: start")
    }

    private func stop() {
        timeout?.cancel()
        timeout = nil
        if let central {
            if central.isScanning {
                central.stopScan()
                Self.log.info("scan: stop")
            }
            if let peripheral { central.cancelPeripheralConnection(peripheral) }
        }
        peripheral = nil
        challenge = nil
    }

    private func finish(_ outcome: String, endpoints: [LanEndpoint] = []) {
        Self.log.info("exchange: \(outcome, privacy: .public) (\(endpoints.count, privacy: .public) addresses)")
        timeout?.cancel()
        timeout = nil
        if let peripheral, let central { central.cancelPeripheralConnection(peripheral) }
        peripheral = nil
        challenge = nil
        moreServices = []
        if !endpoints.isEmpty {
            interval = endpoints == lastAnswer ? min(interval * 2, Self.maxInterval) : baseInterval
            lastAnswer = endpoints
            onEndpoints?(endpoints.map { .init(host: $0.host, port: $0.port) })
        }
        scanIfReady()
    }

    // MARK: Delegate hops (CoreBluetooth calls back on the main queue)

    fileprivate func stateChanged(_ state: CBManagerState) {
        switch state {
        case .poweredOn: scanIfReady()
        case .unauthorized: Self.log.notice("bluetooth: not allowed for Conduit")
        default: break
        }
    }

    fileprivate func discovered(_ p: CBPeripheral, serviceData: Data?) {
        guard wanted, peripheral == nil, let link, let central, let serviceData,
              Date().timeIntervalSince(lastExchange) >= interval,
              link.matchesAdvert(serviceData: serviceData)
        else { return }
        lastExchange = Date()
        central.stopScan()
        peripheral = p
        p.delegate = self
        central.connect(p, options: nil)
        Self.log.info("exchange: paired phone in range, connecting")
        timeout = Task { [weak self] in
            try? await Task.sleep(for: .seconds(Self.exchangeTimeout))
            guard !Task.isCancelled else { return }
            self?.finish("timed out")
        }
    }

    fileprivate func connected(_ p: CBPeripheral) {
        guard p === peripheral else { return }
        p.discoverServices([serviceUUID])
    }

    fileprivate func failed(_ p: CBPeripheral) {
        guard p === peripheral else { return }
        finish("connect failed")
    }

    fileprivate func servicesFound(_ p: CBPeripheral) {
        var services = (p.services ?? []).filter { $0.uuid == serviceUUID }
        guard p === peripheral, !services.isEmpty else { return finish("no Conduit service") }
        let first = services.removeFirst()
        moreServices = services
        p.discoverCharacteristics([charUUID], for: first)
    }

    fileprivate func characteristicsFound(_ p: CBPeripheral, _ service: CBService) {
        guard p === peripheral, let ch = service.characteristics?.first(where: { $0.uuid == charUUID }),
              let fresh = try? link?.newChallenge()
        else { return finish("no candidates characteristic") }
        challenge = fresh
        p.writeValue(fresh.bytes, for: ch, type: .withResponse)
    }

    fileprivate func wrote(_ p: CBPeripheral, _ ch: CBCharacteristic, ok: Bool) {
        guard p === peripheral else { return }
        guard ok else { return finish("challenge refused") }
        p.readValue(for: ch)
    }

    fileprivate func read(_ p: CBPeripheral, value: Data?) {
        guard p === peripheral, let challenge, let link else { return }
        guard let value, let endpoints = try? link.openAnswer(challenge: challenge, answer: value) else {
            if !moreServices.isEmpty {
                p.discoverCharacteristics([charUUID], for: moreServices.removeFirst())
                return
            }
            return finish("answer did not open")
        }
        finish("ok", endpoints: endpoints)
    }
}

extension BleLocator: CBCentralManagerDelegate, CBPeripheralDelegate {
    nonisolated func centralManagerDidUpdateState(_ central: CBCentralManager) {
        let state = central.state
        Task { @MainActor in self.stateChanged(state) }
    }

    nonisolated func centralManager(_ central: CBCentralManager, didDiscover peripheral: CBPeripheral,
                                    advertisementData: [String: Any], rssi RSSI: NSNumber) {
        // Everything nearby shows up in an unfiltered scan: drop what is not Conduit before the hop.
        guard let data = (advertisementData[CBAdvertisementDataServiceDataKey] as? [CBUUID: Data])?[CBUUID(string: Self.serviceUUIDString)] else {
            return
        }
        let p = UncheckedPeripheral(peripheral)
        Task { @MainActor in self.discovered(p.value, serviceData: data) }
    }

    nonisolated func centralManager(_ central: CBCentralManager, didConnect peripheral: CBPeripheral) {
        let p = UncheckedPeripheral(peripheral)
        Task { @MainActor in self.connected(p.value) }
    }

    nonisolated func centralManager(_ central: CBCentralManager, didFailToConnect peripheral: CBPeripheral, error: Error?) {
        let p = UncheckedPeripheral(peripheral)
        Task { @MainActor in self.failed(p.value) }
    }

    nonisolated func peripheral(_ peripheral: CBPeripheral, didDiscoverServices error: Error?) {
        let p = UncheckedPeripheral(peripheral)
        Task { @MainActor in self.servicesFound(p.value) }
    }

    nonisolated func peripheral(_ peripheral: CBPeripheral, didDiscoverCharacteristicsFor service: CBService, error: Error?) {
        let p = UncheckedPeripheral(peripheral)
        let s = UncheckedService(service)
        Task { @MainActor in self.characteristicsFound(p.value, s.value) }
    }

    nonisolated func peripheral(_ peripheral: CBPeripheral, didWriteValueFor characteristic: CBCharacteristic, error: Error?) {
        let p = UncheckedPeripheral(peripheral)
        let c = UncheckedCharacteristic(characteristic)
        let ok = error == nil
        Task { @MainActor in self.wrote(p.value, c.value, ok: ok) }
    }

    nonisolated func peripheral(_ peripheral: CBPeripheral, didUpdateValueFor characteristic: CBCharacteristic, error: Error?) {
        let p = UncheckedPeripheral(peripheral)
        let value = error == nil ? characteristic.value : nil
        Task { @MainActor in self.read(p.value, value: value) }
    }
}

/// CoreBluetooth objects are not `Sendable`; they are only touched on the main actor after the hop.
private struct UncheckedPeripheral: @unchecked Sendable { let value: CBPeripheral; init(_ v: CBPeripheral) { value = v } }
private struct UncheckedService: @unchecked Sendable { let value: CBService; init(_ v: CBService) { value = v } }
private struct UncheckedCharacteristic: @unchecked Sendable { let value: CBCharacteristic; init(_ v: CBCharacteristic) { value = v } }
