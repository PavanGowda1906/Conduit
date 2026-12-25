import AppKit
import Carbon.HIToolbox
import Combine
import ConduitHelpers

/// Mirror Mode and PC Mode shortcuts as Carbon hot keys. Only the active scope's bindings are
/// registered (`setActiveScope`): PC Mode's while its scrcpy window, taskbar or popovers are
/// frontmost, Mirror Mode's while the Mirror scrcpy window is, nothing otherwise, so the same
/// keys work normally in every other app. Hot keys reach Conduit even though scrcpy is the active
/// app, and before the key window sees them (so they also work while the App Drawer's search field
/// has focus).
///
/// Bindings come from `ShortcutStore` and are re-registered as soon as it changes. While the
/// Settings editor records a shortcut the hot keys are paused, so pressing a bound combo records
/// it instead of firing it. A combination macOS refuses (for example ⌃⌥Space when it selects the
/// next input source) lands in `failures`; the others still work. Key events are never logged.
@MainActor
final class HotkeyCenter {
    /// A registered shortcut was pressed.
    var onAction: ((ShortcutAction) -> Void)?
    /// Its key was let go (not reported when the shortcut was unregistered meanwhile).
    var onRelease: ((ShortcutAction) -> Void)?
    /// `failures` changed.
    var onFailuresChange: (() -> Void)?

    /// Only `ShortcutScope.usesSystemHotkeys` scopes; nil registers nothing.
    private(set) var activeScope: ShortcutScope?
    private(set) var isPaused = false
    /// Per scope: bound actions (with the combo tried) that did not register the last time that
    /// scope was active.
    private(set) var failures: [ShortcutScope: [ShortcutAction: KeyCombo]] = [:]

    private let store: ShortcutStore
    private var storeCancellable: AnyCancellable?
    private var hotKeys: [EventHotKeyRef] = []
    /// What is registered now, so a store change that leaves the active scope alone costs nothing.
    private var registeredBindings: [ShortcutAction: KeyCombo] = [:]
    private var handler: EventHandlerRef?

    /// The instance the Carbon callback reports to (AppDelegate owns the only one).
    private static weak var current: HotkeyCenter?

    init(store: ShortcutStore) {
        self.store = store
        storeCancellable = store.didChange.sink { [weak self] in self?.apply() }
    }

    func setActiveScope(_ scope: ShortcutScope?) {
        let next = scope.flatMap { $0.usesSystemHotkeys ? $0 : nil }
        guard next != activeScope else { return }
        activeScope = next
        apply()
    }

    /// Unregisters everything while `paused` (shortcut recording), then restores the active scope.
    func setPaused(_ paused: Bool) {
        guard paused != isPaused else { return }
        isPaused = paused
        apply()
    }

    /// App termination: unregister and remove the event handler.
    func tearDown() {
        storeCancellable = nil
        activeScope = nil
        apply()
        if let handler {
            RemoveEventHandler(handler)
            self.handler = nil
        }
        if Self.current === self { Self.current = nil }
    }

    // MARK: Carbon

    /// Registers exactly the active scope's bindings (none while paused).
    private func apply() {
        let wanted: [ShortcutAction: KeyCombo]
        if let scope = activeScope, !isPaused {
            wanted = store.bindings(in: scope)
        } else {
            wanted = [:]
        }
        guard wanted != registeredBindings else { return }
        unregisterAll()
        registeredBindings = wanted
        guard let scope = activeScope, !isPaused else { return }
        guard !wanted.isEmpty else {
            setFailures([:], for: scope)
            return
        }
        guard installHandlerIfNeeded() else {
            setFailures(wanted, for: scope)
            return
        }
        var failed: [ShortcutAction: KeyCombo] = [:]
        // allCases order: when two actions share a combo the first one wins, every run.
        for action in ShortcutAction.allCases {
            guard let combo = wanted[action] else { continue }
            var ref: EventHotKeyRef?
            let id = EventHotKeyID(signature: OSType(ShortcutDefaults.hotkeySignature), id: action.hotkeyId)
            let status = RegisterEventHotKey(combo.keyCode, combo.carbonModifiers, id, GetApplicationEventTarget(), 0, &ref)
            if status == noErr, let ref {
                hotKeys.append(ref)
            } else {
                // eventHotKeyExistsErr: macOS or another app already owns this combination.
                failed[action] = combo
            }
        }
        setFailures(failed, for: scope)
    }

    private func unregisterAll() {
        for ref in hotKeys { UnregisterEventHotKey(ref) }
        hotKeys.removeAll()
    }

    private func installHandlerIfNeeded() -> Bool {
        Self.current = self
        if handler != nil { return true }
        let kinds = [kEventHotKeyPressed, kEventHotKeyReleased]
        let specs = kinds.map { EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32($0)) }
        var ref: EventHandlerRef?
        let status = InstallEventHandler(GetApplicationEventTarget(), conduitHotKeyHandler, specs.count, specs, nil, &ref)
        guard status == noErr, let ref else { return false }
        handler = ref
        return true
    }

    private func setFailures(_ list: [ShortcutAction: KeyCombo], for scope: ShortcutScope) {
        guard failures[scope, default: [:]] != list else { return }
        failures[scope] = list
        onFailuresChange?()
    }

    /// From the Carbon callback, on the main thread.
    fileprivate static func dispatch(id: UInt32, released: Bool) {
        guard let center = current, !center.isPaused, let scope = center.activeScope,
              let action = ShortcutAction(hotkeyId: id), action.scope == scope,
              center.registeredBindings[action] != nil else { return }
        if released { center.onRelease?(action) } else { center.onAction?(action) }
    }
}

/// Carbon hot key callback. No captures (it is a C function pointer); it reads the hot key id and
/// hands it to the main actor. Carbon delivers application-target events on the main thread.
private func conduitHotKeyHandler(_ next: EventHandlerCallRef?, _ event: EventRef?,
                                  _ userData: UnsafeMutableRawPointer?) -> OSStatus {
    guard let event else { return OSStatus(eventNotHandledErr) }
    var hotKeyID = EventHotKeyID()
    let status = GetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
                                   nil, MemoryLayout<EventHotKeyID>.size, nil, &hotKeyID)
    guard status == noErr, hotKeyID.signature == OSType(ShortcutDefaults.hotkeySignature) else {
        return OSStatus(eventNotHandledErr)
    }
    let id = hotKeyID.id
    let released = GetEventKind(event) == UInt32(kEventHotKeyReleased)
    MainActor.assumeIsolated {
        HotkeyCenter.dispatch(id: id, released: released)
    }
    return noErr
}
