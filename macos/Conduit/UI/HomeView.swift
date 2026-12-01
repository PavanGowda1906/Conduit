import ConduitHelpers
import ConduitScrcpy
import SwiftUI

/// Bento dashboard matching `Conduit — Home Dashboard` with 100% live FFI telemetry,
/// VFS storage summary, Finder mount controls, Now Playing, Super Clipboard, Call HUD,
/// and Quick Actions.
struct HomeView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.conduitPalette) private var palette

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: ConduitTheme.spaceLg) {
                deviceHeaderCard

                if let err = env.tunnel.lastError {
                    ConduitBanner(message: err, tone: .error)
                }
                if case .failed(let msg) = env.mounts.state {
                    ConduitBanner(message: msg, tone: .warning)
                }

                // Bento Grid (2x2 at 1120px, gracefully stacks on narrow windows)
                LazyVGrid(
                    columns: [GridItem(.adaptive(minimum: 360), spacing: ConduitTheme.spaceMd)],
                    alignment: .leading,
                    spacing: ConduitTheme.spaceMd
                ) {
                    batteryCard
                    storageCard
                    nowPlayingCard
                    clipboardCard
                }

                if let call = env.telemetry.call, call.enabled, call.phase != .idle {
                    callCard(call)
                }

                quickLaunchSection
            }
            .padding(ConduitTheme.spaceXl)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onAppear {
            env.fileBrowser.loadStorageSummary()
        }
    }

    // MARK: - Device Connection Strip

    @ViewBuilder
    private var deviceHeaderCard: some View {
        let active = env.tunnel.state == .active
        ConduitCard(
            borderColor: active ? palette.accent.opacity(0.42) : nil,
            padding: 14
        ) {
            HStack(spacing: 12) {
                ZStack {
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(active ? palette.accentSecondary.opacity(0.14) : Color.white.opacity(0.06))
                        .frame(width: 40, height: 40)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .strokeBorder(active ? palette.accentSecondary.opacity(0.35) : palette.borderHairline, lineWidth: 0.75)
                        )
                    Image(systemName: "iphone")
                        .font(.system(size: 18, weight: .semibold))
                        .foregroundStyle(active ? palette.accentSecondary : palette.textSecondary)
                }

                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 8) {
                        Text(env.tunnel.peerDescription ?? "No Device Connected")
                            .font(ConduitTheme.headlineSm)
                            .foregroundStyle(palette.textPrimary)
                            .lineLimit(1)

                        StatusPill(
                            text: stateLabel(env.tunnel.state),
                            dotColor: statusColor,
                            tint: statusColor
                        )
                    }

                    HStack(spacing: 8) {
                        Text("127.0.0.1:27777 · ADB Loopback")
                            .font(ConduitTheme.labelCaption)
                            .foregroundStyle(palette.textTertiary)
                            .lineLimit(1)

                        if let ms = env.tunnel.lastPingMillis, active {
                            Text("·")
                                .foregroundStyle(palette.textQuaternary)
                            Text("Latency \(ms) ms")
                                .font(ConduitTheme.metricMono)
                                .foregroundStyle(palette.accent)
                                .monospacedDigit()
                        }
                    }
                }
                .layoutPriority(1)

                Spacer(minLength: 8)

                HStack(spacing: 8) {
                    if active {
                        Button {
                            env.tunnel.ping()
                        } label: {
                            Label("Ping", systemImage: "waveform.path.ecg")
                        }
                        .buttonStyle(ConduitButtonStyle(variant: .secondary))
                    }

                    Button {
                        if env.tunnel.state == .disconnected {
                            env.tunnel.connect()
                        } else {
                            env.tunnel.disconnect()
                        }
                    } label: {
                        Label(
                            env.tunnel.state == .disconnected ? "Connect" : "Disconnect",
                            systemImage: env.tunnel.state == .disconnected ? "bolt.horizontal.fill" : "eject.fill"
                        )
                    }
                    .buttonStyle(ConduitButtonStyle(variant: env.tunnel.state == .disconnected ? .primary : .secondary))
                }
                .fixedSize(horizontal: true, vertical: false)
            }
        }
    }

    // MARK: - Power & Thermal Card

    @ViewBuilder
    private var batteryCard: some View {
        ConduitCard {
            VStack(alignment: .leading, spacing: 14) {
                HStack {
                    Label("Power & Thermal", systemImage: "bolt.fill")
                        .font(ConduitTheme.headlineSm)
                        .foregroundStyle(palette.textPrimary)
                    Spacer()
                    if let bat = env.telemetry.battery {
                        let source = TelemetryStore.chargeSourceLabel(bat.chargeSource)
                        StatusPill(
                            text: bat.isCharging ? (source.isEmpty ? "Charging" : "Charging · \(source)") : "On Battery",
                            icon: bat.isCharging ? "bolt.fill" : "battery.75percent",
                            tint: palette.accent
                        )
                    } else {
                        StatusPill(text: "Offline", tint: palette.textTertiary)
                    }
                }

                if let bat = env.telemetry.battery {
                    HStack(alignment: .center, spacing: 16) {
                        VStack(alignment: .leading, spacing: 4) {
                            HStack(alignment: .firstTextBaseline, spacing: 2) {
                                Text("\(bat.levelPct)")
                                    .font(ConduitTheme.metricMonoLg)
                                    .foregroundStyle(palette.textPrimary)
                                    .monospacedDigit()
                                Text("%")
                                    .font(ConduitTheme.headlineSm)
                                    .foregroundStyle(palette.textSecondary)
                            }
                            Text(bat.isCharging ? "External power connected" : "Discharging")
                                .font(ConduitTheme.bodySubtext)
                                .foregroundStyle(palette.textSecondary)
                        }

                        Spacer()

                        batteryRing(level: Int(bat.levelPct), charging: bat.isCharging)
                    }

                    ConduitInsetWell(padding: 10) {
                        VStack(spacing: 7) {
                            metricRow(
                                label: "Core Temperature",
                                value: FormatHelpers.formatTemperature(bat.tempTenthsC),
                                valueColor: thermalColor(bat.tempTenthsC)
                            )
                            Divider().overlay(palette.borderHairline)
                            metricRow(
                                label: "Charge Source",
                                value: bat.isCharging
                                    ? (TelemetryStore.chargeSourceLabel(bat.chargeSource).isEmpty ? "Wired" : TelemetryStore.chargeSourceLabel(bat.chargeSource))
                                    : "Battery",
                                valueColor: palette.textPrimary
                            )
                            Divider().overlay(palette.borderHairline)
                            metricRow(
                                label: "Tunnel Ping",
                                value: env.tunnel.lastPingMillis.map { "\($0) ms" } ?? "—",
                                valueColor: palette.textSecondary
                            )
                        }
                    }
                } else {
                    Text("Connect your phone to inspect live battery level, charging source, and thermal telemetry.")
                        .font(ConduitTheme.bodySubtext)
                        .lineSpacing(3)
                        .foregroundStyle(palette.textTertiary)
                        .multilineTextAlignment(.center)
                        .frame(maxWidth: .infinity, minHeight: 132, alignment: .center)
                }
            }
            .frame(maxHeight: .infinity, alignment: .topLeading)
        }
        .frame(minHeight: 226)
    }

    @ViewBuilder
    private func batteryRing(level: Int, charging: Bool) -> some View {
        let clamped = min(max(Double(level) / 100.0, 0), 1)
        let color: Color = level <= 15 && !charging ? ConduitTheme.systemRed : palette.accent
        ZStack {
            Circle()
                .stroke(Color.white.opacity(0.08), lineWidth: 5)
            Circle()
                .trim(from: 0, to: clamped)
                .stroke(color, style: StrokeStyle(lineWidth: 5, lineCap: .round))
                .rotationEffect(.degrees(-90))
            Image(systemName: charging ? "bolt.fill" : "battery.100percent")
                .font(.system(size: 14, weight: .semibold))
                .foregroundStyle(color)
        }
        .frame(width: 50, height: 50)
    }

    @ViewBuilder
    private func metricRow(label: String, value: String, valueColor: Color) -> some View {
        HStack {
            Text(label)
                .font(ConduitTheme.bodySubtext)
                .foregroundStyle(palette.textSecondary)
            Spacer()
            Text(value)
                .font(ConduitTheme.metricMono)
                .foregroundStyle(valueColor)
                .monospacedDigit()
        }
    }

    // MARK: - Internal Storage Card

    @ViewBuilder
    private var storageCard: some View {
        let mounted = env.mounts.mountedURL != nil
        ConduitCard {
            VStack(alignment: .leading, spacing: 14) {
                HStack {
                    Label("Internal Storage", systemImage: "internaldrive.fill")
                        .font(ConduitTheme.headlineSm)
                        .foregroundStyle(palette.textPrimary)
                    Spacer()
                    if let s = env.fileBrowser.storage {
                        Text("\(FormatHelpers.formatBytes(s.usedBytes)) / \(FormatHelpers.formatBytes(s.totalBytes))")
                            .font(ConduitTheme.metricMono)
                            .foregroundStyle(palette.textSecondary)
                            .monospacedDigit()
                    } else {
                        StatusPill(text: "Offline", tint: palette.textTertiary)
                    }
                }

                if let s = env.fileBrowser.storage {
                    let progress = FormatHelpers.storageProgress(used: s.usedBytes, total: s.totalBytes)
                    let highUsage = progress > 0.9

                    VStack(alignment: .leading, spacing: 10) {
                        MetricBar(
                            progress: progress,
                            tint: highUsage ? ConduitTheme.systemRed : palette.accent,
                            secondaryTint: highUsage ? ConduitTheme.systemOrange : palette.accentSecondary,
                            height: 8
                        )

                        HStack(spacing: 14) {
                            storageStat(dot: palette.accent, title: "Used", value: FormatHelpers.formatBytes(s.usedBytes))
                            storageStat(dot: palette.accentSecondary, title: "Free", value: FormatHelpers.formatBytes(s.freeBytes))
                            Spacer()
                            StatusPill(
                                text: s.allFilesAccess ? "All Files" : "Restricted",
                                dotColor: s.allFilesAccess ? palette.accent : ConduitTheme.systemOrange,
                                tint: s.allFilesAccess ? palette.accent : ConduitTheme.systemOrange
                            )
                        }
                    }

                    Spacer(minLength: 0)

                    ConduitInsetWell(padding: 10) {
                        VStack(alignment: .leading, spacing: 8) {
                            HStack(spacing: 6) {
                                Image(systemName: mounted ? "externaldrive.fill.badge.checkmark" : "externaldrive")
                                    .font(.system(size: 12))
                                    .foregroundStyle(mounted ? palette.accent : palette.textSecondary)
                                Text(mounted ? "Mounted at \(env.mounts.mountedURL?.lastPathComponent ?? "Volumes")" : "Finder WebDAV loopback ready")
                                    .font(ConduitTheme.bodySubtext)
                                    .foregroundStyle(palette.textSecondary)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                                Spacer()
                            }
                            mountButtons
                        }
                    }
                } else {
                    VStack(spacing: 12) {
                        Text("Connect your phone to read storage usage and mount phone storage in Finder.")
                            .font(ConduitTheme.bodySubtext)
                            .lineSpacing(3)
                            .foregroundStyle(palette.textTertiary)
                            .multilineTextAlignment(.center)
                        mountButtons
                    }
                    .frame(maxWidth: .infinity, minHeight: 132, alignment: .center)
                }
            }
            .frame(maxHeight: .infinity, alignment: .topLeading)
        }
        .frame(minHeight: 226)
    }

    @ViewBuilder
    private func storageStat(dot: Color, title: String, value: String) -> some View {
        HStack(spacing: 6) {
            Circle().fill(dot).frame(width: 7, height: 7)
            VStack(alignment: .leading, spacing: 1) {
                Text(title)
                    .font(ConduitTheme.labelCaption)
                    .foregroundStyle(palette.textTertiary)
                Text(value)
                    .font(ConduitTheme.metricMono)
                    .foregroundStyle(palette.textPrimary)
                    .monospacedDigit()
            }
        }
    }

    @ViewBuilder
    private var mountButtons: some View {
        let mounted = env.mounts.mountedURL != nil
        HStack(spacing: 8) {
            Button {
                if mounted { env.mounts.unmount() } else { env.mounts.mount() }
            } label: {
                Label(mounted ? "Eject" : "Mount Volume", systemImage: mounted ? "eject" : "externaldrive")
            }
            .buttonStyle(ConduitButtonStyle(variant: .secondary, compact: true))
            .disabled(env.mounts.isBusy || (!mounted && env.tunnel.state != .active))

            if mounted {
                Button {
                    env.mounts.openInFinder()
                } label: {
                    Label("Open in Finder", systemImage: "folder")
                }
                .buttonStyle(ConduitButtonStyle(variant: .primary, compact: true))
            }

            Spacer(minLength: 0)
        }
    }

    // MARK: - Now Playing Card

    @ViewBuilder
    private var nowPlayingCard: some View {
        ConduitCard {
            VStack(alignment: .leading, spacing: 12) {
                HStack {
                    Label("Now Playing", systemImage: "waveform")
                        .font(ConduitTheme.headlineSm)
                        .foregroundStyle(palette.textPrimary)
                    Spacer()
                    if let m = env.telemetry.media, m.available, !m.title.isEmpty {
                        StatusPill(
                            text: m.isPlaying ? "Playing" : "Paused",
                            dotColor: m.isPlaying ? palette.accent : ConduitTheme.systemOrange,
                            tint: m.isPlaying ? palette.accent : palette.textSecondary
                        )
                    } else {
                        StatusPill(text: "Idle", tint: palette.textTertiary)
                    }
                }

                if let m = env.telemetry.media, m.available, !m.title.isEmpty {
                    HStack(spacing: 12) {
                        Group {
                            if let jpeg = m.artworkJpeg, let img = NSImage(data: jpeg) {
                                Image(nsImage: img)
                                    .resizable()
                                    .aspectRatio(contentMode: .fill)
                            } else {
                                ZStack {
                                    palette.surfaceDim
                                    Image(systemName: "music.note")
                                        .font(.title2)
                                        .foregroundStyle(palette.accentSecondary)
                                }
                            }
                        }
                        .frame(width: 56, height: 56)
                        .clipShape(RoundedRectangle(cornerRadius: 9, style: .continuous))
                        .overlay(
                            RoundedRectangle(cornerRadius: 9, style: .continuous)
                                .strokeBorder(palette.borderProminent, lineWidth: 0.75)
                        )

                        VStack(alignment: .leading, spacing: 3) {
                            Text(m.title)
                                .font(ConduitTheme.headlineSm)
                                .foregroundStyle(palette.textPrimary)
                                .lineLimit(1)
                            if !m.artist.isEmpty {
                                Text(m.album.isEmpty ? m.artist : "\(m.artist) · \(m.album)")
                                    .font(ConduitTheme.bodySubtext)
                                    .foregroundStyle(palette.accent)
                                    .lineLimit(1)
                            }
                            if !m.package.isEmpty {
                                Text(m.package)
                                    .font(ConduitTheme.labelCaption)
                                    .foregroundStyle(palette.textTertiary)
                                    .lineLimit(1)
                            }
                        }
                        Spacer(minLength: 0)
                    }

                    Spacer(minLength: 0)

                    HStack(spacing: 8) {
                        Button { env.telemetry.prev() } label: {
                            Image(systemName: "backward.fill")
                        }
                        .buttonStyle(ConduitButtonStyle(variant: .subtle, compact: true, iconOnly: true))
                        .disabled(!m.canPrev)

                        Button { env.telemetry.togglePlayPause() } label: {
                            Label(m.isPlaying ? "Pause" : "Play", systemImage: m.isPlaying ? "pause.fill" : "play.fill")
                                .frame(minWidth: 72)
                        }
                        .buttonStyle(ConduitButtonStyle(variant: .primary, compact: true))

                        Button { env.telemetry.next() } label: {
                            Image(systemName: "forward.fill")
                        }
                        .buttonStyle(ConduitButtonStyle(variant: .subtle, compact: true, iconOnly: true))
                        .disabled(!m.canNext)

                        Spacer()
                    }
                    .onAppear {
                        if m.artworkJpeg == nil {
                            env.telemetry.refreshWithArtwork()
                        }
                    }
                } else {
                    Text("No active media session on the phone.")
                        .font(ConduitTheme.bodySubtext)
                        .foregroundStyle(palette.textTertiary)
                        .frame(maxWidth: .infinity, minHeight: 100, alignment: .center)
                }
            }
            .frame(maxHeight: .infinity, alignment: .topLeading)
        }
        .frame(minHeight: 182)
    }

    // MARK: - Super Clipboard Card

    @ViewBuilder
    private var clipboardCard: some View {
        let syncLive = env.clipboard.autoSyncEnabled && env.tunnel.state == .active
        ConduitCard {
            VStack(alignment: .leading, spacing: 12) {
                HStack {
                    Label("Super Clipboard", systemImage: "doc.on.clipboard")
                        .font(ConduitTheme.headlineSm)
                        .foregroundStyle(palette.textPrimary)
                    Spacer()
                    StatusPill(
                        text: syncLive ? "Auto-Sync Live" : (env.clipboard.autoSyncEnabled ? "Armed" : "Manual"),
                        dotColor: syncLive ? palette.accent : palette.textTertiary,
                        tint: syncLive ? palette.accent : palette.textSecondary
                    )
                }

                ConduitInsetWell(padding: 10) {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text("RELAY STATUS")
                                .font(.system(size: 10, weight: .semibold, design: .monospaced))
                                .foregroundStyle(palette.textTertiary)
                            Spacer()
                            Toggle("Auto-Sync", isOn: Binding(
                                get: { env.clipboard.autoSyncEnabled },
                                set: { env.clipboard.autoSyncEnabled = $0 }
                            ))
                            .toggleStyle(.switch)
                            .controlSize(.mini)
                            .font(ConduitTheme.labelCaption)
                            .fixedSize()
                        }

                        Text(env.clipboard.statusLine.isEmpty
                             ? "In-memory relay active · Concealed & password items skipped."
                             : env.clipboard.statusLine)
                            .font(ConduitTheme.bodySubtext)
                            .lineSpacing(2)
                            .foregroundStyle(env.clipboard.statusLine.isEmpty ? palette.textSecondary : palette.accentSecondary)
                            .lineLimit(2)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }

                Spacer(minLength: 0)

                HStack(spacing: 8) {
                    Button {
                        env.clipboard.pushToPhone()
                    } label: {
                        Label("Push to Phone", systemImage: "arrow.up.circle")
                    }
                    .buttonStyle(ConduitButtonStyle(variant: .secondary, compact: true))
                    .disabled(env.tunnel.state != .active)

                    Button {
                        env.clipboard.pullFromPhone()
                    } label: {
                        Label("Pull from Phone", systemImage: "arrow.down.circle")
                    }
                    .buttonStyle(ConduitButtonStyle(variant: .secondary, compact: true))
                    .disabled(env.tunnel.state != .active)

                    Spacer()
                }
            }
            .frame(maxHeight: .infinity, alignment: .topLeading)
        }
        .frame(minHeight: 182)
    }

    // MARK: - Conditional Call Card

    @ViewBuilder
    private func callCard(_ call: CallInfo) -> some View {
        let isRinging = call.phase == .ringing
        ConduitCard(
            borderColor: palette.accent.opacity(isRinging ? 0.55 : 0.35),
            padding: 14
        ) {
            HStack(spacing: 14) {
                ZStack {
                    Circle()
                        .fill(palette.accent.opacity(0.16))
                        .frame(width: 40, height: 40)
                    Image(systemName: isRinging ? "phone.fill.arrow.down.left" : "phone.fill")
                        .foregroundStyle(palette.accent)
                }

                VStack(alignment: .leading, spacing: 2) {
                    Text(call.phase == .ringing ? (call.isIncoming ? "Incoming Call" : "Outgoing Call") : "Active Call")
                        .font(ConduitTheme.headlineSm)
                        .foregroundStyle(palette.textPrimary)
                    Text(call.canControl ? "Remote call controls available" : "Call state mirrored (read-only)")
                        .font(ConduitTheme.bodySubtext)
                        .foregroundStyle(palette.textSecondary)
                }

                Spacer()

                if call.canControl {
                    HStack(spacing: 8) {
                        if isRinging, call.isIncoming {
                            Button {
                                env.telemetry.answerCall()
                            } label: {
                                Label("Answer", systemImage: "phone.fill")
                            }
                            .buttonStyle(ConduitButtonStyle(variant: .primary))
                        }
                        Button {
                            env.telemetry.endCall()
                        } label: {
                            Label("End", systemImage: "phone.down.fill")
                        }
                        .buttonStyle(ConduitButtonStyle(variant: .destructive))
                    }
                }
            }
        }
    }

    // MARK: - Quick Actions Row

    @ViewBuilder
    private var quickLaunchSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            ConduitSectionLabel(title: "System Integrations & Actions")

            LazyVGrid(
                columns: [GridItem(.adaptive(minimum: 185), spacing: ConduitTheme.spaceMd)],
                spacing: ConduitTheme.spaceMd
            ) {
                quickActionTile(
                    title: "Mirror Screen",
                    subtitle: env.scrcpy.isRunning(.screen) ? "Running · Stop" : "Metal HW · \(presetName)",
                    icon: "rectangle.on.rectangle",
                    accent: palette.accent,
                    active: env.scrcpy.isRunning(.screen),
                    disabled: !env.scrcpy.isAvailable
                ) {
                    toggleScrcpy(.screen, ScrcpyConfig(mode: .screen(env.scrcpy.screenOptions), windowTitle: "Conduit — Phone"))
                }

                quickActionTile(
                    title: "PC Mode",
                    subtitle: env.scrcpy.isRunning(.desktop) ? "Running · Stop" : "\(env.scrcpy.desktopOptions.width)×\(env.scrcpy.desktopOptions.height) display",
                    icon: "desktopcomputer",
                    accent: palette.accent,
                    active: env.scrcpy.isRunning(.desktop),
                    disabled: !env.scrcpy.isAvailable
                ) {
                    toggleScrcpy(.desktop, ScrcpyConfig(mode: .desktop(env.scrcpy.desktopOptions), windowTitle: "Conduit — PC Mode"))
                }

                quickActionTile(
                    title: "Phone Camera",
                    subtitle: env.camera.isRunning ? "Active · \(env.camera.facing.rawValue.capitalized)" : "\(env.camera.facing.rawValue.capitalized) lens · \(env.camera.physicalDeg)°",
                    icon: "camera.fill",
                    accent: palette.accent,
                    active: env.camera.isRunning,
                    disabled: !env.scrcpy.isAvailable
                ) {
                    env.camera.toggle()
                }

                quickActionTile(
                    title: env.telemetry.isRinging ? "Stop Ring" : "Ring Phone",
                    subtitle: env.telemetry.isRinging ? "Ringing phone…" : "Locate & chime",
                    icon: env.telemetry.isRinging ? "bell.slash.fill" : "bell.badge.fill",
                    accent: palette.accent,
                    active: env.telemetry.isRinging,
                    disabled: env.tunnel.state != .active
                ) {
                    env.telemetry.toggleRing()
                }
            }
        }
    }

    @ViewBuilder
    private func quickActionTile(
        title: String,
        subtitle: String,
        icon: String,
        accent: Color,
        active: Bool,
        disabled: Bool,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            ConduitCard(
                borderColor: active ? accent.opacity(0.55) : nil,
                padding: 14,
                background: active ? accent.opacity(0.10) : ConduitTheme.surfaceContent.opacity(0.94)
            ) {
                VStack(alignment: .leading, spacing: 10) {
                    HStack {
                        ZStack {
                            RoundedRectangle(cornerRadius: 8, style: .continuous)
                                .fill(accent.opacity(0.15))
                                .frame(width: 30, height: 30)
                                .overlay(
                                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                                        .strokeBorder(accent.opacity(0.32), lineWidth: 0.75)
                                )
                            Image(systemName: icon)
                                .font(.system(size: 13, weight: .semibold))
                                .foregroundStyle(accent)
                        }
                        Spacer()
                        Image(systemName: active ? "stop.circle.fill" : "chevron.right")
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundStyle(active ? accent : palette.textQuaternary)
                    }

                    VStack(alignment: .leading, spacing: 2) {
                        Text(title)
                            .font(ConduitTheme.bodyMedium)
                            .foregroundStyle(palette.textPrimary)
                            .lineLimit(1)
                        Text(subtitle)
                            .font(ConduitTheme.labelCaption)
                            .foregroundStyle(palette.textSecondary)
                            .lineLimit(1)
                    }
                }
            }
            .contentShape(RoundedRectangle(cornerRadius: ConduitTheme.cardRadius, style: .continuous))
        }
        .buttonStyle(.plain)
        .disabled(disabled)
        .opacity(disabled ? 0.45 : 1.0)
    }

    // MARK: - Helpers

    private var presetName: String {
        switch env.scrcpy.selectedPreset {
        case .balanced, .none: return "Balanced"
        case .sharp: return "Sharp"
        case .lowLatency: return "Low Latency"
        }
    }

    private var statusColor: Color {
        switch env.tunnel.state {
        case .active: return palette.accent
        case .disconnected: return palette.textTertiary
        default: return ConduitTheme.systemOrange
        }
    }

    private func thermalColor(_ tenthsC: Int16) -> Color {
        if tenthsC >= 420 { return ConduitTheme.systemRed }
        if tenthsC >= 380 { return ConduitTheme.systemOrange }
        return palette.accent
    }

    private func toggleScrcpy(_ key: ScrcpySessionKey, _ config: ScrcpyConfig) {
        if env.scrcpy.isRunning(key) {
            env.scrcpy.stop(key)
        } else {
            Task { try? await env.scrcpy.start(key, config: config) }
        }
    }

    private func stateLabel(_ s: ConnState) -> String {
        switch s {
        case .disconnected: return "Disconnected"
        case .ensuringForward: return "Setting up ADB…"
        case .startingService: return "Starting service…"
        case .connecting: return "Connecting…"
        case .handshaking: return "Authenticating…"
        case .active: return "Connected"
        case .reconnecting: return "Reconnecting…"
        }
    }
}
