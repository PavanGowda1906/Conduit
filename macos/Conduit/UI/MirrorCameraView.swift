import ConduitHelpers
import ConduitScrcpy
import SwiftUI

/// PixelOS Screen Mirror, PC Mode, and upright Phone Camera controls powered by
/// `ScrcpySessionManager` and `CameraController`.
struct MirrorCameraView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette

    @State private var scrcpyError: String?
    @State private var containerWidth: CGFloat = 960

    private struct DesktopPreset: Identifiable, Hashable {
        let id: String
        let label: String
        let width: Int
        let height: Int
        let dpi: Int
    }

    private let desktopPresets: [DesktopPreset] = [
        DesktopPreset(id: "1080p160", label: "1920 × 1080 · 160 dpi", width: 1920, height: 1080, dpi: 160),
        DesktopPreset(id: "1080p240", label: "1920 × 1080 · 240 dpi", width: 1920, height: 1080, dpi: 240),
        DesktopPreset(id: "1440p280", label: "2560 × 1440 · 280 dpi", width: 2560, height: 1440, dpi: 280),
        DesktopPreset(id: "1440p200", label: "2560 × 1440 · 200 dpi", width: 2560, height: 1440, dpi: 200),
        DesktopPreset(id: "720p160", label: "1280 × 720 · 160 dpi", width: 1280, height: 720, dpi: 160),
    ]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                headerBar

                if !env.scrcpy.isAvailable && env.streamRoute != .wirelessH264 {
                    warningBanner(ScrcpySessionManager.LaunchError.scrcpyNotFound.errorDescription ?? "scrcpy not found")
                }
                if env.streamRoute == .bridgeScrcpy {
                    routeBanner("No cable needed: Mirror, PC Mode, App Windows, Camera, sound and keyboard all run over the encrypted \(env.tunnel.routeShortName) connection.")
                }
                if env.tunnel.state == .active, env.tunnel.isWifiRoute, case .unavailable(let why) = env.streamRoute {
                    routeBanner(why)
                }
                if env.tunnel.state == .active, env.tunnel.isWifiRoute {
                    noAdbMirrorRow
                }
                if let error = scrcpyError ?? env.scrcpy.lastError {
                    warningBanner(error)
                }

                GeometryReader { proxy in
                    Color.clear.frame(height: 0)
                        .preference(key: MirrorWidthKey.self, value: proxy.size.width)
                }
                .frame(height: 0)

                if containerWidth >= 860 {
                    HStack(alignment: .top, spacing: 20) {
                        VStack(spacing: 20) {
                            screenMirrorCard
                            pcModeCard
                        }
                        .frame(maxWidth: .infinity)

                        phoneCameraCard
                            .frame(maxWidth: .infinity)
                    }
                } else {
                    VStack(spacing: 20) {
                        screenMirrorCard
                        pcModeCard
                        phoneCameraCard
                    }
                }
            }
            .padding(.horizontal, 28)
            .padding(.top, 20)
            .padding(.bottom, PixelLayout.floatingNavClearance)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onPreferenceChange(MirrorWidthKey.self) { w in
            if w > 0 { containerWidth = w }
        }
        .onAppear {
            if MirrorAutostart.shouldStart(isWanted: UserDefaults.standard.bool(forKey: DefaultsKey.mirrorStartOnOpen.rawValue),
                                           isIdle: !env.isMirroring && !env.pcMode.isActive && !env.isCameraRunning && !env.screenRecording.isActive,
                                           scrcpyReachesPhone: env.streamRoute.isScrcpy) {
                env.toggleMirror(ScrcpyConfig(mode: .screen(env.scrcpy.screenOptions), windowTitle: "Conduit — Phone"))
            }
        }
    }

    // MARK: - Header

    @ViewBuilder
    private var headerBar: some View {
        HStack(alignment: .center, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Mirror & Camera")
                    .font(PixelTypography.headlineMedium)
                    .foregroundStyle(palette.onSurface)
                Text("The phone's screen in a window, a desktop of its own, and its camera")
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
            }

            Spacer()

            HStack(spacing: 6) {
                PixelIcon("speed", size: 15)
                    .foregroundStyle(env.scrcpy.isAvailable ? palette.primary : palette.error)
                Text(env.scrcpy.isAvailable
                     ? "Renderer: \(env.scrcpy.screenOptions.renderDriver.rawValue.capitalized)"
                     : "scrcpy missing")
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(palette.onSurface)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .background(palette.surfaceContainerHigh, in: Capsule())
        }
    }

    // MARK: - Screen Mirror Card

    @ViewBuilder
    private var screenMirrorCard: some View {
        let running = env.isMirroring
        let wireless = env.streamRoute == .wirelessH264 || env.wireless.isActive(.mirror)
        PixelCard(radius: 28, padding: 22, surfaceColor: palette.surfaceContainerLow) {
            VStack(alignment: .leading, spacing: 18) {
                HStack(spacing: 12) {
                    ZStack {
                        RoundedRectangle(cornerRadius: 14, style: .continuous)
                            .fill(palette.surfaceContainer)
                            .frame(width: 44, height: 44)
                        PixelIcon("screen_share", size: 22, isFilled: running)
                            .foregroundStyle(palette.primary)
                    }

                    VStack(alignment: .leading, spacing: 2) {
                        Text("Screen Mirror")
                            .font(PixelTypography.titleLarge)
                            .foregroundStyle(palette.onSurface)
                        Text(wireless
                             ? "\(PhoneStreamRoute.wirelessH264.subtitle(over: env.tunnel.routeShortName)) · without scrcpy"
                             : "\(scrcpyRoute) · the phone's screen and sound in a window")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.onSurfaceVariant)
                        if running, !wireless { StreamNumbersLine(meter: env.streamMeter, key: .screen) }
                    }

                    Spacer()

                    if running {
                        Text("Live")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.onPrimaryContainer)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 5)
                            .background(palette.primaryContainer, in: Capsule())
                    }
                }

                // Quality Preset Segmented Strip
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Text("STREAMING PRESET")
                        Spacer()
                        // None of the three is marked then.
                        if presetBinding.wrappedValue == nil { Text("Your own values") }
                    }
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(palette.outline)

                    segmentedStrip(items: [
                        (ScrcpyQualityPreset?.some(.balanced), "Balanced"),
                        (.some(.sharp), "Sharp"),
                        (.some(.lowLatency), "Low Latency"),
                    ], selection: presetBinding)
                }

                // Bitrate PixelSlider
                VStack(alignment: .leading, spacing: 8) {
                    let mbps = Double(env.scrcpy.screenOptions.bitRate ?? 8_000_000) / 1_000_000.0
                    HStack {
                        Text("Bit Rate")
                            .font(PixelTypography.labelMedium)
                            .foregroundStyle(palette.onSurface)
                        Spacer()
                        Text("\(Int(mbps)) Mbps")
                            .font(PixelTypography.numeric(13, weight: .semibold))
                            .foregroundStyle(palette.primary)
                            .pixelNumericTransition(value: Int(mbps))
                    }
                    PixelSlider(value: bitRateMbpsBinding, in: 4...24, step: 4, stopCount: 6)
                    // One number under each stop.
                    HStack(spacing: 0) {
                        ForEach([4, 8, 12, 16, 20, 24], id: \.self) { stop in
                            if stop > 4 { Spacer(minLength: 0) }
                            Text("\(stop)").frame(width: 20)
                        }
                    }
                    .font(PixelTypography.numeric(11, weight: .regular))
                    .foregroundStyle(palette.onSurfaceVariant)
                    if let note = ScrcpyRouteTuning.bitRateNote(env.scrcpy.screenOptions, route: env.scrcpy.routeNow) {
                        Text(note)
                            .font(PixelTypography.bodyMedium)
                            .foregroundStyle(palette.onSurfaceVariant)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .padding(14)
                .background(palette.surfaceContainer, in: RoundedRectangle(cornerRadius: 18, style: .continuous))

                // Max Size, FPS, Codec & Rotation Lock Chips
                VStack(alignment: .leading, spacing: 10) {
                    Text("MAX SIZE")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.outline)
                    ScrollView(.horizontal, showsIndicators: false) {
                        PixelGlideScope("mirror.maxSize") {
                        HStack(spacing: 8) {
                            ForEach([
                                (Int?.none, "Native"),
                                (Int?.some(1920), "1920 px"),
                                (Int?.some(1280), "1280 px"),
                                (Int?.some(1024), "1024 px"),
                                (Int?.some(800), "800 px"),
                            ], id: \.1) { sizeVal, title in
                                PixelFilterChip(title, isSelected: env.scrcpy.screenOptions.maxSize == sizeVal) {
                                    env.scrcpy.screenOptions.maxSize = sizeVal
                                }
                            }
                        }
                        }
                    }

                    Text("MAX FPS")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.outline)
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 8) {
                            PixelGlideScope("mirror.fps") {
                            ForEach([
                                (Int?.none, "Auto FPS"),
                                (Int?.some(30), "30 fps"),
                                (Int?.some(60), "60 fps"),
                                (Int?.some(90), "90 fps"),
                                (Int?.some(120), "120 fps"),
                            ], id: \.1) { fpsVal, title in
                                PixelFilterChip(title, isSelected: env.scrcpy.screenOptions.maxFPS == fpsVal) {
                                    env.scrcpy.screenOptions.maxFPS = fpsVal
                                }
                            }
                            }
                        }
                    }

                    Text("CODEC")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.outline)
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 8) {
                            PixelGlideScope("mirror.codec") {
                            PixelFilterChip("H.264", isSelected: env.scrcpy.screenOptions.codec == .h264) {
                                env.scrcpy.screenOptions.codec = .h264
                            }
                            PixelFilterChip("H.265", isSelected: env.scrcpy.screenOptions.codec == .h265) {
                                env.scrcpy.screenOptions.codec = .h265
                            }
                            }
                        }
                    }

                    Text("ROTATION LOCK")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.outline)
                    ScrollView(.horizontal, showsIndicators: false) {
                        PixelGlideScope("mirror.rotation") {
                        HStack(spacing: 8) {
                            ForEach([
                                (ScrcpyRotationLock.unlocked, "Unlocked"),
                                (.initial, "Initial"),
                                (.locked(degrees: 0), "0°"),
                                (.locked(degrees: 90), "90°"),
                                (.locked(degrees: 180), "180°"),
                                (.locked(degrees: 270), "270°"),
                            ], id: \.1) { lockVal, title in
                                PixelFilterChip(title, isSelected: env.scrcpy.screenOptions.rotationLock == lockVal) {
                                    env.scrcpy.screenOptions.rotationLock = lockVal
                                }
                            }
                        }
                        }
                    }
                }

                // Segmented Feature Switches
                if wireless {
                    wirelessMirrorNote
                } else {
                PixelSegmentedGroup {
                    switchRow("Audio Passthrough", subtitle: "Stream phone audio to Mac", position: .first, isOn: screenToggle(\.audioEnabled))
                    switchRow("Stay Awake", subtitle: "Keep device awake while plugged in", position: .middle, isOn: screenToggle(\.stayAwake))
                    switchRow("Turn Screen Off", subtitle: "Phone screen dark while mirroring; it stays unlocked. Applies now if a mirror runs", position: .middle, isOn: screenOffBinding)
                    switchRow("Always on Top", subtitle: "Float mirror window above other apps", position: .middle, isOn: screenToggle(\.alwaysOnTop))
                    switchRow("Borderless Window", subtitle: "Hide the window's title bar", position: .middle, isOn: screenToggle(\.borderless))
                    GameModeRow(gameMode: env.gameMode, options: env.scrcpy.screenOptions)
                        .disabled(env.screenRecording.isActive)
                    switchRow("Flex Display", subtitle: "Resizable virtual display mirror", position: .last, isOn: screenToggle(\.flexDisplay))
                }
                }

                ScreenRecordingPanel(recorder: env.screenRecording, refusal: env.screenRecording.refusal,
                                     place: "\(env.screenRecording.format.title) in \(env.screenRecording.folder.lastPathComponent)")

                PixelPillButton(
                    running ? "Stop Mirror" : (wireless ? "Start Wireless Mirror" : "Start Mirror"),
                    icon: running ? "close" : "play_arrow",
                    role: running ? .destructive : .primary,
                    height: 44,
                    fillWidth: true
                ) {
                    scrcpyError = nil
                    env.toggleMirror(ScrcpyConfig(mode: .screen(env.scrcpy.screenOptions), windowTitle: "Conduit — Phone"))
                }
                .disabled(!running && !routeUsable)
            }
        }
    }

    // MARK: - PC Mode Card

    @ViewBuilder
    private var pcModeCard: some View {
        let pc = env.pcMode
        let running = pc.isActive
        PixelCard(radius: 28, padding: 22, surfaceColor: palette.surfaceContainerLow) {
            VStack(alignment: .leading, spacing: 16) {
                HStack(spacing: 12) {
                    ZStack {
                        RoundedRectangle(cornerRadius: 14, style: .continuous)
                            .fill(palette.surfaceContainer)
                            .frame(width: 44, height: 44)
                        PixelIcon("desktop_windows", size: 22, isFilled: running)
                            .foregroundStyle(palette.primary)
                    }

                    VStack(alignment: .leading, spacing: 2) {
                        Text("PC Mode (Virtual Display)")
                            .font(PixelTypography.titleLarge)
                            .foregroundStyle(palette.onSurface)
                        Text(pc.statusLine ?? "Desktop-sized virtual display with freeform app windows")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.onSurfaceVariant)
                        if pc.display != nil { StreamNumbersLine(meter: env.streamMeter, key: .desktop) }
                    }
                    Spacer()

                    if pc.display != nil {
                        Text("Live")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.onPrimaryContainer)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 5)
                            .background(palette.primaryContainer, in: Capsule())
                    }
                }

                if let error = pc.lastError {
                    Text(error)
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onErrorContainer)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(palette.errorContainer, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
                }

                if pc.pendingRestore != nil, !running {
                    // R-31: the phone kept PC Mode's settings; put them back on request.
                    PixelPillButton("Restore Phone Settings Now", icon: "restart_alt", role: .tonal, height: 36) {
                        env.pcMode.restoreNow()
                    }
                    .help("Turns the phone's screen back on and puts back the window settings PC Mode changed")
                }

                VStack(alignment: .leading, spacing: 8) {
                    Text("DISPLAY RESOLUTION")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.outline)

                    PixelGlideScope("mirror.desktop") {
                        FlowChipWrap(items: desktopChoices) { choice in
                            PixelFilterChip(choice.label, isSelected: pc.settings.resolution == choice.resolution) {
                                env.pcMode.settings.resolution = choice.resolution
                            }
                        }
                    }
                }

                if pc.settings.resolution == .matchScreen {
                    VStack(alignment: .leading, spacing: 8) {
                        if let match = env.pcMode.previewPlan(resolution: .matchScreen) {
                            Text("\(String(match.width)) × \(String(match.height)) · \(match.dpi) dpi on the chosen screen")
                                .font(PixelTypography.numeric(12, weight: .medium))
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                        Text("DENSITY")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.outline)
                        PixelGlideScope("mirror.desktopDensity") {
                            HStack(spacing: 8) {
                                ForEach([(DesktopDensity.compact, "Compact"), (.standard, "Default"), (.large, "Large")], id: \.1) { value, title in
                                    PixelFilterChip(title, isSelected: pc.settings.density == value) {
                                        env.pcMode.settings.density = value
                                    }
                                }
                            }
                        }
                    }
                }

                VStack(alignment: .leading, spacing: 8) {
                    Text("WINDOW")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.outline)
                    PixelGlideScope("mirror.desktopStyle") {
                        HStack(spacing: 8) {
                            ForEach([(DesktopWindowStyle.fullScreen, "Full Screen"), (.windowed, "Windowed")], id: \.1) { value, title in
                                PixelFilterChip(title, isSelected: pc.settings.style == value) {
                                    env.pcMode.settings.style = value
                                }
                            }
                        }
                    }
                }

                if NSScreen.screens.count > 1 {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("SCREEN")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.outline)
                        PixelGlideScope("mirror.desktopScreen") {
                            FlowChipWrap(items: screenChoices) { choice in
                                PixelFilterChip(choice.name, isSelected: pc.settings.screenID == choice.screenID) {
                                    env.pcMode.settings.screenID = choice.screenID
                                }
                            }
                        }
                    }
                }

                PixelSegmentedGroup {
                    switchRow("PC Mode Audio", subtitle: "Forward audio from virtual display", position: .single, isOn: Binding(
                        get: { env.pcMode.settings.audioEnabled },
                        set: { env.pcMode.settings.audioEnabled = $0 }
                    ))
                }

                if !pc.windows.isEmpty {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("OPEN WINDOWS")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.outline)
                        FlowChipWrap(items: pc.windows.map { PcWindowChip(taskId: $0.taskId, package: $0.package) }) { w in
                            pcWindowChip(w.package)
                        }
                    }
                }

                if running {
                    Text("Resolution and window changes apply the next time PC Mode starts.")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.onSurfaceVariant)
                }

                PixelPillButton(
                    pc.phase == .stopping ? "Stopping…" : (running ? "Stop PC Mode" : "Start PC Mode"),
                    icon: running ? "close" : "open_in_new",
                    role: running ? .destructive : .primary,
                    height: 44,
                    fillWidth: true
                ) {
                    env.pcMode.toggle()
                }
                .disabled(pc.phase == .stopping || (!running && !env.streamRoute.isScrcpy))
                .help("PC Mode creates a virtual display through adb: USB, or Wireless scrcpy over encrypted Wi-Fi")
            }
        }
    }

    private struct DesktopChoice: Identifiable {
        let id: String
        let label: String
        let resolution: PcModeSettings.Resolution
    }

    private struct ScreenChoice: Identifiable {
        let id: String
        let name: String
        let screenID: UInt32?
    }

    private struct PcWindowChip: Identifiable {
        let taskId: Int
        let package: String
        var id: Int { taskId }
    }

    /// "Match Screen" followed by the fixed presets.
    private var desktopChoices: [DesktopChoice] {
        [DesktopChoice(id: "match", label: "Match Screen", resolution: .matchScreen)]
            + desktopPresets.map {
                DesktopChoice(id: $0.id, label: $0.label, resolution: .fixed(width: $0.width, height: $0.height, dpi: $0.dpi))
            }
    }

    private var screenChoices: [ScreenChoice] {
        [ScreenChoice(id: "main", name: "Main Screen", screenID: nil)]
            + NSScreen.screens.compactMap { screen in
                PcModeController.screenID(of: screen).map { ScreenChoice(id: String($0), name: screen.localizedName, screenID: $0) }
            }
    }

    @ViewBuilder
    private func pcWindowChip(_ package: String) -> some View {
        HStack(spacing: 6) {
            if let icon = env.appCatalog.icons[package] {
                Image(nsImage: icon)
                    .resizable()
                    .interpolation(.high)
                    .frame(width: 18, height: 18)
                    .clipShape(RoundedRectangle(cornerRadius: 5, style: .continuous))
            } else {
                PixelIcon("apps", size: 16, isFilled: true)
                    .foregroundStyle(palette.onSurfaceVariant)
            }
            Text(env.appCatalog.apps.first { $0.package == package }?.label ?? package)
                .font(PixelTypography.labelMedium)
                .foregroundStyle(palette.onSurface)
                .lineLimit(1)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .background(palette.surfaceContainer, in: Capsule())
    }

    // MARK: - Phone Camera Card

    @ViewBuilder
    private var phoneCameraCard: some View {
        let running = env.isCameraRunning
        let wireless = env.cameraRoute == .wirelessH264 || env.wireless.isActive(.camera)
        // Changing these relaunches scrcpy, which would end the file.
        let locked = env.cameraRecording.isActive || env.camera.isRecordingLocked
        PixelCard(radius: 28, padding: 22, surfaceColor: palette.surfaceContainerLow) {
            VStack(alignment: .leading, spacing: 18) {
                HStack(spacing: 12) {
                    ZStack {
                        RoundedRectangle(cornerRadius: 14, style: .continuous)
                            .fill(palette.surfaceContainer)
                            .frame(width: 44, height: 44)
                        PixelIcon("photo_camera", size: 22, isFilled: running)
                            .foregroundStyle(palette.primary)
                    }

                    VStack(alignment: .leading, spacing: 2) {
                        Text("Phone Camera")
                            .font(PixelTypography.titleLarge)
                            .foregroundStyle(palette.onSurface)
                        Text(wireless
                             ? "\(PhoneStreamRoute.wirelessH264.subtitle(over: env.tunnel.routeShortName)) · without scrcpy"
                             : "\(scrcpyRoute) · the picture stays upright when the phone turns")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.onSurfaceVariant)
                    }

                    Spacer()

                    if env.cameraRecording.isRecording {
                        HStack(spacing: 5) {
                            PixelIcon("fiber_manual_record", size: 14, isFilled: true)
                            Text("Recording")
                                .font(PixelTypography.labelSmall)
                        }
                        .foregroundStyle(palette.onErrorContainer)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 5)
                        .background(palette.errorContainer, in: Capsule())
                    } else if running {
                        HStack(spacing: 5) {
                            PixelIcon("videocam", size: 14, isFilled: true)
                            Text("Streaming")
                                .font(PixelTypography.labelSmall)
                        }
                        .foregroundStyle(palette.onPrimaryContainer)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 5)
                        .background(palette.primaryContainer, in: Capsule())
                    }
                }

                // Back / Front Segmented Pill
                VStack(alignment: .leading, spacing: 8) {
                    Text("CAMERA LENS")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.outline)

                    segmentedStrip(items: [
                        (ScrcpyCameraFacing.back, "Back Camera"),
                        (ScrcpyCameraFacing.front, "Front Camera"),
                    ], selection: cameraFacingBinding)
                }
                .disabled(locked)
                .opacity(locked ? 0.45 : 1)

                // Orientation Chips (Auto + 0°/90°/180°/270°)
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Text("ORIENTATION")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.outline)
                        Spacer()
                        if env.camera.orientationMode == .auto {
                            Text("Phone turned \(env.camera.physicalDeg)°")
                                .font(PixelTypography.numeric(11, weight: .semibold))
                                .foregroundStyle(palette.primary)
                                .pixelNumericTransition(value: env.camera.physicalDeg)
                        }
                    }

                    PixelGlideScope("camera.orientation") {
                    HStack(spacing: 8) {
                        ForEach([
                            ("auto", "Auto"),
                            ("0", "0°"),
                            ("90", "90°"),
                            ("180", "180°"),
                            ("270", "270°"),
                        ], id: \.0) { val, title in
                            PixelFilterChip(title, isSelected: currentOrientationTag == val) {
                                if val == "auto" {
                                    env.camera.setOrientationMode(.auto)
                                } else {
                                    env.camera.setOrientationMode(.manual(val))
                                }
                            }
                        }
                    }
                    }

                    Text("Auto turns the picture with the phone. Pick an angle to keep it.")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                .disabled(locked)

                // Aspect Ratio Chips
                VStack(alignment: .leading, spacing: 8) {
                    Text("ASPECT RATIO")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.outline)

                    PixelGlideScope("camera.aspect") {
                    HStack(spacing: 8) {
                        ForEach([
                            ("default", "Default"),
                            ("sensor", "Sensor"),
                            ("4:3", "4:3"),
                            ("16:9", "16:9"),
                        ], id: \.0) { val, title in
                            PixelFilterChip(title, isSelected: currentAspectTag == val) {
                                switch val {
                                case "sensor": env.camera.aspectRatio = .sensor
                                case "4:3": env.camera.aspectRatio = .fourByThree
                                case "16:9": env.camera.aspectRatio = .sixteenByNine
                                default: env.camera.aspectRatio = nil
                                }
                            }
                        }
                    }
                    }
                }
                .disabled(locked)

                VStack(alignment: .leading, spacing: 8) {
                    Text("QUALITY")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.outline)
                    PixelGlideScope("camera.quality") {
                        HStack(spacing: 8) {
                            ForEach(CameraQuality.allCases, id: \.self) { quality in
                                PixelFilterChip(quality.title, isSelected: env.camera.quality == quality) {
                                    env.camera.quality = quality
                                }
                            }
                        }
                    }
                }
                .disabled(locked)

                // Zoom Slider
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Text("Zoom")
                            .font(PixelTypography.labelMedium)
                            .foregroundStyle(palette.onSurface)
                        Spacer()
                        Text(String(format: "%.2fx", env.camera.zoom ?? 1.0))
                            .font(PixelTypography.numeric(13, weight: .semibold))
                            .foregroundStyle(palette.primary)
                        if env.camera.zoom != nil {
                            PixelPillButton("Reset", role: .surface, height: 26) {
                                env.camera.zoom = nil
                            }
                        }
                    }

                    PixelSlider(value: zoomSliderBinding, in: 1.0...5.0, step: 0.25, stopCount: 5)

                    HStack {
                        Text("1.0x")
                        Spacer()
                        Text("3.0x")
                        Spacer()
                        Text("5.0x")
                    }
                    .font(PixelTypography.numeric(11, weight: .regular))
                    .foregroundStyle(palette.onSurfaceVariant)
                }
                .padding(14)
                .background(palette.surfaceContainer, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
                .disabled(locked)

                // Torch Quick Tile: the running camera's light, else the phone's flashlight.
                PixelQuickTile(
                    title: "Torch (Flashlight)",
                    subtitle: env.torchStatus,
                    icon: env.isTorchOn ? "flashlight_on" : "flashlight_off",
                    isActive: env.isTorchOn
                ) {
                    env.toggleTorch()
                }
                .disabled(!env.canToggleTorch)
                .help(env.torchRoute == .flashlight
                      ? "Switch the phone's flashlight on or off"
                      : "Switch the camera light on or off")

                CameraRecordingPanel(recorder: env.cameraRecording, routeAllowsRecording: env.canRecordCamera,
                                     isTooOld: env.streamRoute.isScrcpy && !env.cameraRoute.isScrcpy)

                if !env.camera.statusLine.isEmpty {
                    Text(env.camera.statusLine)
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }

                if wireless {
                    Text("Lens, orientation, zoom, torch and snapshot controls are in the camera window.")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }

                PixelPillButton(
                    running
                        ? (env.cameraRecording.isActive ? "Stop Recording & Camera" : "Stop Camera Preview")
                        : (wireless ? "Start Wireless Camera" : "Start Camera Preview"),
                    icon: running ? "close" : "videocam",
                    role: running ? .destructive : .primary,
                    height: 44,
                    fillWidth: true
                ) {
                    scrcpyError = nil
                    env.toggleCamera()
                }
                .disabled(!running && !routeUsable)
            }
        }
    }

    // MARK: - Reusable Pieces

    private var scrcpyRoute: String {
        (env.streamRoute == .bridgeScrcpy ? PhoneStreamRoute.bridgeScrcpy : .usbScrcpy).subtitle(over: env.tunnel.routeShortName)
    }

    private func segmentedStrip<T: Hashable>(items: [(T, String)], selection: Binding<T>) -> some View {
        PixelSegmentedButtons(
            items.map { PixelSegment($0.0, $0.1) },
            selection: selection,
            trackColor: palette.surfaceContainer
        )
    }

    @ViewBuilder
    private func switchRow(_ title: String, subtitle: String, position: PixelSegmentPosition, isOn: Binding<Bool>) -> some View {
        PixelGroupRow(position: position, baseColor: palette.surfaceContainer, padding: EdgeInsets(top: 12, leading: 14, bottom: 12, trailing: 14)) {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(palette.onSurface)
                    Text(subtitle)
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer()
                PixelSwitch(isOn: isOn)
            }
        }
    }

    @ViewBuilder
    private func warningBanner(_ message: String) -> some View {
        HStack(spacing: 10) {
            PixelIcon("warning", size: 18, isFilled: true)
                .foregroundStyle(palette.onErrorContainer)
            Text(message)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onErrorContainer)
            Spacer()
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .pixelSurface(palette.errorContainer, in: RoundedRectangle(cornerRadius: 18, style: .continuous), tone: .error)
    }

    // MARK: - Bindings

    /// The preset whose values are in use; nil after one of them was changed by hand.
    private var presetBinding: Binding<ScrcpyQualityPreset?> {
        Binding(
            get: { env.scrcpy.screenOptions.matchingPreset },
            set: { preset in
                guard let preset else { return }
                env.scrcpy.selectedPreset = preset
                env.scrcpy.screenOptions = env.scrcpy.screenOptions.applying(preset)
            }
        )
    }

    private var bitRateMbpsBinding: Binding<Double> {
        Binding(
            get: { Double(env.scrcpy.screenOptions.bitRate ?? 8_000_000) / 1_000_000.0 },
            set: { mbps in
                env.scrcpy.screenOptions.bitRate = Int(round(mbps)) * 1_000_000
            }
        )
    }

    /// The launch option, and live on a running mirror (scrcpy's own display power, so the
    /// mirror keeps streaming and the phone stays unlocked).
    private var screenOffBinding: Binding<Bool> {
        Binding(
            // The real state while a mirror runs, whatever switched it.
            get: { env.scrcpy.isRunning(.screen) ? PhoneScreenPower.shared.isOff : env.scrcpy.screenOptions.screenOff },
            set: { off in
                env.scrcpy.screenOptions.screenOff = off
                _ = env.setMirrorPanel?(off)
            }
        )
    }

    private func screenToggle(_ keyPath: WritableKeyPath<ScrcpyScreenOptions, Bool>) -> Binding<Bool> {
        Binding(
            get: { env.scrcpy.screenOptions[keyPath: keyPath] },
            set: { env.scrcpy.screenOptions[keyPath: keyPath] = $0 }
        )
    }

    private var cameraFacingBinding: Binding<ScrcpyCameraFacing> {
        Binding(
            get: { env.camera.facing },
            set: { env.camera.setFacing($0) }
        )
    }

    private var currentOrientationTag: String {
        switch env.camera.orientationMode {
        case .auto: return "auto"
        case .manual(let deg): return deg
        }
    }

    private var currentAspectTag: String {
        switch env.camera.aspectRatio {
        case .none: return "default"
        case .some(.sensor): return "sensor"
        case .some(.ratio(let w, let h)): return "\(w):\(h)"
        }
    }

    private var zoomSliderBinding: Binding<Double> {
        Binding(
            get: { env.camera.zoom ?? 1.0 },
            set: { value in
                env.camera.zoom = value <= 1.0 ? nil : value
            }
        )
    }

    private var routeUsable: Bool {
        if case .unavailable = env.streamRoute { return false }
        return true
    }

    private var wirelessMirrorNote: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Android asks for permission on the phone every time mirroring starts.")
            Text(env.wireless.isActive(.mirror) && !env.wireless.inputAvailable
                 ? "View-only: turn on Conduit Input in the phone's Accessibility settings to tap and swipe from the Mac."
                 : "Click to tap, hold for long press, drag or scroll to swipe, right-click for Back.")
            if let line = env.wireless.statusLine {
                Text(line).foregroundStyle(palette.primary)
            }
        }
        .font(PixelTypography.bodyMedium)
        .foregroundStyle(palette.onSurfaceVariant)
    }

    /// The no-adb mirror, offered by hand on any Wi-Fi route until it measures up to scrcpy:
    /// after a phone restart it is the only mirror, and with scrcpy armed it is the comparison.
    private var noAdbMirrorRow: some View {
        HStack(spacing: 10) {
            PixelPillButton("Try the no-adb mirror (beta)", icon: "screen_share", role: .tonal, height: 36) {
                env.wireless.startMirror()
            }
            Text("Live touch, scrolling and typing from this Mac's keyboard. Needs Conduit Input on the phone for control.")
                .font(PixelTypography.labelMedium)
                .foregroundStyle(palette.onSurfaceVariant)
        }
    }

    private func routeBanner(_ text: String) -> some View {
        HStack(spacing: 10) {
            PixelIcon("lock", size: 18, isFilled: true)
                .foregroundStyle(palette.onPrimaryContainer)
            Text(text)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onPrimaryContainer)
            Spacer(minLength: 0)
        }
        .padding(14)
        .pixelSurface(palette.primaryContainer, in: RoundedRectangle(cornerRadius: 20, style: .continuous), tone: .primary)
    }
}

private struct FlowChipWrap<Item: Identifiable, Content: View>: View {
    let items: [Item]
    let content: (Item) -> Content

    var body: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 168), spacing: 8)], alignment: .leading, spacing: 8) {
            ForEach(items) { item in
                content(item)
            }
        }
    }
}

private struct MirrorWidthKey: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        let next = nextValue()
        if next > 0 { value = next }
    }
}
