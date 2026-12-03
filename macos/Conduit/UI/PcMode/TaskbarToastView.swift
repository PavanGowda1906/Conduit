import AppKit
import SwiftUI

/// What the taskbar toast says. Memory only.
@MainActor
final class TaskbarToastModel: ObservableObject {
    @Published private(set) var message = ""
    /// Text column width: the message's one-line width, capped so long messages wrap to two lines.
    @Published private(set) var textWidth: CGFloat = 120

    static let maxTextWidth: CGFloat = 440

    func set(_ text: String) {
        message = text
        let measured = (text as NSString).size(withAttributes: [.font: NSFont.systemFont(ofSize: 12, weight: .medium)]).width
        textWidth = min(ceil(measured) + 12, Self.maxTextWidth)
    }
}

/// A failed PC Mode action, in a dark pill above the taskbar: error glyph and up to two lines.
/// Observes only `TaskbarToastModel`; the panel's single NSVisualEffectView is the only blur.
struct TaskbarToastView: View {
    @ObservedObject var model: TaskbarToastModel

    var body: some View {
        HStack(spacing: PcModeStyle.spaceSM) {
            PixelIcon("error", size: 16, isFilled: true)
                .foregroundColor(PcModeStyle.onSurface)
            Text(model.message)
                .font(PcModeStyle.labelMd)
                .foregroundColor(PcModeStyle.onSurface)
                .lineLimit(2)
                .multilineTextAlignment(.leading)
                .frame(width: model.textWidth, alignment: .leading)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.horizontal, PcModeStyle.spaceLG)
        .padding(.vertical, PcModeStyle.spaceSM + 2)
        .frame(minHeight: 40)
        .background(RoundedRectangle(cornerRadius: 20, style: .continuous).fill(PcModeStyle.containerHigh.opacity(0.96)))
        .overlay(RoundedRectangle(cornerRadius: 20, style: .continuous).strokeBorder(PcModeStyle.outline, lineWidth: 1))
        .environment(\.colorScheme, .dark)
        .accessibilityElement(children: .combine)
    }
}
