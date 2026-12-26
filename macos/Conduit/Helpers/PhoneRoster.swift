import Foundation

/// Whose phone is on the USB cable, as the core proved it (`usb_gate.rs`): a session with this
/// phone's key over the cable, or its key rejected there.
public enum UsbCableState: Equatable, Sendable {
    /// adb is starting, restarting or missing.
    case unknown
    case absent
    /// Several phones with Conduit: adb addresses none of them.
    case several
    case mine(String)
    /// Neither accepted nor rejected this phone's key yet.
    case unproven(String)
    case other(String)
    case refused(String)

    public var serial: String? {
        switch self {
        case .mine(let s), .unproven(let s), .other(let s), .refused(let s): return s
        case .unknown, .absent, .several: return nil
        }
    }
}

/// Who a phone on the cable is to this Mac.
public enum CableOwner: Equatable, Sendable {
    case inUse
    /// Paired too, but not the one in use.
    case stored(String)
    /// Certainly none of the paired phones.
    case stranger
    /// No phone, or nobody knows yet.
    case undecided
}

/// The Wi-Fi arm state of a phone while another one is in use (not secret: a port and a serial).
public struct WirelessArm: Codable, Equatable, Sendable {
    public var serialNo: String?
    public var port: UInt16?
    public var userDisarmed: Bool
    public var portPersistent: Bool

    public init(serialNo: String?, port: UInt16?, userDisarmed: Bool, portPersistent: Bool) {
        self.serialNo = serialNo
        self.port = port
        self.userDisarmed = userDisarmed
        self.portPersistent = portPersistent
    }
}

public struct PairedPhone: Codable, Equatable, Identifiable, Sendable {
    public let peerId: String
    public var name: String
    /// Proven by an authenticated session over the cable.
    public var usbSerial: String?
    /// `ro.serialno`, read through the phone's own encrypted bridge. Nearly always the USB serial,
    /// but not on every ROM: good for recognising the phone, never for ruling it out.
    public var serialNo: String?
    public var lastLanHost: String?
    public var lastSeen: Date?
    public var wireless: WirelessArm?
    /// The user's own name for it; nil: the phone's.
    public var nickname: String?

    public var id: String { peerId }
    /// What the app calls it (two phones of one model: `PhoneRoster.label`).
    public var displayName: String { nickname ?? name }

    public init(peerId: String, name: String, usbSerial: String? = nil, serialNo: String? = nil,
                lastLanHost: String? = nil, lastSeen: Date? = nil, wireless: WirelessArm? = nil,
                nickname: String? = nil) {
        self.peerId = peerId
        self.name = name
        self.usbSerial = usbSerial
        self.serialNo = serialNo
        self.lastLanHost = lastLanHost
        self.lastSeen = lastSeen
        self.wireless = wireless
        self.nickname = nickname
    }

    func has(serial: String) -> Bool { usbSerial == serial || serialNo == serial }
}

/// Every phone paired with this Mac and which one is in use. Names, serials and addresses only:
/// the keys are in the Keychain (`PhoneVault`).
public struct PhoneRoster: Codable, Equatable, Sendable {
    /// What the core must know about USB serials (`UsbPhonePolicy`).
    public struct UsbRule: Equatable, Sendable {
        public let known: String?
        public let foreign: [String]
        public let strict: Bool

        public init(known: String?, foreign: [String], strict: Bool) {
            self.known = known
            self.foreign = foreign
            self.strict = strict
        }
    }

    public private(set) var phones: [PairedPhone] = []
    private var inUseId: String?

    public init() {}

    public var inUse: PairedPhone? { phones.first { $0.peerId == inUseId } }

    public func phone(_ peerId: String) -> PairedPhone? { phones.first { $0.peerId == peerId } }

    private func index(_ peerId: String?) -> Int? { phones.firstIndex { $0.peerId == peerId } }

    // MARK: Pairing

