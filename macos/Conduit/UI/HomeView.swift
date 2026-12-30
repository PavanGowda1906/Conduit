import ConduitHelpers
import ConduitScrcpy
import SwiftUI

/// Home: the phone's name and state, and below it what `HomePage` says. Connected that is Now Playing (across the
/// top or tall at the side, `PlayerStyle`) while something plays, the quick controls, recent alerts, and the cards for
/// screenshots, clipboard and storage.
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
    /// The link broke off while something played: the player stays as long as the page does.
    @State private var keepsPlayer = false
    @AppStorage(DefaultsKey.callAlerts.rawValue) private var showsCalls = true
    @AppStorage(DefaultsKey.homePlayerStyle.rawValue) private var savedPlayerStyle: String?

    var body: some View {
        let page = env.homePage
        ScrollView {
            VStack(alignment: .leading, spacing: HomeArrangement.sectionSpacing) {
                headerBar

                if let problem = problem(on: page) { statusBanner(problem) }

                if page == .connected, showsCalls, let call = env.telemetry.call, call.enabled, call.phase != .idle {
                    callCard(call)
                }

                ForEach(HomeNotice.all(isConnected: page == .connected, cable: env.tunnel.cable,
                                       alertsBlocked: env.notifications.accessIsOff,
                                       allFilesAccess: env.notifications.permissions?.allFilesAccess,
                                       screen: env.screenNeed)) { notice in
                    HomeNoticeRow(notice: notice) { env.commands.showSettings($0) }
                }

                Observing(env.firstSteps.ready) { ready in
                    // Away it only asks for the cable, as the page itself does.
                    if ready.isOpen, page == .connected || ready.isBusy || env.adbReachable {
                        PhoneReadyCard(ready: ready, phone: env.pairing.pairedDeviceName ?? "",
                                       calls: env.telemetry.call.flatMap { $0.supported ? $0.enabled && $0.permissionGranted : nil })
                    }
                }

                switch page {
                case .loading: EmptyView()
                case .guide: FirstStepsView(guide: env.firstSteps, autoConnect: env.autoConnect)
                case .away: PhoneAwayView().transition(arrival)
                case .connected: connected.transition(arrival)
                }
            }
            .animation(PixelMotion.defaultSpatial, value: page)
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

    /// The new page slides in a little; the old one is gone at once, or the two would lie over each other.
    private var arrival: AnyTransition {
        .asymmetric(insertion: PixelMotion.reduceMotion ? .opacity : .offset(y: 12).combined(with: .opacity), removal: .identity)
    }

    /// Only whether something plays changes the layout (Task 11): not every track.
    private var connected: some View {
        Observing(env.telemetry.mediaPresence) { presence in
            let isActive = env.tunnel.state == .active
            dashboard(HomeArrangement(style: PlayerStyle(saved: savedPlayerStyle), width: containerWidth,
                                      hasMedia: presence.hasMedia || keepsPlayer))
                .task(id: [presence.hasMedia, isActive]) {
                    if presence.hasMedia { return keepsPlayer = true }
                    guard isActive else { return }
                    // The phone may be on its way out, or just back and about to say what plays.
                    try? await Task.sleep(for: .seconds(1))
                    if !Task.isCancelled { keepsPlayer = false }
                }
                .onDisappear { keepsPlayer = false }
        }
    }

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
                        // Its buttons are words.
                        clipboardCard.frame(minWidth: 330)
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
            sound: env.phoneSound, phoneName: env.phoneInUse, isTall: isTall,
            sourceLabel: mediaSourceLabel(for:),
            onPrevious: { env.telemetry.prev() },
            onPlayPause: { env.telemetry.togglePlayPause() },
            onNext: { env.telemetry.next() }
        )
    }

    // MARK: - Header

    private var headerBar: some View {
        HStack(alignment: .center, spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                HomePhoneTitle()
                HStack(spacing: 8) {
                    Circle()
                        .fill(env.tunnel.state == .active ? palette.primary : palette.outline)
                        .frame(width: 8, height: 8)
                        .accessibilityHidden(true)
                    // The battery is a small model of its own, and "last seen" goes on by the minute.
                    Observing(env.telemetry.batteryModel) { battery in
                        TimelineView(.everyMinute) { context in
                            let line = statusLine(battery.battery, now: context.date)
                            Text(line)
                                .font(PixelTypography.bodyMedium)
                                .foregroundStyle(palette.onSurfaceVariant)
                                .lineLimit(1)
                                .help(line)
                        }
                    }
                }
            }

            Spacer(minLength: 12)

            if env.homePage != .guide {
                HeaderButton(icon: "search", words: "Search", shortcut: .openCommands) { env.commands.isSearchOpen = true }
            }
            HeaderButton(icon: "settings", shortcut: .openSettings, action: onOpenSettings)
        }
        .frame(height: HomeArrangement.headerHeight)
    }

    private func statusLine(_ battery: BatteryInfo?, now: Date) -> String {
        switch env.homePage {
        case .connected where env.tunnel.state == .active:
            return PhoneLine.connected(env.linkWay, battery: battery.map { Int($0.levelPct) }, isCharging: battery?.isCharging ?? false)
        case .connected: return "Connecting…"
        case _ where env.pairing.isPairing: return "Waiting for your phone to scan the code…"
        case .away: return PhoneLine.away(lastSeen: env.lastSeen, now: now)
        case .guide: return "Your phone and this Mac, together. No account, no server"
        case .loading:
            return env.pairing.isWaitingForKeychain
                ? "macOS is asking for your password: choose Always Allow, so Conduit can read its pairing"
                : "Reading this Mac's pairing…"
        }
    }

    // MARK: - Quick Controls

    @ViewBuilder
    private func quickControlsSection(columns: Int) -> some View {
        let need = env.screenNeed
        let isActive = env.tunnel.state == .active
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                heading("Quick controls")
                Spacer()
                HomeTextButton(title: showsMoreControls ? "Less" : "More", icon: showsMoreControls ? "expand_less" : "expand_more") {
                    withAnimation(PixelMotion.defaultSpatial) { showsMoreControls.toggle() }
                }
                .accessibilityLabel("More quick controls")
                .accessibilityValue(showsMoreControls ? "Open" : "Closed")
            }

            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: HomeArrangement.tileSpacing), count: columns),
                      spacing: HomeArrangement.tileSpacing) {
                let isMirroring = env.isMirroring || env.isMirrorOpening
                HomeTile(title: "Phone screen",
                         line: !isMirroring ? "See and use it here" : running(isOpening: env.isMirrorOpening, over: .mirror),
                         icon: "smartphone", isActive: isMirroring, need: isMirroring ? nil : need) {
                    env.toggleMirror(ScrcpyConfig(mode: .screen(env.scrcpy.screenOptions), windowTitle: "Conduit — Phone"))
                }

                let isPcMode = env.pcMode.isActive
                HomeTile(title: "PC Mode", line: pcModeLine, icon: "desktop_windows", isActive: isPcMode,
                         need: isPcMode ? nil : need) {
                    env.pcMode.toggle()
                }

                let isCameraOn = env.isCameraRunning
                HomeTile(title: "Phone camera",
                         line: !isCameraOn ? "See it here, or record it" : running(isOpening: env.isCameraOpening, over: .camera),
                         icon: "photo_camera", isActive: isCameraOn, need: isCameraOn ? nil : need,
                         endRoom: env.switchableLens == nil ? 0 : SwitchCameraButton.size + 4) {
                    env.toggleCamera()
                }
                .overlay(alignment: .trailing) {
                    if let lens = env.switchableLens {
                        SwitchCameraButton(isFront: lens == .front) { env.switchCamera(to: lens == .front ? .back : .front) }
                            .padding(.trailing, 14)
                    }
                }

                HomeTile(title: "Send to phone", line: env.handoff.statusLine ?? "A link or a file", icon: "upload_file",
                         isActive: env.handoff.isSending) {
                    showingSendSheet = true
                }
                .disabled(!env.handoff.canSend)

                let isMounted = env.mounts.mountedURL != nil
                HomeTile(title: "Show in Finder", line: finderLine, icon: "folder_shared", isActive: isMounted) {
                    if isMounted { env.mounts.unmount() } else { env.mounts.mount() }
                }
                .disabled(env.mounts.isBusy || (!isMounted && !isActive))
                .help(isMounted ? "Hide from Finder" : "Opens the phone's files as a folder in Finder")

                let isRinging = env.telemetry.isRinging
                HomeTile(title: "Ring phone", line: isRinging ? "Ringing, click to stop" : "Find it by its sound", icon: "ring_volume",
                         isActive: isRinging) {
                    env.telemetry.toggleRing()
                }
                .disabled(!isActive)
            }

            if showsMoreControls {
                MoreQuickControls(columns: columns)
                    .padding(.top, 6)
            }
        }
    }

    private func heading(_ title: String) -> some View {
        Text(title)
            .font(PixelTypography.titleMedium)
            .foregroundStyle(palette.onSurface)
            .accessibilityAddTraits(.isHeader)
    }

    // MARK: - Screenshots, Clipboard and Storage

    private var handoffCard: some View {
        let on = env.screenshotHandoff.enabled
        return HomeCard(icon: "screenshot", isHighlighted: on, title: "Photos and screenshots",
                        subtitle: on && !env.screenshotHandoff.autoCopyEnabled ? "Appear here as a preview" : "Appear here, ready to paste") {
            PixelSwitch("Photos and screenshots", isOn: Binding(
                get: { env.screenshotHandoff.enabled },
                set: { env.screenshotHandoff.setEnabled($0) }
            ))
        }
    }

    private var clipboardCard: some View {
        HomeCard(icon: "content_paste", isHighlighted: false, title: "Clipboard",
                 subtitle: env.clipboard.statusLine.isEmpty ? "Copy here, paste there" : env.clipboard.statusLine) {
            HStack(spacing: 4) {
                Group {
                    HomeTextButton(title: "Send", isFilled: true) { env.clipboard.pushToPhone() }
                        .help("Send what is on this Mac's clipboard to the phone")
                        .accessibilityLabel("Send this Mac's clipboard to the phone")
                    HomeTextButton(title: "Get", isFilled: true) { env.clipboard.pullFromPhone() }
                        .help("Get what is on the phone's clipboard")
                        .accessibilityLabel("Get the phone's clipboard")
                }
                .disabled(env.tunnel.state != .active)
                HomeIconButton(icon: "history", label: "Recent clips", help: "Recent clips: what went over the clipboard in the last hour") {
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
            warning: accessOff ? "All files access is off" : nil,
            progress: storage.map { FormatHelpers.storageProgress(used: $0.usedBytes, total: $0.totalBytes) }
        ) {
            HStack(spacing: 8) {
                if env.mounts.mountedURL != nil {
                    HomeIconButton(icon: "open_in_new", label: "Open in Finder", help: "Open the phone's folder in Finder") {
                        env.mounts.openInFinder()
                    }
                }
                HomeIconButton(icon: "folder", label: "Browse files", help: "Browse the phone's files", action: onOpenFiles)
            }
        }
    }

    // MARK: - Recent Alerts

    @ViewBuilder
    private func recentAlerts(_ place: HomeArrangement.Alerts) -> some View {
        // Alerts only: ongoing and silent rows are listed apart in Alerts and never shown as recent.
        let items = Array(env.notifications.alerting.prefix(3))
        // While the link is on its way back nothing here changes.
        let isLive = env.notifications.isLive || env.tunnel.state != .active
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 4) {
                heading("Recent alerts")
                Spacer()
                if !env.notifications.active.isEmpty {
                    HomeTextButton(title: "See all") { onOpenAlerts() }
                }
                if env.notifications.clearedCount > 0 {
                    HomeTextButton(title: "Undo", isFilled: true) { env.notifications.undoClear() }
                } else if env.notifications.hasClearable {
                    HomeTextButton(title: "Clear all") {
                        Task { _ = await env.notifications.clearAll() }
                    }
                }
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
                .opacity(isLive ? 1 : 0.55)
                if !isLive {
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
            // The app's icon when known, else what kind of alert it is.
            ZStack {
                if !item.redacted, let icon = env.appCatalog.icons[item.package] {
                    Image(nsImage: icon)
                        .resizable()
                        .interpolation(.high)
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                } else {
                    Circle().fill(palette.surfaceContainerLow)
                    PixelIcon(item.redacted ? "lock" : (item.otp != nil ? "sms" : "notifications_active"),
                              size: 18, isFilled: true)
                        .foregroundStyle(item.otp != nil ? palette.accent : palette.onSurfaceVariant)
                }
            }
            .frame(width: 36, height: 36)
            .accessibilityHidden(true)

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
                            .frame(width: 28, height: 28)
                            .contentShape(Circle())
                    }
                    .buttonStyle(PixelPlainButtonStyle(focusShape: .circle))
                    .disabled(item.isOngoing)
                    .opacity(item.isOngoing ? 0.3 : 1)
                    .help("Dismiss here and on the phone")
                    .accessibilityLabel("Dismiss")
                    // The row stays as tall as its words.
                    .padding(.vertical, -6)
                    .padding(.trailing, -6)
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
                                    .transition(PixelMotion.pop(0.5))
                                Text(copied ? "Copied" : "Copy \(otp)")
                                    .font(PixelTypography.numeric(12, weight: .semibold))
                            }
                            .foregroundStyle(palette.strong.text)
                            .padding(.horizontal, 12)
                            .frame(height: 28)
                            .background(palette.strong.color, in: Capsule())
                        }
                        .buttonStyle(PixelTactileButtonStyle(haptic: true))
                        .padding(.top, 4)
                    }
                }
            }
        }
        .accessibilityElement(children: .contain)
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
                    let caller = env.caller
                    let state = call.phase == .ringing ? (call.isIncoming ? "Incoming call" : "Outgoing call") : "Call in progress"
                    let todo = call.canControl ? (call.phase == .ringing && call.isIncoming ? "Answer or decline it here" : "End it here or on the phone") : "Take it on the phone"
                    Text(caller ?? state)
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                        .lineLimit(1)
                    Text(caller == nil ? todo : "\(state) · \(todo)")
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
                    PixelPillButton(call.phase == .ringing && call.isIncoming ? "Decline" : "End", icon: "call_end", role: .destructive, height: 36) {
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
                .fixedSize(horizontal: false, vertical: true)
            Spacer()
            if message == env.tunnel.lastError, HomeStep.Trouble(env) == .blockedByMacos {
                LocalNetworkButton(role: .surface)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .pixelSurface(palette.errorContainer, in: RoundedRectangle(cornerRadius: 18, style: .continuous), tone: .error)
    }

    // MARK: - Helpers

    /// What went wrong, unless the page says it itself.
    private func problem(on page: HomePage) -> String? {
        let mount: String? = if case .failed(let why) = env.mounts.state { why } else { nil }
        let found: String? = switch page {
        case .connected: (env.tunnel.state == .active ? env.tunnel.lastError : nil) ?? env.telemetry.lastError ?? env.phoneSound.problem ?? mount
        case .guide, .loading: env.tunnel.lastError
        case .away: nil
        }
        return found?.isEmpty == false ? found : nil
    }

    private var finderLine: String {
        switch env.mounts.state {
        case .mounted: return "On, click to hide"
        case .mounting: return "Opening…"
        case .unmounting: return "Closing…"
        case .failed: return "Click to try again"
        case .unmounted: return "The phone as a folder"
        }
    }

    private var pcModeLine: String {
        switch env.pcMode.phase {
        case .idle: return "Phone apps on a desktop"
        case .preparing, .launching: return "Opening…"
        case .running: return "On, click to close"
        case .stopping: return "Closing…"
        }
    }

    private func running(isOpening: Bool, over kind: WirelessStreamKind) -> String {
        if env.wireless.isActive(kind), env.wireless.phase == .awaitingConsent { return "Allow it on the phone" }
        return isOpening ? "Opening…" : "On, click to close"
    }

    private var noAlertsLine: String {
        let store = env.notifications
        if store.accessIsOff { return "The phone doesn't share them yet" }
        guard store.isLive, store.listenerBound == true else { return store.statusLine }
        return store.quiet.isEmpty ? "New ones show up here" : "\(store.quiet.count) ongoing or silent"
    }

    private func mediaSourceLabel(for package: String) -> String {
        // The phone's app list arrives some seconds after the connection.
        guard let app = env.appCatalog.apps.first(where: { $0.package == package }), !app.label.isEmpty else {
            return "Now playing"
        }
        return app.label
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
                    .accessibilityAddTraits(.isHeader)
                // Two lines: these say what to do next ("Open Conduit on the phone, then Get").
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
        // Read as one: three cards side by side were read line by line across all of them.
        .accessibilityElement(children: .contain)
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

/// Search and Settings at the top, for anyone who does not use their shortcuts.
private struct HeaderButton: View {
    @Environment(\.pixelPalette) private var palette
    /// The button and its tooltip show the current shortcut.
    @ObservedObject private var shortcuts = ShortcutStore.shared
    @State private var hovering = false
    let icon: String
    var words: String?
    let shortcut: ShortcutAction
    let action: () -> Void

    var body: some View {
        let keys = shortcuts.combo(for: shortcut)?.displayString
        let name = words ?? "Settings"
        Button(action: action) {
            HStack(spacing: 7) {
                PixelIcon(icon, size: 19, isFilled: hovering)
                if let words {
                    Text(words)
                        .font(PixelTypography.labelLarge)
                    if let keys {
                        Text(keys)
                            .font(PixelTypography.labelMedium)
                            .foregroundStyle(palette.onSurfaceVariant)
                    }
                }
            }
            .foregroundStyle(palette.onSurface)
            .padding(.horizontal, words == nil ? 0 : 14)
            .frame(minWidth: 36, minHeight: 36)
            .pixelSurface(hovering ? palette.surfaceContainerHighest : palette.surfaceContainerHigh, in: Capsule(), isControl: true)
        }
        .buttonStyle(PixelTactileButtonStyle(focusShape: .capsule))
        .onHover { hovering = $0 }
        .animation(PixelMotion.fastEffects, value: hovering)
        .help(keys.map { "\(name) (\($0))" } ?? name)
        .accessibilityLabel(name)
    }
}
