import AppKit
import ConduitHelpers
import SwiftUI

/// Records one shortcut for the Settings editor with an AppKit local event monitor, so modifier
/// chords, arrows, function keys and Space all arrive (SwiftUI text input would eat some of them,
/// and menu key equivalents would fire). Keys are swallowed while recording; Carbon hot keys pause
/// through `WorkspaceCommands.isRecordingShortcut`. Esc cancels, Delete clears, a click elsewhere or
/// leaving the window cancels. Key events are never logged or stored.
@MainActor
final class ShortcutRecorder: ObservableObject {
    enum Outcome {
        case combo(KeyCombo)
        case cancel
        case clear
    }

    @Published private(set) var action: ShortcutAction?
    /// Modifiers held right now, shown live in the pill.
    @Published private(set) var heldModifiers: ShortcutModifiers = []

    private var monitor: Any?
    private var observers: [NSObjectProtocol] = []
    private var handler: ((Outcome) -> Void)?
    private weak var commands: WorkspaceCommands?
    /// A click ended recording; the same click landing on that pill must not start it again.
    private var clickCancel: (action: ShortcutAction, at: Date)?

    /// `handler` gets every chord (call `stop()` once one is accepted), and Esc / Delete / clicks
    /// after recording stopped.
    func start(_ action: ShortcutAction, commands: WorkspaceCommands, handler: @escaping (Outcome) -> Void) {
        if let c = clickCancel, c.action == action, Date().timeIntervalSince(c.at) < 0.4 {
            clickCancel = nil
            return
        }
        stop()
        self.action = action
        self.handler = handler
        self.commands = commands
        heldModifiers = []
        commands.isRecordingShortcut = true
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .flagsChanged, .leftMouseDown, .rightMouseDown]) { [weak self] event in
            // Plain values only cross into the main actor (NSEvent is not Sendable).
            let input = RecordedInput(type: event.type, keyCode: UInt32(event.keyCode),
                                      modifiers: ShortcutModifiers(eventFlags: event.modifierFlags),
                                      isRepeat: event.type == .keyDown && event.isARepeat)
            let swallow = MainActor.assumeIsolated { self?.handle(input) ?? false }
            return swallow ? nil : event
        }
        let center = NotificationCenter.default
        for name in [NSApplication.didResignActiveNotification, NSWindow.didResignKeyNotification] {
            observers.append(center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.finish(.cancel) }
            })
        }
    }

    func stop() {
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
        observers.forEach { NotificationCenter.default.removeObserver($0) }
        observers.removeAll()
        handler = nil
        if action != nil { action = nil }
        if !heldModifiers.isEmpty { heldModifiers = [] }
        commands?.isRecordingShortcut = false
    }

    private func finish(_ outcome: Outcome) {
        let handler = self.handler
        stop()
        handler?(outcome)
    }

    private struct RecordedInput: Sendable {
        let type: NSEvent.EventType
        let keyCode: UInt32
        let modifiers: ShortcutModifiers
        let isRepeat: Bool
    }

    /// true: the event is consumed (every key while recording).
    private func handle(_ input: RecordedInput) -> Bool {
        switch input.type {
        case .flagsChanged:
            heldModifiers = input.modifiers
            return false
        case .keyDown:
            guard !input.isRepeat else { return true }
            if input.modifiers.isEmpty && input.keyCode == KeyCode.escape {
                finish(.cancel)
            } else if input.modifiers.isEmpty && (input.keyCode == KeyCode.delete || input.keyCode == KeyCode.forwardDelete) {
                finish(.clear)
            } else {
                handler?(.combo(KeyCombo(input.keyCode, input.modifiers)))
            }
            return true
        default:
            if let action { clickCancel = (action, Date()) }
            finish(.cancel)
            return false
        }
    }
}

/// Settings › Keyboard Shortcuts: every bindable action by scope, with search, in-place recording,
/// clear and per-row reset, conflict warnings with one-click Reassign, and Reset to Defaults.
struct KeyboardShortcutsSection: View {
    static let scrollID = "settings.keyboardShortcuts"

    @EnvironmentObject private var env: AppEnvironment

