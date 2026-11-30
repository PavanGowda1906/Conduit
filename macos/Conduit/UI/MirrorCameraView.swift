import ConduitScrcpy
import SwiftUI

/// Screen Mirror, PC Mode, and upright Phone Camera controls powered by `ScrcpySessionManager`
/// and `CameraController`.
struct MirrorCameraView: View {
    @EnvironmentObject private var env: AppEnvironment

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
            VStack(alignment: .leading, spacing: 20) {
                if !env.scrcpy.isAvailable {
                    warningBanner(ScrcpySessionManager.LaunchError.scrcpyNotFound.errorDescription ?? "scrcpy not found")
                }
                if let error = scrcpyError ?? env.scrcpy.lastError {
                    warningBanner(error)
                }

                screenMirrorSection
                pcModeSection
                phoneCameraSection
            }
            .padding(24)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    // MARK: - Screen Mirror

    @ViewBuilder
    private var screenMirrorSection: some View {
        let running = env.scrcpy.isRunning(.screen)
        sectionCard(title: "Screen Mirror", icon: "rectangle.on.rectangle") {
            VStack(alignment: .leading, spacing: 14) {
                HStack {
                    Picker("Preset", selection: presetBinding) {
                        Text("Balanced").tag(ScrcpyQualityPreset.balanced)
                        Text("Sharp").tag(ScrcpyQualityPreset.sharp)
                        Text("Low Latency").tag(ScrcpyQualityPreset.lowLatency)
                    }
                    .pickerStyle(.segmented)
                    .frame(maxWidth: 340)

                    Spacer()

                    Button(running ? "Stop Mirror" : "Start Mirror") {
                        toggleSession(.screen, ScrcpyConfig(mode: .screen(env.scrcpy.screenOptions), windowTitle: "Conduit — Phone"))
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(running ? .red : .accentColor)
                    .disabled(!env.scrcpy.isAvailable)
                }

                Divider()

                Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 10) {
                    GridRow {
                        Text("Max Size").foregroundStyle(.secondary)
                        Picker("", selection: maxSizeBinding) {
                            Text("Native").tag(Int?.none)
                            Text("1920 px").tag(Int?.some(1920))
                            Text("1280 px").tag(Int?.some(1280))
                            Text("1024 px").tag(Int?.some(1024))
                            Text("800 px").tag(Int?.some(800))
                        }
                        .labelsHidden()
                        .frame(width: 140)

                        Text("Max FPS").foregroundStyle(.secondary)
                        Picker("", selection: maxFPSBinding) {
                            Text("Default").tag(Int?.none)
                            Text("30 fps").tag(Int?.some(30))
                            Text("60 fps").tag(Int?.some(60))
                            Text("90 fps").tag(Int?.some(90))
                            Text("120 fps").tag(Int?.some(120))
                        }
                        .labelsHidden()
                        .frame(width: 140)
                    }

                    GridRow {
                        Text("Bit Rate").foregroundStyle(.secondary)
                        Picker("", selection: bitRateBinding) {
                            Text("4 Mbps").tag(Int?.some(4_000_000))
                            Text("8 Mbps").tag(Int?.some(8_000_000))
                            Text("16 Mbps").tag(Int?.some(16_000_000))
                            Text("24 Mbps").tag(Int?.some(24_000_000))
                        }
                        .labelsHidden()
                        .frame(width: 140)

                        Text("Codec").foregroundStyle(.secondary)
                        Picker("", selection: codecBinding) {
                            Text("H.264").tag(ScrcpyVideoCodec.h264)
                            Text("H.265").tag(ScrcpyVideoCodec.h265)
                        }
                        .pickerStyle(.segmented)
                        .labelsHidden()
                        .frame(width: 140)
                    }
                }

                LazyVGrid(columns: [GridItem(.adaptive(minimum: 150), alignment: .leading)], spacing: 8) {
                    Toggle("Audio", isOn: screenToggle(\.audioEnabled))
                    Toggle("Stay Awake", isOn: screenToggle(\.stayAwake))
                    Toggle("Turn Screen Off", isOn: screenToggle(\.screenOff))
                    Toggle("Always on Top", isOn: screenToggle(\.alwaysOnTop))
                    Toggle("Borderless Window", isOn: screenToggle(\.borderless))
                    Toggle("Flex Display", isOn: screenToggle(\.flexDisplay))
                }

                Text("Renderer: \(env.scrcpy.screenOptions.renderDriver.rawValue.capitalized) (pinned across preset changes)")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
    }

    // MARK: - PC Mode

    @ViewBuilder
    private var pcModeSection: some View {
        let running = env.scrcpy.isRunning(.desktop)
        sectionCard(title: "PC Mode (Virtual Display)", icon: "desktopcomputer") {
            HStack(spacing: 16) {
                Picker("Display Preset", selection: desktopPresetBinding) {
                    ForEach(desktopPresets) { preset in
                        Text(preset.label).tag(preset.id)
                    }
                }
                .frame(maxWidth: 320)

                Toggle("Audio", isOn: Binding(
                    get: { env.scrcpy.desktopOptions.audioEnabled },
                    set: { env.scrcpy.desktopOptions.audioEnabled = $0 }
                ))

                Spacer()

                Button(running ? "Stop PC Mode" : "Start PC Mode") {
                    toggleSession(.desktop, ScrcpyConfig(mode: .desktop(env.scrcpy.desktopOptions), windowTitle: "Conduit — PC Mode"))
                }
                .buttonStyle(.borderedProminent)
                .tint(running ? .red : .accentColor)
                .disabled(!env.scrcpy.isAvailable)
            }
        }
    }

    // MARK: - Phone Camera

    @ViewBuilder
    private var phoneCameraSection: some View {
        let running = env.camera.isRunning
        sectionCard(title: "Phone Camera", icon: "camera") {
            VStack(alignment: .leading, spacing: 14) {
                HStack {
                    Picker("Lens", selection: cameraFacingBinding) {
                        Text("Back").tag(ScrcpyCameraFacing.back)
                        Text("Front").tag(ScrcpyCameraFacing.front)
                    }
                    .pickerStyle(.segmented)
                    .frame(width: 180)

                    Spacer()

                    Button(running ? "Stop Camera Preview" : "Start Camera Preview") {
                        scrcpyError = nil
                        env.camera.toggle()
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(running ? .red : .accentColor)
                    .disabled(!env.scrcpy.isAvailable)
                }

                Divider()

                Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 10) {
                    GridRow {
                        Text("Orientation").foregroundStyle(.secondary)
                        HStack(spacing: 10) {
                            Picker("", selection: orientationPickerBinding) {
                                Text("Auto").tag("auto")
                                Text("0°").tag("0")
                                Text("90°").tag("90")
                                Text("180°").tag("180")
                                Text("270°").tag("270")
                            }
                            .labelsHidden()
                            .pickerStyle(.segmented)
                            .frame(width: 260)

                            if env.camera.orientationMode == .auto {
                                Text("Physical: \(env.camera.physicalDeg)°")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .monospacedDigit()
                            }
                        }
                    }

                    GridRow {
                        Text("")
                        Text("Auto tracks phone rotation by restarting scrcpy; pick a fixed angle to lock.")
                            .font(.caption2)
                            .foregroundStyle(.tertiary)
                    }

                    GridRow {
                        Text("Aspect Ratio").foregroundStyle(.secondary)
                        Picker("", selection: aspectRatioBinding) {
                            Text("Default").tag("default")
                            Text("Sensor").tag("sensor")
                            Text("4:3").tag("4:3")
                            Text("16:9").tag("16:9")
                        }
                        .labelsHidden()
                        .pickerStyle(.segmented)
                        .frame(width: 260)
                    }

                    GridRow {
                        Text("Zoom").foregroundStyle(.secondary)
                        HStack(spacing: 10) {
                            Slider(value: zoomSliderBinding, in: 1.0...5.0, step: 0.25)
                                .frame(width: 200)
                            Text(String(format: "%.2fx", env.camera.zoom ?? 1.0))
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .monospacedDigit()
                            if env.camera.zoom != nil {
                                Button("Reset") { env.camera.zoom = nil }
                                    .controlSize(.small)
                            }
                        }
                    }
                }

                Toggle("Torch (Flashlight)", isOn: Binding(
                    get: { env.camera.torch },
                    set: { env.camera.torch = $0 }
                ))
                .disabled(env.camera.facing == .front)
                .help(env.camera.facing == .front ? "Torch is only available on the back camera" : "Toggle camera flash")

                if !env.camera.statusLine.isEmpty {
                    Text(env.camera.statusLine)
                        .font(.caption)
                        .foregroundStyle(.secondary)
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

    private func sectionCard<Content: View>(title: String, icon: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Label(title, systemImage: icon)
                .font(.headline)
            content()
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 10))
    }

    @ViewBuilder
    private func warningBanner(_ message: String) -> some View {
        HStack(spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(.orange)
            Text(message)
                .font(.caption)
            Spacer()
        }
        .padding(10)
        .background(Color.orange.opacity(0.1), in: RoundedRectangle(cornerRadius: 8))
    }
}
