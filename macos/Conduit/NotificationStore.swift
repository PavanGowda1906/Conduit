import AppKit
import ConduitHelpers

/// Main-actor state for phone notifications, fed by the Rust notification stream.
/// Notification content is held in memory only: never logged, never persisted (only the two
/// toggles are stored in UserDefaults).
@MainActor
final class NotificationStore {
    private(set) var active: [String: NotificationItem] = [:] {
        didSet { activeVersion &+= 1 }
    }
    /// Bumped on every change to `active`; keys the sorted sections (Task 12).
    private var activeVersion: UInt64 = 0
    private let sectionsCache = Memoized<UInt64, (alerts: [NotificationItem], quiet: [NotificationItem])>()
    /// `nil` until the phone has answered once.
    private(set) var listenerBound: Bool?
    /// Last good permissions answer and the latest refresh error, kept side by side (R-41).
    private(set) var permissionsRead = LastKnown<PermissionsState>()
    var permissions: PermissionsState? { permissionsRead.value }
    /// Why the latest permissions refresh failed (the checklist keeps the last good answer).
    var permissionsError: String? { permissionsRead.error }
    private(set) var isRefreshingPermissions = false
    /// Live vs stale; stale is only shown after `NotificationFeedHealth.grace`.
    private(set) var health = NotificationFeedHealth()
    private var graceTimer: DispatchWorkItem?
    var onChange: (() -> Void)?

    /// Alerts, newest first: everything that is neither ongoing nor silent.
    var alerting: [NotificationItem] { sections.alerts }
    /// Ongoing and silent rows, newest first: listed apart, never toasted or counted as unread.
    var quiet: [NotificationItem] { sections.quiet }

    /// Sorted once per change of `active`, not on every render and every reader (Task 12).
    private var sections: (alerts: [NotificationItem], quiet: [NotificationItem]) {
        sectionsCache.value(for: activeVersion) {
            NotificationSections.split(active.values, isQuiet: \.isQuiet, postTimeMs: \.postTimeMs, key: \.key)
        }
    }

    /// False once the list has been stale for longer than the grace period.
    var isLive: Bool { health.isLive(at: Date()) }

    /// "Not live" banner for the Alerts list, or nil while live.
    var staleBanner: String? {
        health.banner(at: Date()) { Self.timeFormatter.string(from: $0) }
    }

    private static let timeFormatter: DateFormatter = {
        let f = DateFormatter()
        f.dateStyle = .none
        f.timeStyle = .short
        return f
    }()

    var floatingAlertsEnabled: Bool {
        didSet {
            defaults.set(floatingAlertsEnabled, forKey: Keys.floatingAlerts)
            if !floatingAlertsEnabled { toasts.dismissAll() }
            onChange?()
        }
    }

    var hideSensitiveApps: Bool {
        didSet {
            defaults.set(hideSensitiveApps, forKey: Keys.hideSensitive)
            client?.setHideSensitiveApps(hide: hideSensitiveApps)
            onChange?()
        }
    }

    private enum Keys {
        static let floatingAlerts = DefaultsKey.floatingAlerts.rawValue
        static let hideSensitive = DefaultsKey.hideSensitiveApps.rawValue
    }

    private static let testKeyPrefix = "conduit.test."

    private let defaults = UserDefaults.standard
    private let toasts = FloatingToastController()
    private var client: ConduitClient?
    private var subscription: FfiSubscription?

    init() {
        defaults.register(defaults: [Keys.floatingAlerts: true, Keys.hideSensitive: true])
        floatingAlertsEnabled = defaults.bool(forKey: Keys.floatingAlerts)
        hideSensitiveApps = defaults.bool(forKey: Keys.hideSensitive)
        toasts.handler = self
    }

    func attach(_ client: ConduitClient) {
        subscription?.cancel()
        // Rows from the previous client stay visible but are no longer live until the new one syncs.
        if !active.isEmpty { markStale(.disconnected) }
        self.client = client
        client.setHideSensitiveApps(hide: hideSensitiveApps)
        // R-03: an ordered stream drained by one main-actor task.
        subscription = FfiSubscription(
            FfiStream<NotificationEvent>(),
            subscribe: { client.subscribeNotifications(listener: $0).cancel },
            handle: { [weak self] event in self?.handle(event) }
        )
    }

