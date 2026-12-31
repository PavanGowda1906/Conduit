import AppKit
import ConduitHelpers
import SwiftUI

/// The command search (⌘K) and the sheets it opens, on top of the Workspace.
struct CommandBarHost: View {
    @EnvironmentObject private var env: AppEnvironment
    @ObservedObject var commands: WorkspaceCommands

    var body: some View {
        ZStack {
            if commands.isSearchOpen {
                CommandBarView(commands: commands.searchCommands(), isConnected: env.tunnel.state == .active, run: { act in
                    commands.isSearchOpen = false
                    // After the panel let go of the keyboard: what is picked may open a window of its own.
                    DispatchQueue.main.async { MainActor.assumeIsolated { commands.run(act) } }
                }, close: { commands.isSearchOpen = false })
                .modifier(SolidInGlass())
                .transition(.opacity)
            }
        }
        .animation(PixelMotion.fastEffects, value: commands.isSearchOpen)
        .sheet(item: $commands.sheet) { sheet in
            Group {
                switch sheet {
                case .sendToPhone: SendToPhoneSheet()
                case .recentClips: RecentClipsSheet(recent: env.clipboard.recent)
                case .whatsNew: WhatsNewSheet()
                case .callNumber: CallNumberSheet(starter: env.callStarter)
                case .phones: PhoneListView(isSheet: true) { commands.sheet = nil }.onExitCommand { commands.sheet = nil }
                }
            }
            .environmentObject(env)
            .modifier(SolidInGlass())
        }
    }
}

/// A search field over a list of everything Conduit can do. Keyboard first: ↑ and ↓ move, Return runs, Esc closes.
private struct CommandBarView: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.pixelSolidPalette) private var solid
    /// As they were when the search opened.
    let commands: [SearchCommand]
    let isConnected: Bool
    let run: (SearchCommand.Act) -> Void
    let close: () -> Void

    @State private var query = ""
    @State private var selected = 0

    var body: some View {
        let colors = solid ?? palette
        let found = CommandSearch.results(query, in: commands)
        ZStack(alignment: .top) {
            Color.black.opacity(colors.isDark ? 0.45 : 0.25)
                .ignoresSafeArea()
                .contentShape(Rectangle())
                .onTapGesture(perform: close)
                .accessibilityHidden(true)
            VStack(spacing: 0) {
                HStack(spacing: 12) {
                    PixelIcon("search", size: 20)
                        .foregroundStyle(colors.onSurfaceVariant)
                    CommandField(text: $query, placeholder: "Search, or type a phone number to call", color: NSColor(colors.onSurface), hint: NSColor(colors.onSurfaceVariant),
                                 move: { selected = CommandSearch.moved(selected, by: $0, count: found.count) },
                                 submit: { pick(found, selected) }, cancel: close)
                        .frame(height: 24)
                }
                .padding(.horizontal, 20)
                .frame(height: 56)
                Rectangle().fill(colors.outlineVariant.opacity(0.5)).frame(height: 1)
                if found.isEmpty {
                    Text("Nothing found. Try another word")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(colors.onSurfaceVariant)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 28)
                } else {
                    list(found)
                }
            }
            .frame(width: 580)
            .background(colors.surfaceContainerHigh, in: shape)
            .overlay(shape.strokeBorder(colors.outlineVariant.opacity(0.4), lineWidth: 1))
            .clipShape(shape)
            .shadow(color: .black.opacity(0.35), radius: 24, y: 10)
            .padding(.top, 76)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Search everything")
        }
        .environment(\.pixelPalette, colors)
        .onChange(of: query) { _ in selected = 0 }
    }

    private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: 26, style: .continuous) }

    private func list(_ found: [SearchCommand]) -> some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 2) {
                    ForEach(Array(found.enumerated()), id: \.element.id) { index, command in
                        CommandRow(command: command, isSelected: index == selected,
                                   subtitle: command.isEnabled ? command.subtitle : CommandSearch.reason(command, isConnected: isConnected)) { pick(found, index) }
                            .onHover { if $0 { selected = index } }
                            .id(command.id)
                    }
                }
                .padding(8)
            }
            .frame(height: min(CGFloat(found.count) * (CommandRow.height + 2) + 16, 412))
            .onChange(of: selected) { index in
                if found.indices.contains(index) { proxy.scrollTo(found[index].id) }
            }
        }
    }

    private func pick(_ found: [SearchCommand], _ index: Int) {
        guard found.indices.contains(index), found[index].isEnabled else {
            NSSound.beep()
            return
        }
        run(found[index].act)
    }
}

