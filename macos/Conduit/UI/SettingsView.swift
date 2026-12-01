import SwiftUI

/// Live permissions checklist (`getPermissions()`), continuity preferences, editable workspace theme
/// with open-source presets (Catppuccin, Gruvbox, Nord, Dracula, Tokyo Night, Rosé Pine) + file import,
/// `scrcpy` / `adb` local tool detection, and local-only About section.
struct SettingsView: View {
    @EnvironmentObject private var env: AppEnvironment
    @EnvironmentObject private var theme: ThemeStore
    @Environment(\.conduitPalette) private var palette

    @State private var showThemeEditor = false

    private var appVersion: String {
        Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0.1.0"
    }

    var body: some View {
        ScrollView {
            LazyVGrid(
                columns: [GridItem(.adaptive(minimum: 380), spacing: ConduitTheme.spaceMd)],
                alignment: .leading,
                spacing: ConduitTheme.spaceMd
            ) {
                permissionsCard
                preferencesCard
                themeCard
                toolsCard
                aboutCard
            }
            .padding(ConduitTheme.spaceXl)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onAppear {
            if env.tunnel.state == .active {
                env.notifications.refreshPermissions()
            }
        }
    }

    // MARK: - Permissions

    @ViewBuilder
    private var permissionsCard: some View {
        ConduitCard {
            VStack(alignment: .leading, spacing: 14) {
                HStack {
                    Label("Phone Permissions", systemImage: "checkmark.shield.fill")
                        .font(ConduitTheme.headlineSm)
                        .foregroundStyle(palette.textPrimary)
                    Spacer()
                    if env.notifications.isRefreshingPermissions {
                        ProgressView()
                            .controlSize(.small)
                    }
                    Button {
                        env.notifications.refreshPermissions()
                    } label: {
                        Label("Refresh", systemImage: "arrow.clockwise")
                    }
                    .buttonStyle(ConduitButtonStyle(variant: .secondary, compact: true))
                    .disabled(env.tunnel.state != .active || env.notifications.isRefreshingPermissions)
                }

                ConduitInsetWell(padding: 12) {
                    VStack(spacing: 10) {
                        if let perms = env.notifications.permissions {
                            permissionRow("Notification Access", granted: perms.notificationListenerGranted)
                            Divider().overlay(palette.borderHairline)
                            permissionRow("Notification Listener Bound", granted: perms.notificationListenerBound)
                            Divider().overlay(palette.borderHairline)
                            permissionRow("Post Notifications", granted: perms.postNotificationsGranted)
                            Divider().overlay(palette.borderHairline)
                            permissionRow("All Files Access", granted: perms.allFilesAccess)
                        } else {
                            HStack {
                                Text("Phone permissions")
                                    .font(ConduitTheme.bodySubtext)
                                    .foregroundStyle(palette.textSecondary)
                                Spacer()
                                StatusPill(
                                    text: env.tunnel.state == .active ? "Not loaded" : "Phone not connected",
                                    tint: palette.textTertiary
                                )
                            }
                        }

                        Divider().overlay(palette.borderHairline)

                        callAwarenessRow
                    }
                }
            }
            .frame(maxHeight: .infinity, alignment: .topLeading)
        }
    }

    @ViewBuilder
    private func permissionRow(_ title: String, granted: Bool) -> some View {
        HStack {
            Text(title)
                .font(ConduitTheme.bodyDefault)
                .foregroundStyle(palette.textPrimary)
            Spacer()
            StatusPill(
                text: granted ? "Granted" : "Not Granted",
                icon: granted ? "checkmark.circle.fill" : "exclamationmark.triangle.fill",
                tint: granted ? palette.accent : ConduitTheme.systemOrange
            )
        }
    }

    @ViewBuilder
    private var callAwarenessRow: some View {
        HStack {
            Text("Call Awareness")
                .font(ConduitTheme.bodyDefault)
                .foregroundStyle(palette.textPrimary)
            Spacer()
            if let call = env.telemetry.call {
                if !call.supported {
                    StatusPill(text: "Unsupported", tint: palette.textTertiary)
                } else if !call.permissionGranted {
                    StatusPill(text: "Permission Missing", icon: "xmark.circle.fill", tint: ConduitTheme.systemRed)
                } else if !call.enabled {
                    StatusPill(text: "Disabled on Phone", tint: palette.textSecondary)
                } else {
                    StatusPill(
                        text: call.canControl ? "Enabled (Full Control)" : "Enabled (Read Only)",
                        icon: "checkmark.circle.fill",
                        tint: palette.accent
                    )
                }
            } else {
                StatusPill(
                    text: env.tunnel.state == .active ? "Waiting for telemetry…" : "Phone not connected",
                    tint: palette.textTertiary
                )
            }
        }
    }

    // MARK: - Preferences

    @ViewBuilder
    private var preferencesCard: some View {
        ConduitCard {
            VStack(alignment: .leading, spacing: 14) {
                Label("Continuity Preferences", systemImage: "slider.horizontal.3")
                    .font(ConduitTheme.headlineSm)
                    .foregroundStyle(palette.textPrimary)

                ConduitInsetWell(padding: 12) {
                    VStack(spacing: 11) {
                        preferenceRow(
                            title: "Auto-Sync Clipboard",
                            subtitle: "Keeps Mac and phone clipboards in sync while connected.",
                            isOn: Binding(
                                get: { env.clipboard.autoSyncEnabled },
                                set: { env.clipboard.autoSyncEnabled = $0 }
                            )
                        )
                        Divider().overlay(palette.borderHairline)
                        preferenceRow(
                            title: "Floating Alerts",
                            subtitle: "Display non-activating floating panels for incoming alerts.",
                            isOn: Binding(
                                get: { env.notifications.floatingAlertsEnabled },
                                set: { env.notifications.floatingAlertsEnabled = $0 }
                            )
                        )
                        Divider().overlay(palette.borderHairline)
                        preferenceRow(
                            title: "Hide Sensitive Apps",
                            subtitle: "Redact banking, wallet, authenticator, and password apps.",
                            isOn: Binding(
                                get: { env.notifications.hideSensitiveApps },
                                set: { env.notifications.hideSensitiveApps = $0 }
                            )
                        )
                    }
                }
            }
            .frame(maxHeight: .infinity, alignment: .topLeading)
        }
    }

    @ViewBuilder
    private func preferenceRow(title: String, subtitle: String, isOn: Binding<Bool>) -> some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(ConduitTheme.bodyMedium)
                    .foregroundStyle(palette.textPrimary)
                Text(subtitle)
                    .font(ConduitTheme.labelCaption)
                    .lineSpacing(2)
                    .foregroundStyle(palette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer()
            Toggle("", isOn: isOn)
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
        }
    }

