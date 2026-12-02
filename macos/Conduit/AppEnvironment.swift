import AppKit
import Combine
import ConduitScrcpy

/// Shared environment holding all live Slice 1–7.5 stores (incl. pairing and LAN discovery) and the PixelOS Monet theme store.
/// Instantiated once in `AppDelegate` and injected into the workspace window via `.environmentObject()`.
@MainActor
final class AppEnvironment: ObservableObject {
    let tunnel: TunnelModel
    let pairing: PairingController
    let lanDiscovery: LanDiscoveryController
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
    private var pairingCancellable: AnyCancellable?
    private var lanCancellable: AnyCancellable?

    init(tunnel: TunnelModel,
         pairing: PairingController,
         lanDiscovery: LanDiscoveryController,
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
        self.pairing = pairing
        self.lanDiscovery = lanDiscovery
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
        pairingCancellable = pairing.objectWillChange.sink { [weak self] _ in
            self?.objectWillChange.send()
        }
        lanCancellable = lanDiscovery.objectWillChange.sink { [weak self] _ in
            self?.objectWillChange.send()
        }
    }

    func notifyChanged() {
        objectWillChange.send()
    }
}
