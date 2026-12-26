import Combine
import Foundation

/// A user's choice for one action, stored only when it differs from the shipped default.
public enum ShortcutOverride: Equatable, Sendable {
    case combo(KeyCombo)
    /// Explicitly cleared, even though the action ships with a default.
    case unassigned
}

/// Result of `ShortcutStore.assign(_:to:)`.
public enum ShortcutAssignment: Equatable, Sendable {
    case saved
    /// The action already had that combo.
    case unchanged
    case invalid(ShortcutValidationError)
    /// Not saved: other actions in an overlapping scope use the combo. `reassign` takes it over.
    case conflict([ShortcutAction])
}

/// Keyboard shortcut bindings: shipped defaults (`ShortcutDefaults`) plus the user's overrides.
///
/// Only overrides are persisted (JSON in `UserDefaults`), including explicit unassignments, so a
/// default added in a later version reaches existing users unless they changed that action.
/// Entries for action ids this build does not know are kept as they are and written back.
/// `didChange` fires after every change, once the new bindings are readable.
@MainActor
public final class ShortcutStore: ObservableObject {
    public static let defaultsKey = DefaultsKey.shortcuts.rawValue

    @Published public private(set) var overrides: [ShortcutAction: ShortcutOverride] = [:]
    /// Fires after each change (`objectWillChange` fires before it).
    public let didChange = PassthroughSubject<Void, Never>()

    private let defaults: UserDefaults
    private let key: String
    private var unknownEntries: [String: StoredEntry] = [:]

    public init(defaults: UserDefaults = .standard, key: String = ShortcutStore.defaultsKey) {
        self.defaults = defaults
        self.key = key
        load()
    }

    // MARK: Reading

    /// The live binding: the override, else the default. nil is unassigned.
    public func combo(for action: ShortcutAction) -> KeyCombo? {
        switch overrides[action] {
        case .combo(let combo): return combo
        case .unassigned: return nil
        case nil: break
        }
        return waitingDefault(for: action) == nil ? ShortcutDefaults.combo(for: action) : nil
    }

    /// A shipped key that the user gave to other actions.
    public struct WaitingDefault: Equatable, Sendable {
        public let combo: KeyCombo
        public let holders: [ShortcutAction]

        public init(combo: KeyCombo, holders: [ShortcutAction]) {
            self.combo = combo
            self.holders = holders
        }
    }

    /// An untouched action whose default key the user gave away has no key until that one is free.
    /// Worked out here and never stored, so it is not mistaken for the user's choice.
    public func waitingDefault(for action: ShortcutAction) -> WaitingDefault? {
        guard overrides[action] == nil, let shipped = ShortcutDefaults.combo(for: action) else { return nil }
        let chosen: [ShortcutAction: KeyCombo] = overrides.compactMapValues { value in
            if case .combo(let combo) = value { return combo }
            return nil
        }
        let holders = ShortcutConflictChecker.conflicts(for: action, combo: shipped, in: chosen)
        return holders.isEmpty ? nil : WaitingDefault(combo: shipped, holders: holders)
    }

    /// Every assigned action and its combo.
    public var bindings: [ShortcutAction: KeyCombo] {
        var out: [ShortcutAction: KeyCombo] = [:]
        for action in ShortcutAction.allCases {
            if let combo = combo(for: action) { out[action] = combo }
        }
        return out
    }

    public func bindings(in scope: ShortcutScope) -> [ShortcutAction: KeyCombo] {
        bindings.filter { $0.key.scope == scope }
    }

    public func isCustomized(_ action: ShortcutAction) -> Bool {
        overrides[action] != nil
    }

    public var hasCustomizations: Bool { !overrides.isEmpty }

    // MARK: Changing

    /// Validates `combo` for the action's scope, then saves it unless another action in an
    /// overlapping scope already uses it.
    @discardableResult
    public func assign(_ combo: KeyCombo, to action: ShortcutAction) -> ShortcutAssignment {
        if let error = ShortcutConflictChecker.validate(combo, for: action.scope) { return .invalid(error) }
        if self.combo(for: action) == combo { return .unchanged }
        let conflicts = ShortcutConflictChecker.conflicts(for: action, combo: combo, in: bindings)
        guard conflicts.isEmpty else { return .conflict(conflicts) }
        write([action: combo])
        return .saved
    }

