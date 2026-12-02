import AppKit
import Combine
import ConduitScrcpy

/// Shared environment holding all Slice 1–6 live stores. Instantiated once in `AppDelegate`
/// and injected into the workspace window via SwiftUI's `.environmentObject()`.
@MainActor
final class AppEnvironment: ObservableObject {
    let tunnel: TunnelModel
    let pairing: PairingController
    let notifications: NotificationStore
    let mounts: MountManager
    let clipboard: ClipboardController
    let screenshotHandoff: ScreenshotHandoffController
    let telemetry: TelemetryStore
    let scrcpy: ScrcpySessionManager
    let camera: CameraController
    let appCatalog: AppCatalogStore
    let fileBrowser: FileBrowserStore

    private var fileBrowserCancellable: AnyCancellable?

    init(tunnel: TunnelModel,
         pairing: PairingController? = nil,
         notifications: NotificationStore,
         mounts: MountManager,
         clipboard: ClipboardController,
         screenshotHandoff: ScreenshotHandoffController,
         telemetry: TelemetryStore,
         scrcpy: ScrcpySessionManager,
         camera: CameraController,
         appCatalog: AppCatalogStore,
         fileBrowser: FileBrowserStore) {
        self.tunnel = tunnel
        self.pairing = pairing ?? PairingController(tunnel: tunnel)
        self.notifications = notifications
        self.mounts = mounts
        self.clipboard = clipboard
        self.screenshotHandoff = screenshotHandoff
        self.telemetry = telemetry
        self.scrcpy = scrcpy
        self.camera = camera
        self.appCatalog = appCatalog
        self.fileBrowser = fileBrowser

        fileBrowserCancellable = fileBrowser.objectWillChange.sink { [weak self] _ in
            self?.objectWillChange.send()
        }
    }

    func notifyChanged() {
        objectWillChange.send()
    }
}
