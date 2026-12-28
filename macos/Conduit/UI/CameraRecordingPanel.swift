import ConduitHelpers
import SwiftUI

/// Phone Camera card: Record / Stop Recording with a live timer and size, the audio, format and
/// folder choices for the next take, and the last saved take. Observes the recorder itself, so
/// its 1 s tick re-renders only this view. Every control is keyboard focusable.
struct CameraRecordingPanel: View {
    @ObservedObject var recorder: CameraRecordingController
    /// The current route can record (USB or Wireless scrcpy).
    let routeAllowsRecording: Bool
    /// scrcpy, which records, has no camera on this phone's Android.
    var isTooOld = false

    @Environment(\.pixelPalette) private var palette

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text("RECORDING")
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(palette.outline)
                Spacer()
                Text(summary)
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(palette.onSurfaceVariant)
            }

            CameraRecordButton(phase: recorder.phase, elapsed: recorder.elapsed, bytes: recorder.liveBytes) {
                recorder.toggle()
            }
            .disabled(!recorder.canToggle)
            .help(recordHelp)

            HStack(alignment: .top, spacing: 12) {
                choice("AUDIO", help: "Mic records the phone's microphone with the video; it is not played on the Mac. Muted records video only.") {
                    PixelSegmentedButtons(
                        [PixelSegment(true, "Mic"), PixelSegment(false, "Muted")],
                        selection: settingBinding(\.includeMicrophone),
                        height: 32,
                        trackColor: palette.surfaceContainerHigh
                    )
                }
                choice("FORMAT", help: "MP4 plays everywhere. MKV stays playable even if the recording is cut off (crash or unplugged cable).") {
                    PixelSegmentedButtons(
                        CameraRecordingFormat.allCases.map { PixelSegment($0, $0.title) },
                        selection: settingBinding(\.format),
                        height: 32,
                        trackColor: palette.surfaceContainerHigh
                    )
                }
            }
            .disabled(recorder.isActive)
            .opacity(recorder.isActive ? 0.45 : 1)

            HStack(spacing: 8) {
                RecordingFolderButton(name: folderName, path: recorder.directoryURL.path) {
                    recorder.chooseFolder()
                }
                .disabled(recorder.isActive)
                PixelPillButton("Open", icon: "folder_open", role: .tonal, height: 44) {
                    recorder.openFolder()
                }
                .help("Show the recordings folder in Finder")
            }

            if recorder.isActive {
                Text("Lens, orientation, aspect ratio, zoom and torch stay as they are until the recording stops. The preview keeps turning upright; the file keeps the orientation it started with.")
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .fixedSize(horizontal: false, vertical: true)
            } else if !routeAllowsRecording {
                Text(recordingNeeds + ".")
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(palette.onSurfaceVariant)
            }

            if let error = recorder.lastError {
                errorBanner(error)
            }

            if let take = recorder.lastRecording {
                lastRecordingStrip(take)
                    .transition(.opacity)
            }
        }
        .padding(14)
        .background(palette.surfaceContainer, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        .animation(PixelMotion.defaultEffects, value: recorder.lastRecording)
        .animation(PixelMotion.fastEffects, value: recorder.phase)
    }

    // MARK: Pieces

    private var summary: String {
        "\(recorder.settings.format.title) · \(recorder.settings.includeMicrophone ? "Mic" : "Muted")"
    }

    private var folderName: String {
        recorder.directoryURL.lastPathComponent
    }

    private var recordingNeeds: String {
        isTooOld ? "Recording needs Android 12 or later on the phone" : "Recording needs scrcpy over USB or Wireless scrcpy"
    }

    private var recordHelp: String {
        switch recorder.phase {
        case .idle:
            return routeAllowsRecording
                ? "Record the phone camera to \(recorder.directoryURL.path)"
                : recordingNeeds
        case .starting: return "Starting the recording"
        case .recording: return "Stop and save the recording, then go back to the preview"
        case .finalizing: return "Saving the recording"
        }
    }

    private func choice<Content: View>(_ title: String, help: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title)
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.outline)
            content()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .help(help)
    }

    private func settingBinding<Value>(_ keyPath: WritableKeyPath<CameraRecordingSettings, Value>) -> Binding<Value> {
        Binding(
            get: { recorder.settings[keyPath: keyPath] },
            set: { recorder.settings[keyPath: keyPath] = $0 }
        )
    }

    private func errorBanner(_ message: String) -> some View {
        HStack(alignment: .top, spacing: 8) {
            PixelIcon("warning", size: 16, isFilled: true)
                .foregroundStyle(palette.onErrorContainer)
            Text(message)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onErrorContainer)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 4)
            Button {
                recorder.clearError()
            } label: {
                PixelIcon("close", size: 16, weight: .medium)
                    .foregroundStyle(palette.onErrorContainer)
                    .frame(width: 24, height: 24)
                    .contentShape(Circle())
            }
            .buttonStyle(PixelPlainButtonStyle(focusShape: .capsule))
            .help("Dismiss")
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .background(palette.errorContainer, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
    }

    private func lastRecordingStrip(_ take: CameraRecordingController.Take) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                ZStack {
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(palette.surfaceContainerHigh)
                        .frame(width: 36, height: 36)
                    PixelIcon("movie", size: 18, isFilled: true)
                        .foregroundStyle(palette.primary)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text("LAST RECORDING")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.outline)
                    Text(take.fileName)
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(palette.onSurface)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Text("\(CameraRecordingPlanner.formatElapsed(take.duration)) · \(FormatHelpers.formatBytes(take.bytes))")
                        .font(PixelTypography.numeric(11, weight: .semibold))
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                Spacer(minLength: 0)
            }
            HStack(spacing: 8) {
                PixelPillButton("Open", icon: "play_arrow", role: .tonal, height: 32, fillWidth: true) {
                    recorder.openLastRecording()
                }
                .help("Open in the default video player")
                PixelPillButton("Reveal in Finder", icon: "folder_open", role: .surface, height: 32, fillWidth: true) {
                    recorder.revealLastRecording()
                }
            }
        }
        .padding(12)
        .background(palette.surfaceContainerLow, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
    }
}

