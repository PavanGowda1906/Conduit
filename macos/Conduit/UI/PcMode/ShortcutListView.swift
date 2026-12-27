import ConduitHelpers
import SwiftUI

/// The list of PC Mode shortcuts with the user's own keys.
@MainActor
final class ShortcutListModel: ObservableObject {
    @Published private(set) var bindings: [ShortcutAction: KeyCombo] = [:]
    @Published private(set) var unavailable: Set<ShortcutAction> = []
    /// The list scrolls beyond this.
    @Published private(set) var maxHeight: CGFloat = 480
    var onChange: (() -> Void)?

    func update(bindings: [ShortcutAction: KeyCombo], unavailable: Set<ShortcutAction>) {
        if self.bindings != bindings { self.bindings = bindings }
        if self.unavailable != unavailable { self.unavailable = unavailable }
    }

    func fit(_ height: CGFloat) {
        if maxHeight != height { maxHeight = height }
    }
}

struct ShortcutListView: View {
    @ObservedObject var model: ShortcutListModel
    @State private var listHeight: CGFloat = 480

    static let width: CGFloat = 760

    var body: some View {
        VStack(alignment: .leading, spacing: PcModeStyle.spaceLG) {
            HStack {
                Text("Keyboard and Trackpad")
                    .font(PcModeStyle.titleMd)
                    .foregroundColor(PcModeStyle.onSurface)
                Spacer(minLength: 0)
                Button { model.onChange?() } label: {
                    Text("Change…")
                        .font(PcModeStyle.labelMd)
                        .foregroundColor(PcModeStyle.onSurface)
                        .padding(.horizontal, PcModeStyle.spaceMD)
                        .frame(height: 28)
                }
                .buttonStyle(PcModeFlatButtonStyle(resting: PcModeStyle.containerHigh))
                .help("Open Conduit Settings; the keys are under Keyboard Shortcuts")
            }
            ScrollView(.vertical) {
                HStack(alignment: .top, spacing: PcModeStyle.spaceXL) {
                    VStack(alignment: .leading, spacing: PcModeStyle.spaceLG) {
                        group(.go)
                        group(.windows)
                    }
                    VStack(alignment: .leading, spacing: PcModeStyle.spaceLG) {
                        group(.layouts)
                        group(.phone)
                        pointer
                    }
                }
                .background(GeometryReader { proxy in
                    Color.clear.preference(key: ShortcutListHeightKey.self, value: proxy.size.height)
                })
            }
            .frame(height: min(listHeight, model.maxHeight))
            .onPreferenceChange(ShortcutListHeightKey.self) { if $0 > 0, $0 != listHeight { listHeight = $0 } }
            Text("All other keys go to the app on the phone.")
                .font(PcModeStyle.labelSm)
                .foregroundColor(PcModeStyle.onSurfaceVariant)
        }
        .frame(width: Self.width - 2 * PcModeStyle.spaceLG)
        .pcModePopoverBody()
    }

    private func group(_ group: PcModeShortcutList.Group) -> some View {
        section(group.title) {
            ForEach(PcModeShortcutList.rows(group, bindings: model.bindings, unavailable: model.unavailable)) { row in
                line(row.action.title) { keys(row) }
            }
        }
    }

    private var pointer: some View {
        section("Mouse and Trackpad") {
            ForEach(PcModeShortcutList.pointer, id: \.how) { row in
                line(row.what) {
                    Text(row.how)
                        .font(PcModeStyle.labelSm)
                        .foregroundColor(PcModeStyle.onSurfaceVariant)
                }
            }
        }
    }

    private func section<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: PcModeStyle.spaceXS) {
            Text(title)
                .font(PcModeStyle.titleSm)
                .foregroundColor(PcModeStyle.onSurfaceVariant)
                .accessibilityAddTraits(.isHeader)
            content()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func line<Right: View>(_ text: String, @ViewBuilder right: () -> Right) -> some View {
        HStack(spacing: PcModeStyle.spaceSM) {
            Text(text)
                .font(PcModeStyle.bodyMd)
                .foregroundColor(PcModeStyle.onSurface)
                .lineLimit(1)
            Spacer(minLength: PcModeStyle.spaceSM)
            right()
                .fixedSize()
        }
        .frame(height: 24)
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private func keys(_ row: PcModeShortcutList.Row) -> some View {
        if row.keys.isEmpty {
            Text("Not set")
                .font(PcModeStyle.labelSm)
                .foregroundColor(PcModeStyle.onSurfaceVariant.opacity(0.7))
        } else {
            HStack(spacing: PcModeStyle.spaceXS) {
                if row.isUnavailable {
                    PixelIcon("warning", size: 14)
                        .foregroundColor(PcModeStyle.onSurfaceVariant)
                        .accessibilityLabel("Used by macOS or another app")
                }
                ForEach(row.keys.indices, id: \.self) { i in
                    Text(row.keys[i])
                        .font(PcModeStyle.monoSm)
                        .foregroundColor(PcModeStyle.onSurface)
                        .padding(.horizontal, 6)
                        .frame(minWidth: 22, minHeight: 20)
                        .background(RoundedRectangle(cornerRadius: 6, style: .continuous).fill(PcModeStyle.containerHigh))
                        .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).strokeBorder(PcModeStyle.outline, lineWidth: 1))
                        .opacity(row.isUnavailable ? 0.45 : 1)
                }
            }
            .help(row.isUnavailable ? "macOS or another app already uses these keys" : "")
        }
    }
}

private struct ShortcutListHeightKey: PreferenceKey {
    static let defaultValue: CGFloat = 0

    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = max(value, nextValue())
    }
}
