import AppKit
import ConduitHelpers
import ImageIO
import SwiftUI

/// What went over the clipboard in the last hour, to copy or send again. One-time codes and whatever looks
/// like a password stay hidden here; copying them still works.
struct RecentClipsSheet: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette
    @Environment(\.dismiss) private var dismiss
    @ObservedObject var recent: RecentClips

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 12) {
                ZStack {
                    Circle().fill(palette.primaryContainer).frame(width: 40, height: 40)
                    PixelIcon("content_paste", size: 20, isFilled: true)
                        .foregroundStyle(palette.onPrimaryContainer)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text("Recent Clips")
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                    Text("Kept in memory for an hour. Gone when this Mac locks or Conduit quits.")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
            }

            if recent.clips.isEmpty {
                VStack(spacing: 8) {
                    PixelIcon("content_paste_off", size: 28)
                        .foregroundStyle(palette.onSurfaceVariant)
                    Text("Nothing went over the clipboard yet")
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(palette.onSurface)
                    Text("Use Push or Pull on Home, or turn on Clipboard Sync.")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                .frame(maxWidth: .infinity)
                .frame(height: 180)
            } else {
                ScrollView {
                    PixelSegmentedGroup {
                        ForEach(Array(recent.clips.enumerated()), id: \.element.id) { index, clip in
                            PixelGroupRow(position: .position(index: index, count: recent.clips.count),
                                          baseColor: palette.surfaceContainerLow) {
                                ClipRow(clip: clip, canSend: env.tunnel.state == .active,
                                        copy: { env.clipboard.copy(clip) },
                                        send: { env.clipboard.send(clip) },
                                        remove: { recent.remove(clip.id) })
                            }
                        }
                    }
                }
                .frame(height: min(CGFloat(recent.clips.count) * 76 + 8, 400))
            }

            HStack(spacing: 10) {
                if !recent.clips.isEmpty {
                    PixelPillButton("Clear all", icon: "delete", role: .surface, height: 38) { recent.clear() }
                }
                Spacer()
                PixelPillButton("Close", role: .tonal, height: 38) { dismiss() }
                    .keyboardShortcut(.cancelAction)
            }
        }
        .padding(24)
        .frame(width: 560)
        .background(palette.surfaceContainerHigh)
    }
}

private struct ClipRow: View {
    @Environment(\.pixelPalette) private var palette
    let clip: Clip
    let canSend: Bool
    let copy: () -> Void
    let send: () -> Void
    let remove: () -> Void
    @State private var picture: CGImage?
    @State private var copied = false

    var body: some View {
        HStack(spacing: 12) {
            ZStack {
                RoundedRectangle(cornerRadius: 12, style: .continuous).fill(palette.surfaceContainerHigh)
                if let picture {
                    Image(decorative: picture, scale: 1).resizable().scaledToFill()
                } else {
                    PixelIcon(icon, size: 19).foregroundStyle(palette.onSurfaceVariant)
                }
            }
            .frame(width: 44, height: 44)
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            VStack(alignment: .leading, spacing: 2) {
                Text(clip.preview { extractOtp(title: "", text: $0) })
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurface)
                    .lineLimit(2)
                Text("\(clip.summary) · \(clip.from == .phone ? "from the phone" : "from this Mac") · \(clip.date.formatted(date: .omitted, time: .shortened))")
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .lineLimit(1)
            }
            Spacer(minLength: 8)
            button(copied ? "check" : "content_copy", "Copy on this Mac") {
                copy()
                copied = true
                Task {
                    try? await Task.sleep(nanoseconds: 1_500_000_000)
                    copied = false
                }
            }
            button("mobile_share", "Send to the phone", action: send)
                .disabled(!canSend)
                .opacity(canSend ? 1 : 0.4)
            button("close", "Remove from this list", action: remove)
        }
        .frame(minHeight: 48)
        .task(id: clip.id) {
            guard case .image(_, let data) = clip.payload else { return }
            picture = await Self.thumbnail(data)
        }
    }

    private var icon: String {
        switch clip.kind {
        case .text: return "notes"
        case .link: return "link"
        case .code: return "password"
        case .secret: return "lock"
        case .image: return "image"
        }
    }

    private func button(_ icon: String, _ help: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            PixelIcon(icon, size: 17)
                .foregroundStyle(palette.onSurface)
                .frame(width: 32, height: 32)
                .background(palette.surfaceContainerHigh, in: Circle())
        }
        .buttonStyle(PixelTactileButtonStyle(focusShape: .circle))
        .help(help)
        .accessibilityLabel(help)
    }

    /// Decoded small and off the main actor.
    private static func thumbnail(_ data: Data) async -> CGImage? {
        await Task.detached(priority: .utility) {
            guard let source = CGImageSourceCreateWithData(data as CFData, [kCGImageSourceShouldCache: false] as CFDictionary) else { return nil }
            return CGImageSourceCreateThumbnailAtIndex(source, 0, [
                kCGImageSourceCreateThumbnailFromImageAlways: true,
                kCGImageSourceCreateThumbnailWithTransform: true,
                kCGImageSourceThumbnailMaxPixelSize: 132,
                kCGImageSourceShouldCacheImmediately: true,
            ] as CFDictionary)
        }.value
    }
}
