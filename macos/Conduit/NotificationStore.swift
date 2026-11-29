import AppKit

/// Main-actor state for phone notifications, fed by the Rust notification stream.
/// Notification content is held in memory only: never logged, never persisted (only the two
/// toggles are stored in UserDefaults).
@MainActor
final class NotificationStore {
    private(set) var active: [String: NotificationItem] = [:]
    /// `nil` until the phone has answered once.
    private(set) var listenerBound: Bool?
    private(set) var permissions: PermissionsState?
    var onChange: (() -> Void)?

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
        static let floatingAlerts = "floatingAlertsEnabled"
        static let hideSensitive = "hideSensitiveApps"
    }

    private static let testKeyPrefix = "conduit.test."

    private let defaults = UserDefaults.standard
    private let toasts = FloatingToastController()
    private var client: ConduitClient?
    private var subscription: NotificationSubscription?

    /// Forwards Rust callbacks (background thread) to the main actor in FIFO order.
    private final class Bridge: NotificationListener, @unchecked Sendable {
        let forward: @Sendable (NotificationEvent) -> Void
        init(_ forward: @escaping @Sendable (NotificationEvent) -> Void) { self.forward = forward }
        func onEvent(event: NotificationEvent) { forward(event) }
    }

    init() {
        defaults.register(defaults: [Keys.floatingAlerts: true, Keys.hideSensitive: true])
        floatingAlertsEnabled = defaults.bool(forKey: Keys.floatingAlerts)
        hideSensitiveApps = defaults.bool(forKey: Keys.hideSensitive)
        toasts.handler = self
    }

    func attach(_ client: ConduitClient) {
        subscription?.cancel()
        self.client = client
        client.setHideSensitiveApps(hide: hideSensitiveApps)
        subscription = client.subscribeNotifications(listener: Bridge { [weak self] event in
            // DispatchQueue.main keeps events strictly ordered (a toast before its removal).
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.handle(event) }
            }
        })
    }

    var statusLine: String {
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
            } else {
                refreshPermissions()
            }
        case .listenerChanged(let bound):
            listenerBound = bound
            if !bound { refreshPermissions() }
        }
        onChange?()
    }

    private func refreshPermissions() {
        guard let client else { return }
        Task { [weak self] in
            let p = try? await client.getPermissions()
            self?.permissions = p
            self?.onChange?()
        }
    }

    // MARK: Test alert

    func showTestAlert() {
        let title = "Test alert"
        let text = "Your Conduit verification code is 482913."
        let item = NotificationItem(
            key: Self.testKeyPrefix + UUID().uuidString,
            package: "com.google.android.apps.messaging",
            appLabel: "Conduit test",
            postTimeMs: Int64(Date().timeIntervalSince1970 * 1000),
            isOngoing: false,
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
        toasts.show(item)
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
        await perform(key) { try await $0.dismissNotification(key: key) }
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