    /// The client was shut down (R-01): cancel its subscriptions and let go of it.
    func detach() {
        subscription?.cancel()
        subscription = nil
        client = nil
        // The next client may be a different phone: its permissions are asked fresh.
        permissionsRead.reset()
        permissionsStamp.invalidate()
        // The rows stay visible but are no longer live (as in `attach`).
        if !active.isEmpty { markStale(.disconnected) }
    }

    var statusLine: String {
        if let line = health.statusLine(at: Date()) { return line }
        switch listenerBound {
        case .none: return "Phone notifications: waiting for phone"
        case .some(true): return "Phone notifications: \(active.count) active"
        case .some(false):
            if permissions?.notificationListenerGranted == false {
                return "Phone notifications: access not granted on phone"
            }
            return "Phone notifications: listener not connected on phone"
        }
    }

    /// The user has not allowed notification access. A listener that is bound proves they have, even
    /// if the last permissions answer is older.
    var accessIsOff: Bool { listenerBound != true && permissions?.notificationListenerGranted == false }

    /// The listener is bound, so an answer that says otherwise is out of date.
    private func correctPermissionsIfOutdated() {
        if permissions?.notificationListenerGranted == false { refreshPermissions() }
    }

    private func handle(_ event: NotificationEvent) {
        switch event {
        case .toast(let item):
            active[item.key] = item
            if floatingAlertsEnabled { toasts.show(item) }
        case .changed(let item):
            active[item.key] = item
        case .removed(let key):
            active.removeValue(forKey: key)
            toasts.dismiss(key: key)
        case .synced(let list):
            listenerBound = list.listenerBound
            if list.listenerBound {
                active = Dictionary(list.items.map { ($0.key, $0) }, uniquingKeysWith: { _, new in new })
                health.didSync(listenerBound: true, at: Date())
                graceTimer?.cancel()
                graceTimer = nil
                correctPermissionsIfOutdated()
            } else {
                markStale(.listenerOff)
                refreshPermissions()
            }
        case .listenerChanged(let bound):
            listenerBound = bound
            if bound {
                correctPermissionsIfOutdated()
            } else {
                markStale(.listenerOff)
                refreshPermissions()
            }
        case .stale(let reason):
            switch reason {
            case .disconnected: markStale(.disconnected)
            case .syncFailed: markStale(.syncFailed)
            }
        }
        onChange?()
    }

