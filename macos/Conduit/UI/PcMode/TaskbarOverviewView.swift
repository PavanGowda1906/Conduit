import AppKit
import ConduitHelpers
import SwiftUI

/// Overview popover (the nav pill's square): the windows open on the PC Mode display, top first.
/// Click focuses a window, ⌥-click or its close button closes it. Android's own Recents does
/// nothing on scrcpy displays (G7), so this is the task switcher.
struct TaskbarOverviewView: View {
    @ObservedObject var model: TaskbarModel
    unowned let extras: PcModeExtras
    @ObservedObject var pictures: WindowPictureModel

    static let width: CGFloat = 384
    private static let rowHeight: CGFloat = 44
    private static let maxVisibleRows = 8

    var body: some View {
        VStack(alignment: .leading, spacing: PcModeStyle.spaceMD) {
            HStack(alignment: .firstTextBaseline, spacing: PcModeStyle.spaceSM) {
                Text("Open Windows")
                    .font(PcModeStyle.titleMd)
                    .foregroundColor(PcModeStyle.onSurface)
                Text("\(model.windows.count)")
                    .font(PcModeStyle.monoSm)
                    .foregroundColor(PcModeStyle.onSurfaceVariant)
                Spacer(minLength: 0)
            }
            if model.windows.isEmpty {
                Text("No windows are open on the PC Mode display.")
                    .font(PcModeStyle.bodyMd)
                    .foregroundColor(PcModeStyle.onSurfaceVariant)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.vertical, PcModeStyle.spaceSM)
            } else if pictures.isOn {
                WindowCardsView(entries: model.windows, stack: model.windows.map(\.window), selected: model.focusedTaskId,
                                space: extras.overviewSpace, maxHeight: 240, pictures: pictures, actions: model.actions,
                                onPick: { model.actions?.focusWindow($0.window) })
            } else if model.windows.count > Self.maxVisibleRows {
                ScrollView(.vertical, showsIndicators: false) { rows }
                    .frame(height: CGFloat(Self.maxVisibleRows) * (Self.rowHeight + PcModeStyle.spaceXS))
            } else {
                rows
            }
            Text("Click to focus or restore · ⌥-click to close · right-click for more")
                .font(PcModeStyle.labelSm)
                .foregroundColor(PcModeStyle.onSurfaceVariant)
        }
        .padding(PcModeStyle.spaceLG)
        // Cards are as wide as they need to be.
        .frame(width: pictures.isOn && !model.windows.isEmpty ? nil : Self.width)
        .frame(minWidth: Self.width)
        .background(PcModeStyle.container.opacity(0.95))
        .clipShape(RoundedRectangle(cornerRadius: PcModeStyle.radiusXL, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: PcModeStyle.radiusXL, style: .continuous)
                .strokeBorder(PcModeStyle.outline, lineWidth: 1)
        )
        .environment(\.colorScheme, .dark)
    }

    private var rows: some View {
        VStack(spacing: PcModeStyle.spaceXS) {
            ForEach(model.windows) { entry in
                OverviewRow(entry: entry, height: Self.rowHeight, actions: model.actions)
            }
        }
    }
}

private struct OverviewRow: View {
    let entry: TaskbarWindowEntry
    let height: CGFloat
    weak var actions: TaskbarActions?

