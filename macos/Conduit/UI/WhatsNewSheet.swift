import ConduitHelpers
import SwiftUI

/// What an update brought: once by itself, later from Settings › About and the command search.
struct WhatsNewSheet: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        let items = env.whatsNew.notes?.items ?? []
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 12) {
                ZStack {
                    Circle().fill(palette.primaryContainer).frame(width: 40, height: 40)
                    PixelIcon("auto_awesome", size: 20, isFilled: true)
                        .foregroundStyle(palette.onPrimaryContainer)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text("What's New in Conduit")
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                    Text("You can read this again in Settings › About Conduit.")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
            }

            ScrollView {
                PixelSegmentedGroup {
                    ForEach(Array(items.enumerated()), id: \.element.id) { index, item in
                        PixelGroupRow(position: .position(index: index, count: items.count),
                                      baseColor: palette.surfaceContainerLow) {
                            row(item)
                        }
                    }
                }
            }
            .frame(height: 430)

            HStack {
                Spacer()
                PixelPillButton("Got it", role: .primary, height: 38) { dismiss() }
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(24)
        .frame(width: 560)
        .background(palette.surfaceContainerHigh)
        .onExitCommand { dismiss() }
        .onAppear { env.whatsNew.markSeen() }
    }

    private func row(_ item: WhatsNew.Item) -> some View {
        HStack(alignment: .top, spacing: 14) {
            PixelIcon(item.icon, size: 19, isFilled: true)
                .foregroundStyle(palette.primary)
                .frame(width: 38, height: 38)
                .background(palette.surfaceContainerHigh, in: Circle())
            VStack(alignment: .leading, spacing: 3) {
                Text(item.title)
                    .font(PixelTypography.labelLarge)
                    .foregroundStyle(palette.onSurface)
                Text(item.text)
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
        }
        .accessibilityElement(children: .combine)
    }
}
