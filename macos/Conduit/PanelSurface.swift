import AppKit
import Combine
import SwiftUI

/// What a floating panel lies on: its one window-level blur, or from macOS 26 the system's glass
/// while the Liquid Glass look is on. `content` moves between the two.
@MainActor
final class PanelSurface {
    private let blur: NSVisualEffectView
    private let content: NSView
    private let cornerRadius: CGFloat
    private var glassView: NSView?
    private var changes: AnyCancellable?

    init(content: NSView, cornerRadius: CGFloat, mask: NSImage) {
        self.content = content
        self.cornerRadius = cornerRadius
        blur = NSVisualEffectView()
        blur.material = .hudWindow
        blur.blendingMode = .behindWindow
        blur.state = .active
        blur.maskImage = mask
    }

    /// Puts the surface in `panel` and keeps it in step with the look and the theme.
    func attach(to panel: NSPanel) {
        apply(to: panel)
        changes = LookStore.panelChanges.sink { [weak self, weak panel] _ in
            Task { @MainActor [weak self, weak panel] in
                if let self, let panel { self.apply(to: panel) }
            }
        }
    }

    private func apply(to panel: NSPanel) {
        let glass = LookStore.shared.panelGlass
        if #available(macOS 26, *), let glass {
            let view = glassView as? NSGlassEffectView ?? NSGlassEffectView()
            view.cornerRadius = cornerRadius
            view.tintColor = NSColor(glass.theme.surfaceContainerHigh).withAlphaComponent(glass.recipe.glassColor)
            guard glassView == nil else { return }
            glassView = view
            let host = NSView(frame: NSRect(origin: .zero, size: panel.frame.size))
            // The panels' spring moves this layer.
            host.wantsLayer = true
            panel.contentView = host
            view.frame = host.bounds
            host.addSubview(view)
            pin(view, to: host)
            // The blur's mask rounds what lies on it; glass does not.
            content.wantsLayer = true
            content.layer?.cornerRadius = cornerRadius
            content.layer?.cornerCurve = .continuous
            content.layer?.masksToBounds = true
            content.frame = view.bounds
            view.contentView = content
            pin(content, to: view)
        } else if panel.contentView !== blur {
            if #available(macOS 26, *) { (glassView as? NSGlassEffectView)?.contentView = nil }
            glassView = nil
            blur.frame = NSRect(origin: .zero, size: panel.frame.size)
            panel.contentView = blur
            content.layer?.cornerRadius = 0
            content.layer?.masksToBounds = false
            content.frame = blur.bounds
            blur.addSubview(content)
            pin(content, to: blur)
        }
    }

    private func pin(_ view: NSView, to parent: NSView) {
        view.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            view.leadingAnchor.constraint(equalTo: parent.leadingAnchor),
            view.trailingAnchor.constraint(equalTo: parent.trailingAnchor),
            view.topAnchor.constraint(equalTo: parent.topAnchor),
            view.bottomAnchor.constraint(equalTo: parent.bottomAnchor),
        ])
    }
}

/// The theme's colour over a panel's glass, so its text stays readable. The Pixel look has none.
struct PanelGlassTint: View {
    @ObservedObject private var look = LookStore.shared
    let theme: PixelPalette

    var body: some View {
        if let glass = look.glass(for: theme) {
            glass.theme.surfaceContainerHigh.opacity(glass.recipe.floating)
        }
    }
}