    var body: some View {
        KeyboardShortcutsEditor(commands: env.commands)
            .id(Self.scrollID)
    }
}

private struct KeyboardShortcutsEditor: View {
    @ObservedObject var commands: WorkspaceCommands
    @Environment(\.pixelPalette) private var palette
    @ObservedObject private var store = ShortcutStore.shared
    @StateObject private var recorder = ShortcutRecorder()
    @State private var query = ""
    @State private var pending: PendingReassign?
    @State private var rowErrors: [ShortcutAction: String] = [:]
    @State private var confirmingResetAll = false
    @FocusState private var searchFocused: Bool

    /// A recorded combo another action already uses, waiting for Reassign or Cancel.
    struct PendingReassign: Equatable {
        let action: ShortcutAction
        let combo: KeyCombo
        let others: [ShortcutAction]
    }

    var body: some View {
        let bindings = store.bindings
        let conflicts = ShortcutConflictChecker.allConflicts(in: bindings)
        let unavailable = commands.unavailableHotkeys
        let groups = ShortcutScope.allCases.map { scope in
            (scope, ShortcutAction.actions(in: scope).filter { $0.matches(query: query, combo: bindings[$0]) })
        }

        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("KEYBOARD SHORTCUTS")
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(palette.onSurfaceVariant)
                Spacer()
                PixelPillButton("Reset to Defaults", icon: "restart_alt", role: .tonal, height: 32) {
                    confirmingResetAll = true
                }
                .disabled(!store.hasCustomizations)
            }

            searchField

            ForEach(groups, id: \.0) { scope, actions in
                if !actions.isEmpty {
                    scopeHeader(scope)
                    PixelSegmentedGroup {
                        ForEach(Array(actions.enumerated()), id: \.element) { index, action in
                            row(action, combo: bindings[action], conflicts: conflicts[action] ?? [],
                                unavailable: unavailable.contains(action),
                                position: .position(index: index, count: actions.count))
                        }
                    }
                }
            }

            if groups.allSatisfy({ $0.1.isEmpty }) {
                PixelGroupRow(position: .single) {
                    HStack(spacing: 14) {
                        badge("search", highlighted: false)
                        Text("No shortcuts match “\(query)”")
                            .font(PixelTypography.bodyMedium)
                            .foregroundStyle(palette.onSurfaceVariant)
                        Spacer()
                    }
                }
            }