    /// Starts (or keeps) the stale clock. Once the grace period passes without a bound re-sync, the
    /// list is shown as not live and floating alerts for it are dismissed.
    private func markStale(_ reason: NotificationFeedHealth.Reason) {
        health.markStale(reason, at: Date())
        guard graceTimer == nil, let deadline = health.graceDeadline else { return }
        let work = DispatchWorkItem { [weak self] in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.graceTimer = nil
                guard !self.health.isLive(at: Date()) else { return }
                self.toasts.dismissAll()
                self.onChange?()
            }
        }
        graceTimer = work
        DispatchQueue.main.asyncAfter(deadline: .now() + max(0, deadline.timeIntervalSinceNow) + 0.05, execute: work)
    }

    /// The session the last good permissions answer belongs to (R-43).
    private var sessionGeneration: UInt64 = 0
    private var permissionsStamp = LoadStamp<UInt64>()

    /// A new phone session: permissions are asked again (AppDelegate, on the connection edge).
    func sessionStarted() {
        sessionGeneration &+= 1
        refreshPermissions()
    }

    /// Settings appeared: ask only when this session has no good answer yet.
    func refreshPermissionsIfStale() {
        guard !isRefreshingPermissions,
              permissionsStamp.isStale(for: sessionGeneration) || permissionsError != nil else { return }
        refreshPermissions()
    }

    func refreshPermissions() {
        guard let client else { return }
        let generation = sessionGeneration
        isRefreshingPermissions = true
        onChange?()
        Task { [weak self] in
            // R-41: a failed refresh keeps the last good answer and reports why beside it.
            let result: Result<PermissionsState, Error>
            do { result = .success(try await client.getPermissions()) } catch { result = .failure(error) }
            guard let self else { return }
            switch result {
            case .success(let p):
                self.permissionsRead.succeeded(p)
                self.permissionsStamp.markLoaded(generation)
            case .failure(let error): self.permissionsRead.failed(Self.message(for: error))
            }
            self.isRefreshingPermissions = false
            self.onChange?()
        }
    }

    // MARK: Test alert & inbox management

    func showTestAlert() {
        let title = "Test alert"
        let text = "Your Conduit verification code is 482913."
        let item = NotificationItem(
            key: Self.testKeyPrefix + UUID().uuidString,
            package: "com.google.android.apps.messaging",
            appLabel: "Conduit test",
            postTimeMs: Int64(Date().timeIntervalSince1970 * 1000),
            isOngoing: false,
            isSilent: false,
            isSensitive: false,
            redacted: false,
            title: title,
            text: text,
            otp: extractOtp(title: title, text: text),
            actions: [
                NotificationActionItem(index: 0, title: "Reply", hasReply: true),
                NotificationActionItem(index: 1, title: "Mark as read", hasReply: false),
            ]
        )
        active[item.key] = item
        if floatingAlertsEnabled { toasts.show(item) }
        onChange?()
    }

    func copyConcealedOTP(_ otp: String) {
        let pb = NSPasteboard.general
        pb.clearContents()
        let concealed = NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType")
        pb.declareTypes([.string, concealed], owner: nil)
        pb.setString(otp, forType: .string)
        pb.setString("", forType: concealed)
    }

    func clearAll() async -> String? {
        toasts.dismissAll()
        let testKeys = active.keys.filter { $0.hasPrefix(Self.testKeyPrefix) }
        for k in testKeys { active.removeValue(forKey: k) }

        let clearable = active.values.filter { !$0.isOngoing && !$0.key.hasPrefix(Self.testKeyPrefix) }
        var firstError: String?
        if let client {
            for item in clearable {
                do {
                    try await client.dismissNotification(key: item.key)
                    active.removeValue(forKey: item.key)
                } catch {
                    if firstError == nil { firstError = Self.message(for: error) }
                }
            }
        } else {
            active.removeAll()
        }
        onChange?()
        return firstError
    }

    private static func message(for error: Error) -> String {
        guard let e = error as? ConduitError else { return error.localizedDescription }
        switch e {
        case .NotConnected: return "Phone not connected"
        case .Timeout: return "Phone did not answer"
        case .InvalidArgument(let reason): return "Invalid request: \(reason)"
        case .Transport: return "Connection error"
        case .NotFound: return "No longer on the phone"
        case .PermissionDenied: return "Not allowed on the phone"
        case .Conflict: return "Conflicts with the phone's current state"
        case .FileSystem: return "File error on the phone"
        case .StorageFull: return "Not enough free space"
        case .FocusRequired: return "Open Conduit on the phone to read its clipboard"
        case .Remote(let status):
            switch status {
            case 404: return "No longer on the phone"
            case 409: return "This notification can't be dismissed"
            case 410: return "The app cancelled this action"
            case 503: return "Notification access is off on the phone"
            default: return "Phone error \(status)"
            }
        }
    }
}

extension NotificationStore: ToastActionHandler {
    private func perform(_ key: String, _ op: @escaping (ConduitClient) async throws -> Void) async -> String? {
        if key.hasPrefix(Self.testKeyPrefix) { return nil }
        guard let client else { return "Phone not connected" }
        do {
            try await op(client)
            return nil
        } catch {
            return Self.message(for: error)
        }
    }

    func toastReply(key: String, text: String) async -> String? {
        await perform(key) { try await $0.replyNotification(key: key, text: text) }
    }

    func toastInvoke(key: String, index: UInt8) async -> String? {
        await perform(key) { try await $0.invokeNotificationAction(key: key, index: index) }
    }

    func toastDismissOnPhone(key: String) async -> String? {
        if key.hasPrefix(Self.testKeyPrefix) {
            active.removeValue(forKey: key)
            toasts.dismiss(key: key)
            onChange?()
            return nil
        }
        return await perform(key) { try await $0.dismissNotification(key: key) }
    }

    func toastOpenOnPhone(package: String) async -> String? {
        do {
            try await PhoneAppLauncher.launch(package: package, adbPath: TunnelModel.locateADB())
            return nil
        } catch {
            return error.localizedDescription
        }
    }
}

extension NotificationItem {
    /// Ongoing or silent: listed apart from alerts, never toasted, never counted as unread.
    var isQuiet: Bool { isOngoing || isSilent }
}
