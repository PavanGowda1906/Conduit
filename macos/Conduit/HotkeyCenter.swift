import AppKit
import Carbon.HIToolbox
import ConduitHelpers

/// The PC Mode ⌃⌥ shortcuts (`PcModeHotkeys.bindings`) as Carbon hot keys. They are registered
/// only while the PC Mode context is active (`setEnabled(true)`), so the same keys work normally
/// in every other app the rest of the time. Hot keys reach Conduit even though scrcpy is the
/// active app, and before the key window sees them, so they also work while the App Drawer's
/// search field has focus.
///
/// A binding macOS refuses (for example ⌃⌥Space when it selects the next input source) lands in
/// `failedBindings` and is shown in the App Drawer tooltip; the others still work. Key events are
/// never logged.
@MainActor
final class HotkeyCenter {
    /// A registered shortcut was pressed.
    var onAction: ((PcModeHotkeyAction) -> Void)?
    /// `failedBindings` changed.
    var onFailedBindingsChange: (() -> Void)?

    private(set) var isEnabled = false
    /// Bindings that did not register the last time the shortcuts were enabled.
    private(set) var failedBindings: [PcModeHotkeyBinding] = []

    private var hotKeys: [EventHotKeyRef] = []
    private var handler: EventHandlerRef?

    /// The instance the Carbon callback reports to (there is one, owned by the PC Mode taskbar).
    private static weak var current: HotkeyCenter?

    /// Registers every binding (`true`) or unregisters them (`false`). Calling it again with the
    /// same value does nothing.
    func setEnabled(_ enabled: Bool) {
        guard enabled != isEnabled else { return }
        isEnabled = enabled
        if enabled { register() } else { unregister() }
    }

    /// App termination or the end of the taskbar: unregister and remove the event handler.
    func tearDown() {
        setEnabled(false)
        if let handler {
            RemoveEventHandler(handler)
            self.handler = nil
        }
        if Self.current === self { Self.current = nil }
    }

    // MARK: Carbon

    private func register() {
        guard installHandlerIfNeeded() else {
            setFailed(PcModeHotkeys.bindings)
            return
        }
        var failed: [PcModeHotkeyBinding] = []
        for binding in PcModeHotkeys.bindings {
            var ref: EventHotKeyRef?
            let id = EventHotKeyID(signature: OSType(PcModeHotkeys.signature), id: binding.id)
            let status = RegisterEventHotKey(binding.keyCode, binding.modifiers, id, GetApplicationEventTarget(), 0, &ref)
            if status == noErr, let ref {
                hotKeys.append(ref)
            } else {
                // eventHotKeyExistsErr: macOS or another app already owns this combination.
                failed.append(binding)
            }
        }
        setFailed(failed)
    }

    private func unregister() {
        for ref in hotKeys { UnregisterEventHotKey(ref) }
        hotKeys.removeAll()
    }

    private func installHandlerIfNeeded() -> Bool {
        Self.current = self
        if handler != nil { return true }
        var spec = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        var ref: EventHandlerRef?
        let status = InstallEventHandler(GetApplicationEventTarget(), pcModeHotKeyHandler, 1, &spec, nil, &ref)
        guard status == noErr, let ref else { return false }
        handler = ref
        return true
    }

    private func setFailed(_ list: [PcModeHotkeyBinding]) {
        guard list != failedBindings else { return }
        failedBindings = list
        onFailedBindingsChange?()
    }

    /// From the Carbon callback, on the main thread.
    fileprivate static func dispatch(id: UInt32) {
        guard let center = current, center.isEnabled, let action = PcModeHotkeys.action(forId: id) else { return }
        center.onAction?(action)
    }
}

/// Carbon hot key callback. No captures (it is a C function pointer); it reads the hot key id and
/// hands it to the main actor. Carbon delivers application-target events on the main thread.
private func pcModeHotKeyHandler(_ next: EventHandlerCallRef?, _ event: EventRef?,
                                 _ userData: UnsafeMutableRawPointer?) -> OSStatus {
    guard let event else { return OSStatus(eventNotHandledErr) }
    var hotKeyID = EventHotKeyID()
    let status = GetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
                                   nil, MemoryLayout<EventHotKeyID>.size, nil, &hotKeyID)
    guard status == noErr, hotKeyID.signature == OSType(PcModeHotkeys.signature) else {
        return OSStatus(eventNotHandledErr)
    }
    let id = hotKeyID.id
    MainActor.assumeIsolated {
        HotkeyCenter.dispatch(id: id)
    }
    return noErr
}