    var body: some View {
        HStack(spacing: PcModeStyle.spaceXS) {
            Button {
                if NSEvent.modifierFlags.contains(.option) {
                    actions?.closeWindow(entry.window)
                } else {
                    actions?.focusWindow(entry.window)
                }
            } label: {
                HStack(spacing: PcModeStyle.spaceTile) {
                    TaskbarAppIcon(icon: entry.icon, size: 22)
                        .opacity(entry.isMinimized ? 0.45 : 1)
                        .frame(width: 32, height: 32)
                        .background(RoundedRectangle(cornerRadius: PcModeStyle.radiusSM, style: .continuous)
                            .fill(PcModeStyle.containerHigh))
                    VStack(alignment: .leading, spacing: 2) {
                        Text(entry.label)
                            .font(PcModeStyle.labelMd)
                            .foregroundColor(PcModeStyle.onSurface)
                            .lineLimit(1)
                        Text(subtitle)
                            .font(PcModeStyle.monoSm)
                            .foregroundColor(PcModeStyle.onSurfaceVariant)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 0)
                    if entry.isFocused {
                        Circle().fill(PcModeStyle.active).frame(width: 6, height: 6)
                    }
                }
                .padding(.horizontal, PcModeStyle.spaceSM)
                .frame(height: height)
                .contentShape(Rectangle())
            }
            .buttonStyle(PcModeFlatButtonStyle(resting: entry.isFocused ? PcModeStyle.containerHigh : .clear,
                                               cornerRadius: PcModeStyle.radiusMD))
            .help(entry.isFocused ? "\(entry.label) (focused)" : "Focus \(entry.label)")

            Button {
                actions?.toggleMinimizeWindow(entry.window)
            } label: {
                PixelIcon(entry.isMinimized ? "open_in_new" : "minimize", size: 14)
                    .foregroundColor(PcModeStyle.onSurfaceVariant)
                    .frame(width: 28, height: 28)
            }
            .buttonStyle(PcModeFlatButtonStyle())
            .help(entry.isMinimized ? "Restore \(entry.label)" : "Minimize \(entry.label)")
            .accessibilityLabel(entry.isMinimized ? "Restore \(entry.label)" : "Minimize \(entry.label)")

            Button {
                actions?.toggleMaximizeWindow(entry.window)
            } label: {
                PixelIcon(entry.isMaximized ? "filter_none" : "crop_square", size: 14)
                    .foregroundColor(PcModeStyle.onSurfaceVariant)
                    .frame(width: 28, height: 28)
            }
            .buttonStyle(PcModeFlatButtonStyle())
            .help(entry.isMaximized ? "Restore the size of \(entry.label)" : "Maximize \(entry.label)")
            .accessibilityLabel(entry.isMaximized ? "Restore size of \(entry.label)" : "Maximize \(entry.label)")

            Button {
                actions?.closeWindow(entry.window)
            } label: {
                PixelIcon("close", size: 14)
                    .foregroundColor(PcModeStyle.onSurfaceVariant)
                    .frame(width: 28, height: 28)
            }
            .buttonStyle(PcModeFlatButtonStyle())
            .help("Close \(entry.label)")
            .accessibilityLabel("Close \(entry.label)")
        }
        .contextMenu { TaskbarWindowMenu(entry: entry, actions: actions) }
    }

    private var subtitle: String {
        let size = "\(entry.window.bounds.width) × \(entry.window.bounds.height)"
        if entry.isMinimized { return "Minimized · \(size)" }
        if entry.isMaximized { return entry.isFocused ? "Focused · Maximized" : "Maximized" }
        return entry.isFocused ? "Focused · \(size)" : size
    }
}

/// What a window's right-click menu offers, on a row and on a card.
struct TaskbarWindowMenu: View {
    let entry: TaskbarWindowEntry
    weak var actions: TaskbarActions?

    var body: some View {
        Button(entry.isMinimized ? "Restore" : "Focus") { actions?.focusWindow(entry.window) }
        Button("Minimize") { actions?.toggleMinimizeWindow(entry.window) }
            .disabled(entry.isMinimized)
        Button(entry.isMaximized ? "Restore Size" : "Maximize") { actions?.toggleMaximizeWindow(entry.window) }
        Divider()
        Button("Snap Left") { actions?.snapWindow(.left, window: entry.window) }
        Button("Snap Right") { actions?.snapWindow(.right, window: entry.window) }
        Divider()
        Button("Close") { actions?.closeWindow(entry.window) }
    }
}