/// The large Record / Stop Recording button: a red dot that blinks with the 1 s timer, the
/// action, and the live `MM:SS · MB` readout while recording.
struct CameraRecordButton: View {
    let phase: CameraRecordingController.Phase
    let elapsed: TimeInterval
    let bytes: UInt64
    let action: () -> Void

    @Environment(\.pixelPalette) private var palette
    @Environment(\.isEnabled) private var isEnabled
    @State private var hovering = false

    var body: some View {
        let recording = phase == .recording
        Button(action: action) {
            HStack(spacing: 10) {
                Circle()
                    .fill(palette.error)
                    .frame(width: 12, height: 12)
                    // Blinks with the timer; solid with Reduce Motion.
                    .opacity(recording && !PixelMotion.reduceMotion && Int(elapsed) % 2 == 1 ? 0.35 : 1)
                    .animation(PixelMotion.defaultEffects, value: Int(elapsed))
                Text(title)
                    .font(PixelTypography.labelLarge)
                    .lineLimit(1)
                Spacer(minLength: 8)
                if recording {
                    Text("\(CameraRecordingPlanner.formatElapsed(elapsed)) · \(CameraRecordingPlanner.formatLiveSize(bytes))")
                        .font(PixelTypography.numeric(13, weight: .semibold))
                        .monospacedDigit()
                        .lineLimit(1)
                        .pixelNumericTransition(value: Int(elapsed))
                }
            }
            .foregroundStyle(recording ? palette.onErrorContainer : palette.onSurface)
            .padding(.horizontal, 18)
            .frame(maxWidth: .infinity)
            .frame(height: 48)
            .background {
                Capsule()
                    .fill(background(recording: recording))
                    .animation(PixelMotion.fastEffects, value: hovering)
            }
            .contentShape(Capsule())
            .opacity(isEnabled ? 1 : 0.45)
        }
        .buttonStyle(PixelTactileButtonStyle())
        .onHover { hovering = $0 }
        .accessibilityLabel(recording ? "Stop Recording, \(CameraRecordingPlanner.formatElapsed(elapsed))" : title)
    }

    private var title: String {
        switch phase {
        case .idle: return "Record"
        case .starting: return "Starting…"
        case .recording: return "Stop Recording"
        case .finalizing: return "Saving…"
        }
    }

    private func background(recording: Bool) -> Color {
        if recording || phase == .finalizing {
            return palette.errorContainer.opacity(hovering && isEnabled ? 0.9 : 1)
        }
        return hovering && isEnabled ? palette.surfaceContainerHighest : palette.surfaceContainerHigh
    }
}

/// Shows the save folder's name; click to pick another one.
private struct RecordingFolderButton: View {
    let name: String
    let path: String
    let action: () -> Void

    @Environment(\.pixelPalette) private var palette
    @Environment(\.isEnabled) private var isEnabled
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 10) {
                PixelIcon("folder", size: 18, isFilled: true)
                    .foregroundStyle(palette.primary)
                VStack(alignment: .leading, spacing: 1) {
                    Text("Save Folder")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.onSurfaceVariant)
                    Text(name)
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(palette.onSurface)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                Spacer(minLength: 4)
                Text("Change")
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.primary)
            }
            .padding(.horizontal, 14)
            .frame(maxWidth: .infinity)
            .frame(height: 44)
            .background {
                Capsule()
                    .fill(hovering && isEnabled ? palette.surfaceContainerHighest : palette.surfaceContainerHigh)
                    .animation(PixelMotion.fastEffects, value: hovering)
            }
            .contentShape(Capsule())
            .opacity(isEnabled ? 1 : 0.45)
        }
        .buttonStyle(PixelTactileButtonStyle())
        .onHover { hovering = $0 }
        .help("\(path)\nClick to choose another folder")
    }
}