    /// A phone was paired. The same peer id is updated; an entry with the same USB serial is the
    /// same hardware and is replaced. Returns the peer ids that were replaced (their keys can go).
    @discardableResult
    public mutating func paired(peerId: String, name: String, usbSerial: String?, lanHost: String?,
                                inUse: Bool) -> [String] {
        let serial = Self.cleanSerial(usbSerial)
        let old = serial.flatMap { s in phones.first { $0.has(serial: s) && $0.peerId != peerId } }
        if index(peerId) == nil { phones.append(PairedPhone(peerId: peerId, name: name)) }
        if let i = index(peerId) {
            phones[i].name = name
            if let serial { phones[i].usbSerial = serial }
            if let lanHost { phones[i].lastLanHost = lanHost }
        }
        if let old { merge(old: old.peerId, into: peerId) }
        if inUse || self.inUse == nil { inUseId = peerId }
        return old.map { [$0.peerId] } ?? []
    }

    /// Makes one entry of two for the same phone: `new` takes the place of `old`.
    @discardableResult
    public mutating func merge(old: String, into new: String) -> Bool {
        guard old != new, let o = index(old), let n = index(new) else { return false }
        var kept = phones[n]
        kept.usbSerial = kept.usbSerial ?? phones[o].usbSerial
        kept.serialNo = kept.serialNo ?? phones[o].serialNo
        kept.lastLanHost = kept.lastLanHost ?? phones[o].lastLanHost
        kept.lastSeen = kept.lastSeen ?? phones[o].lastSeen
        kept.wireless = kept.wireless ?? phones[o].wireless
        kept.nickname = kept.nickname ?? phones[o].nickname
        phones[o] = kept
        phones.remove(at: n)
        if inUseId == old { inUseId = new }
        return true
    }

