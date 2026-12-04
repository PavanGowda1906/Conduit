import AppKit
import ConduitHelpers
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
    let handoff: HandoffController
    let wireless: WirelessMediaController
    let wirelessScrcpy: WirelessScrcpyController
    let telemetry: TelemetryStore
    let scrcpy: ScrcpySessionManager
    let pcMode: PcModeController
    let appWindows: AppWindowController
    let camera: CameraController
    /// Not forwarded into `objectWillChange`: its 1 s tick only re-renders views observing it.
    /// Phase changes reach the rest of the UI through `notifyChanged()`.
    let cameraRecording: CameraRecordingController
    let appCatalog: AppCatalogStore
    let fileBrowser: FileBrowserStore
    let theme: PixelThemeStore
    /// Menu bar shortcuts to the Workspace (section, Focus Search, shortcut recording).
    let commands = WorkspaceCommands()

    private var fileBrowserCancellable: AnyCancellable?
    private var themeCancellable: AnyCancellable?
    private var pairingCancellable: AnyCancellable?
    private var lanCancellable: AnyCancellable?
    private var handoffCancellable: AnyCancellable?
    private var wirelessCancellable: AnyCancellable?
    private var wirelessScrcpyCancellable: AnyCancellable?

    init(tunnel: TunnelModel,
         pairing: PairingController,
         lanDiscovery: LanDiscoveryController,
         notifications: NotificationStore,
         mounts: MountManager,
         clipboard: ClipboardController,
         screenshotHandoff: ScreenshotHandoffController,
         handoff: HandoffController,
         wireless: WirelessMediaController,
         wirelessScrcpy: WirelessScrcpyController,
         telemetry: TelemetryStore,
         scrcpy: ScrcpySessionManager,
         pcMode: PcModeController,
         appWindows: AppWindowController,
         camera: CameraController,
         cameraRecording: CameraRecordingController,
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
        self.handoff = handoff
        self.wireless = wireless
        self.wirelessScrcpy = wirelessScrcpy
        self.telemetry = telemetry
        self.scrcpy = scrcpy
        self.pcMode = pcMode
        self.appWindows = appWindows
        self.camera = camera
        self.cameraRecording = cameraRecording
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
        handoffCancellable = handoff.objectWillChange.sink { [weak self] _ in
            self?.objectWillChange.send()
        }
        wirelessCancellable = wireless.objectWillChange.sink { [weak self] _ in
            self?.objectWillChange.send()
        }
        wirelessScrcpyCancellable = wirelessScrcpy.objectWillChange.sink { [weak self] _ in
            self?.objectWillChange.send()
        }
        cameraRecording.canRecord = { [weak self] in self?.canRecordCamera ?? false }
    }

    /// USB scrcpy, then stock scrcpy through the encrypted Wi-Fi bridge, then the encrypted
    /// Wi-Fi H.264 fallback (after a phone restart, before the cable has re-armed the bridge).
    var streamRoute: PhoneStreamRoute {
        PhoneStreamRoute.choose(
            tunnelActive: tunnel.state == .active,
            wifiRoute: tunnel.isWifiRoute,
            usbAdbAttached: tunnel.usbAdbAttached,
            scrcpyAvailable: scrcpy.isAvailable,
            bridgeReady: wirelessScrcpy.isReady
        )
    }

    /// The tunnel runs over this Mac's Wi-Fi to the phone's own Mobile Hotspot (the route host is
    /// the Mac's Wi-Fi gateway). Turning the phone's Wi-Fi on can stop the hotspot then.
    var isPhoneHotspotLink: Bool {
        guard case .wifi(let host, _) = tunnel.activeRoute else { return false }
        return LanEndpointHelpers.isPhoneHotspotLink(routeHost: host, wifiGateway: lanDiscovery.wifiGatewayHost)
    }

    /// adb reaches the phone (USB or the verified bridge): app launches and scrcpy work.
    var adbReachable: Bool { tunnel.usbAdbAttached || wirelessScrcpy.isReady }

    var isMirroring: Bool { scrcpy.isRunning(.screen) || wireless.isActive(.mirror) }
    var isCameraRunning: Bool { camera.isRunning || wireless.isActive(.camera) }

    /// Camera recording runs scrcpy `--record` (USB or Wireless scrcpy). The encrypted H.264
    /// fallback camera has no recorder, and it holds the phone camera while it runs.
    var canRecordCamera: Bool { streamRoute.isScrcpy && !wireless.isActive(.camera) }

    /// Mirror Screen: stops whatever runs, otherwise starts on the current route.
    func toggleMirror(_ config: ScrcpyConfig) {
        if wireless.isActive(.mirror) { return wireless.stop() }
        if scrcpy.isRunning(.screen) { return scrcpy.stop(.screen) }
        switch streamRoute {
        case .wirelessH264: wireless.startMirror()
        case .usbScrcpy, .bridgeScrcpy: Task { try? await scrcpy.start(.screen, config: config) }
        case .unavailable: break
        }
    }

    /// Phone Camera: same routing as Mirror Screen.
    func toggleCamera() {
        if wireless.isActive(.camera) { return wireless.stop() }
        if camera.isRunning { return camera.toggle() }
        switch streamRoute {
        case .wirelessH264: wireless.startCamera()
        case .usbScrcpy, .bridgeScrcpy: camera.toggle()
        case .unavailable: break
        }
    }

    func notifyChanged() {
        objectWillChange.send()
    }
}
