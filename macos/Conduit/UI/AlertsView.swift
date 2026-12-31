import ConduitHelpers
import SwiftUI

/// The phone's alerts, backed strictly by `NotificationStore`.
/// Notification titles, bodies, and OTPs remain in memory only and are never logged or written to disk.
struct AlertsView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette

    @State private var statusBanner: String?
    /// The "Ongoing and silent" section starts collapsed.
    @State private var showQuiet = false
    @State private var showEarlier = false
    @State private var searchText = ""
    /// The package the list is narrowed to.
    @State private var appFilter: String?
    @FocusState private var searchFocused: Bool

    /// A search or an app is chosen: the closed parts open, so a match is never out of sight.
    private var isNarrowed: Bool {
        appFilter != nil || !searchText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private func isShown(_ item: NotificationItem) -> Bool {
        guard isNarrowed else { return true }
        return (appFilter == nil || appFilter == item.package) && AlertsList.matches(item.fields, query: searchText)
    }

    private var earlierShown: [EarlierAlerts<NotificationItem>.Entry] {
        env.notifications.earlier.filter { isShown($0.item) }
    }

    private var apps: [AlertsList.App] {
        AlertsList.apps((sortedNotifications + quietNotifications + env.notifications.earlier.map(\.item)).map(\.fields))
    }

    private func showEverything() {
        searchText = ""
        appFilter = nil
    }

    /// Alerts only (newest first); ongoing and silent rows are listed apart in `quietNotifications`.
    private var sortedNotifications: [NotificationItem] { env.notifications.alerting }
    private var quietNotifications: [NotificationItem] { env.notifications.quiet }
    private var hasAnyNotification: Bool { !env.notifications.active.isEmpty }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            headerBar

            if let stale = env.notifications.staleBanner {
                staleBannerView(stale)
            }

            if let statusBanner {
                bannerView(statusBanner)
            }

            content
        }
        .padding(.horizontal, 28)
        .padding(.top, 20)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onReceive(env.commands.requests) { request in
            if request == .focusSearch(.workspace), env.commands.takePendingFocusSearch(in: .workspace) { searchFocused = true }
        }
        .onAppear {
            if env.commands.takePendingFocusSearch(in: .workspace) { DispatchQueue.main.async { searchFocused = true } }
        }
        // The chosen app has no alert left: widen again instead of showing nothing.
        .onChange(of: apps.map(\.package)) { packages in
            if let chosen = appFilter, !packages.contains(chosen) { appFilter = nil }
        }
        .onChange(of: env.pairing.pairedPeerId) { _ in showEverything() }
    }

    // MARK: - Header

    @ViewBuilder
    private var headerBar: some View {
        HStack(spacing: 8) {
            titleAndStatus
            Spacer(minLength: 12)
            AlertsHeaderTools(searchText: $searchText, appFilter: $appFilter, searchFocused: $searchFocused, apps: apps)
            if env.notifications.clearedCount > 0 {
                PixelPillButton("Undo", role: .primary, height: 36) { env.notifications.undoClear() }
                    .help("Brings the alerts back. After \(NotificationStore.undoSeconds) seconds they go from the phone too")
            } else if hasAnyNotification {
                PixelPillButton("Clear all", icon: "clear_all", role: .tonal, height: 36) {
                    Task { statusBanner = await env.notifications.clearAll() }
                }
                .disabled(!env.notifications.hasClearable)
                .help("Dismisses every notification on the phone, also those a search leaves out. Ongoing ones stay")
            }
        }
    }

    @ViewBuilder
    private var titleAndStatus: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Alerts")
                .font(PixelTypography.headlineMedium)
                .foregroundStyle(palette.onSurface)
                .accessibilityAddTraits(.isHeader)

            Text(statusLine)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurfaceVariant)
        }
    }

    /// Shown while the list is not live; it has no Dismiss: it clears itself on the next re-sync.
    @ViewBuilder
    private func staleBannerView(_ message: String) -> some View {
        HStack(spacing: 10) {
            PixelIcon("link_off", size: 18)
                .foregroundStyle(palette.error)
            Text(message)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurface)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .pixelSurface(palette.surfaceContainerHigh, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder
    private func bannerView(_ message: String) -> some View {
        HStack(spacing: 10) {
            PixelIcon("info", size: 18)
                .foregroundStyle(palette.primary)
            Text(message)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurface)
            Spacer()
            PixelPillButton("Dismiss", role: .surface, height: 30) {
                statusBanner = nil
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .pixelSurface(palette.surfaceContainerHigh, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
    }

    private var statusLine: String {
        let cleared = env.notifications.clearedCount
        if cleared > 0 { return cleared == 1 ? "1 alert cleared" : "\(cleared) alerts cleared" }
        return env.tunnel.state == .active ? env.notifications.statusLine : "What your phone tells you, here too"
    }

    // MARK: - Content

    @ViewBuilder
    private var emptyPage: some View {
        if env.tunnel.state != .active {
            PhoneAwayPage(icon: "notifications", what: "Its alerts")
        } else if env.notifications.listenerBound == false {
            PixelEmptyState(icon: "notifications_off", title: "Alerts don't arrive yet",
                            message: "The phone has to allow Conduit to read its notifications.", button: "How to fix") {
                env.commands.showSettings(.permissions)
            }
        } else {
            PixelEmptyState(icon: "notifications", title: "No alerts", message: "New ones from your phone show up here.",
                            button: "Show a test alert") { env.notifications.showTestAlert() }
        }
    }

    @ViewBuilder
    private var content: some View {
        let alerts = sortedNotifications.filter(isShown)
        let quiet = quietNotifications.filter(isShown)
        let earlier = earlierShown
        if isNarrowed, alerts.isEmpty, quiet.isEmpty, earlier.isEmpty {
            PixelEmptyState(icon: "search", title: "Nothing found", message: "No alert matches this search or app.",
                            button: "Show everything", action: showEverything)
                .padding(.bottom, PixelLayout.floatingNavClearance)
        } else if !hasAnyNotification, earlier.isEmpty {
            emptyPage
                .padding(.bottom, PixelLayout.floatingNavClearance)
        } else {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    if alerts.isEmpty, !isNarrowed {
                        Text("No new alerts")
                            .font(PixelTypography.bodyMedium)
                            .foregroundStyle(palette.onSurfaceVariant)
                            .padding(.leading, 4)
                    }
                    ForEach(AlertBlock.blocks(alerts, byApp: env.notifications.groupsByApp)) { block in
                        notificationGroup(block.items)
                    }
                    if !quiet.isEmpty {
                        quietSection(quiet)
                    }
                    if !earlier.isEmpty {
                        earlierSection(earlier)
                    }
                }
                // Not live: the rows are the last known state, so they read as such.
                .opacity(env.notifications.isLive ? 1 : 0.55)
                .padding(.bottom, PixelLayout.floatingNavClearance)
            }
        }
    }
}

/// In an alert's title row; its words show under the pointer.
private struct AlertRowButton: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.isEnabled) private var isEnabled
    @State private var hovering = false
    let icon: String
    let label: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            PixelIcon(icon, size: 17)
                .foregroundStyle(hovering ? palette.onSurface : palette.onSurfaceVariant)
                .frame(width: 28, height: 28)
                .background(palette.onSurface.opacity(hovering ? 0.10 : 0), in: Circle())
                .contentShape(Circle())
                .opacity(isEnabled ? 1 : 0.45)
        }
        .buttonStyle(PixelTactileButtonStyle(focusShape: .circle))
        .onHover { hovering = $0 }
        .animation(PixelMotion.fastEffects, value: hovering)
        .help(label)
        .accessibilityLabel(label)
    }
}

