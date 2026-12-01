import ConduitScrcpy
import SwiftUI

/// Screen Mirror, PC Mode, and upright Phone Camera controls matching `Conduit — Mirror & Camera`,
/// powered by `ScrcpySessionManager` and `CameraController`. Preserves pinned `metal` renderer
/// across preset changes and live physical angle orientation tracking.
struct MirrorCameraView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.conduitPalette) private var palette

    @State private var scrcpyError: String?

    private struct DesktopPreset: Identifiable, Hashable {
        let id: String
        let label: String
        let width: Int
        let height: Int
        let dpi: Int
    }

    private let desktopPresets: [DesktopPreset] = [
        DesktopPreset(id: "1080p160", label: "1920 × 1080 (160 dpi)", width: 1920, height: 1080, dpi: 160),
        DesktopPreset(id: "1080p240", label: "1920 × 1080 (240 dpi)", width: 1920, height: 1080, dpi: 240),
        DesktopPreset(id: "1440p280", label: "2560 × 1440 (280 dpi)", width: 2560, height: 1440, dpi: 280),
        DesktopPreset(id: "1440p200", label: "2560 × 1440 (200 dpi)", width: 2560, height: 1440, dpi: 200),
        DesktopPreset(id: "720p160", label: "1280 × 720 (160 dpi)", width: 1280, height: 720, dpi: 160),
    ]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: ConduitTheme.spaceLg) {
                sessionSummaryStrip

                if !env.scrcpy.isAvailable {
                    ConduitBanner(
                        message: ScrcpySessionManager.LaunchError.scrcpyNotFound.errorDescription ?? "scrcpy not found",
                        tone: .warning
                    )
                }
                if let error = scrcpyError ?? env.scrcpy.lastError {
                    ConduitBanner(message: error, tone: .error, actionTitle: scrcpyError != nil ? "Dismiss" : nil) {
                        scrcpyError = nil
                    }
                }

                screenMirrorSection

                LazyVGrid(
                    columns: [GridItem(.adaptive(minimum: 380), spacing: ConduitTheme.spaceMd)],
                    alignment: .leading,
                    spacing: ConduitTheme.spaceMd
                ) {
                    pcModeSection
                    phoneCameraSection
                }
            }
            .padding(ConduitTheme.spaceXl)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    // MARK: - Session Summary Strip

    @ViewBuilder
    private var sessionSummaryStrip: some View {
        ConduitCard(padding: 12) {
            HStack(spacing: 10) {
                StatusPill(
                    text: "Renderer: \(env.scrcpy.screenOptions.renderDriver.rawValue.capitalized) (Pinned)",
                    icon: "cpu",
                    tint: palette.accent
                )
                StatusPill(
                    text: env.scrcpy.isRunning(.screen) ? "Mirror Live" : "Mirror Standby",
                    dotColor: env.scrcpy.isRunning(.screen) ? palette.accent : palette.textTertiary,
                    tint: env.scrcpy.isRunning(.screen) ? palette.accent : palette.textSecondary
                )
                StatusPill(
                    text: env.scrcpy.isRunning(.desktop) ? "PC Mode Live" : "PC Mode Standby",
                    dotColor: env.scrcpy.isRunning(.desktop) ? palette.accent : palette.textTertiary,
                    tint: env.scrcpy.isRunning(.desktop) ? palette.accent : palette.textSecondary
                )
                StatusPill(
                    text: env.camera.isRunning ? "Camera Active" : "Camera Standby",
                    dotColor: env.camera.isRunning ? palette.accent : palette.textTertiary,
                    tint: env.camera.isRunning ? palette.accent : palette.textSecondary
                )
                Spacer()
            }
        }
    }

    // MARK: - Screen Mirror

    @ViewBuilder
    private var screenMirrorSection: some View {
        let running = env.scrcpy.isRunning(.screen)
        ConduitCard(borderColor: running ? palette.accent.opacity(0.55) : nil) {
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 12) {
                    Label("Screen Mirror", systemImage: "rectangle.on.rectangle")
                        .font(ConduitTheme.headlineSm)
                        .foregroundStyle(palette.textPrimary)

                    Picker("Preset", selection: presetBinding) {
                        Text("Balanced").tag(ScrcpyQualityPreset.balanced)
                        Text("Sharp").tag(ScrcpyQualityPreset.sharp)
                        Text("Low Latency").tag(ScrcpyQualityPreset.lowLatency)
                    }
                    .labelsHidden()
                    .pickerStyle(.segmented)
                    .frame(maxWidth: 320)

                    Spacer()

                    Button {
                        toggleSession(.screen, ScrcpyConfig(mode: .screen(env.scrcpy.screenOptions), windowTitle: "Conduit — Phone"))
                    } label: {
                        Label(running ? "Stop Mirror" : "Start Mirror", systemImage: running ? "stop.fill" : "play.fill")
                    }
                    .buttonStyle(ConduitButtonStyle(variant: running ? .destructive : .primary))
                    .disabled(!env.scrcpy.isAvailable)
                }

                ConduitInsetWell(padding: 12) {
                    Grid(alignment: .leading, horizontalSpacing: 20, verticalSpacing: 12) {
                        GridRow {
                            Text("Max Size")
                                .font(ConduitTheme.bodySubtext)
                                .foregroundStyle(palette.textSecondary)
                                .frame(width: 68, alignment: .leading)
                            Picker("", selection: maxSizeBinding) {
                                Text("Native").tag(Int?.none)
                                Text("1920 px").tag(Int?.some(1920))
                                Text("1280 px").tag(Int?.some(1280))
                                Text("1024 px").tag(Int?.some(1024))
                                Text("800 px").tag(Int?.some(800))
                            }
                            .labelsHidden()
                            .frame(width: 150)

                            Text("Max FPS")
                                .font(ConduitTheme.bodySubtext)
                                .foregroundStyle(palette.textSecondary)
                                .frame(width: 64, alignment: .leading)
                            Picker("", selection: maxFPSBinding) {
                                Text("Default").tag(Int?.none)
                                Text("30 fps").tag(Int?.some(30))
                                Text("60 fps").tag(Int?.some(60))
                                Text("90 fps").tag(Int?.some(90))
                                Text("120 fps").tag(Int?.some(120))
                            }
                            .labelsHidden()
                            .frame(width: 150)
                        }

                        GridRow {
                            Text("Bit Rate")
                                .font(ConduitTheme.bodySubtext)
                                .foregroundStyle(palette.textSecondary)
                                .frame(width: 68, alignment: .leading)
                            Picker("", selection: bitRateBinding) {
                                Text("4 Mbps").tag(Int?.some(4_000_000))
                                Text("8 Mbps").tag(Int?.some(8_000_000))
                                Text("16 Mbps").tag(Int?.some(16_000_000))
                                Text("24 Mbps").tag(Int?.some(24_000_000))
                            }
                            .labelsHidden()
                            .frame(width: 150)

                            Text("Codec")
                                .font(ConduitTheme.bodySubtext)
                                .foregroundStyle(palette.textSecondary)
                                .frame(width: 64, alignment: .leading)
                            Picker("", selection: codecBinding) {
                                Text("H.264").tag(ScrcpyVideoCodec.h264)
                                Text("H.265").tag(ScrcpyVideoCodec.h265)
                            }
                            .labelsHidden()
                            .pickerStyle(.segmented)
                            .frame(width: 150)
                        }
                    }
                }

                LazyVGrid(columns: [GridItem(.adaptive(minimum: 180), alignment: .leading)], spacing: 10) {
                    mirrorToggle("Audio", isOn: screenToggle(\.audioEnabled))
                    mirrorToggle("Stay Awake", isOn: screenToggle(\.stayAwake))
                    mirrorToggle("Turn Screen Off", isOn: screenToggle(\.screenOff))
                    mirrorToggle("Always on Top", isOn: screenToggle(\.alwaysOnTop))
                    mirrorToggle("Borderless Window", isOn: screenToggle(\.borderless))
                    mirrorToggle("Flex Display", isOn: screenToggle(\.flexDisplay))
                }

                Text("Renderer: \(env.scrcpy.screenOptions.renderDriver.rawValue.capitalized) (pinned across preset changes)")
                    .font(ConduitTheme.labelCaption)
                    .foregroundStyle(palette.textTertiary)
            }
        }
    }

    @ViewBuilder
    private func mirrorToggle(_ title: String, isOn: Binding<Bool>) -> some View {
        Toggle(title, isOn: isOn)
            .toggleStyle(.switch)
            .controlSize(.small)
            .font(ConduitTheme.bodySubtext)
            .foregroundStyle(palette.textPrimary)
            .fixedSize()
    }

    // MARK: - PC Mode

    @ViewBuilder
    private var pcModeSection: some View {
        let running = env.scrcpy.isRunning(.desktop)
        ConduitCard(borderColor: running ? palette.accent.opacity(0.5) : nil) {
            VStack(alignment: .leading, spacing: 14) {
                HStack {
                    Label("PC Mode", systemImage: "desktopcomputer")
                        .font(ConduitTheme.headlineSm)
                        .foregroundStyle(palette.textPrimary)
                    Spacer()
                    Button {
                        toggleSession(.desktop, ScrcpyConfig(mode: .desktop(env.scrcpy.desktopOptions), windowTitle: "Conduit — PC Mode"))
                    } label: {
                        Label(running ? "Stop PC Mode" : "Start PC Mode", systemImage: running ? "stop.fill" : "play.fill")
                    }
                    .buttonStyle(ConduitButtonStyle(variant: running ? .destructive : .primary, compact: true))
                    .disabled(!env.scrcpy.isAvailable)
                }

                Text("Launches a dedicated Android virtual display window scaled like a desktop monitor.")
                    .font(ConduitTheme.bodySubtext)
                    .lineSpacing(2)
                    .foregroundStyle(palette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)

                ConduitInsetWell(padding: 12) {
                    VStack(alignment: .leading, spacing: 12) {
                        HStack {
                            Text("Display Preset")
                                .font(ConduitTheme.bodySubtext)
                                .foregroundStyle(palette.textSecondary)
                            Spacer()
                            Picker("", selection: desktopPresetBinding) {
                                ForEach(desktopPresets) { preset in
                                    Text(preset.label).tag(preset.id)
                                }
                            }
                            .labelsHidden()
                            .frame(width: 210)
                        }

                        Divider().overlay(palette.borderHairline)

                        HStack {
                            Text("Forward Device Audio")
                                .font(ConduitTheme.bodySubtext)
                                .foregroundStyle(palette.textSecondary)
                            Spacer()
                            Toggle("", isOn: Binding(
                                get: { env.scrcpy.desktopOptions.audioEnabled },
                                set: { env.scrcpy.desktopOptions.audioEnabled = $0 }
                            ))
                            .labelsHidden()
                            .toggleStyle(.switch)
                            .controlSize(.small)
                        }
                    }
                }
            }
            .frame(maxHeight: .infinity, alignment: .topLeading)
        }
    }

    // MARK: - Phone Camera

    @ViewBuilder
    private var phoneCameraSection: some View {
        let running = env.camera.isRunning
        ConduitCard(borderColor: running ? palette.accent.opacity(0.55) : nil) {
            VStack(alignment: .leading, spacing: 14) {
                HStack {
                    Label("Phone Camera", systemImage: "camera.fill")
                        .font(ConduitTheme.headlineSm)
                        .foregroundStyle(palette.textPrimary)

                    Spacer()

                    Button {
                        scrcpyError = nil
                        env.camera.toggle()
                    } label: {
                        Label(running ? "Stop Camera" : "Start Camera", systemImage: running ? "stop.fill" : "video.fill")
                    }
                    .buttonStyle(ConduitButtonStyle(variant: running ? .destructive : .primary, compact: true))
                    .disabled(!env.scrcpy.isAvailable)
                }

                ConduitInsetWell(padding: 12) {
                    VStack(alignment: .leading, spacing: 11) {
                        HStack {
                            Text("Lens")
                                .font(ConduitTheme.bodySubtext)
                                .foregroundStyle(palette.textSecondary)
                            Spacer()
                            Picker("", selection: cameraFacingBinding) {
                                Text("Back").tag(ScrcpyCameraFacing.back)
                                Text("Front").tag(ScrcpyCameraFacing.front)
                            }
                            .labelsHidden()
                            .pickerStyle(.segmented)
                            .frame(width: 170)
                        }

                        Divider().overlay(palette.borderHairline)

                        VStack(alignment: .leading, spacing: 6) {
                            HStack {
                                Text("Orientation")
                                    .font(ConduitTheme.bodySubtext)
                                    .foregroundStyle(palette.textSecondary)
                                Spacer()
                                if env.camera.orientationMode == .auto {
                                    StatusPill(
                                        text: "Physical: \(env.camera.physicalDeg)°",
                                        icon: "gyroscope",
                                        tint: palette.accentSecondary
                                    )
                                }
                            }
                            Picker("", selection: orientationPickerBinding) {
                                Text("Auto").tag("auto")
                                Text("0°").tag("0")
                                Text("90°").tag("90")
                                Text("180°").tag("180")
                                Text("270°").tag("270")
                            }
                            .labelsHidden()
                            .pickerStyle(.segmented)
                            Text("Auto keeps the preview upright as the phone rotates; pick a fixed angle to lock.")
                                .font(ConduitTheme.labelCaption)
                                .foregroundStyle(palette.textTertiary)
                                .fixedSize(horizontal: false, vertical: true)
                        }

                        Divider().overlay(palette.borderHairline)

                        VStack(alignment: .leading, spacing: 6) {
                            Text("Aspect Ratio")
                                .font(ConduitTheme.bodySubtext)
                                .foregroundStyle(palette.textSecondary)
                            Picker("", selection: aspectRatioBinding) {
                                Text("Default").tag("default")
                                Text("Sensor").tag("sensor")
                                Text("4:3").tag("4:3")
                                Text("16:9").tag("16:9")
                            }
                            .labelsHidden()
                            .pickerStyle(.segmented)
                        }

                        Divider().overlay(palette.borderHairline)

                        HStack(spacing: 10) {
                            Text("Zoom")
                                .font(ConduitTheme.bodySubtext)
                                .foregroundStyle(palette.textSecondary)
                            Slider(value: zoomSliderBinding, in: 1.0...5.0, step: 0.25)
                            Text(String(format: "%.2fx", env.camera.zoom ?? 1.0))
                                .font(ConduitTheme.metricMono)
                                .foregroundStyle(palette.accentSecondary)
                                .monospacedDigit()
                                .frame(width: 46, alignment: .trailing)
                            if env.camera.zoom != nil {
                                Button("Reset") { env.camera.zoom = nil }
                                    .buttonStyle(ConduitButtonStyle(variant: .subtle, compact: true))
                            }
                        }

                        Divider().overlay(palette.borderHairline)

                        HStack {
                            Text("Torch (Flashlight)")
                                .font(ConduitTheme.bodySubtext)
                                .foregroundStyle(palette.textSecondary)
                            Spacer()
                            Toggle("", isOn: Binding(
                                get: { env.camera.torch },
                                set: { env.camera.torch = $0 }
                            ))
                            .labelsHidden()
                            .toggleStyle(.switch)
                            .controlSize(.small)
                            .disabled(env.camera.facing == .front)
                        }
                        .help(env.camera.facing == .front ? "Torch is only available on the back camera" : "Toggle camera flash")
                    }
                }

                if !env.camera.statusLine.isEmpty {
                    Text(env.camera.statusLine)
                        .font(ConduitTheme.labelCaption)
                        .foregroundStyle(palette.accentSecondary)
                }
            }
        }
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

    private var maxSizeBinding: Binding<Int?> {
        Binding(get: { env.scrcpy.screenOptions.maxSize }, set: { env.scrcpy.screenOptions.maxSize = $0 })
    }

    private var maxFPSBinding: Binding<Int?> {
        Binding(get: { env.scrcpy.screenOptions.maxFPS }, set: { env.scrcpy.screenOptions.maxFPS = $0 })
    }

    private var bitRateBinding: Binding<Int?> {
        Binding(get: { env.scrcpy.screenOptions.bitRate }, set: { env.scrcpy.screenOptions.bitRate = $0 })
    }

    private var codecBinding: Binding<ScrcpyVideoCodec> {
        Binding(get: { env.scrcpy.screenOptions.codec }, set: { env.scrcpy.screenOptions.codec = $0 })
    }

    private func screenToggle(_ keyPath: WritableKeyPath<ScrcpyScreenOptions, Bool>) -> Binding<Bool> {
        Binding(
            get: { env.scrcpy.screenOptions[keyPath: keyPath] },
            set: { env.scrcpy.screenOptions[keyPath: keyPath] = $0 }
        )
    }

    private var desktopPresetBinding: Binding<String> {
        Binding(
            get: {
                let d = env.scrcpy.desktopOptions
                return desktopPresets.first(where: { $0.width == d.width && $0.height == d.height && $0.dpi == d.dpi })?.id ?? "1080p160"
            },
            set: { id in
                guard let preset = desktopPresets.first(where: { $0.id == id }) else { return }
                env.scrcpy.desktopOptions.width = preset.width
                env.scrcpy.desktopOptions.height = preset.height
                env.scrcpy.desktopOptions.dpi = preset.dpi
            }
        )
    }

    private var cameraFacingBinding: Binding<ScrcpyCameraFacing> {
        Binding(
            get: { env.camera.facing },
            set: { env.camera.setFacing($0) }
        )
    }

    private var orientationPickerBinding: Binding<String> {
        Binding(
            get: {
                switch env.camera.orientationMode {
                case .auto: return "auto"
                case .manual(let deg): return deg
                }
            },
            set: { value in
                if value == "auto" {
                    env.camera.setOrientationMode(.auto)
                } else {
                    env.camera.setOrientationMode(.manual(value))
                }
            }
        )
    }

    private var aspectRatioBinding: Binding<String> {
        Binding(
            get: {
                switch env.camera.aspectRatio {
                case .none: return "default"
                case .some(.sensor): return "sensor"
                case .some(.ratio(let w, let h)): return "\(w):\(h)"
                }
            },
            set: { value in
                switch value {
                case "sensor": env.camera.aspectRatio = .sensor
                case "4:3": env.camera.aspectRatio = .fourByThree
                case "16:9": env.camera.aspectRatio = .sixteenByNine
                default: env.camera.aspectRatio = nil
                }
            }
        )
    }

    private var zoomSliderBinding: Binding<Double> {
        Binding(
            get: { env.camera.zoom ?? 1.0 },
            set: { value in
                env.camera.zoom = value <= 1.0 ? nil : value
            }
        )
    }

    // MARK: - Helpers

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