            Text("Click a shortcut (or focus it and press Space) to record a new one. Esc cancels, Delete clears it. Mirror Mode and PC Mode shortcuts only work while their window is frontmost, so they can reuse keys other apps need.")
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)
                .padding(.horizontal, 4)
        }
        .onReceive(commands.requests) { request in
            guard request == .focusSearch(.settings) else { return }
            _ = commands.takePendingFocusSearch(in: .settings)
            searchFocused = true
        }
        .onAppear {
            // A ⌘F asked for before this view existed (A2). Taken on the next turn, after
            // SettingsView's own onAppear has seen it and scrolled here.
            DispatchQueue.main.async {
                if commands.takePendingFocusSearch(in: .settings) { searchFocused = true }
            }
        }
        .onDisappear { recorder.stop() }
        .alert("Reset all keyboard shortcuts?", isPresented: $confirmingResetAll) {
            Button("Reset", role: .destructive) {
                recorder.stop()
                pending = nil
                rowErrors = [:]
                store.resetAll()
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Every shortcut goes back to Conduit's default, and the ones you cleared are assigned again.")
        }
    }

    // MARK: - Search

    private var searchField: some View {
        HStack(spacing: 10) {
            PixelIcon("search", size: 19)
                .foregroundStyle(palette.onSurfaceVariant)
            TextField("Search shortcuts, actions or keys…", text: $query)
                .textFieldStyle(.plain)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurface)
                .focused($searchFocused)
            if !query.isEmpty {
                Button { query = "" } label: {
                    PixelIcon("close", size: 16)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                .buttonStyle(PixelPlainButtonStyle(focusShape: .circle))
                .help("Clear search")
            }
        }
        .padding(.horizontal, 16)
        .frame(height: 44)
        .pixelSurface(palette.surfaceContainerHigh, in: Capsule())
    }

    private func scopeHeader(_ scope: ShortcutScope) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(scope.title)
                .font(PixelTypography.labelLarge)
                .foregroundStyle(palette.onSurface)
            Text(scope.subtitle)
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)
        }
        .padding(.horizontal, 4)
        .padding(.top, 8)
    }

    // MARK: - Rows

    @ViewBuilder
    private func row(_ action: ShortcutAction, combo: KeyCombo?, conflicts: [ShortcutAction], unavailable: Bool,
                     position: PixelSegmentPosition) -> some View {
        let isRecording = recorder.action == action
        let pendingHere = pending?.action == action ? pending : nil
        PixelGroupRow(position: position, padding: EdgeInsets(top: 10, leading: 16, bottom: 10, trailing: 14)) {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 14) {
                    badge(action.icon, highlighted: combo != nil)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(action.title)
                            .font(PixelTypography.titleMedium)
                            .foregroundStyle(palette.onSurface)
                        if let status = statusLine(action, combo: combo, conflicts: conflicts, unavailable: unavailable,
                                                   isRecording: isRecording) {
                            Text(status.text)
                                .font(PixelTypography.labelMedium)
                                .foregroundStyle(status.isWarning ? palette.error : palette.onSurfaceVariant)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    Spacer(minLength: 8)
                    if !conflicts.isEmpty, let combo, pendingHere == nil, !isRecording {
                        PixelPillButton("Reassign", role: .surface, height: 30) {
                            store.reassign(combo, to: action)
                        }
                        .help("Keep \(combo.displayString) here and unassign it from \(Self.names(conflicts))")
                    }
                    if let waiting = store.waitingDefault(for: action), pendingHere == nil, !isRecording {
                        PixelPillButton("Reassign", role: .surface, height: 30) {
                            store.reassign(waiting.combo, to: action)
                        }
                        .help("Use \(waiting.combo.displayString) here and unassign it from \(Self.names(waiting.holders))")
                    }
                    if store.isCustomized(action) && !isRecording {
                        iconButton("restart_alt", help: "Restore default (\(ShortcutDefaults.combo(for: action)?.displayString ?? "Unassigned"))") {
                            rowErrors[action] = nil
                            if pending?.action == action { pending = nil }
                            store.reset(action: action)
                        }
                    }
                    if combo != nil && !isRecording {
                        iconButton("close", help: "Clear shortcut") {
                            rowErrors[action] = nil
                            store.unassign(action)
                        }
                    }
                    shortcutPill(action, combo: combo, isRecording: isRecording,
                                 isWarning: !conflicts.isEmpty || unavailable)
                }
                if let pendingHere {
                    reassignCard(pendingHere)
                }
            }
        }
        .animation(PixelMotion.fastSpatial, value: isRecording)
        .animation(PixelMotion.fastSpatial, value: pendingHere)
    }

    private struct Status {
        let text: String
        let isWarning: Bool
    }

    private func statusLine(_ action: ShortcutAction, combo: KeyCombo?, conflicts: [ShortcutAction], unavailable: Bool,
                            isRecording: Bool) -> Status? {
        if let error = rowErrors[action] { return Status(text: error, isWarning: true) }
        if isRecording {
            return Status(text: "Press the new shortcut · Esc cancels · Delete clears", isWarning: false)
        }
        if !conflicts.isEmpty, let combo {
            return Status(text: "\(combo.displayString) is also assigned to \(Self.names(conflicts))", isWarning: true)
        }
        if unavailable, let combo {
            return Status(text: "macOS or another app already uses \(combo.displayString); pick another", isWarning: true)
        }
        if let waiting = store.waitingDefault(for: action) {
            return Status(text: "Its default, \(waiting.combo.displayString), is assigned to \(Self.names(waiting.holders))",
                          isWarning: false)
        }
        return nil
    }

    private func shortcutPill(_ action: ShortcutAction, combo: KeyCombo?, isRecording: Bool, isWarning: Bool) -> some View {
        let label: String
        if isRecording {
            label = recorder.heldModifiers.isEmpty ? "Recording…" : recorder.heldModifiers.symbols + "…"
        } else {
            label = combo?.displayString ?? "Unassigned"
        }
        return Button {
            if isRecording {
                recorder.stop()
                rowErrors[action] = nil
            } else {
                record(action)
            }
        } label: {
            HStack(spacing: 6) {
                if isRecording {
                    PixelIcon("keyboard", size: 15, isFilled: true)
                        .transition(.scale(scale: 0.5).combined(with: .opacity))
                }
                Text(label)
                    .font(combo == nil && !isRecording ? PixelTypography.labelMedium : PixelTypography.numeric(13, weight: .semibold))
                    .lineLimit(1)
                    .fixedSize()
            }
            .foregroundStyle(pillForeground(combo: combo, isRecording: isRecording, isWarning: isWarning))
            .padding(.horizontal, 14)
            .frame(minWidth: 112)
            .frame(height: 34)
            .background(isRecording ? palette.primaryContainer : palette.surfaceContainerLow, in: Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(PixelTactileButtonStyle(pressedScale: 0.96))
        .help(isRecording ? "Press the new shortcut. Esc cancels, Delete clears."
              : "Click to record a shortcut for \(action.title)")
        .accessibilityLabel("\(action.title) shortcut: \(combo?.displayString ?? "Unassigned")")
    }

    private func pillForeground(combo: KeyCombo?, isRecording: Bool, isWarning: Bool) -> Color {
        if isRecording { return palette.onPrimaryContainer }
        if combo == nil { return palette.onSurfaceVariant }
        return isWarning ? palette.error : palette.onSurface
    }

    private func reassignCard(_ p: PendingReassign) -> some View {
        HStack(spacing: 12) {
            PixelIcon("warning", size: 18, isFilled: true)
                .foregroundStyle(palette.onErrorContainer)
            Text("\(p.combo.displayString) is already used by \(Self.names(p.others, withScope: true)).")
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onErrorContainer)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 8)
            PixelPillButton("Cancel", role: .surface, height: 32) {
                pending = nil
            }
            PixelPillButton("Reassign", icon: "swap_vert", role: .primary, height: 32) {
                store.reassign(p.combo, to: p.action)
                pending = nil
            }
            .help("Use \(p.combo.displayString) for \(p.action.title) and unassign it from \(Self.names(p.others))")
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(palette.errorContainer, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        .transition(.opacity.combined(with: .scale(scale: 0.98, anchor: .top)))
    }

    // MARK: - Recording

    private func record(_ action: ShortcutAction) {
        pending = nil
        rowErrors[action] = nil
        recorder.start(action, commands: commands) { outcome in
            switch outcome {
            case .cancel:
                rowErrors[action] = nil
            case .clear:
                rowErrors[action] = nil
                store.unassign(action)
            case .combo(let combo):
                switch store.assign(combo, to: action) {
                case .saved, .unchanged:
                    recorder.stop()
                    rowErrors[action] = nil
                case .invalid(let error):
                    // Stays in recording mode for another try.
                    rowErrors[action] = error.message
                case .conflict(let others):
                    recorder.stop()
                    rowErrors[action] = nil
                    pending = PendingReassign(action: action, combo: combo, others: others)
                }
            }
        }
    }

    // MARK: - Pieces

    private static func names(_ actions: [ShortcutAction], withScope: Bool = false) -> String {
        actions.map { withScope ? "\($0.title) (\($0.scope.title))" : $0.title }.joined(separator: ", ")
    }

    private func badge(_ icon: String, highlighted: Bool) -> some View {
        ZStack {
            Circle()
                .fill(palette.surfaceContainerLow)
                .frame(width: 40, height: 40)
            PixelIcon(icon, size: 19, isFilled: highlighted)
                .foregroundStyle(highlighted ? palette.primary : palette.onSurfaceVariant)
        }
    }

    private func iconButton(_ icon: String, help: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Circle()
                .fill(palette.surfaceContainerLow)
                .frame(width: 30, height: 30)
                .overlay {
                    PixelIcon(icon, size: 16)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
        }
        .buttonStyle(PixelTactileButtonStyle(pressedScale: 0.92))
        .help(help)
        .accessibilityLabel(help)
    }
}
