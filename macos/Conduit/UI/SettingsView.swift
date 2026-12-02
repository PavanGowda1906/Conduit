import SwiftUI

/// PixelOS Settings: Wallpaper & Style Monet engine, live phone permissions checklist,
/// continuity preferences, local tools detection, and clean local-only About card.
struct SettingsView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette

    private var appVersion: String {
        Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0.1.0"
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 24) {
                headerBar
                wallpaperAndStyleCard
                permissionsSection
                preferencesSection
                toolsSection
                aboutCard
            }
            .padding(.horizontal, 28)
            .padding(.top, 20)
            .padding(.bottom, 28)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onAppear {
            if env.tunnel.state == .active {
                env.notifications.refreshPermissions()
            }
        }
    }

    // MARK: - Header

    @ViewBuilder
    private var headerBar: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Settings")
                .font(PixelTypography.headlineMedium)
                .foregroundStyle(palette.onSurface)
            Text("Wallpaper & style, live phone permissions, continuity toggles & local tools")
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurfaceVariant)
        }
    }

    // MARK: - Wallpaper & Style

    @ViewBuilder
    private var wallpaperAndStyleCard: some View {
        PixelCard(radius: 28, padding: 22, surfaceColor: palette.surfaceContainerHigh) {
            VStack(alignment: .leading, spacing: 20) {
                HStack(spacing: 12) {
                    ZStack {
                        Circle()
                            .fill(palette.surfaceContainerLow)
                            .frame(width: 44, height: 44)
                        PixelIcon("palette", size: 22, isFilled: true)
                            .foregroundStyle(palette.primaryContainer)
                    }

                    VStack(alignment: .leading, spacing: 2) {
                        Text("Wallpaper & Style")
                            .font(PixelTypography.titleLarge)
                            .foregroundStyle(palette.onSurface)
                        Text("Single-seed Material 3 Expressive Monet palette")
                            .font(PixelTypography.bodyMedium)
                            .foregroundStyle(palette.onSurfaceVariant)
                    }

                    Spacer()

                    HStack(spacing: 6) {
                        Circle()
                            .fill(palette.primaryContainer)
                            .frame(width: 8, height: 8)
                        Text("Seed \(palette.seedHex)")
                            .font(PixelTypography.numeric(11, weight: .semibold))
                            .foregroundStyle(palette.primary)
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
                    .background(palette.surfaceContainerLow, in: Capsule())
                }

                HStack(alignment: .top, spacing: 24) {
                    // Left: 5 Monet Seed Swatches + Light/Dark/System
                    VStack(alignment: .leading, spacing: 18) {
                        VStack(alignment: .leading, spacing: 10) {
                            Text("Color palette")
                                .font(PixelTypography.labelLarge)
                                .foregroundStyle(palette.onSurface)

                            HStack(spacing: 14) {
                                ForEach(MonetSeedPreset.allCases) { preset in
                                    monetSwatchButton(preset)
                                }
                            }
                        }

                        VStack(alignment: .leading, spacing: 8) {
                            Text("Appearance")
                                .font(PixelTypography.labelSmall)
                                .foregroundStyle(palette.onSurfaceVariant)

                            HStack(spacing: 4) {
                                ForEach(AppearancePreference.allCases) { mode in
                                    let active = env.theme.appearance == mode
                                    Button {
                                        withAnimation(PixelMotion.effects) {
                                            env.theme.appearance = mode
                                        }
                                    } label: {
                                        Text(mode.displayName)
                                            .font(PixelTypography.labelMedium)
                                            .foregroundStyle(active ? palette.onPrimaryContainer : palette.onSurfaceVariant)
                                            .frame(maxWidth: .infinity)
                                            .frame(height: 36)
                                            .background(active ? palette.primaryContainer : Color.clear, in: Capsule())
                                    }
                                    .buttonStyle(PixelTactileButtonStyle())
                                }
                            }
                            .padding(4)
                            .frame(maxWidth: 320)
                            .background(palette.surfaceContainerLow, in: Capsule())
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)

                    // Right: Dynamic from Now Playing switch
                    VStack(alignment: .leading, spacing: 12) {
                        HStack(spacing: 14) {
                            VStack(alignment: .leading, spacing: 3) {
                                Text("Dynamic from Now Playing")
                                    .font(PixelTypography.titleMedium)
                                    .foregroundStyle(palette.onSurface)
                                Text("Extract a muted Monet seed from live album artwork while media is playing.")
                                    .font(PixelTypography.bodyMedium)
                                    .foregroundStyle(palette.onSurfaceVariant)
                            }
                            Spacer()
                            PixelSwitch(isOn: Binding(
                                get: { env.theme.dynamicFromNowPlaying },
                                set: { enabled in
                                    withAnimation(PixelMotion.effects) {
                                        env.theme.dynamicFromNowPlaying = enabled
                                        if enabled {
                                            env.theme.updateFromMedia(
                                                isPlaying: env.telemetry.isPlaying,
                                                artworkJpeg: env.telemetry.media?.artworkJpeg
                                            )
                                        }
                                    }
                                }
                            ))
                        }
                        .padding(16)
                        .background(palette.surfaceContainerLow, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
    }

    @ViewBuilder
    private func monetSwatchButton(_ preset: MonetSeedPreset) -> some View {
        let selected = env.theme.preset == preset && !env.theme.dynamicFromNowPlaying
        let colors = preset.swatchColors

        Button {
            withAnimation(PixelMotion.effects) {
                env.theme.dynamicFromNowPlaying = false
                env.theme.preset = preset
            }
        } label: {
            VStack(spacing: 6) {
                ZStack {
                    Circle()
                        .fill(palette.surfaceContainerLow)
                        .frame(width: 52, height: 52)

                    ZStack {
                        VStack(spacing: 0) {
                            HStack(spacing: 0) {
                                colors.0
                                colors.1
                            }
                            HStack(spacing: 0) {
                                colors.2
                                colors.3
                            }
                        }
                    }
                    .frame(width: 44, height: 44)
                    .clipShape(Circle())

                    if selected {
                        Circle()
                            .fill(palette.surfaceContainerHighest)
                            .frame(width: 22, height: 22)
                            .overlay {
                                PixelIcon("check", size: 14, weight: .bold)
                                    .foregroundStyle(palette.primary)
                            }
                    }
                }

                Text(preset.displayName)
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(selected ? palette.primary : palette.onSurfaceVariant)
                    .lineLimit(1)
            }
        }
        .buttonStyle(PixelTactileButtonStyle(pressedScale: 0.94))
    }

    // MARK: - Permissions

    @ViewBuilder
    private var permissionsSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("PHONE PERMISSIONS")
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(palette.onSurfaceVariant)
                Spacer()
                if env.notifications.isRefreshingPermissions {
                    ProgressView().controlSize(.small)
                }
                PixelPillButton("Refresh", icon: "refresh", role: .tonal, height: 32) {
                    env.notifications.refreshPermissions()
                }
                .disabled(env.tunnel.state != .active || env.notifications.isRefreshingPermissions)
            }

            PixelSegmentedGroup {
                if let perms = env.notifications.permissions {
                    permissionRow(
                        "Notification Access",
                        subtitle: "Read posted alerts and verification codes from phone",
                        icon: "notifications_active",
                        granted: perms.notificationListenerGranted,
                        position: .first
                    )
                    permissionRow(
                        "Notification Listener Bound",
                        subtitle: "Android listener service actively bound to Conduit",
                        icon: "link",
                        granted: perms.notificationListenerBound,
                        position: .middle
                    )
                    permissionRow(
                        "Post Notifications",
                        subtitle: "Show local companion foreground service status",
                        icon: "chat",
                        granted: perms.postNotificationsGranted,
                        position: .middle
                    )
                    permissionRow(
                        "All Files Access",
                        subtitle: "Browse, upload, and mount shared storage over WebDAV",
                        icon: "folder_shared",
                        granted: perms.allFilesAccess,
                        position: .middle
                    )
                } else {
                    PixelGroupRow(position: .first) {
                        HStack(spacing: 12) {
                            circularBadge("shield", highlighted: false)
                            VStack(alignment: .leading, spacing: 2) {
                                Text("Phone Permissions")
                                    .font(PixelTypography.titleMedium)
                                    .foregroundStyle(palette.onSurface)
                                Text(env.tunnel.state == .active ? "Tap Refresh to query permissions" : "Phone not connected")
                                    .font(PixelTypography.bodyMedium)
                                    .foregroundStyle(palette.onSurfaceVariant)
                            }
                            Spacer()
                        }
                    }
                }

                callAwarenessRow
            }
        }
    }

    @ViewBuilder
    private func permissionRow(_ title: String, subtitle: String, icon: String, granted: Bool, position: PixelSegmentPosition) -> some View {
        PixelGroupRow(position: position) {
            HStack(spacing: 14) {
                circularBadge(icon, highlighted: granted)

                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                    Text(subtitle)
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }

                Spacer()

                HStack(spacing: 5) {
                    PixelIcon(granted ? "check_circle" : "warning", size: 15, isFilled: true)
                    Text(granted ? "Granted" : "Not Granted")
                        .font(PixelTypography.labelSmall)
                }
                .foregroundStyle(granted ? palette.onPrimaryContainer : palette.onErrorContainer)
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .background(granted ? palette.primaryContainer : palette.errorContainer, in: Capsule())
            }
        }
    }

    @ViewBuilder
    private var callAwarenessRow: some View {
        PixelGroupRow(position: .last) {
            HStack(spacing: 14) {
                let call = env.telemetry.call
                let isEnabled = call?.enabled == true && call?.permissionGranted == true
                circularBadge("call", highlighted: isEnabled)

                VStack(alignment: .leading, spacing: 2) {
                    Text("Call Awareness")
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                    Text("Detect incoming/active calls and answer or end from Mac")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }

                Spacer()

                if let call {
                    if !call.supported {
                        statusChip("Unsupported", positive: false, isError: false)
                    } else if !call.permissionGranted {
                        statusChip("Permission Missing", positive: false, isError: true)
                    } else if !call.enabled {
                        statusChip("Disabled on Phone", positive: false, isError: false)
                    } else {
                        statusChip(call.canControl ? "Enabled (Full Control)" : "Enabled (Read Only)", positive: true, isError: false)
                    }
                } else {
                    statusChip(env.tunnel.state == .active ? "Waiting for telemetry…" : "Phone not connected", positive: false, isError: false)
                }
            }
        }
    }

    @ViewBuilder
    private func statusChip(_ label: String, positive: Bool, isError: Bool) -> some View {
        Text(label)
            .font(PixelTypography.labelSmall)
            .foregroundStyle(positive ? palette.onPrimaryContainer : (isError ? palette.onErrorContainer : palette.onSurfaceVariant))
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .background(positive ? palette.primaryContainer : (isError ? palette.errorContainer : palette.surfaceContainerLow), in: Capsule())
    }

    // MARK: - Preferences

    @ViewBuilder
    private var preferencesSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("PREFERENCES")
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)

            PixelSegmentedGroup {
                preferenceRow(
                    "Auto-Sync Clipboard",
                    subtitle: "Duplex sync between Mac and phone while connected",
                    icon: "content_paste",
                    position: .first,
                    isOn: Binding(
                        get: { env.clipboard.autoSyncEnabled },
                        set: { env.clipboard.autoSyncEnabled = $0 }
                    )
                )
                preferenceRow(
                    "Floating Alerts",
                    subtitle: "Show non-activating Pixel toast panels for incoming alerts",
                    icon: "flip_to_front",
                    position: .middle,
                    isOn: Binding(
                        get: { env.notifications.floatingAlertsEnabled },
                        set: { env.notifications.floatingAlertsEnabled = $0 }
                    )
                )
                preferenceRow(
                    "Hide Sensitive Apps",
                    subtitle: "Redact banking, wallet, authenticator, and password-manager alerts",
                    icon: "visibility_off",
                    position: .middle,
                    isOn: Binding(
                        get: { env.notifications.hideSensitiveApps },
                        set: { env.notifications.hideSensitiveApps = $0 }
                    )
                )
                preferenceRow(
                    "Screenshot Handoff",
                    subtitle: "Show floating preview panel immediately when you capture on phone",
                    icon: "screenshot",
                    position: .middle,
                    isOn: Binding(
                        get: { env.screenshotHandoff.enabled },
                        set: { env.screenshotHandoff.setEnabled($0) }
                    )
                )
                preferenceRow(
                    "Auto-Copy Screenshots",
                    subtitle: "Automatically copy full-resolution phone screenshots to Mac clipboard",
                    icon: "content_copy",
                    position: .last,
                    isOn: Binding(
                        get: { env.screenshotHandoff.autoCopyEnabled },
                        set: { env.screenshotHandoff.autoCopyEnabled = $0 }
                    )
                )
            }
        }
    }

    @ViewBuilder
    private func preferenceRow(_ title: String, subtitle: String, icon: String, position: PixelSegmentPosition, isOn: Binding<Bool>) -> some View {
        PixelGroupRow(position: position) {
            HStack(spacing: 14) {
                circularBadge(icon, highlighted: isOn.wrappedValue)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                    Text(subtitle)
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                Spacer()
                PixelSwitch(isOn: isOn)
            }
        }
    }

    // MARK: - Local Tools

    @ViewBuilder
    private var toolsSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("LOCAL TOOLS")
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)

            PixelSegmentedGroup {
                toolRow("scrcpy", path: env.scrcpy.scrcpyPath, missingLabel: "Not found (brew install scrcpy)", icon: "screen_share", position: .first)
                toolRow("adb", path: env.scrcpy.adbPath, missingLabel: "Not found", icon: "usb", position: .last)
            }
        }
    }

    @ViewBuilder
    private func toolRow(_ name: String, path: String?, missingLabel: String, icon: String, position: PixelSegmentPosition) -> some View {
        PixelGroupRow(position: position) {
            HStack(spacing: 14) {
                circularBadge(icon, highlighted: path != nil)
                Text(name)
                    .font(PixelTypography.titleMedium)
                    .foregroundStyle(palette.onSurface)
                Spacer()
                HStack(spacing: 6) {
                    PixelIcon(path != nil ? "check_circle" : "warning", size: 15, isFilled: true)
                        .foregroundStyle(path != nil ? palette.primaryContainer : palette.error)
                    Text(path ?? missingLabel)
                        .font(PixelTypography.labelMedium)
                        .foregroundStyle(path != nil ? palette.onSurfaceVariant : palette.error)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
            }
        }
    }

    // MARK: - About Conduit

    @ViewBuilder
    private var aboutCard: some View {
        PixelCard(radius: 28, padding: 22, surfaceColor: palette.surfaceContainerHigh) {
            VStack(alignment: .leading, spacing: 18) {
                HStack(spacing: 14) {
                    ZStack {
                        Circle()
                            .fill(palette.primaryContainer)
                            .frame(width: 48, height: 48)
                        PixelIcon("smartphone", size: 24, isFilled: true)
                            .foregroundStyle(palette.onPrimaryContainer)
                    }

                    VStack(alignment: .leading, spacing: 2) {
                        Text("About Conduit")
                            .font(PixelTypography.titleLarge)
                            .foregroundStyle(palette.onSurface)
                        Text("100% local continuity suite · Zero accounts · Zero telemetry")
                            .font(PixelTypography.bodyMedium)
                            .foregroundStyle(palette.onSurfaceVariant)
                    }

                    Spacer()

                    HStack(spacing: 6) {
                        PixelIcon("lock", size: 15, isFilled: true)
                            .foregroundStyle(palette.primary)
                        Text("Loopback Only")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.onSurface)
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
                    .background(palette.surfaceContainerLow, in: Capsule())
                }

                LazyVGrid(columns: [GridItem(.adaptive(minimum: 200), spacing: 12)], spacing: 12) {
                    aboutCell(label: "APPLICATION", value: "Conduit v2")
                    aboutCell(label: "VERSION", value: appVersion)
                    aboutCell(label: "ARCHITECTURE", value: "127.0.0.1 local loopback")
                    aboutCell(label: "CONNECTED PEER", value: env.tunnel.peerDescription ?? "Not connected")
                }
            }
        }
    }

    @ViewBuilder
    private func aboutCell(label: String, value: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label)
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)
            Text(value)
                .font(PixelTypography.titleMedium)
                .foregroundStyle(palette.onSurface)
                .lineLimit(1)
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(palette.surfaceContainerLow, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
    }

    @ViewBuilder
    private func circularBadge(_ icon: String, highlighted: Bool) -> some View {
        ZStack {
            Circle()
                .fill(palette.surfaceContainerLow)
                .frame(width: 40, height: 40)
            PixelIcon(icon, size: 19, isFilled: highlighted)
                .foregroundStyle(highlighted ? palette.primary : palette.onSurfaceVariant)
        }
    }
}
