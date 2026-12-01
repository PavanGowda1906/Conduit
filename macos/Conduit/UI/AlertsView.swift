import SwiftUI

/// Live notification inbox matching `Conduit — Alerts`: OTP 1-click Copy pills, inline Reply,
/// custom notification actions, Open on Phone, Dismiss, Floating Alerts & Sensitive App toggles.
/// Notification titles, bodies, and OTPs remain in memory only and are never logged or written to disk.
struct AlertsView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.conduitPalette) private var palette

    enum Filter: String, CaseIterable {
        case all = "All"
        case otp = "OTP"
        case replyable = "Replyable"
        case ongoing = "Ongoing"
    }

    @State private var filter: Filter = .all
    @State private var searchText = ""
    @State private var statusBanner: String?

    private var allSorted: [NotificationItem] {
        env.notifications.active.values.sorted {
            if $0.postTimeMs != $1.postTimeMs { return $0.postTimeMs > $1.postTimeMs }
            return $0.key < $1.key
        }
    }

    private var filteredNotifications: [NotificationItem] {
        allSorted.filter { item in
            switch filter {
            case .all: break
            case .otp:
                guard item.otp != nil, !item.redacted else { return false }
            case .replyable:
                guard item.actions.contains(where: { $0.hasReply }) else { return false }
            case .ongoing:
                guard item.isOngoing else { return false }
            }
            if !searchText.isEmpty {
                let q = searchText.lowercased()
                let appMatch = item.appLabel.lowercased().contains(q) || item.package.lowercased().contains(q)
                let contentMatch = !item.redacted && (item.title.lowercased().contains(q) || item.text.lowercased().contains(q))
                return appMatch || contentMatch
            }
            return true
        }
    }

    var body: some View {
        VStack(spacing: ConduitTheme.spaceMd) {
            controlHeaderCard

            if let statusBanner {
                ConduitBanner(message: statusBanner, tone: .info, actionTitle: "Dismiss") {
                    self.statusBanner = nil
                }
            }

            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .padding(ConduitTheme.spaceXl)
        .frame(minWidth: 0, maxWidth: .infinity, maxHeight: .infinity)
    }

    // MARK: - Control Header

    @ViewBuilder
    private var controlHeaderCard: some View {
        ConduitCard(padding: 12) {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 10) {
                    ConduitSearchField(
                        placeholder: "Filter alerts…",
                        text: $searchText,
                        minWidth: 110,
                        maxWidth: 250
                    )

                    StatusPill(
                        text: compactStatusLabel,
                        dotColor: listenerDotColor,
                        tint: listenerDotColor
                    )
                    .help(env.notifications.statusLine)

                    Spacer(minLength: 4)

                    Button {
                        env.notifications.showTestAlert()
                    } label: {
                        Label("Test Alert", systemImage: "bell.badge")
                    }
                    .buttonStyle(ConduitButtonStyle(variant: .secondary, compact: true))

                    Button {
                        Task { statusBanner = await env.notifications.clearAll() }
                    } label: {
                        Label("Clear All", systemImage: "checkmark.circle")
                    }
                    .buttonStyle(ConduitButtonStyle(variant: .destructive, compact: true))
                    .disabled(allSorted.isEmpty)
                }

                Divider().overlay(palette.borderHairline)

                FlowRowLayout(spacing: 8, rowSpacing: 8) {
                    ForEach(Filter.allCases, id: \.self) { f in
                        filterPill(f)
                    }

                    Toggle("Floating Alerts", isOn: Binding(
                        get: { env.notifications.floatingAlertsEnabled },
                        set: { env.notifications.floatingAlertsEnabled = $0 }
                    ))
                    .toggleStyle(.switch)
                    .controlSize(.small)
                    .font(ConduitTheme.bodySubtext)
                    .fixedSize()
                    .padding(.leading, 6)

                    Toggle("Hide Sensitive", isOn: Binding(
                        get: { env.notifications.hideSensitiveApps },
                        set: { env.notifications.hideSensitiveApps = $0 }
                    ))
                    .toggleStyle(.switch)
                    .controlSize(.small)
                    .font(ConduitTheme.bodySubtext)
                    .fixedSize()
                    .help("Hide content from banking, wallet, authenticator, and password-manager apps.")
                }
            }
        }
    }

    @ViewBuilder
    private func filterPill(_ f: Filter) -> some View {
        let count = countForFilter(f)
        let selected = filter == f
        Button {
            filter = f
        } label: {
            HStack(spacing: 5) {
                Text(f.rawValue)
                    .font(ConduitTheme.labelCaption.weight(selected ? .semibold : .medium))
                Text("\(count)")
                    .font(.system(size: 10, weight: .semibold, design: .monospaced))
                    .padding(.horizontal, 5)
                    .padding(.vertical, 1)
                    .background(Color.white.opacity(selected ? 0.22 : 0.09), in: Capsule())
            }
            .foregroundStyle(selected ? palette.accentForeground : palette.textSecondary)
            .padding(.horizontal, 10)
            .frame(height: ConduitTheme.compactControlHeight)
            .background(
                selected ? palette.accent : Color.white.opacity(0.05),
                in: Capsule()
            )
            .overlay(
                Capsule().strokeBorder(selected ? Color.white.opacity(0.20) : palette.borderHairline, lineWidth: 0.75)
            )
        }
        .buttonStyle(.plain)
        .fixedSize()
    }

    private func countForFilter(_ f: Filter) -> Int {
        switch f {
        case .all: return allSorted.count
        case .otp: return allSorted.filter { $0.otp != nil && !$0.redacted }.count
        case .replyable: return allSorted.filter { $0.actions.contains(where: { $0.hasReply }) }.count
        case .ongoing: return allSorted.filter(\.isOngoing).count
        }
    }

    private var compactStatusLabel: String {
        switch env.notifications.listenerBound {
        case .none: return "Waiting for Phone"
        case .some(true): return "Listener Active · \(allSorted.count)"
        case .some(false):
            if env.notifications.permissions?.notificationListenerGranted == false {
                return "Access Not Granted"
            }
            return "Listener Disconnected"
        }
    }

    private var listenerDotColor: Color {
        switch env.notifications.listenerBound {
        case .some(true): return palette.accent
        case .some(false): return ConduitTheme.systemOrange
        case .none: return palette.textTertiary
        }
    }

    // MARK: - Content

    @ViewBuilder
    private var content: some View {
        if filteredNotifications.isEmpty {
            ConduitCard {
                ConduitEmptyState(
                    icon: allSorted.isEmpty ? "bell.slash" : "line.3.horizontal.decrease.circle",
                    title: emptyTitle,
                    message: emptyMessage,
                    actionTitle: allSorted.isEmpty && env.tunnel.state == .disconnected ? "Connect Phone" : (filter != .all ? "Show All Alerts" : nil)
                ) {
                    if allSorted.isEmpty && env.tunnel.state == .disconnected {
                        env.tunnel.connect()
                    } else {
                        filter = .all
                        searchText = ""
                    }
                }
            }
        } else {
            ScrollView {
                LazyVStack(spacing: 10) {
                    ForEach(filteredNotifications, id: \.key) { item in
                        NotificationCardRow(item: item) { msg in
                            statusBanner = msg
                        }
                    }
                }
                .padding(.bottom, 8)
            }
        }
    }

    private var emptyTitle: String {
        if allSorted.isEmpty { return "No Active Notifications" }
        switch filter {
        case .all: return "No Matching Alerts"
        case .otp: return "No OTP Alerts"
        case .replyable: return "No Replyable Alerts"
        case .ongoing: return "No Ongoing Alerts"
        }
    }

    private var emptyMessage: String {
        if allSorted.isEmpty {
            return env.tunnel.state == .active
                ? env.notifications.statusLine
                : "Connect your phone to receive live alerts, inline replies, and 1-click OTP pills."
        }
        return "No active notifications match this filter. Clear the filter to view all alerts."
    }
}