private struct CommandRow: View {
    static let height: CGFloat = 48

    @Environment(\.pixelPalette) private var palette
    let command: SearchCommand
    let isSelected: Bool
    let subtitle: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                PixelIcon(command.icon, size: 19, isFilled: isSelected)
                    .foregroundStyle(isSelected ? palette.onSecondaryContainer : palette.onSurfaceVariant)
                    .opacity(command.isEnabled ? 1 : 0.45)
                    .frame(width: 28)
                VStack(alignment: .leading, spacing: 1) {
                    Text(command.title)
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(isSelected ? palette.onSecondaryContainer : command.isEnabled ? palette.onSurface : palette.onSurfaceVariant)
                    // Why it can't be done now has to be readable.
                    Text(subtitle)
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(isSelected ? palette.onSecondaryContainer.opacity(0.8) : palette.onSurfaceVariant)
                }
                .lineLimit(1)
                Spacer(minLength: 8)
                if let keys = command.keys {
                    Text(keys)
                        .font(PixelTypography.numeric(12, weight: .medium))
                        .foregroundStyle(isSelected ? palette.onSecondaryContainer : palette.onSurfaceVariant)
                }
            }
            .padding(.horizontal, 12)
            .frame(height: Self.height)
            .background(isSelected ? palette.secondaryContainer : .clear, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .focusable(false)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }
}

/// A plain text field that hands ↑, ↓, Return and Esc on (SwiftUI's own keeps the arrows on macOS 13).
struct CommandField: NSViewRepresentable {
    @Binding var text: String
    let placeholder: String
    let color: NSColor
    let hint: NSColor
    let move: (Int) -> Void
    let submit: () -> Void
    let cancel: () -> Void

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> NSTextField {
        let field = FocusingField()
        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.font = PixelFonts.uiNSFont(size: 16, weight: .medium)
        field.lineBreakMode = .byTruncatingTail
        field.cell?.isScrollable = true
        field.setAccessibilityLabel(placeholder)
        field.delegate = context.coordinator
        return field
    }

    func updateNSView(_ field: NSTextField, context: Context) {
        context.coordinator.parent = self
        field.isEditable = context.environment.isEnabled
        field.textColor = color
        field.placeholderAttributedString = NSAttributedString(string: placeholder, attributes: [
            .foregroundColor: hint, .font: field.font ?? .systemFont(ofSize: 16),
        ])
        if field.stringValue != text { field.stringValue = text }
    }

    /// Takes the keyboard as soon as it is in a window.
    private final class FocusingField: NSTextField {
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            window?.makeFirstResponder(self)
        }
    }

    @MainActor
    final class Coordinator: NSObject, NSTextFieldDelegate {
        var parent: CommandField

        init(_ parent: CommandField) { self.parent = parent }

        func controlTextDidChange(_ notification: Notification) {
            guard let field = notification.object as? NSTextField else { return }
            parent.text = field.stringValue
        }

        func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
            switch selector {
            case #selector(NSResponder.moveUp(_:)): parent.move(-1)
            case #selector(NSResponder.moveDown(_:)): parent.move(1)
            case #selector(NSResponder.insertNewline(_:)): parent.submit()
            case #selector(NSResponder.cancelOperation(_:)): parent.cancel()
            default: return false
            }
            return true
        }
    }
}
