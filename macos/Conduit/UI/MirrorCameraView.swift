import ConduitHelpers
import ConduitScrcpy
import SwiftUI

/// The Mirror page: the phone's screen, PC Mode and the phone's camera, each with Start or Stop and its Options closed.
struct MirrorCameraView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette

    @State private var scrcpyError: String?
    @State private var containerWidth: CGFloat = 960

    /// The cards whose Options are open; remembered in the defaults.
    @State private var open = Set(MirrorCard.allCases.filter { UserDefaults.standard.bool(forKey: $0.optionsKey.rawValue) })

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                headerBar
                notices

                screenCard
                pcModeCard
                cameraCard
            }
            // Behind the content, not a row in it: a zero-height row would double the spacing.
            .background {
                GeometryReader { proxy in
                    Color.clear.preference(key: MirrorWidthKey.self, value: proxy.size.width)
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
                toggleScreen()
            }
        }
    }

    private var headerBar: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Mirror")
                .font(PixelTypography.headlineMedium)
                .foregroundStyle(palette.onSurface)
                .accessibilityAddTraits(.isHeader)
            Text("Your phone's screen, its apps and its camera on this Mac")
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurfaceVariant)
        }
    }

    // MARK: - What is in the way

    @ViewBuilder
    private var notices: some View {
        if !env.scrcpy.isAvailable, env.streamRoute != .wirelessH264 {
            notice(ScrcpySessionManager.LaunchError.scrcpyNotFound.errorDescription ?? "scrcpy not found", isError: true) {
                PixelPillButton("How to fix", role: .surface, height: 32) { env.commands.showSettings(.tools) }
            }
            // It needs neither scrcpy nor adb.
            if env.tunnel.state == .active, env.tunnel.isWifiRoute { simpleMirror }
        } else if env.tunnel.state != .active, !routeUsable {
            let step = HomeStep(env)
            notice(step == .pair ? "No phone yet." : env.tunnel.lastError ?? "Your phone isn't connected.") {
                if let title = step.leadsOn {
                    PixelPillButton(title, role: .primary, height: 32) { step.leadOn(env) }
                }
            }
        } else if case .unavailable(let why) = env.streamRoute {
            notice(why + ".") {
                PixelPillButton("How to fix", role: .surface, height: 32) { env.commands.showSettings(.wirelessMirroring) }
            }
            if env.tunnel.isWifiRoute { simpleMirror }
        }
        if let error = scrcpyError ?? env.scrcpy.lastError {
            notice(error, isError: true) {}
        }
    }

    private func notice(_ text: String, isError: Bool = false, @ViewBuilder button: () -> some View) -> some View {
        HStack(spacing: 10) {
            PixelIcon(isError ? "warning" : "info", size: 18, isFilled: isError)
                .foregroundStyle(isError ? palette.onErrorContainer : palette.accent)
            Text(text)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(isError ? palette.onErrorContainer : palette.onSurface)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            button()
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .pixelSurface(isError ? palette.errorContainer : palette.surfaceContainerHigh,
                      in: RoundedRectangle(cornerRadius: 24, style: .continuous), tone: isError ? .error : .neutral)
    }

    /// The mirror without adb: the only one after a phone restart, and still behind scrcpy otherwise.
    private var simpleMirror: some View {
        HStack(spacing: 12) {
            PixelPillButton("Open the simple view (beta)", icon: "smartphone", role: .tonal, height: 36) {
                env.wireless.startMirror()
            }
            Text("Comes from the phone app, which asks on the phone each time. To click and type in it, allow Control from the computer there, in Conduit › Setup.")
                .font(PixelTypography.labelMedium)
                .foregroundStyle(palette.onSurfaceVariant)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    // MARK: - Phone screen

    private var screenCard: some View {
        let running = env.isMirroring || env.isMirrorOpening
        let wireless = env.streamRoute == .wirelessH264 || env.wireless.isActive(.mirror)
        return card(.screen, state: running ? (env.isMirrorOpening ? .opening : .on) : .off,
                    canPress: running || routeUsable, press: toggleScreen) {
            if running, !wireless { StreamNumbersLine(meter: env.streamMeter, key: .screen) }
            if wireless { wirelessMirrorNote }
            if !open.contains(.screen), env.screenRecording.isActive || env.screenRecording.lastError != nil { screenRecording }
        } options: {
            columns {
                screenPicture
            } _: {
                if !wireless { screenSwitches }
                screenRecording
                if env.tunnel.state == .active, env.tunnel.isWifiRoute, routeUsable { simpleMirror }
            }
        }
    }

    private func toggleScreen() {
        scrcpyError = nil
        env.toggleMirror(ScrcpyConfig(mode: .screen(env.scrcpy.screenOptions), windowTitle: "Conduit — Phone"))
    }

    private var screenRecording: some View {
        ScreenRecordingPanel(recorder: env.screenRecording, refusal: env.screenRecording.refusal,
                             place: "in “\(env.screenRecording.folder.lastPathComponent)” as \(env.screenRecording.format.title)")
    }

    @ViewBuilder
    private var screenPicture: some View {
        choice("Picture quality", value: presetBinding.wrappedValue == nil ? "Your own values" : nil) {
            segmentedStrip(items: [
                (ScrcpyQualityPreset?.some(.balanced), "Balanced"),
                (.some(.sharp), "Sharp"),
                (.some(.lowLatency), "Least delay"),
            ], selection: presetBinding)
        }

        VStack(alignment: .leading, spacing: 8) {
            let mbps = Int(Double(env.scrcpy.screenOptions.bitRate ?? 8_000_000) / 1_000_000.0)
            HStack {
                Text("Bit rate (Mbit/s)")
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.onSurface)
                Spacer()
                Text("\(mbps)")
                    .font(PixelTypography.numeric(13, weight: .semibold))
                    .foregroundStyle(palette.primary)
                    .pixelNumericTransition(value: mbps)
            }
            PixelSlider("Bit rate", value: bitRateMbpsBinding, in: 4...24, step: 4, stopCount: 6, spoken: "\(mbps) megabits per second")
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
        .background(palette.surfaceContainerLow, in: RoundedRectangle(cornerRadius: 18, style: .continuous))

        chips("Largest size", "mirror.maxSize", [(Int?.none, "Full"), (1920, "1920 px"), (1280, "1280 px"), (1024, "1024 px"), (800, "800 px")],
              selected: env.scrcpy.screenOptions.maxSize) { env.scrcpy.screenOptions.maxSize = $0 }
        chips("Pictures per second", "mirror.fps", [(Int?.none, "Auto"), (30, "30"), (60, "60"), (90, "90"), (120, "120")],
              selected: env.scrcpy.screenOptions.maxFPS) { env.scrcpy.screenOptions.maxFPS = $0 }
        chips("Video format", "mirror.codec", [(.h264, "H.264"), (.h265, "H.265")],
              selected: env.scrcpy.screenOptions.codec) { env.scrcpy.screenOptions.codec = $0 }
        chips("Rotation", "mirror.rotation", [
            (ScrcpyRotationLock.unlocked, "With the phone"), (.initial, "As it starts"), (.locked(degrees: 0), "0°"),
            (.locked(degrees: 90), "90°"), (.locked(degrees: 180), "180°"), (.locked(degrees: 270), "270°"),
        ], selected: env.scrcpy.screenOptions.rotationLock) { env.scrcpy.screenOptions.rotationLock = $0 }
    }

    private var screenSwitches: some View {
        PixelSegmentedGroup {
            switchRow("Phone sound here", subtitle: "What the phone plays comes out of this Mac", position: .first, isOn: screenToggle(\.audioEnabled))
            switchRow("Stay awake", subtitle: "The phone doesn't sleep while it is plugged in", position: .middle, isOn: screenToggle(\.stayAwake))
            switchRow("Turn the phone's screen off", subtitle: "The phone stays dark while you use it here, and unlocked. Counts at once when its screen is open here", position: .middle, isOn: screenOffBinding)
            switchRow("Always on top", subtitle: "The window stays above those of other apps", position: .middle, isOn: screenToggle(\.alwaysOnTop))
            switchRow("No title bar", subtitle: "Only the picture, without a window around it", position: .middle, isOn: screenToggle(\.borderless))
            GameModeRow(gameMode: env.gameMode, options: env.scrcpy.screenOptions)
                .disabled(env.screenRecording.isActive)
            switchRow("Flex Display", subtitle: "A second screen for the phone, in whatever shape you give the window", position: .last, isOn: screenToggle(\.flexDisplay))
        }
    }

    // MARK: - PC Mode

    private var pcModeCard: some View {
        let pc = env.pcMode
        let state: MirrorCard.State
        switch pc.phase {
        case .idle: state = .off
        case .preparing, .launching: state = .opening
        case .running: state = .on
        case .stopping: state = .closing
        }
        return card(.pcMode, state: state, line: pc.statusLine, canPress: state != .closing && (state != .off || env.streamRoute.isScrcpy),
                    press: { env.pcMode.toggle() }) {
            if pc.display != nil { StreamNumbersLine(meter: env.streamMeter, key: .desktop) }

            if let error = pc.lastError {
                Text(error)
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onErrorContainer)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(palette.errorContainer, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            }

            if pc.pendingRestore != nil, !pc.isActive {
                // R-31: the phone kept PC Mode's settings; put them back on request.
                PixelPillButton("Put the phone's settings back", icon: "restart_alt", role: .surface, height: 36) {
                    env.pcMode.restoreNow()
                }
                .help("Turns the phone's screen back on and puts back the window settings PC Mode changed")
            }

            if !pc.windows.isEmpty {
                ChipFlow {
                    ForEach(pc.windows, id: \.taskId) { pcWindowChip($0.package) }
                }
            }
        } options: {
            columns {
                chips("Size", "mirror.desktop", desktopSizes, selected: pc.settings.resolution) { env.pcMode.settings.resolution = $0 }
                if pc.settings.resolution == .matchScreen {
                    chips("Text and window size", "mirror.desktopDensity", [(DesktopDensity.compact, "Small"), (.standard, "Normal"), (.large, "Large")],
                          selected: pc.settings.density) { env.pcMode.settings.density = $0 }
                }
            } _: {
                chips("Window", "mirror.desktopStyle", [(DesktopWindowStyle.fullScreen, "Full screen"), (.windowed, "In a window")],
                      selected: pc.settings.style) { env.pcMode.settings.style = $0 }
                if NSScreen.screens.count > 1 {
                    chips("Screen", "mirror.desktopScreen", screenChoices, selected: pc.settings.screenID) { env.pcMode.settings.screenID = $0 }
                }
                PixelSegmentedGroup {
                    switchRow("Phone sound here", subtitle: "What PC Mode plays comes out of this Mac", position: .single, isOn: Binding(
                        get: { env.pcMode.settings.audioEnabled },
                        set: { env.pcMode.settings.audioEnabled = $0 }
                    ))
                }
                if pc.isActive { caption("Changes count from the next start of PC Mode.") }
            }
        }
    }

    private var desktopSizes: [(PcModeSettings.Resolution, String)] {
        [(.matchScreen, "Like this screen"),
         (.fixed(width: 1280, height: 720, dpi: 160), "1280 × 720"),
         (.fixed(width: 1920, height: 1080, dpi: 160), "1920 × 1080"),
         (.fixed(width: 1920, height: 1080, dpi: 240), "1920 × 1080, large text"),
         (.fixed(width: 2560, height: 1440, dpi: 200), "2560 × 1440"),
         (.fixed(width: 2560, height: 1440, dpi: 280), "2560 × 1440, large text")]
    }

    private var screenChoices: [(UInt32?, String)] {
        [(nil, "Main screen")] + NSScreen.screens.compactMap { screen in
            PcModeController.screenID(of: screen).map { ($0, screen.localizedName) }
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
        .background(palette.surfaceContainerLow, in: Capsule())
    }

    // MARK: - Phone camera

    private var cameraCard: some View {
        let running = env.isCameraRunning
        let wireless = env.cameraRoute == .wirelessH264 || env.wireless.isActive(.camera)
        return card(.camera, state: running ? (env.isCameraOpening ? .opening : .on) : .off,
                    line: env.cameraRecording.isRecording ? "On, recording" : nil,
                    canPress: running || routeUsable, press: {
            scrcpyError = nil
            env.toggleCamera()
        }) {
            if !env.camera.statusLine.isEmpty { caption(env.camera.statusLine) }
            if !open.contains(.camera), env.cameraRecording.isActive || env.cameraRecording.lastError != nil { cameraRecording }
        } options: {
            columns {
                if wireless {
                    caption("Lens, turning, zoom, light and photos are in the camera's own window.")
                } else {
                    // Changing these starts scrcpy again, which would end the file.
                    let locked = env.cameraRecording.isActive || env.camera.isRecordingLocked
                    cameraPicture
                        .disabled(locked)
                        .opacity(locked ? 0.45 : 1)
                }
            } _: {
                // The running camera's light, else the phone's flashlight.
                PixelQuickTile(title: "Flashlight", subtitle: env.torchStatus, icon: env.isTorchOn ? "flashlight_on" : "flashlight_off",
                               isActive: env.isTorchOn) {
                    env.toggleTorch()
                }
                .disabled(!env.canToggleTorch)
                .help(env.torchRoute == .flashlight
                      ? "Switch the phone's flashlight on or off"
                      : "Switch the camera light on or off")

                cameraRecording
            }
        }
    }

    private var cameraRecording: some View {
        CameraRecordingPanel(recorder: env.cameraRecording, routeAllowsRecording: env.canRecordCamera,
                             isTooOld: env.streamRoute.isScrcpy && !env.cameraRoute.isScrcpy)
    }

    private var cameraPicture: some View {
        VStack(alignment: .leading, spacing: 18) {
            choice("Lens") {
                segmentedStrip(items: [(ScrcpyCameraFacing.back, "Back"), (.front, "Front")], selection: cameraFacingBinding)
            }
            chips("Picture quality", "camera.quality", CameraQuality.allCases.map { ($0, $0.title) },
                  selected: env.camera.quality) { env.camera.quality = $0 }
            VStack(alignment: .leading, spacing: 8) {
                chips("Turned", "camera.orientation", [("auto", "Auto"), ("0", "0°"), ("90", "90°"), ("180", "180°"), ("270", "270°")],
                      selected: currentOrientationTag) { env.camera.setOrientationMode($0 == "auto" ? .auto : .manual($0)) }
                caption("Auto turns the picture with the phone.")
            }
            chips("Shape", "camera.aspect", [("default", "Default"), ("sensor", "Whole sensor"), ("4:3", "4:3"), ("16:9", "16:9")],
                  selected: currentAspectTag) { choice in
                switch choice {
                case "sensor": env.camera.aspectRatio = .sensor
                case "4:3": env.camera.aspectRatio = .fourByThree
                case "16:9": env.camera.aspectRatio = .sixteenByNine
                default: env.camera.aspectRatio = nil
                }
            }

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
                        PixelPillButton("Reset", role: .surface, height: 28) {
                            env.camera.zoom = nil
                        }
                    }
                }

                PixelSlider("Zoom", value: zoomSliderBinding, in: 1.0...5.0, step: 0.25, stopCount: 5)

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
            .background(palette.surfaceContainerLow, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        }
    }

    // MARK: - Reusable Pieces

    /// One card: what it is, Start or Stop, and the rest under Options.
    private func card(_ card: MirrorCard, state: MirrorCard.State, line: String? = nil, canPress: Bool, press: @escaping () -> Void,
                      @ViewBuilder always: () -> some View, @ViewBuilder options: @escaping () -> some View) -> some View {
        let isOff = state == .off
        return PixelCard(radius: 24, padding: 20, surfaceColor: palette.surfaceContainerHigh) {
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 14) {
                    PixelIcon(card.icon, size: 22, isFilled: !isOff)
                        .foregroundStyle(isOff ? palette.primary : palette.strong.text)
                        .frame(width: 44, height: 44)
                        .background(isOff ? palette.surfaceContainerLow : palette.strong.color, in: Circle())

                    VStack(alignment: .leading, spacing: 2) {
                        Text(card.title)
                            .font(PixelTypography.titleLarge)
                            .foregroundStyle(palette.onSurface)
                            .accessibilityAddTraits(.isHeader)
                        Text(line ?? card.line(state))
                            .font(PixelTypography.bodyMedium)
                            .foregroundStyle(palette.onSurfaceVariant)
                    }
                    .help(routeUsable ? env.tunnel.isWifiRoute ? "Over \(env.tunnel.routeShortName)" : "Over the cable" : "")

                    Spacer(minLength: 12)

                    PixelPillButton(isOff ? "Start" : "Stop", icon: isOff ? "play_arrow" : "stop_circle", role: isOff ? .primary : .surface, height: 40, action: press)
                        .disabled(!canPress)
                        .accessibilityLabel("\(isOff ? "Start" : "Stop") \(card.title)")
                }
                always()
                OpensBelow(title: "Options", detail: card.holds, isOpen: Binding(
                    get: { open.contains(card) },
                    set: { isOpen in
                        UserDefaults.standard.set(isOpen, forKey: card.optionsKey.rawValue)
                        if isOpen { open.insert(card) } else { open.remove(card) }
                    }
                ), content: options)
            }
        }
        .animation(PixelMotion.defaultEffects, value: state)
    }

    /// Side by side in a wide window.
    @ViewBuilder
    private func columns(@ViewBuilder _ first: () -> some View, @ViewBuilder _ second: () -> some View) -> some View {
        let first = VStack(alignment: .leading, spacing: 18, content: first).frame(maxWidth: .infinity, alignment: .leading)
        let second = VStack(alignment: .leading, spacing: 18, content: second).frame(maxWidth: .infinity, alignment: .leading)
        if containerWidth >= 860 {
            HStack(alignment: .top, spacing: 28) { first; second }
        } else {
            VStack(spacing: 18) { first; second }
        }
    }

    private func choice(_ title: String, value: String? = nil, @ViewBuilder content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(title)
                Spacer()
                if let value { Text(value) }
            }
            .font(PixelTypography.labelMedium)
            .foregroundStyle(palette.onSurfaceVariant)
            content()
        }
    }

    /// `glide`: names the group its highlight glides in.
    private func chips<Value: Equatable>(_ title: String, _ glide: String, _ values: [(Value, String)], selected: Value,
                                        pick: @escaping (Value) -> Void) -> some View {
        choice(title) {
            PixelGlideScope(glide) {
                ChipFlow {
                    ForEach(values, id: \.1) { value, name in
                        PixelFilterChip(name, isSelected: value == selected) { pick(value) }
                    }
                }
            }
        }
    }

    private func caption(_ text: String) -> some View {
        Text(text)
            .font(PixelTypography.labelMedium)
            .foregroundStyle(palette.onSurfaceVariant)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func segmentedStrip<T: Hashable>(items: [(T, String)], selection: Binding<T>) -> some View {
        PixelSegmentedButtons(
            items.map { PixelSegment($0.0, $0.1) },
            selection: selection,
            trackColor: palette.surfaceContainerLow
        )
    }

    @ViewBuilder
    private func switchRow(_ title: String, subtitle: String, position: PixelSegmentPosition, isOn: Binding<Bool>) -> some View {
        PixelGroupRow(position: position, baseColor: palette.surfaceContainerLow, padding: EdgeInsets(top: 12, leading: 14, bottom: 12, trailing: 14)) {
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
                PixelSwitch(title, isOn: isOn)
            }
        }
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
                 ? "You can only watch. To tap and swipe from the Mac, open Conduit › Setup on the phone and allow Control from the computer."
                 : "Click to tap, hold for long press, drag or scroll to swipe, right-click for Back.")
            if let line = env.wireless.statusLine {
                Text(line).foregroundStyle(palette.primary)
            }
        }
        .font(PixelTypography.bodyMedium)
        .foregroundStyle(palette.onSurfaceVariant)
    }
}

/// As many beside each other as fit.
private struct ChipFlow: Layout {
    private static let gap: CGFloat = 8

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let frames = frames(subviews, width: proposal.width ?? .infinity)
        return CGSize(width: frames.map(\.maxX).max() ?? 0, height: frames.map(\.maxY).max() ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (view, frame) in zip(subviews, frames(subviews, width: bounds.width)) {
            view.place(at: CGPoint(x: bounds.minX + frame.minX, y: bounds.minY + frame.minY), proposal: ProposedViewSize(frame.size))
        }
    }

    private func frames(_ views: Subviews, width: CGFloat) -> [CGRect] {
        var next = CGPoint.zero, height: CGFloat = 0
        return views.map { view in
            let size = view.sizeThatFits(.unspecified)
            if next.x > 0, next.x + size.width > width { next = CGPoint(x: 0, y: next.y + height + Self.gap); height = 0 }
            defer { next.x += size.width + Self.gap }
            height = max(height, size.height)
            return CGRect(origin: next, size: size)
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
