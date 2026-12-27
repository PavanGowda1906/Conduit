import Foundation

/// When to pair over USB with no click ("trust this computer", Apple-style): the phone on the
/// cable already authorized this Mac's adb key, so plugging it in is the trust step.
///
/// One state per plug: a new serial, or an unplug, starts over. Within a plug it pairs at most
/// once, retries a failed attempt with backoff (3 tries), waits a minute after the phone's user
/// said no (Conduit off, or this Mac paused) and stops for a phone app too old to offer it.
/// Pure state, no I/O; the caller supplies the clock.
public struct UsbAutoPairPolicy: Sendable {
    public enum Trigger: Equatable, Sendable {
        /// No pairing on this Mac yet.
        case firstPairing
        /// The phone in use rejected this Mac's key (it was paired again elsewhere).
        case keyRejected
        /// A phone this Mac has never paired with, next to the paired ones: it is added.
        case newPhone
    }

    public enum Outcome: Equatable, Sendable {
        case paired
        /// Conduit is off on the phone, or the phone's user paused this Mac.
        case refusedByPhone
        /// The phone app predates USB pairing.
        case unsupported
        case failed
    }

    public static let failureBackoff: [TimeInterval] = [5, 20, 60]
    public static let refusalRetry: TimeInterval = 60
    /// A phone paired this recently is never re-paired for a rejected key: the hand-over from
    /// the pre-pairing watcher to the tunnel's own reads as an unplug, and must not loop.
    public static let repairQuietPeriod: TimeInterval = 600

    private var serial: String?
    private var doneForThisPlug = false
    private var failures = 0
    private var inFlight = false
    public private(set) var nextAttemptAt: Date = .distantPast
    /// Survives unplugs (see `repairQuietPeriod`).
    private var lastPaired: (serial: String, at: Date)?
    /// The phone the user just unpaired ("Forget This Device"): never paired again until it has
    /// been seen attached and then unplugged, i.e. a real replug, or the app restarts.
    private var unpairedSerial: String?
    private var unpairedSeenAttached = false

    public init() {}

    /// A trigger when an attempt should start now (and marks it in flight), else nil.
    /// `owner` is who that phone is to this Mac; with several phones only a proven answer counts.
    public mutating func trigger(enabled: Bool, serial: String?, owner: CableOwner, isPaired: Bool,
                                 keyRejected: Bool, busy: Bool, now: Date) -> Trigger? {
        // An attempt in flight keeps its state: the pairing itself drops the serial for a moment
        // (the pre-pairing watcher stops), and that must not erase what the attempt learns.
        if let forgotten = unpairedSerial {
            if serial == forgotten {
                unpairedSeenAttached = true
            } else if serial == nil, unpairedSeenAttached {
                unpairedSerial = nil
            }
        }
        if serial != self.serial, !inFlight {
            let kept = (lastPaired, unpairedSerial, unpairedSeenAttached)
            self = UsbAutoPairPolicy()
            self.serial = serial
            (lastPaired, unpairedSerial, unpairedSeenAttached) = kept
        }
        if let serial, serial == unpairedSerial { return nil }
        guard enabled, serial != nil, !busy, !inFlight, !doneForThisPlug, now >= nextAttemptAt else { return nil }
        let trigger: Trigger
        if !isPaired {
            trigger = .firstPairing
        } else if owner == .stranger {
            trigger = .newPhone
        } else if keyRejected, owner == .inUse {
            if let last = lastPaired, last.serial == serial,
               now.timeIntervalSince(last.at) < Self.repairQuietPeriod {
                return nil
            }
            trigger = .keyRejected
        } else {
            return nil
        }
        inFlight = true
        return trigger
    }

    /// The user unpaired while `serial` (if any) was on the cable: leave it alone until replugged.
    public mutating func userUnpaired(serial: String?) {
        unpairedSerial = serial
        unpairedSeenAttached = false
    }

    /// The user asks for it: nothing that kept Conduit from pairing `serial` by itself counts any more.
    public mutating func userAsked() {
        unpairedSerial = nil
        doneForThisPlug = false
        failures = 0
        nextAttemptAt = .distantPast
    }

    /// Conduit does not pair `serial` by itself any more, until it is plugged in again or the user asks.
    public func isLeftAlone(_ serial: String) -> Bool {
        serial == unpairedSerial || (serial == self.serial && doneForThisPlug && lastPaired?.serial != serial)
    }

    /// `serial` is the phone the attempt paired with (the one `trigger` was given).
    public mutating func finished(_ outcome: Outcome, serial: String, now: Date) {
        inFlight = false
        switch outcome {
        case .paired:
            doneForThisPlug = true
            lastPaired = (serial, now)
        case .unsupported:
            doneForThisPlug = true
        case .refusedByPhone:
            nextAttemptAt = now.addingTimeInterval(Self.refusalRetry)
        case .failed:
            failures += 1
            if failures >= Self.failureBackoff.count {
                doneForThisPlug = true
            } else {
                nextAttemptAt = now.addingTimeInterval(Self.failureBackoff[failures - 1])
            }
        }
    }

    /// Maps a `pair_over_usb` failure to an outcome (`ConduitError` reasons from the FFI).
    public static func outcome(errorReason: String?) -> Outcome {
        switch errorReason {
        case "phone_off", "phone_paused": return .refusedByPhone
        case "unsupported": return .unsupported
        default: return .failed
        }
    }
}

/// Open at Login, decided once: the first launch registers Conduit as a login item, and from then
/// on only the user's own choice (Settings, or System Settings › Login Items) counts.
public enum LoginItemPolicy {
    /// True when this launch should register the login item.
    public static func shouldRegisterOnLaunch(alreadyDecided: Bool, isRegistered: Bool) -> Bool {
        !alreadyDecided && !isRegistered
    }
}
