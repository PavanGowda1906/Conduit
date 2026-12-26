import AppKit
import SwiftUI

/// "Controlled by <phone>" with Stop, under the menu bar for as long as the phone controls this Mac.
@MainActor
final class RemotePcPanel {
    private let onStop: () -> Void
    private var panel: Pill?

    init(onStop: @escaping () -> Void) { self.onStop = onStop }

    func show(phone: String) {
        hide()
        let host = SizeReportingHostingView(rootView: RemotePcPill(phone: phone, onStop: onStop))
        let size = host.fittingSize
        let p = Pill(contentRect: NSRect(origin: .zero, size: size), cornerRadius: size.height / 2)
        host.frame = NSRect(origin: .zero, size: size)
        host.autoresizingMask = [.width, .height]
        p.content.addSubview(host)
        if let screen = NSScreen.screens.first {
            let area = screen.visibleFrame
            p.setFrameOrigin(NSPoint(x: area.midX - size.width / 2, y: area.maxY - size.height - 8))
        }
        p.orderFrontRegardless()
        panel = p
    }

    func hide() {
        panel?.hidePanel()
        panel = nil
    }

    private final class Pill: ConduitToastPanel {
        override var canAutoDismiss: Bool { false }
        override var canBecomeKey: Bool { false }
    }
}

private struct RemotePcPill: View {
    @ObservedObject private var theme = PixelThemeStore.shared
    @ObservedObject private var look = LookStore.shared
    @Environment(\.colorScheme) private var colorScheme
    let phone: String
    let onStop: () -> Void

    var body: some View {
        let solid = theme.palette(forSystemColorScheme: colorScheme)
        let palette = look.panelPalette(solid)
        HStack(spacing: 10) {
            PixelIcon("smartphone", size: 18, isFilled: true)
                .foregroundStyle(palette.primary)
            Text("Controlled by \(phone)")
                .font(PixelTypography.labelLarge)
                .foregroundStyle(palette.onSurface)
                .lineLimit(1)
            PixelPillButton("Stop", icon: "close", role: .destructive, height: 30, action: onStop)
        }
        .padding(.leading, 16)
        .padding(.trailing, 7)
        .padding(.vertical, 7)
        .fixedSize()
        .background { PanelGlassTint(theme: solid) }
        .environment(\.pixelPalette, palette)
    }
}
