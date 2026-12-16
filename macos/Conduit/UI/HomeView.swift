import ConduitHelpers
import ConduitScrcpy
import SwiftUI

/// PixelOS Home dashboard: device hero header, 2×3 Quick Controls grid + Screenshot Handoff,
/// real storage summary, Pixel Media Player with squiggly indicator, and Recent Alerts stack.
struct HomeView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette

    var onOpenFiles: () -> Void = {}
    var onOpenAlerts: () -> Void = {}

    @State private var copiedAlertKeys: Set<String> = []
    @State private var showingSendSheet = false
    @State private var dropTargeted = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 22) {
                topStatusBar
                deviceHeroHeader

                if let err = env.tunnel.lastError ?? env.telemetry.lastError, !err.isEmpty {
                    statusBanner(err)
                }

                if let call = env.telemetry.call, call.enabled, call.phase != .idle {
                    callCard(call)
                }

                GeometryReader { proxy in
                    // Keep two-column layout on standard desktop widths (>= 860pt inside detail pane)
                    Color.clear.frame(height: 0)
                        .preference(key: HomeWidthKey.self, value: proxy.size.width)
                }
                .frame(height: 0)

                dashboardColumns
            }
            .padding(.horizontal, 28)
            .padding(.top, 20)
            .padding(.bottom, PixelLayout.floatingNavClearance)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onPreferenceChange(HomeWidthKey.self) { width in
            if width > 0 { containerWidth = width }
        }
        .onDrop(of: [.fileURL, .url, .plainText], isTargeted: $dropTargeted) { providers in
            env.handoff.handleDrop(providers)
        }
        .overlay {
            if dropTargeted {
                RoundedRectangle(cornerRadius: 28, style: .continuous)
                    .strokeBorder(palette.primary, style: StrokeStyle(lineWidth: 2, dash: [8, 6]))
                    .background(palette.primaryContainer.opacity(0.12), in: RoundedRectangle(cornerRadius: 28, style: .continuous))
                    .overlay {
                        Text(env.handoff.canSend ? "Drop to send to your phone" : "Connect your phone to send")
                            .font(PixelTypography.titleMedium)
                            .foregroundStyle(palette.onSurface)
                    }
                    .padding(8)
                    .allowsHitTesting(false)
            }
        }
        .sheet(isPresented: $showingSendSheet) {
            SendToPhoneSheet()
                .environmentObject(env)
        }
        .onAppear {
            env.fileBrowser.loadStorageSummaryIfStale()
            if let m = env.telemetry.media, m.available, m.artworkJpeg == nil {
                env.telemetry.refreshWithArtwork()
            }
        }
    }

    @State private var containerWidth: CGFloat = 960

    private var dashboardColumns: some View {
        Group {
            if containerWidth >= 820 {
                HStack(alignment: .top, spacing: 22) {
                    leftColumn
                        .frame(maxWidth: .infinity)
                    rightColumn
                        .frame(width: min(max(containerWidth * 0.40, 320), 420))
                }
            } else {
                VStack(alignment: .leading, spacing: 22) {
                    leftColumn
                    rightColumn
                }
            }
        }
    }

    // MARK: - Top Bar & Device Hero

    @ViewBuilder
    private var topStatusBar: some View {
        let active = env.tunnel.state == .active
        HStack(spacing: 12) {
            Text("Conduit")
                .font(PixelTypography.titleMedium)
                .foregroundStyle(palette.onSurface)

            HStack(spacing: 6) {
                Circle()
                    .fill(active ? palette.primaryContainer : palette.outline)
                    .frame(width: 7, height: 7)
                // Only this label follows the latency figure (Task 11).
                Observing(env.tunnel.latency) { _ in
                    let topLine = env.tunnel.routeBadge.map { "Connected · \($0)" } ?? stateLabel(env.tunnel.state)
                    Text(topLine)
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .pixelNumericTransition(value: topLine)
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .background(palette.surfaceContainerHigh, in: Capsule())

            Spacer()

            if !active {
                PixelPillButton(
                    env.pairing.isPairing ? "Pairing…" : "Pair via QR",
                    icon: "qr_code_2",
                    role: env.pairing.isPaired ? .tonal : .primary,
                    height: 36
                ) {
                    env.pairing.presentQrPairing()
                }
                .help("Show a QR code to pair your phone over encrypted Wi-Fi")
            }

            PixelPillButton(
                env.tunnel.state == .disconnected ? "Connect" : "Disconnect",
                icon: env.tunnel.state == .disconnected ? "link" : "link_off",
                role: env.tunnel.state == .disconnected && env.pairing.isPaired ? .primary : .tonal,
                height: 36
            ) {
                if env.tunnel.state == .disconnected {
                    env.tunnel.connect()
                } else {
                    env.tunnel.disconnect()
                }
            }
        }
    }

    @ViewBuilder
    private var deviceHeroHeader: some View {
        let active = env.tunnel.state == .active
        VStack(alignment: .leading, spacing: 6) {
            Text(env.tunnel.deviceModel ?? "No Device Connected")
                .font(PixelTypography.displaySmall)
                .foregroundStyle(palette.onSurface)
                .lineLimit(1)

            HStack(spacing: 10) {
                Circle()
                    .fill(active ? palette.primaryContainer : palette.outline)
                    .frame(width: 8, height: 8)

                if let desc = env.tunnel.peerDescription, active {
                    Text(desc)
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                } else {
                    Text(heroStatusLine)
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }

                Observing(env.tunnel.latency) { _ in
                    if let badge = env.tunnel.routeBadge {
                        HStack(spacing: 5) {
                            PixelIcon(env.tunnel.routeIconName, size: 14, isFilled: true)
                            Text(badge)
                                .font(PixelTypography.numeric(12, weight: .semibold))
                                .pixelNumericTransition(value: badge)
                        }
                        .foregroundStyle(palette.onPrimaryContainer)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 4)
                        .background(palette.primaryContainer, in: Capsule())
                        .help(env.tunnel.isWifiRoute ? "Encrypted \(env.tunnel.routeShortName) tunnel (Protocol v3 PFS + AEAD)" : "USB tunnel via adb forward")
                    }
                }

                Observing(env.telemetry.batteryModel) { batteryModel in
                    if let bat = batteryModel.battery, active {
                        Text("·")
                            .foregroundStyle(palette.outline)
                        HStack(spacing: 4) {
                            PixelIcon(bat.isCharging ? "battery_charging_full" : "battery_full", size: 15, isFilled: true)
                                .foregroundStyle(palette.primary)
                            Text("\(bat.levelPct)%")
                                .font(PixelTypography.numeric(13, weight: .medium))
                                .foregroundStyle(palette.onSurface)
                                .pixelNumericTransition(value: bat.levelPct)
                            if bat.isCharging {
                                let src = TelemetryStore.chargeSourceLabel(bat.chargeSource)
                                if !src.isEmpty {
                                    Text("(\(src))")
                                        .font(PixelTypography.labelSmall)
                                        .foregroundStyle(palette.onSurfaceVariant)
                                }
                            }
                            Text("· \(FormatHelpers.formatTemperature(bat.tempTenthsC))")
                                .font(PixelTypography.numeric(12, weight: .regular))
                                .foregroundStyle(palette.onSurfaceVariant)
                                .pixelNumericTransition(value: bat.tempTenthsC)
                        }
                    }
                }
            }
        }
    }

    // MARK: - Left Column: Quick Controls + Screenshot Handoff + Storage

    @ViewBuilder
    private var leftColumn: some View {
        VStack(alignment: .leading, spacing: 20) {
            quickControlsSection
            screenshotAndClipboardBar
            storageCard
        }
    }

    @ViewBuilder
    private var quickControlsSection: some View {
        let mounted = env.mounts.mountedURL != nil
        let mirrorRunning = env.isMirroring
        let pcRunning = env.pcMode.isActive
        let camRunning = env.isCameraRunning
        let ringing = env.telemetry.isRinging
        let activeCount = [mounted, env.clipboard.autoSyncEnabled, mirrorRunning, pcRunning, camRunning, ringing]
            .filter { $0 }.count

        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("Quick Controls")
                    .font(PixelTypography.titleMedium)
                    .foregroundStyle(palette.onSurface)
                Spacer()
                Text(activeCount > 0 ? "\(activeCount) active" : "6 controls")
                    .font(PixelTypography.numeric(12, weight: .medium))
                    .foregroundStyle(palette.onSurfaceVariant)
                    .pixelNumericTransition(value: activeCount)
            }

            LazyVGrid(columns: [GridItem(.flexible(), spacing: 12), GridItem(.flexible(), spacing: 12)], spacing: 12) {
                PixelQuickTile(
                    title: mounted ? "Mounted in Finder" : "Mount in Finder",
                    subtitle: mountSubtitle,
                    icon: "folder_shared",
                    isActive: mounted
                ) {
                    if mounted { env.mounts.unmount() } else { env.mounts.mount() }
                }
                .disabled(env.mounts.isBusy || (!mounted && env.tunnel.state != .active))

                PixelQuickTile(
                    title: "Auto-Sync Clipboard",
                    subtitle: clipboardSubtitle,
                    icon: "content_paste",
                    isActive: env.clipboard.autoSyncEnabled
                ) {
                    env.clipboard.autoSyncEnabled.toggle()
                }

                PixelQuickTile(
                    title: "Mirror Screen",
                    subtitle: streamSubtitle(running: mirrorRunning, wireless: env.wireless.isActive(.mirror)),
                    icon: "screen_share",
                    isActive: mirrorRunning
                ) {
                    env.toggleMirror(ScrcpyConfig(mode: .screen(env.scrcpy.screenOptions), windowTitle: "Conduit — Phone"))
                }
                .disabled(!mirrorRunning && !streamRouteUsable)

                PixelQuickTile(
                    title: "PC Mode",
                    subtitle: pcRunning ? (env.pcMode.statusLine ?? "Virtual display active") : pcModeSubtitle,
                    icon: "desktop_windows",
                    isActive: pcRunning
                ) {
                    env.pcMode.toggle()
                }
                .disabled(!pcRunning && !env.streamRoute.isScrcpy)

                PixelQuickTile(
                    title: "Phone Camera",
                    subtitle: env.camera.isRunning ? cameraSubtitle : streamSubtitle(running: camRunning, wireless: env.wireless.isActive(.camera)),
                    icon: "photo_camera",
                    isActive: camRunning
                ) {
                    env.toggleCamera()
                }
                .disabled(!camRunning && !streamRouteUsable)

                PixelQuickTile(
                    title: ringing ? "Ringing Phone" : "Ring Phone",
                    subtitle: ringing ? "Tap to silence" : "Play alarm tone",
                    icon: "ring_volume",
                    isActive: ringing
                ) {
                    env.telemetry.toggleRing()
                }
                .disabled(env.tunnel.state != .active)

                PixelQuickTile(
                    title: "Send to Phone",
                    subtitle: env.handoff.statusLine ?? (env.handoff.canSend ? "Link or file, or drop one here" : "Connect to send"),
                    icon: "upload_file",
                    isActive: env.handoff.isSending
                ) {
                    showingSendSheet = true
                }
                .disabled(!env.handoff.canSend)
            }
        }
    }

    @ViewBuilder
    private var screenshotAndClipboardBar: some View {
        PixelSegmentedGroup {
            PixelGroupRow(position: .first) {
                HStack(spacing: 12) {
                    ZStack {
                        Circle()
                            .fill(palette.surfaceContainerLow)
                            .frame(width: 38, height: 38)
                        PixelIcon("screenshot", size: 19, isFilled: env.screenshotHandoff.enabled)
                            .foregroundStyle(env.screenshotHandoff.enabled ? palette.primary : palette.onSurfaceVariant)
                    }

                    VStack(alignment: .leading, spacing: 2) {
                        Text("Screenshot Handoff")
                            .font(PixelTypography.labelLarge)
                            .foregroundStyle(palette.onSurface)
                        Text(env.screenshotHandoff.enabled
                             ? (env.screenshotHandoff.autoCopyEnabled ? "Preview & auto-copy on capture" : "Floating preview on capture")
                             : "Show phone screenshots immediately on Mac")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.onSurfaceVariant)
                            .lineLimit(1)
                    }

                    Spacer(minLength: 8)

                    PixelSwitch(isOn: Binding(
                        get: { env.screenshotHandoff.enabled },
                        set: { env.screenshotHandoff.setEnabled($0) }
                    ))
                }
            }

            PixelGroupRow(position: .last) {
                HStack(spacing: 10) {
                    PixelIcon("sync_alt", size: 18)
                        .foregroundStyle(palette.onSurfaceVariant)
                    Text("Clipboard Transfer")
                        .font(PixelTypography.labelMedium)
                        .foregroundStyle(palette.onSurface)

                    if !env.clipboard.statusLine.isEmpty {
                        Text("· \(env.clipboard.statusLine)")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.onSurfaceVariant)
                            .lineLimit(1)
                    }

                    Spacer()

                    PixelPillButton("Push", icon: "arrow_upward", role: .surface, height: 32) {
                        env.clipboard.pushToPhone()
                    }
                    .disabled(env.tunnel.state != .active)

                    PixelPillButton("Pull", icon: "arrow_downward", role: .surface, height: 32) {
                        env.clipboard.pullFromPhone()
                    }
                    .disabled(env.tunnel.state != .active)
                }
            }
        }
    }

    @ViewBuilder
    private var storageCard: some View {
        PixelCard(radius: 24, padding: 20, surfaceColor: palette.surfaceContainerHigh) {
            VStack(alignment: .leading, spacing: 16) {
                if let s = env.fileBrowser.storage {
                    let progress = FormatHelpers.storageProgress(used: s.usedBytes, total: s.totalBytes)

                    HStack(spacing: 12) {
                        ZStack {
                            Circle()
                                .fill(palette.surfaceContainerLow)
                                .frame(width: 40, height: 40)
                            PixelIcon("storage", size: 20, isFilled: true)
                                .foregroundStyle(palette.primaryContainer)
                        }

                        VStack(alignment: .leading, spacing: 2) {
                            Text("\(FormatHelpers.formatBytes(s.usedBytes)) of \(FormatHelpers.formatBytes(s.totalBytes)) used")
                                .font(PixelTypography.numeric(15, weight: .semibold))
                                .foregroundStyle(palette.onSurface)
                                .pixelNumericTransition(value: s.usedBytes)
                            Text("\(FormatHelpers.formatBytes(s.freeBytes)) free")
                                .font(PixelTypography.numeric(12, weight: .medium))
                                .foregroundStyle(palette.onSurfaceVariant)
                                .pixelNumericTransition(value: s.freeBytes)
                        }

                        Spacer()

                        if !s.allFilesAccess {
                            Text("All Files Access off")
                                .font(PixelTypography.labelSmall)
                                .foregroundStyle(palette.onErrorContainer)
                                .padding(.horizontal, 10)
                                .padding(.vertical, 4)
                                .background(palette.errorContainer, in: Capsule())
                        }
                    }

                    GeometryReader { geo in
                        ZStack(alignment: .leading) {
                            Capsule()
                                .fill(palette.surfaceContainerLow)
                                .frame(height: 12)
                            Capsule()
                                .fill(progress > 0.9 ? palette.error : palette.primaryContainer)
                                .frame(width: max(geo.size.width * progress, 12), height: 12)
                        }
                        .animation(PixelMotion.defaultSpatial, value: progress)
                    }
                    .frame(height: 12)
                } else {
                    HStack(spacing: 12) {
                        ZStack {
                            Circle()
                                .fill(palette.surfaceContainerLow)
                                .frame(width: 40, height: 40)
                            PixelIcon("storage", size: 20)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Phone Storage")
                                .font(PixelTypography.titleMedium)
                                .foregroundStyle(palette.onSurface)
                            Text(env.tunnel.state == .active ? "Loading storage summary…" : "Connect your phone to inspect storage")
                                .font(PixelTypography.bodyMedium)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                    }
                }

                HStack(spacing: 10) {
                    if env.mounts.mountedURL != nil {
                        PixelPillButton("Open in Finder", icon: "folder_open", role: .surface, height: 36) {
                            env.mounts.openInFinder()
                        }
                    } else {
                        PixelPillButton("Mount in Finder", icon: "folder_shared", role: .surface, height: 36) {
                            env.mounts.mount()
                        }
                        .disabled(env.mounts.isBusy || env.tunnel.state != .active)
                    }

                    PixelPillButton("Browse Files", icon: "folder", role: .surface, height: 36) {
                        onOpenFiles()
                    }
                }
            }
        }
    }

    // MARK: - Right Column: Media Player + Recent Alerts

    @ViewBuilder
    private var rightColumn: some View {
        VStack(alignment: .leading, spacing: 20) {
            mediaPlayerCard
            recentAlertsCard
        }
    }

    /// Observes only Now Playing (Task 11): a media push re-renders this card, not the dashboard.
    private var mediaPlayerCard: some View {
        Observing(env.telemetry.mediaModel) { model in
            mediaPlayerCard(model.media)
        }
    }

    @ViewBuilder
    private func mediaPlayerCard(_ media: MediaInfo?) -> some View {
        let artworkKey = Self.artworkKey(media)
        let hasActiveMedia = media?.available == true && !(media?.title.isEmpty ?? true)
        let artworkImage = media?.artworkJpeg.flatMap(NSImage.init(data:))

        ZStack {
            // Atmospheric blurred artwork scrim (live JPEG only) or calm Monet surface
            palette.surfaceContainerHigh

            if let artworkImage, hasActiveMedia {
                // The fill image must never size the card: Color.clear takes the proposed size and
                // the artwork only paints inside it (a bare .fill image inflated the whole column).
                Color.clear
                    .overlay {
                        Image(nsImage: artworkImage)
                            .resizable()
                            .aspectRatio(contentMode: .fill)
                            .blur(radius: 34)
                    }
                    .clipped()
                    .id(artworkKey)
                    .transition(.opacity)
                    .opacity(palette.isDark ? 0.26 : 0.20)
                    .overlay(
                        LinearGradient(
                            colors: [
                                palette.surfaceContainerHigh.opacity(0.65),
                                palette.surfaceContainerHigh.opacity(0.92),
                            ],
                            startPoint: .top,
                            endPoint: .bottom
                        )
                    )
            } else {
                Circle()
                    .fill(palette.primaryContainer.opacity(0.08))
                    .frame(width: 180, height: 180)
                    .offset(x: 90, y: -70)
                    .blur(radius: 28)
                    .transition(.opacity)
            }

            VStack(alignment: .leading, spacing: 18) {
                if let m = media, m.available, !m.title.isEmpty {
                    HStack {
                        HStack(spacing: 6) {
                            PixelIcon("music_note", size: 15, isFilled: true)
                                .foregroundStyle(palette.primaryContainer)
                            Text(mediaSourceLabel(for: m.package))
                                .font(PixelTypography.labelSmall)
                                .foregroundStyle(palette.onSurface)
                                .lineLimit(1)
                        }
                        .padding(.horizontal, 10)
                        .padding(.vertical, 5)
                        .background(palette.surfaceContainerLow.opacity(0.88), in: Capsule())

                        Spacer()

                        Text(m.isPlaying ? "Playing" : "Paused")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(m.isPlaying ? palette.primary : palette.onSurfaceVariant)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 5)
                            .background(palette.surfaceContainerLow.opacity(0.88), in: Capsule())
                    }

                    HStack(spacing: 14) {
                        if let artworkImage {
                            Image(nsImage: artworkImage)
                                .resizable()
                                .aspectRatio(contentMode: .fill)
                                .frame(width: 56, height: 56)
                                .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
                        }

                        VStack(alignment: .leading, spacing: 3) {
                            Text(m.title)
                                .font(PixelTypography.titleLarge)
                                .foregroundStyle(palette.onSurface)
                                .lineLimit(2)
                            if !m.artist.isEmpty {
                                Text(m.album.isEmpty ? m.artist : "\(m.artist) — \(m.album)")
                                    .font(PixelTypography.bodyMedium)
                                    .foregroundStyle(palette.onSurfaceVariant)
                                    .lineLimit(1)
                            }
                        }
                    }

                    PixelSquigglyProgress(isPlaying: m.isPlaying)

                    HStack(spacing: 14) {
                        Spacer()

                        Button { env.telemetry.prev() } label: {
                            Circle()
                                .fill(palette.surfaceContainerLow)
                                .frame(width: 42, height: 42)
                                .overlay {
                                    PixelIcon("skip_previous", size: 20, isFilled: true)
                                        .foregroundStyle(palette.onSurface)
                                }
                        }
                        .buttonStyle(PixelTactileButtonStyle())
                        .disabled(!m.canPrev)
                        .opacity(m.canPrev ? 1 : 0.4)

                        Button { env.telemetry.togglePlayPause() } label: {
                            // Circle (paused) <-> 16pt rounded square (playing). Circular corner
                            // style keeps the 28pt radius an exact circle so the radius can animate.
                            RoundedRectangle(cornerRadius: m.isPlaying ? 16 : 28, style: .circular)
                                .fill(palette.primaryContainer)
                                .frame(width: 56, height: 56)
                                .overlay {
                                    PixelIcon(m.isPlaying ? "pause" : "play_arrow", size: 28, isFilled: true)
                                        .foregroundStyle(palette.onPrimaryContainer)
                                        .id(m.isPlaying)
                                        .transition(.scale(scale: 0.6).combined(with: .opacity))
                                }
                        }
                        .buttonStyle(PixelTactileButtonStyle(pressedScale: 0.94, haptic: true))
                        .animation(PixelMotion.fastSpatial, value: m.isPlaying)

                        Button { env.telemetry.next() } label: {
                            Circle()
                                .fill(palette.surfaceContainerLow)
                                .frame(width: 42, height: 42)
                                .overlay {
                                    PixelIcon("skip_next", size: 20, isFilled: true)
                                        .foregroundStyle(palette.onSurface)
                                }
                        }
                        .buttonStyle(PixelTactileButtonStyle())
                        .disabled(!m.canNext)
                        .opacity(m.canNext ? 1 : 0.4)

                        Spacer()
                    }
                } else {
                    HStack {
                        HStack(spacing: 6) {
                            PixelIcon("music_note", size: 15, isFilled: false)
                                .foregroundStyle(palette.onSurfaceVariant)
                            Text("Now Playing")
                                .font(PixelTypography.labelSmall)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                        .padding(.horizontal, 10)
                        .padding(.vertical, 5)
                        .background(palette.surfaceContainerLow, in: Capsule())
                        Spacer()
                    }

                    VStack(alignment: .leading, spacing: 6) {
                        Text("Nothing playing")
                            .font(PixelTypography.titleLarge)
                            .foregroundStyle(palette.onSurface)
                        Text(env.tunnel.state == .active
                             ? "Start media playback on your phone to control it here."
                             : "Connect your phone to see live media controls.")
                            .font(PixelTypography.bodyMedium)
                            .foregroundStyle(palette.onSurfaceVariant)
                    }
                    .padding(.vertical, 12)

                    PixelSquigglyProgress(isPlaying: false)
                }
            }
            .padding(22)
        }
        .clipShape(RoundedRectangle(cornerRadius: 28, style: .continuous))
        .animation(PixelMotion.slowEffects, value: artworkKey)
    }

    /// Changes when the track or its artwork changes, so the blurred scrim cross-fades.
    private static func artworkKey(_ media: MediaInfo?) -> String {
        guard let m = media, m.available else { return "" }
        return "\(m.title)|\(m.artist)|\(m.artworkJpeg?.count ?? 0)"
    }

    @ViewBuilder
    private var recentAlertsCard: some View {
        let items = Array(sortedAlerts.prefix(3))
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Recent Alerts")
                    .font(PixelTypography.titleMedium)
                    .foregroundStyle(palette.onSurface)
                Spacer()
                if !env.notifications.active.isEmpty {
                    Button("See all") { onOpenAlerts() }
                        .buttonStyle(PixelPlainButtonStyle(focusShape: .rounded(4)))
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.primary)
                    Text("·")
                        .foregroundStyle(palette.outline)
                }
                Button("Clear all") {
                    Task { _ = await env.notifications.clearAll() }
                }
                .buttonStyle(PixelPlainButtonStyle(focusShape: .rounded(4)))
                .font(PixelTypography.labelSmall)
                .foregroundStyle(env.notifications.active.isEmpty ? palette.outline : palette.onSurfaceVariant)
                .disabled(env.notifications.active.isEmpty)
            }

            if items.isEmpty {
                PixelSegmentedGroup {
                    PixelGroupRow(position: .single) {
                        HStack(spacing: 12) {
                            ZStack {
                                Circle()
                                    .fill(palette.surfaceContainerLow)
                                    .frame(width: 36, height: 36)
                                PixelIcon("notifications_off", size: 18)
                                    .foregroundStyle(palette.onSurfaceVariant)
                            }
                            VStack(alignment: .leading, spacing: 2) {
                                Text("No recent alerts")
                                    .font(PixelTypography.labelLarge)
                                    .foregroundStyle(palette.onSurface)
                                Text(env.tunnel.state == .active
                                     ? env.notifications.statusLine
                                     : "Connect your phone to receive live alerts")
                                    .font(PixelTypography.labelSmall)
                                    .foregroundStyle(palette.onSurfaceVariant)
                            }
                        }
                    }
                }
            } else {
                PixelSegmentedGroup {
                    ForEach(Array(items.enumerated()), id: \.element.key) { idx, item in
                        let pos = PixelSegmentPosition.position(index: idx, count: items.count)
                        PixelGroupRow(position: pos) {
                            recentAlertRow(item)
                        }
                        .transition(PixelAlertTransition.card)
                    }
                }
                .animation(PixelMotion.defaultSpatial, value: items.map(\.key))
                // Not live: last known state (Alerts explains why).
                .opacity(env.notifications.isLive ? 1 : 0.55)
                if !env.notifications.isLive {
                    Text(env.notifications.statusLine)
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
            }
        }
    }

    @ViewBuilder
    private func recentAlertRow(_ item: NotificationItem) -> some View {
        let copied = copiedAlertKeys.contains(item.key)
        HStack(alignment: .top, spacing: 12) {
            ZStack {
                Circle()
                    .fill(palette.surfaceContainerLow)
                    .frame(width: 36, height: 36)
                PixelIcon(item.redacted ? "lock" : (item.otp != nil ? "sms" : "notifications_active"),
                          size: 18, isFilled: true)
                    .foregroundStyle(item.otp != nil ? palette.primaryContainer : palette.onSurfaceVariant)
            }

            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    Text(item.appLabel.isEmpty ? item.package : item.appLabel)
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(palette.onSurface)
                        .lineLimit(1)
                    Text(Self.timeFormatter.string(from: Date(timeIntervalSince1970: Double(item.postTimeMs) / 1000)))
                        .font(PixelTypography.numeric(11, weight: .medium))
                        .foregroundStyle(palette.onSurfaceVariant)
                    Spacer(minLength: 0)
                    Button {
                        Task { _ = await env.notifications.toastDismissOnPhone(key: item.key) }
                    } label: {
                        PixelIcon("close", size: 15)
                            .foregroundStyle(palette.onSurfaceVariant)
                    }
                    .buttonStyle(PixelPlainButtonStyle(focusShape: .circle))
                    .disabled(item.isOngoing)
                    .opacity(item.isOngoing ? 0.3 : 1)
                }

                if item.redacted {
                    Text("Hidden for privacy")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                } else {
                    if !item.title.isEmpty {
                        Text(item.title)
                            .font(PixelTypography.labelMedium)
                            .foregroundStyle(palette.onSurface)
                            .lineLimit(1)
                    }
                    if !item.text.isEmpty {
                        Text(item.text)
                            .font(PixelTypography.bodyMedium)
                            .foregroundStyle(palette.onSurfaceVariant)
                            .lineLimit(2)
                    }
                    if let otp = item.otp {
                        Button {
                            env.notifications.copyConcealedOTP(otp)
                            let key = item.key
                            withAnimation(PixelMotion.fastSpatial) {
                                _ = copiedAlertKeys.insert(key)
                            }
                            Task {
                                try? await Task.sleep(nanoseconds: PixelAlertTransition.copiedRevertNanos)
                                withAnimation(PixelMotion.fastSpatial) {
                                    _ = copiedAlertKeys.remove(key)
                                }
                            }
                        } label: {
                            HStack(spacing: 6) {
                                PixelIcon(copied ? "check" : "content_copy", size: 14, weight: .semibold)
                                    .id(copied)
                                    .transition(.scale(scale: 0.5).combined(with: .opacity))
                                Text(copied ? "Copied" : "Copy \(otp)")
                                    .font(PixelTypography.numeric(12, weight: .semibold))
                            }
                            .foregroundStyle(palette.onPrimaryContainer)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 6)
                            .background(palette.primaryContainer, in: Capsule())
                        }
                        .buttonStyle(PixelTactileButtonStyle(haptic: true))
                        .padding(.top, 4)
                    }
                }
            }
        }
    }

    // MARK: - Conditional Call Card

    @ViewBuilder
    private func callCard(_ call: CallInfo) -> some View {
        PixelCard(radius: 24, padding: 18, surfaceColor: palette.surfaceContainerHigh) {
            HStack(spacing: 14) {
                ZStack {
                    Circle()
                        .fill(palette.primaryContainer)
                        .frame(width: 44, height: 44)
                    PixelIcon(call.phase == .ringing ? "phone_in_talk" : "call", size: 22, isFilled: true)
                        .foregroundStyle(palette.onPrimaryContainer)
                }

                VStack(alignment: .leading, spacing: 2) {
                    Text(call.phase == .ringing ? (call.isIncoming ? "Incoming Call" : "Outgoing Call") : "Active Call")
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                    Text(call.canControl ? "Call controls ready on Mac" : "Read-only call awareness")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }

                Spacer()

                if call.canControl {
                    if call.phase == .ringing && call.isIncoming {
                        PixelPillButton("Answer", icon: "call", role: .primary, height: 36) {
                            env.telemetry.answerCall()
                        }
                    }
                    PixelPillButton("End", icon: "call_end", role: .destructive, height: 36) {
                        env.telemetry.endCall()
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func statusBanner(_ message: String) -> some View {
        HStack(spacing: 10) {
            PixelIcon("warning", size: 18, isFilled: true)
                .foregroundStyle(palette.onErrorContainer)
            Text(message)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onErrorContainer)
            Spacer()
            if env.tunnel.connectionProblem == .localNetworkBlocked,
               let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork") {
                PixelPillButton("Open Settings", icon: "open_in_new", role: .surface, height: 32) {
                    NSWorkspace.shared.open(url)
                }
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .background(palette.errorContainer, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
    }

    // MARK: - Helpers

    /// Alerts only: ongoing and silent rows are listed apart in Alerts and never shown as recent.
    private var sortedAlerts: [NotificationItem] { env.notifications.alerting }

    private var mountSubtitle: String {
        switch env.mounts.state {
        case .mounted(let url): return url.lastPathComponent
        case .mounting: return "Mounting…"
        case .unmounting: return "Ejecting…"
        case .failed(let msg): return msg
        case .unmounted: return env.tunnel.state == .active ? "Ready to mount" : "Connect phone"
        }
    }

    private var streamRouteUsable: Bool {
        if case .unavailable = env.streamRoute { return false }
        return true
    }

    /// The active route (`USB scrcpy`, `Encrypted Wi-Fi scrcpy`, `Encrypted Wi-Fi H.264`), or
    /// what the live wireless stream is doing.
    private func streamSubtitle(running: Bool, wireless: Bool) -> String {
        if wireless {
            switch env.wireless.phase {
            case .awaitingConsent: return "Allow on phone…"
            case .starting: return "Starting…"
            case .streaming: return "Encrypted Wi-Fi H.264 · live"
            case .idle: break
            }
        }
        if running { return "\(env.streamRoute.subtitle) · live" }
        return env.streamRoute.subtitle
    }

    private var pcModeSubtitle: String {
        switch env.streamRoute {
        case .usbScrcpy: return "USB · desktop window"
        case .bridgeScrcpy: return "Encrypted Wi-Fi · desktop window"
        case .wirelessH264:
            return env.wirelessScrcpy.needsRearm ? "Phone restarted · re-arm with the cable once" : "Arm Wireless scrcpy, or connect a cable"
        case .unavailable(let why): return why
        }
    }

    private var heroStatusLine: String {
        if env.pairing.isPairing { return "Waiting for your phone to scan the QR code…" }
        switch env.tunnel.state {
        case .active:
            return "Connected"
        case .disconnected:
            if env.pairing.isPaired, let name = env.pairing.pairedDeviceName {
                return "Paired with \(name) · Connect over encrypted Wi-Fi or USB"
            }
            return "Pair via QR to connect over encrypted Wi-Fi or USB"
        default:
            return stateLabel(env.tunnel.state)
        }
    }

    private var clipboardSubtitle: String {
        if !env.clipboard.statusLine.isEmpty { return env.clipboard.statusLine }
        return env.clipboard.autoSyncEnabled ? "Duplex sync active" : "Paused"
    }

    private var cameraSubtitle: String {
        if !env.camera.statusLine.isEmpty { return env.camera.statusLine }
        return env.camera.isRunning ? "Webcam active" : "Webcam mode"
    }

    private func mediaSourceLabel(for package: String) -> String {
        if package.isEmpty { return "Now Playing" }
        if let app = env.appCatalog.apps.first(where: { $0.package == package }) {
            return app.label
        }
        return package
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

    private static let timeFormatter: DateFormatter = {
        let f = DateFormatter()
        f.timeStyle = .short
        f.dateStyle = .none
        return f
    }()
}

private struct HomeWidthKey: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        let next = nextValue()
        if next > 0 { value = next }
    }
}
