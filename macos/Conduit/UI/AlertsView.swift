import SwiftUI

/// Live notification inbox backed by `NotificationStore`.
/// Notification titles, bodies, and OTPs remain in memory only and are never logged or written to disk.
struct AlertsView: View {
    @EnvironmentObject private var env: AppEnvironment

    @State private var statusBanner: String?

    private var sortedNotifications: [NotificationItem] {
        env.notifications.active.values.sorted {
            if $0.postTimeMs != $1.postTimeMs { return $0.postTimeMs > $1.postTimeMs }
            return $0.key < $1.key
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            toolbar
            Divider()
            if let statusBanner {
                bannerView(statusBanner)
                Divider()
            }
            content
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    // MARK: - Toolbar

    @ViewBuilder
    private var toolbar: some View {
        HStack(spacing: 12) {
            Toggle("Floating Alerts", isOn: Binding(
                get: { env.notifications.floatingAlertsEnabled },
                set: { env.notifications.floatingAlertsEnabled = $0 }
            ))
            Toggle("Hide Sensitive Apps", isOn: Binding(
                get: { env.notifications.hideSensitiveApps },
                set: { env.notifications.hideSensitiveApps = $0 }
            ))
            .help("Hide content from banking, wallet, authenticator, and password-manager apps.")

            Spacer()

            Button("Test Alert") {
                env.notifications.showTestAlert()
            }
            .controlSize(.small)

            Button("Clear All") {
                Task {
                    statusBanner = await env.notifications.clearAll()
                }
            }
            .controlSize(.small)
            .disabled(sortedNotifications.isEmpty)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }

    @ViewBuilder
    private func bannerView(_ message: String) -> some View {
        HStack(spacing: 8) {
            Image(systemName: "info.circle")
                .foregroundStyle(.secondary)
            Text(message)
                .font(.caption)
            Spacer()
            Button("Dismiss") { statusBanner = nil }
                .controlSize(.small)
                .buttonStyle(.borderless)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(Color.secondary.opacity(0.08))
    }

    // MARK: - Content

    @ViewBuilder
    private var content: some View {
        if sortedNotifications.isEmpty {
            VStack(spacing: 8) {
                Image(systemName: "bell.slash")
                    .font(.largeTitle)
                    .foregroundStyle(.secondary)
                Text("No Active Notifications")
                    .font(.headline)
                Text(env.tunnel.state == .active ? env.notifications.statusLine : "Connect your phone to receive live alerts.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            List {
                ForEach(sortedNotifications, id: \.key) { item in
                    NotificationRowView(item: item) { msg in
                        statusBanner = msg
                    }
                    .padding(.vertical, 4)
                }
            }
            .listStyle(.inset)
        }
    }
}

private struct NotificationRowView: View {
    @EnvironmentObject private var env: AppEnvironment

    let item: NotificationItem
    let onError: (String?) -> Void

    @State private var showingReply = false
    @State private var replyText = ""
    @State private var busy = false
    @State private var copiedOTP = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text(item.appLabel.isEmpty ? item.package : item.appLabel)
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                if item.isOngoing {
                    Text("Ongoing")
                        .font(.caption2)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 1)
                        .background(Color.secondary.opacity(0.12), in: Capsule())
                        .foregroundStyle(.secondary)
                }
                Spacer()
                Text(Self.timeFormatter.string(from: Date(timeIntervalSince1970: Double(item.postTimeMs) / 1000)))
                    .font(.caption2)
                    .foregroundStyle(.tertiary)
            }

            if item.redacted {
                Text("Hidden for privacy")
                    .font(.subheadline.weight(.medium))
                    .foregroundStyle(.secondary)
                Text("Content from this app is not shown on the Mac.")
                    .font(.caption)
                    .foregroundStyle(.tertiary)
            } else {
                if !item.title.isEmpty {
                    Text(item.title)
                        .font(.subheadline.weight(.semibold))
                }
                if !item.text.isEmpty {
                    Text(item.text)
                        .font(.body)
                        .foregroundStyle(.secondary)
                }
            }

            HStack(spacing: 8) {
                if let otp = item.otp, !item.redacted {
                    Button {
                        env.notifications.copyConcealedOTP(otp)
                        copiedOTP = true
                    } label: {
                        Label(copiedOTP ? "Copied \(otp)" : "Copy \(otp)", systemImage: copiedOTP ? "checkmark" : "key.fill")
                    }
                    .controlSize(.small)
                    .buttonStyle(.borderedProminent)
                }

                if item.actions.contains(where: { $0.hasReply }) {
                    Button(showingReply ? "Cancel Reply" : "Reply") {
                        showingReply.toggle()
                    }
                    .controlSize(.small)
                    .disabled(busy)
                }

                ForEach(item.actions.filter { !$0.hasReply }, id: \.index) { action in
                    Button(action.title) {
                        run {
                            await env.notifications.toastInvoke(key: item.key, index: action.index)
                        }
                    }
                    .controlSize(.small)
                    .disabled(busy)
                }

                Spacer()

                Button("Open on Phone") {
                    run {
                        await env.notifications.toastOpenOnPhone(package: item.package)
                    }
                }
                .controlSize(.small)
                .disabled(busy)

                Button("Dismiss") {
                    run {
                        await env.notifications.toastDismissOnPhone(key: item.key)
                    }
                }
                .controlSize(.small)
                .disabled(busy || item.isOngoing)
            }

            if showingReply {
                HStack(spacing: 8) {
                    TextField("Reply…", text: $replyText)
                        .textFieldStyle(.roundedBorder)
                        .onSubmit { sendReply() }
                    Button("Send") { sendReply() }
                        .controlSize(.small)
                        .disabled(busy || replyText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
                .padding(.top, 2)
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