private struct NotificationRowView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette

    let item: NotificationItem
    /// When it left the phone: then nothing can be done with it there any more.
    var leftLine: String?
    let onError: (String?) -> Void

    @State private var showingReply = false
    @State private var replyText = ""
    @State private var busy = false
    @State private var copiedOTP = false

    var body: some View {
        HStack(alignment: .top, spacing: 14) {
            // The app's icon when known, else what kind of alert it is.
            ZStack {
                if !item.redacted, let icon = env.appCatalog.icons[item.package] {
                    Image(nsImage: icon)
                        .resizable()
                        .interpolation(.high)
                        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
                } else {
                    RoundedRectangle(cornerRadius: 14, style: .continuous)
                        .fill(palette.surfaceContainerLow)
                    PixelIcon(item.redacted ? "lock" : (item.otp != nil ? "security" : "notifications_active"),
                              size: 20, isFilled: true)
                        .foregroundStyle(item.otp != nil ? palette.accent : palette.onSurfaceVariant)
                }
            }
            .frame(width: 42, height: 42)
            .accessibilityHidden(true)

            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    Text(item.appLabel.isEmpty ? item.package : item.appLabel)
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                        .lineLimit(1)

                    if item.isOngoing {
                        Text("Ongoing")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.onSurfaceVariant)
                            .padding(.horizontal, 8)
                            .padding(.vertical, 3)
                            .background(palette.surfaceContainerLow, in: Capsule())
                    }

                    if env.notifications.muted.contains(item.package), !item.isTest {
                        Text("Muted")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.onSurfaceVariant)
                            .padding(.horizontal, 8)
                            .padding(.vertical, 3)
                            .background(palette.surfaceContainerLow, in: Capsule())
                            .help("Listed here, but it doesn't pop up on this Mac")
                    }

                    Text("·")
                        .foregroundStyle(palette.outline)

                    Text(leftLine ?? Self.timeFormatter.string(from: Date(timeIntervalSince1970: Double(item.postTimeMs) / 1000)))
                        .font(PixelTypography.numeric(11, weight: .medium))
                        .foregroundStyle(palette.onSurfaceVariant)

                    Spacer()

                    if leftLine == nil {
                        AlertRowButton(icon: "open_in_new", label: "Open on phone") {
                            run { await env.notifications.toastOpenOnPhone(item) }
                        }
                        .disabled(busy)
                    }
                    if AlertAppActions.apply(to: item) {
                        Menu {
                            AlertAppActions(item: item, isActive: leftLine == nil, onCleared: onError)
                        } label: {
                            PixelIcon("more_horiz", size: 17)
                                .foregroundStyle(palette.onSurfaceVariant)
                                .frame(width: 28, height: 28)
                                .contentShape(Circle())
                        }
                        .menuStyle(.button)
                        .buttonStyle(.plain)
                        .menuIndicator(.hidden)
                        .fixedSize()
                        .accessibilityLabel("More about \(item.fields.appName)")
                    }
                    if leftLine == nil, !item.isOngoing {
                        AlertRowButton(icon: "close", label: "Dismiss") {
                            run { await env.notifications.toastDismissOnPhone(key: item.key) }
                        }
                        .disabled(busy)
                    }
                }
                .frame(height: 24)

                if item.redacted {
                    Text("Hidden for privacy")
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(palette.onSurfaceVariant)
                    Text("This app's alerts show without their text here.")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                } else {
                    if !item.title.isEmpty {
                        Text(item.title)
                            .font(PixelTypography.labelLarge)
                            .foregroundStyle(palette.onSurface)
                    }
                    if !item.text.isEmpty {
                        Text(item.text)
                            .font(PixelTypography.bodyMedium)
                            .foregroundStyle(palette.onSurfaceVariant)
                    }
                }

                if showingReply {
                    HStack(spacing: 8) {
                        TextField("Reply…", text: $replyText)
                            .textFieldStyle(.plain)
                            .font(PixelTypography.bodyMedium)
                            .foregroundStyle(palette.onSurface)
                            .onSubmit { sendReply() }

                        Button {
                            sendReply()
                        } label: {
                            Circle()
                                .fill(palette.strong.color)
                                .frame(width: 30, height: 30)
                                .overlay {
                                    PixelIcon("arrow_upward", size: 16, weight: .bold)
                                        .foregroundStyle(palette.strong.text)
                                }
                        }
                        .buttonStyle(PixelTactileButtonStyle(focusShape: .circle))
                        .accessibilityLabel("Send reply")
                        .disabled(busy || replyText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                        .opacity(replyText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? 0.45 : 1)
                    }
                    .padding(.leading, 14)
                    .padding(.trailing, 6)
                    .frame(height: 40)
                    .background(palette.surfaceContainerLow, in: Capsule())
                }

                if hasButtons {
                    HStack(spacing: 8) {
                        if let otp = item.otp, !item.redacted {
                            PixelPillButton(
                                copiedOTP ? "Copied" : "Copy \(otp)",
                                icon: copiedOTP ? "check" : "content_copy",
                                role: .primary,
                                height: 32
                            ) {
                                env.notifications.copyConcealedOTP(otp)
                                PixelHaptics.tap()
                                withAnimation(PixelMotion.fastSpatial) {
                                    copiedOTP = true
                                }
                                Task {
                                    try? await Task.sleep(nanoseconds: PixelAlertTransition.copiedRevertNanos)
                                    withAnimation(PixelMotion.fastSpatial) {
                                        copiedOTP = false
                                    }
                                }
                            }
                        }

                        if leftLine == nil, item.actions.contains(where: { $0.hasReply }) {
                            PixelPillButton(
                                showingReply ? "Cancel reply" : "Reply",
                                icon: "reply",
                                role: showingReply ? .primary : .surface,
                                height: 32
                            ) {
                                withAnimation(PixelMotion.defaultSpatial) {
                                    showingReply.toggle()
                                }
                            }
                            .disabled(busy)
                        }

                        ForEach(leftLine == nil ? item.actions.filter { !$0.hasReply } : [], id: \.index) { action in
                            PixelPillButton(action.title, role: .surface, height: 32) {
                                run {
                                    await env.notifications.toastInvoke(key: item.key, index: action.index)
                                }
                            }
                            .disabled(busy)
                        }
                    }
                    .padding(.top, 2)
                }
            }
        }
    }

    private var hasButtons: Bool { item.otp != nil && !item.redacted || leftLine == nil && !item.actions.isEmpty }

    private func sendReply() {
        let text = replyText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !busy else { return }
        run {
            let err = await env.notifications.toastReply(key: item.key, text: text)
            if err == nil {
                replyText = ""
                showingReply = false
            }
            return err
        }
    }

    private func run(_ op: @escaping () async -> String?) {
        guard !busy else { return }
        busy = true
        Task {
            let err = await op()
            busy = false
            onError(err)
        }
    }

    private static let timeFormatter: DateFormatter = {
        let f = DateFormatter()
        f.timeStyle = .short
        f.dateStyle = .none
        return f
    }()
}