private struct NotificationCardRow: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.conduitPalette) private var palette

    let item: NotificationItem
    let onError: (String?) -> Void

    @State private var showingReply = false
    @State private var replyText = ""
    @State private var busy = false
    @State private var copiedOTP = false

    var body: some View {
        let hasOTP = item.otp != nil && !item.redacted
        ConduitCard(
            borderColor: hasOTP ? palette.accentSecondary.opacity(0.4) : nil,
            padding: 14
        ) {
            VStack(alignment: .leading, spacing: 10) {
                HStack(alignment: .center, spacing: 8) {
                    StatusPill(
                        text: item.appLabel.isEmpty ? item.package : item.appLabel,
                        icon: item.redacted ? "lock.shield.fill" : "app.badge",
                        tint: item.redacted ? ConduitTheme.systemOrange : palette.accent
                    )

                    if item.isOngoing {
                        StatusPill(text: "Ongoing", tint: palette.textSecondary)
                    }
                    if hasOTP {
                        StatusPill(text: "OTP Detected", icon: "key.fill", tint: palette.accentSecondary)
                    }

                    Spacer()

                    Text(Self.timeFormatter.string(from: Date(timeIntervalSince1970: Double(item.postTimeMs) / 1000)))
                        .font(ConduitTheme.metricMono)
                        .foregroundStyle(palette.textTertiary)
                        .monospacedDigit()
                }

                if item.redacted {
                    ConduitInsetWell(padding: 10) {
                        HStack(spacing: 8) {
                            Image(systemName: "eye.slash.fill")
                                .foregroundStyle(ConduitTheme.systemOrange)
                            VStack(alignment: .leading, spacing: 2) {
                                Text("Hidden for privacy")
                                    .font(ConduitTheme.bodyMedium)
                                    .foregroundStyle(palette.textPrimary)
                                Text("Content from this sensitive app is not shown on the Mac.")
                                    .font(ConduitTheme.bodySubtext)
                                    .foregroundStyle(palette.textSecondary)
                            }
                        }
                    }
                } else {
                    VStack(alignment: .leading, spacing: 3) {
                        if !item.title.isEmpty {
                            Text(item.title)
                                .font(ConduitTheme.headlineSm)
                                .foregroundStyle(palette.textPrimary)
                        }
                        if !item.text.isEmpty {
                            Text(item.text)
                                .font(ConduitTheme.bodyDefault)
                                .lineSpacing(2)
                                .foregroundStyle(palette.textSecondary)
                        }
                    }
                }

                FlowRowLayout(spacing: 8, rowSpacing: 8) {
                    if let otp = item.otp, !item.redacted {
                        Button {
                            env.notifications.copyConcealedOTP(otp)
                            copiedOTP = true
                        } label: {
                            Label(copiedOTP ? "Copied \(otp)" : "Copy \(otp)", systemImage: copiedOTP ? "checkmark" : "key.fill")
                        }
                        .buttonStyle(ConduitButtonStyle(variant: .primary, compact: true))
                    }

                    if item.actions.contains(where: { $0.hasReply }) {
                        Button {
                            showingReply.toggle()
                        } label: {
                            Label(showingReply ? "Cancel" : "Reply", systemImage: "arrowshape.turn.up.left")
                        }
                        .buttonStyle(ConduitButtonStyle(variant: .secondary, compact: true))
                        .disabled(busy)
                    }

                    ForEach(item.actions.filter { !$0.hasReply }.prefix(2), id: \.index) { action in
                        Button(action.title) {
                            run {
                                await env.notifications.toastInvoke(key: item.key, index: action.index)
                            }
                        }
                        .buttonStyle(ConduitButtonStyle(variant: .secondary, compact: true))
                        .disabled(busy)
                    }

                    Button {
                        run {
                            await env.notifications.toastOpenOnPhone(package: item.package)
                        }
                    } label: {
                        Label("Open", systemImage: "iphone")
                    }
                    .buttonStyle(ConduitButtonStyle(variant: .subtle, compact: true))
                    .disabled(busy)
                    .help("Open on Phone")

                    Button {
                        run {
                            await env.notifications.toastDismissOnPhone(key: item.key)
                        }
                    } label: {
                        Label("Dismiss", systemImage: "xmark")
                    }
                    .buttonStyle(ConduitButtonStyle(variant: .subtle, compact: true))
                    .disabled(busy || item.isOngoing)
                }

                if showingReply {
                    ConduitInsetWell(padding: 8) {
                        HStack(spacing: 8) {
                            TextField("Type reply to send from Mac…", text: $replyText)
                                .textFieldStyle(.plain)
                                .font(ConduitTheme.bodyDefault)
                                .onSubmit { sendReply() }
                            Button {
                                sendReply()
                            } label: {
                                Label("Send", systemImage: "paperplane.fill")
                            }
                            .buttonStyle(ConduitButtonStyle(variant: .primary, compact: true))
                            .disabled(busy || replyText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                        }
                    }
                }
            }
        }
    }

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
