import SwiftUI

/// A line that opens what it stands for below itself, and closes it again.
struct OpensBelow<Content: View>: View {
    @Environment(\.pixelPalette) private var palette
    @State private var hovering = false
    let title: String
    /// What is in there, while it is closed.
    var detail = ""
    @Binding var isOpen: Bool
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                withAnimation(PixelMotion.reduceMotion ? .linear(duration: 0.15) : .easeOut(duration: 0.22)) { isOpen.toggle() }
            } label: {
                HStack(spacing: 8) {
                    Text(title)
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(palette.onSurface)
                    if !isOpen {
                        Text(detail)
                            .font(PixelTypography.labelMedium)
                            .foregroundStyle(palette.onSurfaceVariant)
                            .lineLimit(1)
                            .transition(.opacity)
                    }
                    Spacer(minLength: 8)
                    PixelIcon("expand_more", size: 20)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .rotationEffect(.degrees(isOpen ? 180 : 0))
                }
                .padding(.horizontal, 12)
                .frame(height: 36)
                .background(palette.onSurface.opacity(hovering ? 0.06 : 0), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                .contentShape(Rectangle())
            }
            .buttonStyle(PixelPlainButtonStyle(focusShape: .rounded(12)))
            .onHover { hovering = $0 }
            .accessibilityLabel(title)
            .accessibilityValue(isOpen ? "Open" : "Closed")
            // In line with what stands above.
            .padding(.horizontal, -12)

            // Clipped, so that it comes out from under the line.
            VStack(spacing: 0) {
                if isOpen {
                    content
                        .padding(.top, 12)
                        .transition(PixelMotion.reduceMotion ? .opacity : .move(edge: .top).combined(with: .opacity))
                }
            }
            // Not at the edge itself: a focus ring reaches over it.
            .clipShape(Rectangle().inset(by: -4))
        }
    }
}