/// Shared notification-shade motion: cards slide in from the top (pushing the stack down on
/// default spatial) and shrink-fade out so neighbors recoil into the gap.
enum PixelAlertTransition {
    static var card: AnyTransition {
        if PixelMotion.reduceMotion { return .opacity }
        return .asymmetric(
            insertion: .move(edge: .top).combined(with: .opacity),
            removal: .scale(scale: 0.92).combined(with: .opacity)
        )
    }

    /// How long a "Copied" pill stays before morphing back to "Copy".
    static let copiedRevertNanos: UInt64 = 1_600_000_000
}

extension AlertsView {
    @ViewBuilder
    fileprivate func notificationGroup(_ items: [NotificationItem]) -> some View {
        PixelSegmentedGroup {
            ForEach(Array(items.enumerated()), id: \.element.key) { index, item in
                let pos = PixelSegmentPosition.position(index: index, count: items.count)
                PixelGroupRow(position: pos, padding: EdgeInsets(top: 16, leading: 18, bottom: 16, trailing: 18)) {
                    NotificationRowView(item: item) { msg in
                        statusBanner = msg
                    }
                }
                .contextMenu { AlertAppActions(item: item, onCleared: { statusBanner = $0 }) }
                .transition(PixelAlertTransition.card)
            }
        }
        // New alerts push the stack down; dismissals let neighbors recoil into place.
        .animation(PixelMotion.defaultSpatial, value: items.map(\.key))
    }

