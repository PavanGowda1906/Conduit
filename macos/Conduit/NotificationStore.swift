import AppKit
import ConduitHelpers

/// Main-actor state for phone notifications, fed by the Rust notification stream.
/// Notification content is held in memory only: never logged, never persisted (only the
/// toggles and the package names of muted apps are stored in UserDefaults).
@MainActor
final class NotificationStore {
    var active: [String: NotificationItem] { shelf.shown }
    private var shelf = AlertShelf<NotificationItem>() {
        didSet {
            activeVersion &+= 1
            running.update(active.values)
        }
    }
    /// What runs on the phone right now.
    let running = RunningList()
    /// Bumped on every change to `shelf`; keys the sorted sections (Task 12).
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
            if hideSensitiveApps, !oldValue { shelf.coverUnchecked().forEach(toasts.dismiss(key:)) }
            if hideSensitiveApps != oldValue { readAgain() }
            onChange?()
        }
    }

    // MARK: Muted apps, order, earlier alerts

    /// Apps whose alerts are listed and never pop up on this Mac.
    private(set) var muted: MutedApps
    /// The Alerts page keeps the rows of one app together.
    var groupsByApp: Bool {
        didSet {
            defaults.set(groupsByApp, forKey: DefaultsKey.alertsByApp.rawValue)
            onChange?()
        }
    }
    /// Alerts that left the phone while Conduit runs. Memory only; gone with the phone in use.
    var earlier: [EarlierAlerts<NotificationItem>.Entry] { shelf.earlier.entries }
    private var reading: Task<Void, Never>?
    private var phoneId: String?

    func setMuted(_ package: String, _ on: Bool) {
        muted = muted.setting(package, muted: on)
        defaults.set(muted.packages, forKey: DefaultsKey.alertsMuted.rawValue)
        if on {
            for item in active.values where item.package == package && !item.isTest { toasts.dismiss(key: item.key) }
        }
        onChange?()
    }

    func forgetEarlier() {
        shelf.forgetEarlier()
        onChange?()
    }

    /// Another phone is in use, or none: nothing of the old one's alerts stays.
    func phoneInUse(_ peerId: String?) {
        guard peerId != phoneId else { return }
        let hadPhone = phoneId != nil
        phoneId = peerId
        guard hadPhone else { return }
        undoClear()
        reading?.cancel()
        reading = nil
        toasts.dismissAll()
        shelf = AlertShelf()
        listenerBound = nil
        health = NotificationFeedHealth()
        graceTimer?.cancel()
        graceTimer = nil
        onChange?()
    }

    private static var nowMs: Int64 { Int64(Date().timeIntervalSince1970 * 1000) }

    /// Reads the phone's list under "Hide Sensitive Apps" as it is now.
    private func readAgain() {
        reading?.cancel()
        guard let client else { return }
        reading = Task { [weak self] in
            guard let list = try? await client.listNotifications(), list.listenerBound,
                  let self, !Task.isCancelled else { return }
            self.shelf.show(again: list.items, hiding: self.hideSensitiveApps)
            self.onChange?()
        }
    }

    private enum Keys {
        static let floatingAlerts = DefaultsKey.floatingAlerts.rawValue
        static let hideSensitive = DefaultsKey.hideSensitiveApps.rawValue
    }

    nonisolated fileprivate static let testKeyPrefix = "conduit.test."

    private let defaults = UserDefaults.standard
    private let toasts = FloatingToastController()
    /// Screenshot Handoff puts a new screenshot on the Mac's screen itself.
    var screenshotsAreShown: () -> Bool = { false }
    /// A ringing call has its own panel (`CallToastController`): the phone app's alert would say it twice.
    var callIsShown = false {
        didSet {
            guard callIsShown, !oldValue else { return }
            for item in active.values where item.isCall { toasts.dismiss(key: item.key) }
        }
    }
    private var client: ConduitClient?
    private var subscription: FfiSubscription?

    init() {
        defaults.register(defaults: [Keys.floatingAlerts: true, Keys.hideSensitive: true])
        floatingAlertsEnabled = defaults.bool(forKey: Keys.floatingAlerts)
        hideSensitiveApps = defaults.bool(forKey: Keys.hideSensitive)
        muted = MutedApps(defaults.stringArray(forKey: DefaultsKey.alertsMuted.rawValue) ?? [])
        groupsByApp = defaults.bool(forKey: DefaultsKey.alertsByApp.rawValue)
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
        undoClear()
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
        case .none: return "Waiting for the phone…"
        case .some(true): return AlertsList.count(alerts: alerting.count, quiet: quiet.count)
        case .some(false):
            if permissions?.notificationListenerGranted == false {
                return "The phone doesn't let Conduit read its notifications"
            }
            return "The phone's notifications don't arrive here"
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
            shelf.keep(item, hiding: hideSensitiveApps)
            let isShownAsCall = callIsShown && item.isCall
            let isShownAsPicture = screenshotsAreShown() && AlertsList.repeatsScreenshot(package: item.package)
            if floatingAlertsEnabled, !muted.contains(item.package), !isShownAsCall, !isShownAsPicture { toasts.show(item) }
        case .changed(let item):
            let isStep = item.isQuiet && !item.isCall && active[item.key]?.isQuiet == true
            shelf.keep(item, hiding: hideSensitiveApps)
            if isStep { return tellSoon() }
        case .removed(let key):
            shelf.retire(key, nowMs: Self.nowMs)
            toasts.dismiss(key: key)
        case .synced(let list):
            listenerBound = list.listenerBound
            if list.listenerBound {
                shelf.sync(list.items, hiding: hideSensitiveApps, nowMs: Self.nowMs)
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

    private var steps = Pace(seconds: 1)
    private var isToldSoon = false

    /// A download changes its words four times a second. `running` has them at once; everything else, which draws the
    /// whole window anew, hears of it once a second.
    private func tellSoon() {
        guard !isToldSoon else { return }
        guard let wait = steps.wait(at: Date()) else { onChange?(); return }
        isToldSoon = true
        Task { [weak self] in
            try? await Task.sleep(for: .seconds(wait))
            guard let self else { return }
            self.isToldSoon = false
            _ = self.steps.wait(at: Date())
            self.onChange?()
        }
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
            package: PhoneAppCommands.companionPackage,
            appLabel: "Conduit test",
            postTimeMs: Int64(Date().timeIntervalSince1970 * 1000),
            isOngoing: false,
            isSilent: false,
            isCall: false,
            isSensitive: false,
            redacted: false,
            title: title,
            text: text,
            otp: extractOtp(title: title, text: text),
            actions: [
                NotificationActionItem(index: 0, title: "Reply", hasReply: true),
                NotificationActionItem(index: 1, title: "Mark as read", hasReply: false),
            ],
            live: nil
        )
        shelf.keep(item, hiding: hideSensitiveApps)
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

    /// How long "Clear all" can be undone. Only then is the phone told.
    static let undoSeconds = 5
    private var undoTime: Task<Void, Error>?
    /// The alerts that "Clear all" took off the list and that can still come back.
    var clearedCount: Int { undoTime == nil ? 0 : shelf.clearing.count }

    /// Off the list at once, off the phone once it can't be undone any more. Why it did not work, if it did not:
    /// then they are back on the list.
    func clearAll() async -> String? {
        toasts.dismissAll()
        shelf.startClearing()
        undoTime?.cancel()
        let time = Task { try await Task.sleep(nanoseconds: UInt64(Self.undoSeconds) * 1_000_000_000) }
        undoTime = time
        onChange?()
        // Undone, or pressed once more: then that press clears them.
        guard (try? await time.value) != nil, undoTime == time else { return nil }
        undoTime = nil
        return await finishClearing()
    }

    func undoClear() {
        guard !shelf.clearing.isEmpty else { return }
        undoTime?.cancel()
        undoTime = nil
        shelf.bringBackAll()
        onChange?()
    }

    /// "Clear all" has something to do; ongoing alerts stay.
    var hasClearable: Bool { active.values.contains { !$0.isOngoing } }

    /// The alerts of one app that can be dismissed.
    func clearable(of package: String) -> [NotificationItem] {
        active.values.filter { $0.package == package && !$0.isOngoing && !$0.isTest }
    }

    /// Dismisses them on the phone. Why it did not work, if it did not.
    func clear(package: String) async -> String? {
        guard let client else { return nil }
        return await dismiss(clearable(of: package).map(\.key), on: client)
    }

    private func finishClearing() async -> String? {
        let keys = shelf.clearing
        // Those the phone doesn't know, and all of them while there is no phone to tell.
        for key in keys where client == nil || key.hasPrefix(Self.testKeyPrefix) { shelf.drop(key) }
        guard let client else {
            onChange?()
            return nil
        }
        return await dismiss(keys.filter(shelf.clearing.contains), on: client, whileClearing: true)
    }

    /// The first thing that went wrong. One that is no longer on the phone is what was wanted.
    /// `whileClearing`: leaves out what came back on the list meanwhile.
    private func dismiss(_ keys: some Sequence<String>, on client: ConduitClient, whileClearing: Bool = false) async -> String? {
        var firstError: String?
        for key in keys where !whileClearing || shelf.clearing.contains(key) {
            do {
                try await client.dismissNotification(key: key)
            } catch ConduitError.NotFound {
            } catch ConduitError.Remote(status: 404) {
            } catch {
                if firstError == nil { firstError = Self.message(for: error) }
                shelf.bringBack(key)
                continue
            }
            toasts.dismiss(key: key)
            shelf.retire(key, nowMs: Self.nowMs)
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
        if key.hasPrefix(Self.testKeyPrefix) {
            // Answered: gone, as on the phone.
            shelf.drop(key)
            onChange?()
            return nil
        }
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
            shelf.drop(key)
            toasts.dismiss(key: key)
            onChange?()
            return nil
        }
        return await perform(key) { try await $0.dismissNotification(key: key) }
    }

    /// As a tap on the alert there: the very chat, not only the app. Without that, or on an older phone app, the
    /// app is opened.
    func toastOpenOnPhone(_ item: NotificationItem) async -> String? {
        if let client, !item.isTest, (try? await client.openNotification(key: item.key)) != nil { return nil }
        return await openOnPhone(package: item.package)
    }

    /// From a click on a line of what runs there.
    func openOnPhone(_ item: RunningOnPhone) {
        guard let alert = active[item.key] else { return }
        Task { _ = await toastOpenOnPhone(alert) }
    }

    func toastMute(package: String) { setMuted(package, true) }

    func toastPicture(key: String) async -> NSImage? {
        guard let client, let png = try? await client.notificationPicture(key: key) else { return nil }
        return await AppCatalogStore.decode([(key, png)])[key]?.nsImage
    }

    private func openOnPhone(package: String) async -> String? {
        do {
            try await PhoneAppLauncher.launch(package: package, adbPath: TunnelModel.locateADB())
            return nil
        } catch {
            return error.localizedDescription
        }
    }
}

/// Changes only when a line does, and never with the rest of the alerts.
@MainActor
final class RunningList: ObservableObject {
    @Published private(set) var items: [RunningOnPhone] = []

    func update(_ alerts: some Sequence<NotificationItem>) {
        let now = RunningOnPhone.sorted(alerts.compactMap(RunningOnPhone.init))
        if now != items { items = now }
    }
}

extension RunningOnPhone {
    init?(_ item: NotificationItem) {
        guard let live = item.live else { return nil }
        let kind: Kind = switch live.kind {
        case .navigation: .navigation
        case .timer: .timer
        case .stopwatch: .stopwatch
        case .workout: .workout
        case .progress: .progress
        case .location: .location
        case .other: .other
        }
        self.init(key: item.key, package: item.package, app: item.appLabel.isEmpty ? item.package : item.appLabel, title: item.title, text: item.text,
                  kind: kind, permille: live.permille.map(Int.init), isUnderWay: live.isUnderWay,
                  clockAt: live.clockAtMs.map { Date(timeIntervalSince1970: Double($0) / 1000) }, countsDown: live.countsDown, short: live.short,
                  buttons: item.redacted ? [] : item.actions.filter { !$0.hasReply }.map { Button(index: $0.index, title: $0.title) })
    }
}

extension NotificationItem: ListedAlert {
    public var isTest: Bool { key.hasPrefix(NotificationStore.testKeyPrefix) }
    public var isRunning: Bool { live != nil }

    /// Ongoing, silent or running: listed apart from alerts, never toasted, never counted as unread.
    var isQuiet: Bool { isOngoing || isSilent || live != nil }

    /// The same alert without its content, as the core gives it for a hidden app.
    public var covered: NotificationItem {
        var item = self
        item.redacted = true
        item.title = ""
        item.text = ""
        item.otp = nil
        item.live?.short = ""
        return item
    }

    /// What the Alerts page's search, filter and grouping go by.
    var fields: AlertFields {
        AlertFields(package: package, appLabel: appLabel, title: title, text: text, isHidden: redacted)
    }
}
