import AppKit
import SwiftUI

// Keyboard-only control for the PixelOS workspace. SwiftUI buttons on macOS take Tab focus only
// when the system's "Keyboard navigation" setting is on, so Pixel controls make themselves
// focusable, fire on Space / Return, step focus with the arrow keys, and draw a monochrome focus
// ring. The ring shows only after keyboard navigation (a click also focuses a control).

/// Whether the last interaction was keyboard navigation (Tab or an arrow key) rather than a click.
@MainActor
final class PixelKeyboardModality: ObservableObject {
    static let shared = PixelKeyboardModality()

    @Published private(set) var isKeyboardNavigating = false
    private var monitor: Any?

    /// Tab and the four arrow keys (Carbon key codes).
    nonisolated private static let navigationKeys: Set<UInt16> = [0x30, 0x7B, 0x7C, 0x7D, 0x7E]

    /// Installs one app-wide local monitor. It reads only key codes and never stores key events.
    func installIfNeeded() {
        guard monitor == nil else { return }
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown]) { event in
            let keyboard = event.type == .keyDown
            let navigation = keyboard && Self.navigationKeys.contains(event.keyCode)
                && event.modifierFlags.isDisjoint(with: [.command, .control, .option])
            if !keyboard || navigation {
                MainActor.assumeIsolated { PixelKeyboardModality.shared.set(navigation) }
            }
            return event
        }
    }

    private func set(_ value: Bool) {
        if isKeyboardNavigating != value { isKeyboardNavigating = value }
    }
}

/// The outline a focus ring follows.
public enum PixelFocusShape: Sendable {
    case capsule
    case circle
    case rounded(CGFloat)
}

/// Makes `content` Tab-focusable even with macOS keyboard navigation off (macOS 14+), runs
/// `action` on Space / Return, moves focus with the arrow keys, and draws the PixelOS focus ring.
/// `onHorizontalMove` lets a control use Left / Right itself (sliders); true is Right.
public struct PixelKeyboardFocus: ViewModifier {
    let shape: PixelFocusShape
    let action: (() -> Void)?
    var onHorizontalMove: ((Bool) -> Void)?

    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.pixelPalette) private var palette
    @ObservedObject private var modality = PixelKeyboardModality.shared
    @FocusState private var focused: Bool

    public init(shape: PixelFocusShape, action: (() -> Void)?, onHorizontalMove: ((Bool) -> Void)? = nil) {
        self.shape = shape
        self.action = action
        self.onHorizontalMove = onHorizontalMove
    }

    public func body(content: Content) -> some View {
        if #available(macOS 14.0, *) {
            content
                // The wrapped Button stays out of the key view loop, so there is one Tab stop
                // whether or not macOS keyboard navigation is on.
                .focusable(false)
                .focusable(isEnabled)
                .focusEffectDisabled()
                .focused($focused)
                .onKeyPress(keys: [.space, .return], phases: .down) { press in
                    guard isEnabled, let action,
                          press.modifiers.isDisjoint(with: [.command, .control, .option]) else { return .ignored }
                    action()
                    return .handled
                }
                .onMoveCommand(perform: move)
                .overlay {
                    ring
                        .opacity(focused && modality.isKeyboardNavigating ? 1 : 0)
                        .animation(PixelMotion.fastEffects, value: focused && modality.isKeyboardNavigating)
                        .allowsHitTesting(false)
                }
        } else {
            // macOS 13: buttons keep the system behaviour (focusable with keyboard navigation on).
            content
        }
    }

    private func move(_ direction: MoveCommandDirection) {
        switch direction {
        case .left where onHorizontalMove != nil: onHorizontalMove?(false)
        case .right where onHorizontalMove != nil: onHorizontalMove?(true)
        case .left, .up: NSApp.keyWindow?.selectPreviousKeyView(nil)
        case .right, .down: NSApp.keyWindow?.selectNextKeyView(nil)
        @unknown default: break
        }
    }

    @ViewBuilder
    private var ring: some View {
        let color = palette.onSurface.opacity(0.92)
        let gap: CGFloat = 3
        switch shape {
        case .capsule:
            Capsule().strokeBorder(color, lineWidth: 2).padding(-gap - 2)
        case .circle:
            Circle().strokeBorder(color, lineWidth: 2).padding(-gap - 2)
        case .rounded(let radius):
            RoundedRectangle(cornerRadius: radius + gap + 2, style: .continuous)
                .strokeBorder(color, lineWidth: 2)
                .padding(-gap - 2)
        }
    }
}

extension View {
    /// See `PixelKeyboardFocus`.
    public func pixelKeyboardFocus(_ shape: PixelFocusShape = .capsule, action: (() -> Void)? = nil,
                                   onHorizontalMove: ((Bool) -> Void)? = nil) -> some View {
        modifier(PixelKeyboardFocus(shape: shape, action: action, onHorizontalMove: onHorizontalMove))
    }
}

/// `.plain` buttons with keyboard focus (Space / Return, arrows, focus ring).
public struct PixelPlainButtonStyle: PrimitiveButtonStyle {
    public var focusShape: PixelFocusShape

    public init(focusShape: PixelFocusShape = .capsule) {
        self.focusShape = focusShape
    }

    public func makeBody(configuration: Configuration) -> some View {
        // Re-wraps the label in a plain Button so mouse presses behave natively; the outer
        // button's keyboard shortcut (if any) stays the only one.
        Button(role: configuration.role, action: configuration.trigger) { configuration.label }
            .buttonStyle(.plain)
            .keyboardShortcut(nil)
            .pixelKeyboardFocus(focusShape, action: configuration.trigger)
    }
}
