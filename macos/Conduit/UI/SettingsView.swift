import SwiftUI

/// Live permissions checklist, continuity preferences, scrcpy detection status, and About info.
struct SettingsView: View {
    @EnvironmentObject private var env: AppEnvironment

    private var appVersion: String {
        Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0.1.0"
    }

    var body: some View {
        Form {
            permissionsSection
            preferencesSection
            toolsSection
            aboutSection
        }
        .formStyle(.grouped)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .onAppear {
            if env.tunnel.state == .active {
                env.notifications.refreshPermissions()
            }
        }
    }

    // MARK: - Permissions

    @ViewBuilder
    private var permissionsSection: some View {
        Section {
            if let perms = env.notifications.permissions {
                permissionRow("Notification Access", granted: perms.notificationListenerGranted)
                permissionRow("Notification Listener Bound", granted: perms.notificationListenerBound)
                permissionRow("Post Notifications", granted: perms.postNotificationsGranted)
                permissionRow("All Files Access", granted: perms.allFilesAccess)
            } else {
                HStack {
                    Text("Phone permissions")
                    Spacer()
                    Text(env.tunnel.state == .active ? "Not loaded" : "Phone not connected")
                        .foregroundStyle(.secondary)
                }
            }

            if let call = env.telemetry.call {
                HStack {
                    Text("Call Awareness")
                    Spacer()
                    if !call.supported {
                        Text("Unsupported").foregroundStyle(.secondary)
                    } else if !call.permissionGranted {
                        Label("Permission Missing", systemImage: "xmark.circle.fill")
                            .foregroundStyle(.red)
                    } else if !call.enabled {
                        Text("Disabled on Phone").foregroundStyle(.secondary)
                    } else {
                        Label(call.canControl ? "Enabled (Full Control)" : "Enabled (Read Only)",
                              systemImage: "checkmark.circle.fill")
                            .foregroundStyle(.green)
                    }
                }
            } else {
                HStack {
                    Text("Call Awareness")
                    Spacer()
                    Text(env.tunnel.state == .active ? "Waiting for telemetry…" : "Phone not connected")
                        .foregroundStyle(.secondary)
                }
            }
        } header: {
            HStack {
                Text("Permissions")
                Spacer()
                if env.notifications.isRefreshingPermissions {
                    ProgressView()
                        .controlSize(.small)
                }
                Button("Refresh") {
                    env.notifications.refreshPermissions()
                }
                .controlSize(.small)
                .disabled(env.tunnel.state != .active || env.notifications.isRefreshingPermissions)
            }
        }
    }

    @ViewBuilder
    private func permissionRow(_ title: String, granted: Bool) -> some View {
        HStack {
            Text(title)
            Spacer()
            Label(granted ? "Granted" : "Not Granted",
                  systemImage: granted ? "checkmark.circle.fill" : "exclamationmark.triangle.fill")
                .foregroundStyle(granted ? .green : .orange)
        }
    }

    // MARK: - Preferences

    @ViewBuilder
    private var preferencesSection: some View {
        Section("Preferences") {
            Toggle("Auto-Sync Clipboard", isOn: Binding(
                get: { env.clipboard.autoSyncEnabled },
                set: { env.clipboard.autoSyncEnabled = $0 }
            ))
            Toggle("Floating Alerts", isOn: Binding(
                get: { env.notifications.floatingAlertsEnabled },
                set: { env.notifications.floatingAlertsEnabled = $0 }
            ))
            Toggle("Hide Sensitive Apps", isOn: Binding(
                get: { env.notifications.hideSensitiveApps },
                set: { env.notifications.hideSensitiveApps = $0 }
            ))
        }
    }

    // MARK: - Tools

    @ViewBuilder
    private var toolsSection: some View {
        Section("Local Tools") {
            HStack {
                Text("scrcpy")
                Spacer()
                if let path = env.scrcpy.scrcpyPath {
                    Label(path, systemImage: "checkmark.circle.fill")
                        .foregroundStyle(.green)
                        .lineLimit(1)
                        .truncationMode(.middle)
                } else {
                    Label("Not found (brew install scrcpy)", systemImage: "xmark.circle.fill")
                        .foregroundStyle(.orange)
                }
            }
            HStack {
                Text("adb")
                Spacer()
                if let path = env.scrcpy.adbPath {
                    Label(path, systemImage: "checkmark.circle.fill")
                        .foregroundStyle(.green)
                        .lineLimit(1)
                        .truncationMode(.middle)
                } else {
                    Label("Not found", systemImage: "xmark.circle.fill")
                        .foregroundStyle(.orange)
                }
            }
        }
    }

    // MARK: - About

    @ViewBuilder
    private var aboutSection: some View {
        Section("About") {
            LabeledContent("Application", value: "Conduit v2")
            LabeledContent("Version", value: appVersion)
            LabeledContent("Architecture", value: "100% local loopback (127.0.0.1)")
            LabeledContent("Privacy", value: "Zero accounts · Zero telemetry")
        }
    }
}
