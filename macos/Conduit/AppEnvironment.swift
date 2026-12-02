import AppKit
import Combine
import ConduitScrcpy

/// Shared environment holding all live Slice 1–7.3 stores and the PixelOS Monet theme store.
/// Instantiated once in `AppDelegate` and injected into the workspace window via `.environmentObject()`.
@MainActor
final class AppEnvironment: ObservableObject {
    let tunnel: TunnelModel
    let notifications: NotificationStore
    let mounts: MountManager
    let clipboard: ClipboardController
    let screenshotHandoff: ScreenshotHandoffController
    let telemetry: TelemetryStore
    let scrcpy: ScrcpySessionManager
    let camera: CameraController
    let appCatalog: AppCatalogStore
    let fileBrowser: FileBrowserStore
    let theme: PixelThemeStore

    private var fileBrowserCancellable: AnyCancellable?
    private var themeCancellable: AnyCancellable?

    init(tunnel: TunnelModel,
         notifications: NotificationStore,
         mounts: MountManager,
         clipboard: ClipboardController,
         screenshotHandoff: ScreenshotHandoffController,
         telemetry: TelemetryStore,
         scrcpy: ScrcpySessionManager,
         camera: CameraController,
         appCatalog: AppCatalogStore,
         fileBrowser: FileBrowserStore,
         theme: PixelThemeStore) {
        self.tunnel = tunnel
        self.notifications = notifications
        self.mounts = mounts
        self.clipboard = clipboard
        self.screenshotHandoff = screenshotHandoff
        self.telemetry = telemetry
        self.scrcpy = scrcpy
        self.camera = camera
        self.appCatalog = appCatalog
        self.fileBrowser = fileBrowser
        self.theme = theme

        fileBrowserCancellable = fileBrowser.objectWillChange.sink { [weak self] _ in
            self?.objectWillChange.send()
        }
        themeCancellable = theme.objectWillChange.sink { [weak self] _ in
            self?.objectWillChange.send()
        }
    }

    func notifyChanged() {
        objectWillChange.send()
    }
}
