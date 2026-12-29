import AppKit

/// Lies over a scrcpy window while something is dragged on it and says what a drop does. Takes no clicks and no drops:
/// they reach the window below.
@MainActor
final class DropHintPanel: NSPanel {
    private let frameLayer = CAShapeLayer()
    private let label = NSTextField(labelWithString: "")
    private let pill = NSView()

    init() {
        super.init(contentRect: .zero, styleMask: [.nonactivatingPanel, .borderless], backing: .buffered, defer: true)
        level = .floating
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        ignoresMouseEvents = true
        hidesOnDeactivate = false
        isReleasedWhenClosed = false
        isOpaque = false
        backgroundColor = .clear
        hasShadow = false
        animationBehavior = .none

        let view = NSView()
        view.wantsLayer = true
        frameLayer.lineWidth = 3
        frameLayer.fillColor = nil
        view.layer?.addSublayer(frameLayer)
        pill.wantsLayer = true
        pill.layer?.cornerRadius = 18
        pill.translatesAutoresizingMaskIntoConstraints = false
        label.font = .systemFont(ofSize: 14, weight: .semibold)
        label.alignment = .center
        label.lineBreakMode = .byWordWrapping
        label.maximumNumberOfLines = 2
        label.translatesAutoresizingMaskIntoConstraints = false
        pill.addSubview(label)
        view.addSubview(pill)
        contentView = view
        NSLayoutConstraint.activate([
            label.leadingAnchor.constraint(equalTo: pill.leadingAnchor, constant: 18),
            label.trailingAnchor.constraint(equalTo: pill.trailingAnchor, constant: -18),
            label.topAnchor.constraint(equalTo: pill.topAnchor, constant: 9),
            label.bottomAnchor.constraint(equalTo: pill.bottomAnchor, constant: -9),
            pill.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            pill.bottomAnchor.constraint(equalTo: view.bottomAnchor, constant: -28),
            pill.widthAnchor.constraint(lessThanOrEqualTo: view.widthAnchor, constant: -24),
        ])
    }

    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }

    func show(over window: CGRect, text: String) {
        let palette = LookStore.shared.panelPalette(PixelThemeStore.shared.currentAppKitPalette)
        label.stringValue = text
        label.textColor = palette.nsOnPrimaryContainer
        pill.layer?.backgroundColor = palette.nsPrimaryContainer.cgColor
        frameLayer.strokeColor = NSColor(palette.primary).cgColor
        setFrame(window, display: true)
        let bounds = CGRect(origin: .zero, size: window.size)
        frameLayer.frame = bounds
        frameLayer.path = CGPath(roundedRect: bounds.insetBy(dx: 3, dy: 3), cornerWidth: 12, cornerHeight: 12, transform: nil)
        alphaValue = 0
        orderFrontRegardless()
        NSAnimationContext.runAnimationGroup {
            $0.duration = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion ? 0 : 0.15
            animator().alphaValue = 1
        }
    }

    func hide() { orderOut(nil) }
}
