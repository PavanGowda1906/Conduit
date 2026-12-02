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

                if !env.scrcpy.isAvailable {
                    warningBanner(ScrcpySessionManager.LaunchError.scrcpyNotFound.errorDescription ?? "scrcpy not found")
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
            .padding(.bottom, 28)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onPreferenceChange(MirrorWidthKey.self) { w in
            if w > 0 { containerWidth = w }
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
                Text("scrcpy display streaming, PC Mode virtual desktop & upright phone webcam")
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
        let running = env.scrcpy.isRunning(.screen)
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
                        Text("Pinned \(env.scrcpy.screenOptions.renderDriver.rawValue.capitalized) renderer across preset changes")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.onSurfaceVariant)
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
                    Text("STREAMING PRESET")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.outline)

                    segmentedStrip(items: [
                        (.balanced, "Balanced"),
                        (.sharp, "Sharp"),
                        (.lowLatency, "Low Latency"),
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
                    }
                    PixelSlider(value: bitRateMbpsBinding, in: 4...24, step: 4, stopCount: 6)
                    HStack {
                        Text("4 Mbps")
                        Spacer()
                        Text("16 Mbps")
                        Spacer()
                        Text("24 Mbps")
                    }
                    .font(PixelTypography.numeric(11, weight: .regular))
                    .foregroundStyle(palette.onSurfaceVariant)
                }
                .padding(14)
                .background(palette.surfaceContainer, in: RoundedRectangle(cornerRadius: 18, style: .continuous))

                // Max Size, FPS, Codec & Rotation Lock Chips
                VStack(alignment: .leading, spacing: 10) {
                    Text("MAX SIZE")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.outline)
                    ScrollView(.horizontal, showsIndicators: false) {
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

                    Text("MAX FPS & CODEC")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.outline)
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 8) {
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

                            PixelFilterChip("H.264", isSelected: env.scrcpy.screenOptions.codec == .h264) {
                                env.scrcpy.screenOptions.codec = .h264
                            }
                            PixelFilterChip("H.265", isSelected: env.scrcpy.screenOptions.codec == .h265) {
                                env.scrcpy.screenOptions.codec = .h265
                            }
                        }
                    }

                    Text("ROTATION LOCK")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.outline)
                    ScrollView(.horizontal, showsIndicators: false) {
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

                // Segmented Feature Switches
                PixelSegmentedGroup {
                    switchRow("Audio Passthrough", subtitle: "Stream phone audio to Mac", position: .first, isOn: screenToggle(\.audioEnabled))
                    switchRow("Stay Awake", subtitle: "Keep device awake while plugged in", position: .middle, isOn: screenToggle(\.stayAwake))
                    switchRow("Turn Screen Off", subtitle: "Conserve battery on phone display", position: .middle, isOn: screenToggle(\.screenOff))
                    switchRow("Always on Top", subtitle: "Float mirror window above other apps", position: .middle, isOn: screenToggle(\.alwaysOnTop))
                    switchRow("Borderless Window", subtitle: "Hide window title bar chrome", position: .middle, isOn: screenToggle(\.borderless))
                    switchRow("Flex Display", subtitle: "Resizable virtual display mirror", position: .last, isOn: screenToggle(\.flexDisplay))
                }

                PixelPillButton(
                    running ? "Stop Mirror" : "Start Mirror",
                    icon: running ? "close" : "play_arrow",
                    role: running ? .destructive : .primary,
                    height: 44,
                    fillWidth: true
                ) {
                    toggleSession(.screen, ScrcpyConfig(mode: .screen(env.scrcpy.screenOptions), windowTitle: "Conduit — Phone"))
                }
                .disabled(!env.scrcpy.isAvailable)
            }
        }
    }

    // MARK: - PC Mode Card

    @ViewBuilder
    private var pcModeCard: some View {
        let running = env.scrcpy.isRunning(.desktop)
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
                        Text("Launch an independent desktop-sized virtual display")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.onSurfaceVariant)
                    }
                    Spacer()
                }

                VStack(alignment: .leading, spacing: 8) {
                    Text("DISPLAY RESOLUTION")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.outline)

                    FlowChipWrap(items: desktopPresets) { preset in
                        PixelFilterChip(preset.label, isSelected: desktopPresetID == preset.id) {
                            env.scrcpy.desktopOptions.width = preset.width
                            env.scrcpy.desktopOptions.height = preset.height
                            env.scrcpy.desktopOptions.dpi = preset.dpi
                        }
                    }
                }

                PixelSegmentedGroup {
                    switchRow("PC Mode Audio", subtitle: "Forward audio from virtual display", position: .single, isOn: Binding(
                        get: { env.scrcpy.desktopOptions.audioEnabled },
                        set: { env.scrcpy.desktopOptions.audioEnabled = $0 }
                    ))
                }

                PixelPillButton(
                    running ? "Stop PC Mode" : "Start PC Mode",
                    icon: running ? "close" : "open_in_new",
                    role: running ? .destructive : .primary,
                    height: 44,
                    fillWidth: true
                ) {
                    toggleSession(.desktop, ScrcpyConfig(mode: .desktop(env.scrcpy.desktopOptions), windowTitle: "Conduit — PC Mode"))
                }
                .disabled(!env.scrcpy.isAvailable)
            }
        }
    }

    // MARK: - Phone Camera Card

    @ViewBuilder
    private var phoneCameraCard: some View {
        let running = env.camera.isRunning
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
                        Text("Upright camera preview with auto gravity tracking")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.onSurfaceVariant)
                    }

                    Spacer()

                    if running {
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

                // Orientation Chips (Auto + 0°/90°/180°/270°)
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Text("ORIENTATION")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.outline)
                        Spacer()
                        if env.camera.orientationMode == .auto {
                            Text("Physical: \(env.camera.physicalDeg)°")
                                .font(PixelTypography.numeric(11, weight: .semibold))
                                .foregroundStyle(palette.primary)
                        }
                    }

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

                    Text("Auto tracks phone rotation; pick a fixed angle to lock.")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.onSurfaceVariant)
                }

                // Aspect Ratio Chips
                VStack(alignment: .leading, spacing: 8) {
                    Text("ASPECT RATIO")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.outline)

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

                // Torch Quick Tile (disabled on front lens)
                PixelQuickTile(
                    title: "Torch (Flashlight)",
                    subtitle: env.camera.facing == .front
                        ? "Available on back camera only"
                        : (env.camera.torch ? "LED flashlight active" : "Tap to toggle flash"),
                    icon: env.camera.torch && env.camera.facing == .back ? "flashlight_on" : "flashlight_off",
                    isActive: env.camera.torch && env.camera.facing == .back
                ) {
                    env.camera.torch.toggle()
                }
                .disabled(env.camera.facing == .front)
                .help(env.camera.facing == .front ? "Torch is only available on the back camera" : "Toggle camera flash")

                if !env.camera.statusLine.isEmpty {
                    Text(env.camera.statusLine)
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }

                PixelPillButton(
                    running ? "Stop Camera Preview" : "Start Camera Preview",
                    icon: running ? "close" : "videocam",
                    role: running ? .destructive : .primary,
                    height: 44,
                    fillWidth: true
                ) {
                    scrcpyError = nil
                    env.camera.toggle()
                }
                .disabled(!env.scrcpy.isAvailable)
            }
        }
    }

    // MARK: - Reusable Pieces

    @ViewBuilder
    private func segmentedStrip<T: Hashable>(items: [(T, String)], selection: Binding<T>) -> some View {
        HStack(spacing: 4) {
            ForEach(items, id: \.0) { value, title in
                let active = selection.wrappedValue == value
                Button {
                    withAnimation(PixelMotion.effects) {
                        selection.wrappedValue = value
                    }
                } label: {
                    Text(title)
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
        .background(palette.surfaceContainer, in: Capsule())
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
        .background(palette.errorContainer, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
    }

    // MARK: - Bindings

    private var presetBinding: Binding<ScrcpyQualityPreset> {
        Binding(
            get: { env.scrcpy.selectedPreset ?? .balanced },
            set: { preset in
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

    private func screenToggle(_ keyPath: WritableKeyPath<ScrcpyScreenOptions, Bool>) -> Binding<Bool> {
        Binding(
            get: { env.scrcpy.screenOptions[keyPath: keyPath] },
            set: { env.scrcpy.screenOptions[keyPath: keyPath] = $0 }
        )
    }

    private var desktopPresetID: String {
        let d = env.scrcpy.desktopOptions
        return desktopPresets.first(where: { $0.width == d.width && $0.height == d.height && $0.dpi == d.dpi })?.id ?? "1080p160"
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

    private func toggleSession(_ key: ScrcpySessionKey, _ config: ScrcpyConfig) {
        scrcpyError = nil
        if env.scrcpy.isRunning(key) {
            env.scrcpy.stop(key)
        } else {
            Task {
                do {
                    try await env.scrcpy.start(key, config: config)
                } catch {
                    scrcpyError = error.localizedDescription
                }
            }
        }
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