    /// Gives `combo` to `action` and unassigns every action in an overlapping scope that had it.
    @discardableResult
    public func reassign(_ combo: KeyCombo, to action: ShortcutAction) -> ShortcutAssignment {
        if let error = ShortcutConflictChecker.validate(combo, for: action.scope) { return .invalid(error) }
        var changes: [ShortcutAction: KeyCombo?] = [action: combo]
        for other in ShortcutConflictChecker.conflicts(for: action, combo: combo, in: bindings) {
            changes.updateValue(nil, forKey: other)
        }
        if changes.count == 1 && self.combo(for: action) == combo { return .unchanged }
        write(changes)
        return .saved
    }

    public func unassign(_ action: ShortcutAction) {
        guard combo(for: action) != nil || waitingDefault(for: action) != nil else { return }
        let cleared: KeyCombo? = nil
        write([action: cleared])
    }

    /// Back to the shipped default (which may itself be unassigned).
    public func reset(action: ShortcutAction) {
        guard overrides[action] != nil else { return }
        overrides[action] = nil
        persistAndNotify()
    }

    /// Every action back to its default. Entries for unknown action ids are dropped too.
    public func resetAll() {
        guard !overrides.isEmpty || !unknownEntries.isEmpty else { return }
        overrides = [:]
        unknownEntries = [:]
        persistAndNotify()
    }

    /// Applies `changes` (nil value: unassign), storing only what differs from the defaults.
    private func write(_ changes: [ShortcutAction: KeyCombo?]) {
        var next = overrides
        for (action, combo) in changes {
            let shipped = ShortcutDefaults.combo(for: action)
            if combo == shipped {
                next[action] = nil
            } else if let combo {
                next[action] = .combo(combo)
            } else {
                next[action] = .unassigned
            }
        }
        guard next != overrides else { return }
        overrides = next
        persistAndNotify()
    }

    // MARK: Persistence

    /// `{"version":1,"bindings":{"action.mirror":{"keyCode":46,"modifiers":256},"mirror.back":{"unassigned":true}}}`
    struct Stored: Codable {
        var version: Int
        var bindings: [String: StoredEntry]
    }

    struct StoredEntry: Codable, Equatable {
        var keyCode: UInt32?
        var modifiers: UInt32?
        var unassigned: Bool?

        init(_ value: ShortcutOverride) {
            switch value {
            case .combo(let combo):
                keyCode = combo.keyCode
                modifiers = combo.modifiers.rawValue
            case .unassigned:
                unassigned = true
            }
        }

        var value: ShortcutOverride? {
            if unassigned == true { return .unassigned }
            guard let keyCode, let modifiers, keyCode <= KeyCode.maxKeyCode else { return nil }
            return .combo(KeyCombo(keyCode: keyCode, modifiers: ShortcutModifiers(rawValue: modifiers)))
        }
    }

    private func load() {
        // Unreadable data counts as no overrides; it is only replaced on the next change.
        guard let data = defaults.data(forKey: key),
              let stored = try? JSONDecoder().decode(Stored.self, from: data) else { return }
        var loaded: [ShortcutAction: ShortcutOverride] = [:]
        for (id, entry) in stored.bindings {
            if let action = ShortcutAction(rawValue: id) {
                if let value = entry.value { loaded[action] = value }
            } else {
                unknownEntries[id] = entry
            }
        }
        // ⌘5 to ⌘7 in the old pill's order (Activity, Mirror, Settings) meant "the keys follow the
        // pill": they go on following it. Any other list is the user's own and stays.
        func cmd(_ digit: Int) -> ShortcutOverride { .combo(KeyCombo(KeyCode.digits[digit - 1], .command)) }
        if loaded[.showActivity] == cmd(5), loaded[.showMirror] == cmd(6), unknownEntries["nav.settings"]?.value == cmd(7) {
            loaded[.showActivity] = nil
            loaded[.showMirror] = nil
            unknownEntries["nav.settings"] = nil
        }
        overrides = loaded
    }

    private func persistAndNotify() {
        var entries = unknownEntries
        for (action, value) in overrides { entries[action.rawValue] = StoredEntry(value) }
        if entries.isEmpty {
            defaults.removeObject(forKey: key)
        } else if let data = try? JSONEncoder().encode(Stored(version: 1, bindings: entries)) {
            defaults.set(data, forKey: key)
        }
        didChange.send()
    }
}
