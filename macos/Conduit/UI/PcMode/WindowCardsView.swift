import AppKit
import ConduitHelpers
import SwiftUI

extension View {
    /// The body of a PC Mode popover, on the panel's one blur.
    func pcModePopoverBody() -> some View {
        padding(PcModeStyle.spaceLG)
            .background(PcModeStyle.container.opacity(0.95))
            .clipShape(RoundedRectangle(cornerRadius: PcModeStyle.radiusXL, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: PcModeStyle.radiusXL, style: .continuous)
                .strokeBorder(PcModeStyle.outline, lineWidth: 1))
            .environment(\.colorScheme, .dark)
    }
}

/// Open windows as cards: a live picture of each window that is fully visible, the app's icon for the
/// others. Used by the Overview (while pictures can be had) and by the window switcher.
struct WindowCardsView: View {
    /// Top first, or in the switcher's order.
    let entries: [TaskbarWindowEntry]
    /// The windows top first: what covers what.
    let stack: [PhoneTask]
    let selected: Int?
    let space: CGSize
    let maxHeight: CGFloat
    @ObservedObject var pictures: WindowPictureModel
    /// The Overview's window menu and close buttons.
    weak var actions: TaskbarActions?
    let onPick: (TaskbarWindowEntry) -> Void
    var onHover: ((TaskbarWindowEntry) -> Void)?

    private static let gap: CGFloat = 8
    private static let titleHeight: CGFloat = 24

    var body: some View {
        // Phone-shaped windows get a wider card, so that their title can be read.
        let aspects = entries.map { max(Double($0.window.bounds.width) / Double(max($0.window.bounds.height, 1)), 0.8) }
        let pad = PcModeStyle.spaceSM
        let layout = WindowCards.rows(aspects: aspects, width: space.width - 2 * pad, height: space.height - 2 * pad,
                                      gap: Self.gap + 2 * pad, chrome: Self.titleHeight + PcModeStyle.spaceXS, maxHeight: maxHeight)
        VStack(spacing: Self.gap) {
            ForEach(layout.rows, id: \.self) { row in
                HStack(spacing: Self.gap) {
                    ForEach(row, id: \.self) { i in
                        card(entries[i], size: layout.sizes[i])
                    }
                }
            }
        }
    }

    private func card(_ entry: TaskbarWindowEntry, size: CGSize) -> some View {
        let isSelected = entry.id == selected
        return Button {
            if let actions, NSEvent.modifierFlags.contains(.option) {
                actions.closeWindow(entry.window)
            } else {
                onPick(entry)
            }
        } label: {
            VStack(spacing: PcModeStyle.spaceXS) {
                HStack(spacing: PcModeStyle.spaceSM) {
                    TaskbarAppIcon(icon: entry.icon, size: 16)
                    Text(entry.label)
                        .font(PcModeStyle.labelMd)
                        .foregroundColor(PcModeStyle.onSurface)
                        .lineLimit(1)
                    Spacer(minLength: 0)
                }
                // Room for the close button.
                .padding(.trailing, actions == nil ? 0 : 24)
                .frame(width: size.width, height: Self.titleHeight)
                picture(entry, size: size)
            }
            .padding(PcModeStyle.spaceSM)
        }
        .buttonStyle(PcModeFlatButtonStyle(resting: isSelected ? PcModeStyle.containerHover : PcModeStyle.containerHigh,
                                           cornerRadius: PcModeStyle.radiusLG))
        .overlay(RoundedRectangle(cornerRadius: PcModeStyle.radiusLG, style: .continuous)
            .strokeBorder(isSelected ? PcModeStyle.active : .clear, lineWidth: 2)
            .allowsHitTesting(false))
        .overlay(alignment: .topTrailing) {
            if let actions {
                Button { actions.closeWindow(entry.window) } label: {
                    PixelIcon("close", size: 14)
                        .foregroundColor(PcModeStyle.onSurfaceVariant)
                        .frame(width: 24, height: 24)
                }
                .buttonStyle(PcModeFlatButtonStyle())
                .padding(PcModeStyle.spaceSM)
                .help("Close \(entry.label)")
                .accessibilityLabel("Close \(entry.label)")
            }
        }
        .modifier(CardMenu(entry: entry, actions: actions))
        .onHover { if $0 { onHover?(entry) } }
        .accessibilityLabel(entry.isMinimized ? "\(entry.label), minimized" : entry.label)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }

    private func picture(_ entry: TaskbarWindowEntry, size: CGSize) -> some View {
        ZStack {
            PcModeStyle.surface
            if let i = stack.firstIndex(where: { $0.taskId == entry.id }), let image = pictures.cut(stack, i) {
                Image(decorative: image, scale: 2)
                    .resizable()
                    .interpolation(.high)
                    .aspectRatio(contentMode: .fit)
            } else {
                VStack(spacing: PcModeStyle.spaceXS) {
                    TaskbarAppIcon(icon: entry.icon, size: min(max(size.height * 0.4, 24), 56))
                        .opacity(entry.isMinimized ? 0.45 : 1)
                    if entry.isMinimized && size.height >= 90 {
                        Text("Minimized")
                            .font(PcModeStyle.labelSm)
                            .foregroundColor(PcModeStyle.onSurfaceVariant)
                    }
                }
            }
        }
        .frame(width: size.width, height: size.height)
        .clipShape(RoundedRectangle(cornerRadius: PcModeStyle.radiusSM, style: .continuous))
    }
}

/// None at all in the switcher: its keys hold Control, and a click with Control asks for the menu.
private struct CardMenu: ViewModifier {
    let entry: TaskbarWindowEntry
    let actions: TaskbarActions?

    func body(content: Content) -> some View {
        if actions != nil {
            content.contextMenu { TaskbarWindowMenu(entry: entry, actions: actions) }
        } else {
            content
        }
    }
}

// MARK: - Switcher

/// What the window switcher shows while its keys are held.
@MainActor
final class WindowSwitcherModel: ObservableObject {
    @Published var entries: [TaskbarWindowEntry] = []
    @Published var stack: [PhoneTask] = []
    @Published var selected: Int?
    @Published var space = CGSize(width: 800, height: 400)
    var onPick: ((Int) -> Void)?
    var onHover: ((Int) -> Void)?

    func set<Value: Equatable>(_ keyPath: ReferenceWritableKeyPath<WindowSwitcherModel, Value>, _ value: Value) {
        if self[keyPath: keyPath] != value { self[keyPath: keyPath] = value }
    }
}

struct WindowSwitcherView: View {
    @ObservedObject var model: WindowSwitcherModel
    let pictures: WindowPictureModel

    var body: some View {
        WindowCardsView(entries: model.entries, stack: model.stack, selected: model.selected, space: model.space, maxHeight: 150,
                        pictures: pictures, onPick: { model.onPick?($0.id) }, onHover: { model.onHover?($0.id) })
            .pcModePopoverBody()
    }
}
