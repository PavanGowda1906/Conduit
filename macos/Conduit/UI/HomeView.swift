import ConduitHelpers
import ConduitScrcpy
import SwiftUI

/// PixelOS Home dashboard: the phone's name and state, Now Playing (across the top or tall at the
/// side, `PlayerStyle`), six Quick Controls, Recent Alerts, and the Screenshot Handoff, Clipboard
/// and Storage cards.
struct HomeView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette

    var onOpenFiles: () -> Void = {}
    var onOpenAlerts: () -> Void = {}
    var onOpenSettings: () -> Void = {}

    @State private var copiedAlertKeys: Set<String> = []
    @State private var showingSendSheet = false
    @State private var dropTargeted = false
    @State private var showsMoreControls = false
    @AppStorage(DefaultsKey.callAlerts.rawValue) private var showsCalls = true
    @AppStorage(DefaultsKey.homePlayerStyle.rawValue) private var savedPlayerStyle: String?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: HomeArrangement.sectionSpacing) {
                headerBar

                if let err = env.tunnel.lastError ?? env.telemetry.lastError ?? env.phoneSound.problem, !err.isEmpty {
                    statusBanner(err)
                }

                ForEach(HomeNotice.all(isConnected: env.tunnel.state == .active, cable: env.tunnel.cable,
                                       alertsBlocked: env.notifications.accessIsOff,
                                       allFilesAccess: env.notifications.permissions?.allFilesAccess)) { notice in
                    HomeNoticeRow(notice: notice) { env.commands.showSettings(.permissions) }
                }

                if showsCalls, let call = env.telemetry.call, call.enabled, call.phase != .idle {
                    callCard(call)
                }

                Observing(env.firstSteps.ready) { ready in
                    if ready.isOpen {
                        PhoneReadyCard(ready: ready, phone: env.pairing.pairedDeviceName ?? "",
                                       calls: env.telemetry.call.flatMap { $0.supported ? $0.enabled && $0.permissionGranted : nil })
                    }
                }

                if isNew {
                    FirstStepsView(guide: env.firstSteps, autoConnect: env.autoConnect)
                } else {
                    // Only whether something plays changes the layout (Task 11): not every track.
                    Observing(env.telemetry.mediaPresence) { presence in
                        dashboard(HomeArrangement(style: PlayerStyle(saved: savedPlayerStyle), width: containerWidth,
                                                  hasMedia: presence.hasMedia))
                    }
                }
            }
            // Behind the content, not a row in it: a zero-height row would double the spacing.
            .background {
                GeometryReader { proxy in
                    Color.clear.preference(key: HomeWidthKey.self, value: proxy.size.width)
                }
            }
            .padding(.horizontal, 28)
            .padding(.top, HomeArrangement.topPadding)
            .padding(.bottom, PixelLayout.floatingNavClearance)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onPreferenceChange(HomeWidthKey.self) { width in
            if width > 0 { containerWidth = width }
        }
        .background {
            GeometryReader { proxy in
                Color.clear
                    .onAppear { viewportHeight = proxy.size.height }
                    .onChange(of: proxy.size.height) { viewportHeight = $0 }
            }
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
                .modifier(SolidInGlass())
        }
        .onAppear {
            env.fileBrowser.loadStorageSummaryIfStale()
            if let m = env.telemetry.media, m.available, m.artworkJpeg == nil {
                env.telemetry.refreshWithArtwork()
            }
        }
    }

    @State private var containerWidth: CGFloat = 1064
    @State private var viewportHeight: CGFloat = 712

    @ViewBuilder
    private func dashboard(_ home: HomeArrangement) -> some View {
        // A real stack, not a `Group`: a group hands the animation to each child, and then a player
        // that appears or goes is not animated.
        VStack(alignment: .leading, spacing: HomeArrangement.sectionSpacing) {
            if let side = home.sideWidth {
                HStack(alignment: .top, spacing: 20) {
                    VStack(alignment: .leading, spacing: HomeArrangement.sectionSpacing) {
                        quickControlsSection(columns: home.tileColumns)
                        VStack(spacing: HomeArrangement.tileSpacing) {
                            handoffCard
                            clipboardCard
                            storageCard
                        }
                    }
                    .frame(maxWidth: .infinity)

                    VStack(alignment: .leading, spacing: HomeArrangement.sectionSpacing) {
                        if home.player == .side {
                            // As tall as the column beside it, if that fits above the pill.
                            nowPlayingCard(isTall: true)
                                .frame(maxHeight: HomeArrangement.tallPlayerHeight(viewport: viewportHeight))
                        } else {
                            nothingPlayingRow
                            recentAlerts(home.alerts)
                        }
                    }
                    .frame(width: side)
                }
                // Both columns get the height of the taller one.
                .fixedSize(horizontal: false, vertical: true)
                if home.alerts != .side { recentAlerts(home.alerts) }
            } else {
                if home.player == .top {
                    nowPlayingCard(isTall: false)
                        .frame(height: HomeArrangement.playerHeight(viewport: viewportHeight))
                } else {
                    nothingPlayingRow
                }
                quickControlsSection(columns: home.tileColumns)
                recentAlerts(home.alerts)
                if home.alerts == .stack {
                    handoffCard
                    clipboardCard
                    storageCard
                } else {
                    HStack(spacing: HomeArrangement.tileSpacing) {
                        handoffCard
                        clipboardCard
                        storageCard
                    }
                    .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        // Not the whole arrangement: it follows the window's width, which is not to be animated.
        .animation(PixelMotion.defaultSpatial, value: home.player)
    }

    private func nowPlayingCard(isTall: Bool) -> some View {
        NowPlayingCard(
            model: env.telemetry.mediaModel, player: env.telemetry.player, art: env.nowPlayingArt,
            sound: env.phoneSound, phoneName: phoneName, isTall: isTall,
            sourceLabel: mediaSourceLabel(for:),
            onPrevious: { env.telemetry.prev() },
            onPlayPause: { env.telemetry.togglePlayPause() },
            onNext: { env.telemetry.next() }
        )
    }

    private var nothingPlayingRow: some View {
        let connected = env.tunnel.state == .active
        // Media is read through the phone's notification access.
        let blocked = connected && env.notifications.accessIsOff
        return NothingPlayingRow(
            message: blocked ? "Notification access is off on the phone."
                : connected ? "Play something on your phone and it appears here."
                : "Connect your phone to control its music and videos.",
            fix: blocked ? ("Open Settings", onOpenSettings) : nil,
            sound: env.phoneSound, phoneName: phoneName
        )
    }

    private var phoneName: String { env.phoneName ?? "Phone" }

    /// No phone has been paired: the guide is shown, and it has the buttons for pairing.
    private var isNew: Bool { env.pairing.isMetadataLoaded && !env.pairing.isPaired }

    // MARK: - Header

    @ViewBuilder
    private var headerBar: some View {
        let active = env.tunnel.state == .active
        HStack(alignment: .center, spacing: 12) {
            deviceTitle

            Spacer(minLength: 12)

            // Unknown yet whether a phone is paired: offer neither.
            if !active, env.pairing.isMetadataLoaded, !isNew {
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

            if !isNew {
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

            SettingsGearButton(action: onOpenSettings)
        }
        .frame(height: HomeArrangement.headerHeight)
    }

    @ViewBuilder
    private var deviceTitle: some View {
        let active = env.tunnel.state == .active
        VStack(alignment: .leading, spacing: 2) {
            HomePhoneTitle()

            HStack(spacing: 10) {
                Circle()
                    .fill(active ? palette.primary : palette.outline)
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

    // MARK: - Quick Controls

    @ViewBuilder
    private func quickControlsSection(columns: Int) -> some View {
        let mounted = env.mounts.mountedURL != nil
        let mirrorRunning = env.isMirroring
        let pcRunning = env.pcMode.isActive
        let camRunning = env.isCameraRunning
        let ringing = env.telemetry.isRinging
        let activeCount = [mounted, mirrorRunning, pcRunning, camRunning, ringing].filter { $0 }.count

        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("Quick Controls")
                    .font(PixelTypography.titleMedium)
                    .foregroundStyle(palette.onSurface)
                Spacer()
                Text(activeCount > 0 ? "\(activeCount) active" : "\(showsMoreControls ? 9 : 6) controls")
                    .font(PixelTypography.numeric(12, weight: .medium))
                    .foregroundStyle(palette.onSurfaceVariant)
                    .pixelNumericTransition(value: activeCount > 0 ? activeCount : showsMoreControls ? 9 : 6)
                Text("·")
                    .foregroundStyle(palette.outline)
                Button(showsMoreControls ? "Less" : "More") {
                    withAnimation(PixelMotion.defaultSpatial) { showsMoreControls.toggle() }
                }
                .buttonStyle(PixelPlainButtonStyle(focusShape: .rounded(4)))
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.primary)
            }

            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: HomeArrangement.tileSpacing), count: columns),
                      spacing: HomeArrangement.tileSpacing) {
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

            if showsMoreControls { MoreQuickControls(columns: columns) }
        }
    }

    // MARK: - Screenshot Handoff, Clipboard and Storage

    private var handoffCard: some View {
        let on = env.screenshotHandoff.enabled
        return HomeCard(icon: "screenshot", isHighlighted: on, title: "Screenshot Handoff",
                        subtitle: on ? (env.screenshotHandoff.autoCopyEnabled ? "Preview and auto-copy" : "Floating preview")
                            : "Show phone screenshots here") {
            PixelSwitch(isOn: Binding(
                get: { env.screenshotHandoff.enabled },
                set: { env.screenshotHandoff.setEnabled($0) }
            ))
            .accessibilityLabel("Screenshot Handoff")
        }
    }

    private var clipboardCard: some View {
        HomeCard(icon: "content_paste", isHighlighted: false, title: "Clipboard",
                 subtitle: env.clipboard.statusLine.isEmpty ? "Copy across once" : env.clipboard.statusLine) {
            // One tight row: three buttons and the title share a narrow card.
            HStack(spacing: 4) {
                Group {
                    HomeIconButton(icon: "arrow_upward", label: "Push", help: "Push: send this Mac's clipboard to the phone") {
                        env.clipboard.pushToPhone()
                    }
                    HomeIconButton(icon: "arrow_downward", label: "Pull", help: "Pull: copy the phone's clipboard to this Mac") {
                        env.clipboard.pullFromPhone()
                    }
                }
                .disabled(env.tunnel.state != .active)
                HomeIconButton(icon: "history", label: "Recent Clips", help: "Recent Clips: what went over the clipboard in the last hour") {
                    env.commands.sheet = .recentClips
                }
            }
        }
    }

    @ViewBuilder
    private var storageCard: some View {
        let storage = env.fileBrowser.storage
        let accessOff = storage?.allFilesAccess == false
        HomeCard(
            icon: "storage", isHighlighted: storage != nil, title: "Storage",
            subtitle: storage.map { "\(FormatHelpers.formatBytes($0.freeBytes)) free of \(FormatHelpers.formatBytes($0.totalBytes))" }
                ?? (env.tunnel.state == .active ? "Loading…" : "Connect your phone"),
            warning: accessOff ? "All Files Access is off" : nil,
            progress: storage.map { FormatHelpers.storageProgress(used: $0.usedBytes, total: $0.totalBytes) }
        ) {
            HStack(spacing: 8) {
                if env.mounts.mountedURL != nil {
                    HomeIconButton(icon: "open_in_new", label: "Open in Finder", help: "Open the mounted phone storage in Finder") {
                        env.mounts.openInFinder()
                    }
                }
                HomeIconButton(icon: "folder", label: "Browse Files", help: "Browse the phone's files", action: onOpenFiles)
            }
        }
    }

    // MARK: - Recent Alerts

    @ViewBuilder
    private func recentAlerts(_ place: HomeArrangement.Alerts) -> some View {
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
                .foregroundStyle(env.notifications.hasClearable ? palette.onSurfaceVariant : palette.outline)
                .disabled(!env.notifications.hasClearable)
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
                                Text(noAlertsLine)
                                    .font(PixelTypography.labelSmall)
                                    .foregroundStyle(palette.onSurfaceVariant)
                            }
                        }
                    }
                }
            } else {
                Group {
                    if place == .row {
                        // Side by side, each as tall as the tallest.
                        HStack(alignment: .top, spacing: HomeArrangement.tileSpacing) {
                            ForEach(items, id: \.key) { item in
                                recentAlertRow(item)
                                    .padding(16)
                                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                                    .pixelSurface(palette.surfaceContainerHigh,
                                                  in: RoundedRectangle(cornerRadius: 24, style: .continuous))
                                    .transition(PixelAlertTransition.card)
                            }
                        }
                        .fixedSize(horizontal: false, vertical: true)
                    } else {
                        PixelSegmentedGroup {
                            ForEach(Array(items.enumerated()), id: \.element.key) { idx, item in
                                PixelGroupRow(position: .position(index: idx, count: items.count)) {
                                    recentAlertRow(item)
                                }
                                .transition(PixelAlertTransition.card)
                            }
                        }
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
                    .foregroundStyle(item.otp != nil ? palette.accent : palette.onSurfaceVariant)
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
            } else if message == env.tunnel.lastError, let title = HomeStep(env).button {
                PixelPillButton(title, role: .surface, height: 32) {
                    if HomeStep(env) == .pairAgain, let phone = env.pairing.pairedPeerId {
                        env.phones.pairAgain(phone)
                    } else {
                        env.tunnel.probeNow()
                    }
                }
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .pixelSurface(palette.errorContainer, in: RoundedRectangle(cornerRadius: 18, style: .continuous), tone: .error)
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

    private var noAlertsLine: String {
        let store = env.notifications
        guard env.tunnel.state == .active else { return "Connect your phone to receive live alerts" }
        guard store.isLive, store.listenerBound == true else { return store.statusLine }
        return store.quiet.isEmpty ? "New ones show up here" : "\(store.quiet.count) ongoing or silent"
    }

    private var streamRouteUsable: Bool {
        if case .unavailable = env.streamRoute { return false }
        return true
    }

    /// The active route (`USB scrcpy`, `Encrypted Ethernet scrcpy`, `Encrypted Wi-Fi H.264`), or
    /// what the live wireless stream is doing.
    private func streamSubtitle(running: Bool, wireless: Bool) -> String {
        if wireless {
            switch env.wireless.phase {
            case .awaitingConsent: return "Allow on phone…"
            case .starting: return "Starting…"
            case .streaming: return PhoneStreamRoute.wirelessH264.subtitle(over: env.tunnel.routeShortName) + " · live"
            case .idle: break
            }
        }
        let route = env.streamRoute.subtitle(over: env.tunnel.routeShortName)
        return running ? "\(route) · live" : route
    }

    private var pcModeSubtitle: String {
        switch env.streamRoute {
        case .usbScrcpy: return "USB · desktop window"
        case .bridgeScrcpy: return "Encrypted \(env.tunnel.routeShortName) · desktop window"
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
            if env.pairing.isWaitingForKeychain {
                return "macOS is asking for your password: choose Always Allow, so Conduit can read its pairing"
            }
            if !env.pairing.isMetadataLoaded { return "Reading this Mac's pairing…" }
            if env.pairing.isPaired, let name = env.pairing.pairedDeviceName {
                return "Paired with \(name) · Connect over encrypted Wi-Fi or USB"
            }
            return "Your phone and this Mac, together. No account, no server"
        default:
            return stateLabel(env.tunnel.state)
        }
    }

    private var cameraSubtitle: String {
        if !env.camera.statusLine.isEmpty { return env.camera.statusLine }
        return env.camera.isRunning ? "Webcam active" : "Webcam mode"
    }

    private func mediaSourceLabel(for package: String) -> String {
        // The phone's app list arrives some seconds after the connection.
        guard let app = env.appCatalog.apps.first(where: { $0.package == package }), !app.label.isEmpty else {
            return "Now Playing"
        }
        return app.label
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

/// One of the three cards under the dashboard: icon, title, one line, and a control.
private struct HomeCard<Control: View>: View {
    @Environment(\.pixelPalette) private var palette
    let icon: String
    let isHighlighted: Bool
    let title: String
    let subtitle: String
    var warning: String?
    var progress: Double?
    @ViewBuilder let control: Control

    var body: some View {
        HStack(spacing: 12) {
            PixelIcon(icon, size: 20, isFilled: isHighlighted)
                .foregroundStyle(isHighlighted ? palette.primary : palette.onSurfaceVariant)
                .frame(width: 40, height: 40)
                .background(palette.surfaceContainerLow, in: Circle())
            VStack(alignment: .leading, spacing: 3) {
                Text(title)
                    .font(PixelTypography.labelLarge)
                    .foregroundStyle(palette.onSurface)
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)
                // Two lines: these say what to do next ("Open Conduit on the phone, then Pull").
                Text(subtitle)
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .lineLimit(2)
                    .help(subtitle)
                if let warning {
                    Text(warning)
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.error)
                        .lineLimit(2)
                }
                if let progress { bar(progress) }
            }
            Spacer(minLength: 0)
            control.fixedSize()
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, minHeight: 76, maxHeight: .infinity, alignment: .leading)
        .pixelSurface(palette.surfaceContainerHigh, in: RoundedRectangle(cornerRadius: 24, style: .continuous))
    }

    private func bar(_ progress: Double) -> some View {
        GeometryReader { geo in
            ZStack(alignment: .leading) {
                Capsule().fill(palette.surfaceContainerLow)
                Capsule()
                    .fill(progress > 0.9 ? palette.error : palette.accent)
                    .frame(width: max(geo.size.width * progress, 6))
            }
            .animation(PixelMotion.defaultSpatial, value: progress)
        }
        .frame(height: 6)
        .padding(.top, 2)
        .accessibilityLabel("\(Int((progress * 100).rounded())) percent used")
    }
}

/// A small round icon button on a card: a word would leave no room for the card's own text.
private struct HomeIconButton: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.isEnabled) private var isEnabled
    @State private var hovering = false
    let icon: String
    let label: String
    let help: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            PixelIcon(icon, size: 18)
                .foregroundStyle(palette.onSurface)
                .frame(width: 34, height: 34)
                .background(hovering && isEnabled ? palette.surfaceContainerHighest : palette.surfaceContainerLow, in: Circle())
        }
        .buttonStyle(PixelTactileButtonStyle(focusShape: .capsule))
        .opacity(isEnabled ? 1 : 0.4)
        .onHover { hovering = $0 }
        .animation(PixelMotion.fastEffects, value: hovering)
        .help(help)
        .accessibilityLabel(label)
    }
}

/// Opens the Settings window, for anyone who does not use ⌘,.
private struct SettingsGearButton: View {
    @Environment(\.pixelPalette) private var palette
    /// The tooltip shows the current shortcut.
    @ObservedObject private var shortcuts = ShortcutStore.shared
    @State private var hovering = false
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            PixelIcon("settings", size: 19, isFilled: hovering)
                .foregroundStyle(palette.onSurface)
                .frame(width: 36, height: 36)
                .pixelSurface(hovering ? palette.surfaceContainerHighest : palette.surfaceContainerHigh, in: Circle(), isControl: true)
        }
        .buttonStyle(PixelTactileButtonStyle(focusShape: .capsule))
        .onHover { hovering = $0 }
        .animation(PixelMotion.fastEffects, value: hovering)
        .help(shortcuts.combo(for: .openSettings).map { "Settings (\($0.displayString))" } ?? "Settings")
        .accessibilityLabel("Settings")
    }
}