    /// Ongoing and silent rows (system status, services, media, low-importance apps): collapsed by
    /// default, as in the phone's own "Silent" shade section.
    @ViewBuilder
    fileprivate func quietSection(_ items: [NotificationItem]) -> some View {
        let isOpen = showQuiet || isNarrowed
        VStack(alignment: .leading, spacing: 10) {
            AlertFoldHeader(title: "Ongoing and silent", count: items.count, isOpen: isOpen) { showQuiet.toggle() }
                .accessibilityLabel(isOpen ? "Hide ongoing and silent notifications" : "Show ongoing and silent notifications")
            if isOpen {
                notificationGroup(items)
            }
        }
    }

    /// Alerts that left the phone while Conduit runs. A code can still be copied; nothing else.
    @ViewBuilder
    fileprivate func earlierSection(_ entries: [EarlierAlerts<NotificationItem>.Entry]) -> some View {
        let isOpen = showEarlier || isNarrowed
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                AlertFoldHeader(title: "Earlier this session", count: entries.count, isOpen: isOpen) { showEarlier.toggle() }
                    .help("Alerts that left the phone. Kept in memory until Conduit quits, never on disk.")
                    .accessibilityLabel(isOpen ? "Hide earlier alerts" : "Show earlier alerts")
                PixelPillButton("Forget", role: .surface, height: 28) { env.notifications.forgetEarlier() }
                    .help("Forgets every earlier alert")
            }
            if isOpen {
                TimelineView(.periodic(from: .now, by: 30)) { timeline in
                    let now = Int64(timeline.date.timeIntervalSince1970 * 1000)
                    PixelSegmentedGroup {
                        ForEach(Array(entries.enumerated()), id: \.element.key) { index, entry in
                            PixelGroupRow(position: .position(index: index, count: entries.count),
                                          padding: EdgeInsets(top: 16, leading: 18, bottom: 16, trailing: 18)) {
                                NotificationRowView(item: entry.item,
                                                    leftLine: AlertsList.leftLine(removedMs: entry.removedMs, nowMs: now)) { _ in }
                            }
                            .contextMenu { AlertAppActions(item: entry.item, isActive: false) }
                        }
                    }
                }
            }
        }
    }
}