    /// Another entry that may be the same phone: same name, and no two serials that say otherwise.
    /// Only good enough to ask the user. `again`: the entry "Pair Again" was pressed on; it is asked about first.
    public func likelySame(as peerId: String, again: String? = nil) -> PairedPhone? {
        guard let p = phone(peerId) else { return nil }
        func key(_ s: String) -> String { s.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
        let likely = phones.filter {
            $0.peerId != peerId && key($0.name) == key(p.name) && ($0.usbSerial == nil || p.usbSerial == nil)
        }
        return likely.first { $0.peerId == again } ?? likely.first
    }

    // MARK: Names

    public static let maxNickname = 40

    /// The user's own name for a phone; an empty one, or the phone's own, goes back to the phone's.
    @discardableResult
    public mutating func rename(_ peerId: String, to name: String) -> Bool {
        guard let i = index(peerId) else { return false }
        let clean = String(name.trimmingCharacters(in: .whitespacesAndNewlines).prefix(Self.maxNickname))
        let next = clean.isEmpty || clean == phones[i].name ? nil : clean
        guard next != phones[i].nickname else { return false }
        phones[i].nickname = next
        return true
    }

    /// What the app calls each phone, in list order: the second of two with one name gets a "(2)".
    public var labels: [String: String] {
        var used: [String: Int] = [:]
        var out: [String: String] = [:]
        for p in phones {
            let n = (used[p.displayName] ?? 0) + 1
            used[p.displayName] = n
            out[p.peerId] = n > 1 ? "\(p.displayName) (\(n))" : p.displayName
        }
        return out
    }

    public func label(_ peerId: String?) -> String? { peerId.flatMap { labels[$0] } }

    /// The phone whose key the Keychain hands out first is the one in use, whatever this list says:
    /// it is new on the first start of this build, and after an older build paired another phone.
    /// Returns whether anything changed.
    @discardableResult
    public mutating func adopt(peerId: String, name: String?, lanHost: String?) -> Bool {
        let before = self
        if index(peerId) == nil {
            phones.append(PairedPhone(peerId: peerId, name: name ?? "Phone", lastLanHost: lanHost))
        }
        inUseId = peerId
        return self != before
    }

    @discardableResult
    public mutating func activate(_ peerId: String) -> Bool {
        guard index(peerId) != nil else { return false }
        inUseId = peerId
        return true
    }

    /// Unpairs one phone. When it was the one in use, the one seen last takes over.
    public mutating func remove(_ peerId: String) {
        phones.removeAll { $0.peerId == peerId }
        guard inUseId == peerId else { return }
        inUseId = phones.max { ($0.lastSeen ?? .distantPast) < ($1.lastSeen ?? .distantPast) }?.peerId
    }

    // MARK: What is learned about a phone

    public mutating func seen(_ peerId: String, at date: Date) {
        if let i = index(peerId) { phones[i].lastSeen = date }
    }

    public mutating func setLanHost(_ host: String?, for peerId: String) {
        if let i = index(peerId) { phones[i].lastLanHost = host }
    }

    public mutating func setWireless(_ arm: WirelessArm?, for peerId: String) {
        if let i = index(peerId) { phones[i].wireless = arm }
    }

    /// `serial` is certainly this phone's. A serial belongs to one phone only. Returns whether
    /// anything changed.
    @discardableResult
    public mutating func proveSerial(_ serial: String, for peerId: String) -> Bool {
        guard let serial = Self.cleanSerial(serial), let i = index(peerId), phones[i].usbSerial != serial else {
            return false
        }
        takeAway(serial, except: peerId)
        phones[i].usbSerial = serial
        return true
    }

    /// The phone itself says its serial is `serial` (over its own encrypted bridge).
    @discardableResult
    public mutating func reportedSerial(_ serial: String, for peerId: String) -> Bool {
        guard let serial = Self.cleanSerial(serial), let i = index(peerId), phones[i].serialNo != serial else {
            return false
        }
        takeAway(serial, except: peerId)
        phones[i].serialNo = serial
        return true
    }

    private mutating func takeAway(_ serial: String, except peerId: String) {
        for j in phones.indices where phones[j].peerId != peerId {
            if phones[j].usbSerial == serial { phones[j].usbSerial = nil }
            if phones[j].serialNo == serial { phones[j].serialNo = nil }
        }
    }

    /// A phone's own USB serial: no TCP, bridge or mDNS name.
    private static func cleanSerial(_ s: String?) -> String? {
        guard let s, !s.isEmpty, !s.contains(":"), !s.contains("._adb"),
              s.allSatisfy({ $0.isASCII && !$0.isWhitespace }) else { return nil }
        return s
    }

    // MARK: The cable

    /// An unproven phone on the cable may be another one: several are paired, or the one in use
    /// has a serial to compare with.
    public var usbRule: UsbRule {
        UsbRule(known: inUse?.usbSerial,
                foreign: Set(phones.filter { $0.peerId != inUseId }.flatMap { [$0.usbSerial, $0.serialNo] }
                    .compactMap { $0 }).sorted(),
                strict: phones.count > 1 || (inUse?.usbSerial == nil && inUse?.serialNo != nil))
    }

    /// The serial adb commands for the phone in use may go to; nil when the phone on the cable is
    /// or could be another one.
    public func addressable(_ cable: UsbCableState) -> String? {
        switch cable {
        case .mine(let s): return s
        case .unproven(let s):
            if let p = inUse, p.usbSerial != nil || p.serialNo != nil { return p.has(serial: s) ? s : nil }
            return phones.count > 1 ? nil : s
        default: return nil
        }
    }

    public func owner(of cable: UsbCableState) -> CableOwner {
        switch cable {
        case .unknown, .absent, .several: return .undecided
        case .mine: return .inUse
        case .unproven(let s), .other(let s), .refused(let s):
            if let p = phones.first(where: { $0.has(serial: s) }) {
                return p.peerId == inUseId ? .inUse : .stored(p.peerId)
            }
            if case .unproven = cable { return .undecided }
            return .stranger
        }
    }

    // MARK: Storage

    /// Empty when nothing is stored or it can't be read: the Keychain is asked then (`adopt`).
    public static func load(from defaults: UserDefaults) -> PhoneRoster {
        defaults.data(forKey: DefaultsKey.pairedPhones.rawValue)
            .flatMap { try? JSONDecoder().decode(PhoneRoster.self, from: $0) } ?? PhoneRoster()
    }

    public func save(to defaults: UserDefaults) {
        guard let data = try? JSONEncoder().encode(self) else { return }
        defaults.set(data, forKey: DefaultsKey.pairedPhones.rawValue)
    }
}