    // MARK: - Workspace Theme Card

    @ViewBuilder
    private var themeCard: some View {
        ConduitCard {
            VStack(alignment: .leading, spacing: 14) {
                HStack {
                    Label("Workspace Theme", systemImage: "paintpalette.fill")
                        .font(ConduitTheme.headlineSm)
                        .foregroundStyle(palette.textPrimary)
                    Spacer()
                    StatusPill(text: theme.activePresetName, icon: theme.mode.icon, tint: palette.accent)
                }

                ConduitInsetWell(padding: 12) {
                    VStack(alignment: .leading, spacing: 12) {
                        HStack(spacing: 12) {
                            ZStack {
                                theme.baseCanvasColor
                                ForEach(theme.nodes) { node in
                                    RadialGradient(
                                        colors: [node.color.opacity(0.65), Color.clear],
                                        center: UnitPoint(x: node.x, y: node.y),
                                        startRadius: 2,
                                        endRadius: 36
                                    )
                                }
                            }
                            .frame(width: 68, height: 42)
                            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                            .overlay(
                                RoundedRectangle(cornerRadius: 8, style: .continuous)
                                    .strokeBorder(palette.borderProminent, lineWidth: 0.75)
                            )

                            VStack(alignment: .leading, spacing: 4) {
                                HStack(spacing: 6) {
                                    Circle().fill(palette.surfaceContent).frame(width: 12, height: 12)
                                        .overlay(Circle().strokeBorder(palette.borderProminent, lineWidth: 0.75))
                                    Circle().fill(palette.accent).frame(width: 12, height: 12)
                                        .overlay(Circle().strokeBorder(palette.borderProminent, lineWidth: 0.75))
                                    ForEach(theme.nodes) { node in
                                        Circle()
                                            .fill(node.color)
                                            .frame(width: 12, height: 12)
                                            .overlay(Circle().strokeBorder(palette.borderProminent, lineWidth: 0.75))
                                    }
                                    Text("· \(Int(round(theme.intensity * 100)))%")
                                        .font(ConduitTheme.metricMono)
                                        .foregroundStyle(palette.textSecondary)
                                        .monospacedDigit()
                                }
                                Text("Catppuccin, Gruvbox, Nord, Dracula, Tokyo Night, or import your own theme.")
                                    .font(ConduitTheme.labelCaption)
                                    .foregroundStyle(palette.textTertiary)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }

                        FlowRowLayout(spacing: 6, rowSpacing: 6) {
                            ForEach(ThemeStore.builtInPresets.prefix(5)) { preset in
                                let active = theme.activePresetID == preset.id
                                Button {
                                    theme.applyPreset(preset)
                                } label: {
                                    HStack(spacing: 5) {
                                        Circle().fill(Color(hex: preset.accentHex)).frame(width: 7, height: 7)
                                        Text(preset.name)
                                    }
                                }
                                .buttonStyle(ConduitButtonStyle(variant: active ? .primary : .subtle, compact: true))
                            }
                        }

                        HStack(spacing: 8) {
                            Button {
                                showThemeEditor.toggle()
                            } label: {
                                Label("Edit & Import…", systemImage: "slider.horizontal.below.rectangle")
                            }
                            .buttonStyle(ConduitButtonStyle(variant: .primary, compact: true))
                            .popover(isPresented: $showThemeEditor, arrowEdge: .bottom) {
                                ThemeEditorView()
                                    .environmentObject(theme)
                                    .environment(\.conduitPalette, palette)
                            }

                            Button {
                                theme.resetToDefault()
                            } label: {
                                Label("Reset Default", systemImage: "arrow.counterclockwise")
                            }
                            .buttonStyle(ConduitButtonStyle(variant: .secondary, compact: true))

                            Spacer()
                        }
                    }
                }
            }
            .frame(maxHeight: .infinity, alignment: .topLeading)
        }
    }

    // MARK: - Local Tools

    @ViewBuilder
    private var toolsCard: some View {
        ConduitCard {
            VStack(alignment: .leading, spacing: 14) {
                Label("Local Tools", systemImage: "terminal.fill")
                    .font(ConduitTheme.headlineSm)
                    .foregroundStyle(palette.textPrimary)

                ConduitInsetWell(padding: 12) {
                    VStack(spacing: 10) {
                        toolRow(name: "scrcpy", hint: "Screen mirror, PC Mode & camera", path: env.scrcpy.scrcpyPath, missingLabel: "Not found (brew install scrcpy)")
                        Divider().overlay(palette.borderHairline)
                        toolRow(name: "adb", hint: "USB loopback tunnel & app launcher", path: env.scrcpy.adbPath, missingLabel: "Not found")
                    }
                }
            }
            .frame(maxHeight: .infinity, alignment: .topLeading)
        }
    }

    @ViewBuilder
    private func toolRow(name: String, hint: String, path: String?, missingLabel: String) -> some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(name)
                    .font(ConduitTheme.bodyMedium)
                    .foregroundStyle(palette.textPrimary)
                Text(hint)
                    .font(ConduitTheme.labelCaption)
                    .foregroundStyle(palette.textTertiary)
            }
            Spacer()
            if let path {
                HStack(spacing: 5) {
                    Image(systemName: "checkmark.circle.fill")
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(palette.accent)
                    Text(path)
                        .font(ConduitTheme.metricMono)
                        .foregroundStyle(palette.accent)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                .padding(.horizontal, 9)
                .padding(.vertical, 4)
                .background(palette.accent.opacity(0.12), in: Capsule())
                .overlay(Capsule().strokeBorder(palette.accent.opacity(0.24), lineWidth: 0.75))
                .frame(maxWidth: 230, alignment: .trailing)
                .help(path)
            } else {
                StatusPill(text: missingLabel, icon: "xmark.circle.fill", tint: ConduitTheme.systemOrange)
            }
        }
    }

    // MARK: - About

    @ViewBuilder
    private var aboutCard: some View {
        ConduitCard {
            VStack(alignment: .leading, spacing: 14) {
                Label("About Conduit", systemImage: "info.circle.fill")
                    .font(ConduitTheme.headlineSm)
                    .foregroundStyle(palette.textPrimary)

                ConduitInsetWell(padding: 12) {
                    VStack(spacing: 10) {
                        aboutRow("Application", value: "Conduit v2")
                        Divider().overlay(palette.borderHairline)
                        aboutRow("Version", value: appVersion)
                        Divider().overlay(palette.borderHairline)
                        aboutRow("Architecture", value: "100% local loopback (127.0.0.1)")
                        Divider().overlay(palette.borderHairline)
                        aboutRow("Privacy", value: "Zero accounts · Zero telemetry")
                    }
                }
            }
            .frame(maxHeight: .infinity, alignment: .topLeading)
        }
    }

    @ViewBuilder
    private func aboutRow(_ label: String, value: String) -> some View {
        HStack {
            Text(label)
                .font(ConduitTheme.bodySubtext)
                .foregroundStyle(palette.textSecondary)
            Spacer()
            Text(value)
                .font(ConduitTheme.metricMono)
                .foregroundStyle(palette.textPrimary)
        }
    }
}
