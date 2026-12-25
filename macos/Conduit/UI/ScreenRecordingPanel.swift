import ConduitHelpers
import SwiftUI

/// Screen Mirror card: Record with its timer, and the last take. Folder and format are the camera's, below.
struct ScreenRecordingPanel: View {
    @ObservedObject var recorder: ScreenRecordingController
    /// Handed in, so that the card follows the connection and the camera's choices.
    let refusal: String?
    let place: String
    @Environment(\.pixelPalette) private var palette

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            CameraRecordButton(phase: recorder.phase, elapsed: recorder.elapsed, bytes: recorder.liveBytes) {
                recorder.toggle()
            }
            .disabled(recorder.phase == .idle ? refusal != nil : !recorder.canToggle)
            .help("Records the phone's screen to a file. A running mirror starts again for it")

            HStack(alignment: .top, spacing: 8) {
                Text(line)
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(recorder.lastError == nil ? palette.onSurfaceVariant : palette.error)
                    .fixedSize(horizontal: false, vertical: true)
                if recorder.lastError != nil {
                    Spacer(minLength: 4)
                    Button { recorder.clearError() } label: {
                        PixelIcon("close", size: 14)
                            .foregroundStyle(palette.onSurfaceVariant)
                    }
                    .buttonStyle(PixelPlainButtonStyle(focusShape: .circle))
                    .help("Dismiss")
                }
            }

            if let take = recorder.lastRecording {
                HStack(spacing: 10) {
                    PixelIcon("movie", size: 18, isFilled: true)
                        .foregroundStyle(palette.primary)
                    VStack(alignment: .leading, spacing: 2) {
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
                    PixelPillButton("Reveal in Finder", icon: "folder_open", role: .surface, height: 32) {
                        recorder.revealLastRecording()
                    }
                }
            }
        }
        .padding(14)
        .background(palette.surfaceContainer, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        .animation(PixelMotion.fastEffects, value: recorder.phase)
    }

    private var line: String {
        if let error = recorder.lastError { return error }
        if recorder.isActive { return "Some players show a recording distorted from where the phone was turned." }
        return refusal ?? "\(place), as chosen for the camera. With the phone's sound if Audio Passthrough is on."
    }
}
