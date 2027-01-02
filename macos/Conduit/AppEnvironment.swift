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
    /// Several phones: the list, names, and what happens when the one in use is gone. Not forwarded.
    let phones: PhoneSwitchController
    /// Neither is forwarded into `objectWillChange`: their rows and lines observe them.
    let gameMode: GameModeController
    let streamMeter: StreamMeterController
    let linkQuality: LinkQualityController
    let trueMouse: TrueMouseController
    let screenRecording: ScreenRecordingController
    /// Turns the phone's panel off / on during a running Mirror (scrcpy's own display power).
    /// Set by AppDelegate; false when no patched mirror runs.
    var setMirrorPanel: ((_ off: Bool) -> Bool)?
    /// Opens an app on the running PC Mode desktop. Set by AppDelegate.
    var openInPcMode: ((_ package: String) -> Void)?
    var canOpenInPcMode: Bool { openInPcMode != nil && pcMode.displayId != nil }
    let pcMode: PcModeController
    let appWindows: AppWindowController
    let continueHere: ContinueHereController
    /// Phone apps in the Dock and in Spotlight.
    let phoneApps: PhoneAppLaunchers
    let camera: CameraController
    /// Not forwarded into `objectWillChange`: its 1 s tick only re-renders views observing it.
    /// Phase changes reach the rest of the UI through `notifyChanged()`.
    let cameraRecording: CameraRecordingController
    let appCatalog: AppCatalogStore
    /// The Apps page's order, pins and sizes.
    let appLibrary = AppLibrary()
    let fileBrowser: FileBrowserStore
    /// The phone's flashlight while no camera preview holds the lens (Mirror tab Torch tile).
    let flashlight: PhoneFlashlightController
    /// The phone controls this Mac (Settings, off by default).
    let remotePc: RemotePcController
    /// Not forwarded into `objectWillChange`: the output button observes it.
    let phoneSound: PhoneSoundController
    let callSound = CallSoundController()
    /// Not forwarded into `objectWillChange`: its window observes it.
    let callStarter = CallStarter()
    let theme: PixelThemeStore
    /// Now Playing's pictures. Not forwarded into `objectWillChange`: the card and the windows'
    /// ambient background observe it.
    let nowPlayingArt = NowPlayingArtStore()
    /// The phone's song in Control Center and island apps.
    let macNowPlaying: MacNowPlaying
    /// The Activity tab's feed. Not forwarded into `objectWillChange`: only that tab observes it.
    let activity: ActivityStore
    let whatsNew = WhatsNewStore()
    /// Open at Login and zero-click USB pairing (Settings rows).
    let autoConnect: AutoConnectController
    /// The guide on Home until a phone is paired.
    let firstSteps: FirstStepsController
    let phoneAppUpdate: PhoneAppUpdateController
    /// Menu bar shortcuts to the Workspace (section, Focus Search, shortcut recording).
    let commands = WorkspaceCommands()

    private var fileBrowserCancellable: AnyCancellable?
    private var flashlightCancellable: AnyCancellable?
    private var remotePcCancellable: AnyCancellable?
    private var themeCancellable: AnyCancellable?
    private var themeSourceCancellable: AnyCancellable?
    private var themeSeedCancellable: AnyCancellable?
    private var pairingCancellable: AnyCancellable?
    private var lanCancellable: AnyCancellable?
    private var handoffCancellable: AnyCancellable?
    private var wirelessCancellable: AnyCancellable?
    private var wirelessScrcpyCancellable: AnyCancellable?
    private var autoConnectCancellable: AnyCancellable?
    private var macNowPlayingCancellable: AnyCancellable?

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
         flashlight: PhoneFlashlightController,
         remotePc: RemotePcController,
         phoneSound: PhoneSoundController,
         theme: PixelThemeStore,
         activity: ActivityStore,
         autoConnect: AutoConnectController) {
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
        phones = PhoneSwitchController(tunnel: tunnel, pairing: pairing, lanDiscovery: lanDiscovery)
        gameMode = GameModeController(scrcpy: scrcpy)
        streamMeter = StreamMeterController(scrcpy: scrcpy)
        linkQuality = LinkQualityController(scrcpy: scrcpy, gameMode: gameMode)
        trueMouse = TrueMouseController(scrcpy: scrcpy)
        trueMouse.announce = { [weak gameMode] in gameMode?.announce($0, $1) }
        screenRecording = ScreenRecordingController(scrcpy: scrcpy, gameMode: gameMode, camera: cameraRecording)
        gameMode.phoneSdk = { [weak tunnel] in tunnel?.phoneSdk }
        scrcpy.phoneSdk = { [weak tunnel] in tunnel?.phoneSdk }
        self.pcMode = pcMode
        self.appWindows = appWindows
        continueHere = ContinueHereController(windows: appWindows)
        phoneApps = PhoneAppLaunchers(library: appLibrary, windows: appWindows)
        continueHere.phoneSdk = { [weak tunnel] in tunnel?.phoneSdk }
        self.camera = camera
        self.cameraRecording = cameraRecording
        self.appCatalog = appCatalog
        self.fileBrowser = fileBrowser
        self.flashlight = flashlight
        self.remotePc = remotePc
        self.phoneSound = phoneSound
        self.theme = theme
        self.activity = activity
        self.autoConnect = autoConnect
        firstSteps = FirstStepsController(autoConnect: autoConnect, pairing: pairing)
        phoneAppUpdate = PhoneAppUpdateController(tunnel: tunnel, pairing: pairing, autoConnect: autoConnect)
        macNowPlaying = MacNowPlaying(telemetry: telemetry, art: nowPlayingArt)
        FloatingToastController.appIcon = { [weak appCatalog] in appCatalog?.icon(of: $0) }
        FloatingToastController.fetchAppIcon = { [weak appCatalog] in await appCatalog?.fetchIcon(of: $0) }
        // There is no route yet: `AdbTarget` holds the one phone that is plugged in.
        firstSteps.showScreen = { [weak self] in
            guard let self, let serial = AdbTarget.shared.serial else { return }
            var config = ScrcpyConfig(mode: .screen(scrcpy.screenOptions), windowTitle: "Conduit — Phone")
            config.serial = serial
            startMirror(config)
        }

        fileBrowserCancellable = fileBrowser.objectWillChange.sink { [weak self] _ in
            self?.objectWillChange.send()
        }
        flashlightCancellable = flashlight.objectWillChange.sink { [weak self] _ in
            self?.objectWillChange.send()
        }
        remotePcCancellable = remotePc.objectWillChange.sink { [weak self] _ in
            self?.objectWillChange.send()
        }
        macNowPlayingCancellable = macNowPlaying.objectWillChange.sink { [weak self] _ in
            self?.objectWillChange.send()
        }
        themeCancellable = theme.objectWillChange.sink { [weak self] _ in
            self?.objectWillChange.send()
        }
        // Following Now Playing was switched on or off: `$` fires before the value lands.
        themeSourceCancellable = theme.$dynamicSource.dropFirst().receive(on: DispatchQueue.main).sink { [weak self] _ in
            self?.nowPlayingChanged()
        }
        themeSeedCancellable = nowPlayingArt.$ambient.dropFirst().sink { [weak self] art in
            self?.theme.setArtworkSeed(art?.seed)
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
        autoConnectCancellable = autoConnect.objectWillChange.sink { [weak self] _ in
            self?.objectWillChange.send()
        }
        screenRecording.scrcpyReachesPhone = { [weak self] in self?.streamRoute.isScrcpy ?? false }
        screenRecording.mirrorsWithoutScrcpy = { [weak self] in self?.wireless.isActive(.mirror) ?? false }
        cameraRecording.canRecord = { [weak self] in self?.canRecordCamera ?? false }
    }

    /// A new track, play state, artwork or theme source.
    func nowPlayingChanged() {
        nowPlayingArt.update(media: telemetry.media, followsNowPlaying: theme.dynamicSource == .nowPlaying)
    }

    /// USB scrcpy, then stock scrcpy through the encrypted Wi-Fi bridge, then the encrypted
    /// Wi-Fi H.264 fallback (after a phone restart, before the cable has re-armed the bridge).
    var streamRoute: PhoneStreamRoute {
        PhoneStreamRoute.choose(
            tunnelActive: tunnel.state == .active,
            wifiRoute: tunnel.isWifiRoute,
            usbAdbAttached: tunnel.usbAdbAttached,
            scrcpyAvailable: scrcpy.isAvailable,
            bridgeReady: wirelessScrcpy.isReady,
            bridgeHint: wirelessScrcpy.routeHint
        )
    }

    /// The camera's way: scrcpy has none before Android 12, so the phone's app shows it there.
    var cameraRoute: PhoneStreamRoute {
        streamRoute.forCamera(sdk: tunnel.state == .active ? tunnel.phoneSdk : nil)
    }

    /// This Mac is on the phone's own Mobile Hotspot (its Wi-Fi gateway is the phone), whether the
    /// tunnel runs over Wi-Fi or USB (R-34). Turning the phone's Wi-Fi on or Airplane Mode on can
    /// stop the hotspot and cut the Mac's only link then.
    var isPhoneHotspotLink: Bool { lanDiscovery.macIsOnPhoneHotspot }

    /// adb reaches the phone (USB or the verified bridge): app launches and scrcpy work.
    var adbReachable: Bool { tunnel.usbAdbAttached || wirelessScrcpy.isReady }

    /// The phone in use: the user's name for it, else what it says it is. Nil while nothing is connected,
    /// except with several phones, where it matters which one is meant.
    var phoneName: String? {
        guard let phone = pairing.phones.first(where: { $0.peerId == pairing.pairedPeerId }) else { return tunnel.deviceModel }
        let several = pairing.phones.count > 1
        if phone.nickname != nil || several, several || tunnel.state == .active { return pairing.name(of: phone.peerId) }
        return tunnel.deviceModel
    }

    /// Who is on the phone, as its own alert says. Nil without a call, for a hidden alert and under Privacy Blur.
    var caller: String? {
        guard !fileBrowser.privacyBlurEnabled, let call = telemetry.call, call.phase != .idle else { return nil }
        // Its alert may come later, or have no name for a number that was typed here.
        return callerName(alerts: notifications.active.values.filter(\.isCall)) ?? (callStarter.own.isUp ? callStarter.own.who : nil)
    }

    /// Tells the sound of the call how the call stands. Without its place on this Mac nothing of it may run either.
    func followCall() {
        callStarter.follow(callPhase, isIncoming: telemetry.call?.isIncoming ?? false)
        guard CallMenu.isWanted() else { return callSound.callChanged(.idle) }
        guard tunnel.state == .active, let call = telemetry.call else { return callSound.callChanged(nil) }
        callSound.callChanged(call.supported && call.permissionGranted && call.enabled ? .init(call.phase) : .idle)
    }

    /// Nil: the phone says nothing about its calls.
    private var callPhase: CallMenu.Phase? {
        guard tunnel.state == .active, let call = telemetry.call, call.supported, call.permissionGranted, call.enabled else { return nil }
        return .init(call.phase)
    }

    /// Its name whether it is connected or not.
    var phoneInUse: String { phoneName ?? pairing.pairedPeerId.map(pairing.name(of:)) ?? "Phone" }

    /// What carries the link right now.
    var linkWay: LinkWay { LinkWay(tunnel.isWifiRoute ? tunnel.routeMedium : nil) }

    /// The link that broke off or was ended last: whose, when, and whether nobody asked for it.
    private var lost: (peerId: String?, at: Date, byItself: Bool)?
    private var wasConnected = false

    var homePage: HomePage {
        HomePage(isPaired: pairing.isMetadataLoaded ? pairing.isPaired : nil, isConnected: tunnel.state == .active,
                 isStopped: tunnel.state == .disconnected && !pairing.isSwitching,
                 lostFor: lost.flatMap { $0.byItself ? Date().timeIntervalSince($0.at) : nil })
    }

    /// When the phone in use was last connected; the list of phones only knows when that began.
    var lastSeen: Date? {
        if let lost, lost.peerId == pairing.pairedPeerId { return lost.at }
        return phones.phones.first(where: \.isInUse)?.lastSeen
    }

    private func watchTheLink() {
        let isConnected = tunnel.state == .active
        if wasConnected, !isConnected {
            lost = (pairing.pairedPeerId, Date(), true)
            Task { [weak self] in
                try? await Task.sleep(for: .seconds(HomePage.patience))
                self?.objectWillChange.send()
            }
        } else if isConnected {
            lost = nil
        }
        // Whoever ends it doesn't wait for it to come back.
        if tunnel.state == .disconnected { lost?.byItself = false }
        wasConnected = isConnected
    }

    /// Why the phone's screen, PC Mode and the camera can't be opened now; nil: they can.
    var screenNeed: ScreenNeed? {
        .now(route: streamRoute, hasScrcpy: scrcpy.isAvailable, wireless: wirelessScrcpy.status,
             turnsOnByItself: UserDefaults.standard.object(forKey: DefaultsKey.wirelessAutoArm.rawValue) as? Bool ?? true)
    }

    var isMirroring: Bool { scrcpy.isRunning(.screen) || wireless.isActive(.mirror) }
    var isCameraRunning: Bool { camera.isRunning || wireless.isActive(.camera) }

    /// For the phone app's tiles: what runs here, what could start, and why something cannot.
    var phoneSurfaces: PhoneSurfacesState {
        let route = streamRoute
        var s = PhoneSurfacesState(can: [], running: [], why: "", lens: switchableLens)
        if case .unavailable(let why) = route { s.why = why + "." } else { s.can = [.mirror, .camera] }
        if route.isScrcpy { s.can.append(.pcMode) }
        if isMirroring { s.running.append(.mirror) }
        if pcMode.isActive { s.running.append(.pcMode) }
        if isCameraRunning { s.running.append(.camera) }
        return s
    }

    /// Camera recording runs scrcpy `--record` (USB or Wireless scrcpy). The encrypted H.264
    /// fallback camera has no recorder, and it holds the phone camera while it runs.
    var canRecordCamera: Bool { cameraRoute.isScrcpy && !wireless.isActive(.camera) }

    /// Mirror Screen: stops whatever runs, otherwise starts on the current route.
    func toggleMirror(_ config: ScrcpyConfig) {
        if wireless.isActive(.mirror) { return wireless.stop() }
        if scrcpy.isRunning(.screen) { return scrcpy.stop(.screen) }
        switch streamRoute {
        case .wirelessH264: wireless.startMirror()
        case .usbScrcpy, .bridgeScrcpy: startMirror(config)
        case .unavailable: break
        }
    }

    private var mirrorWhenAppOpens = MirrorWhenAppOpens()

    func appOpened() {
        mirrorWhenAppOpens.appOpened(at: Date())
        mirrorIfJustOpened()
    }

    /// After every change of the app's state: "Turn on Mirror when app opens".
    func mirrorIfJustOpened() {
        guard mirrorWhenAppOpens.shouldStart(
            isWanted: UserDefaults.standard.bool(forKey: DefaultsKey.mirrorWhenAppOpens.rawValue),
            isIdle: !isMirroring && !isMirrorOpening && !pcMode.isActive && !isCameraRunning && !screenRecording.isActive,
            scrcpyReachesPhone: streamRoute.isScrcpy, now: Date()) else { return }
        startMirror(ScrcpyConfig(mode: .screen(scrcpy.screenOptions), windowTitle: "Conduit — Phone"))
    }

    // MARK: A phone whose screen is broken

    private var brokenScreens = ChosenPhones(UserDefaults.standard.stringArray(forKey: DefaultsKey.brokenScreens.rawValue) ?? [])
    private var mirrorForBrokenScreen = MirrorForBrokenScreen()

    /// Of the phone in use.
    var isScreenBroken: Bool { brokenScreens.contains(pairing.pairedPeerId) }

    func setScreenBroken(_ on: Bool) {
        guard let peer = pairing.pairedPeerId else { return }
        keep(brokenScreens.keeping(pairing.phones.map(\.peerId)).setting(peer, on))
        openMirrorForBrokenScreen()
    }

    func phoneMoved(_ old: String, to new: String) { keep(brokenScreens.moving(old, to: new)) }

    private func keep(_ next: ChosenPhones) {
        guard next != brokenScreens else { return }
        objectWillChange.send()
        brokenScreens = next
        UserDefaults.standard.set(next.peers, forKey: DefaultsKey.brokenScreens.rawValue)
    }

    /// After every change of the app's state.
    func openMirrorForBrokenScreen() {
        guard mirrorForBrokenScreen.shouldOpen(
            phone: isScreenBroken ? pairing.pairedPeerId : nil,
            isIdle: !isMirroring && !isMirrorOpening && !pcMode.isActive && !isCameraRunning && !screenRecording.isActive,
            isPrivate: fileBrowser.privacyBlurEnabled, scrcpyReachesPhone: streamRoute.isScrcpy, now: Date()) else { return }
        startMirror(ScrcpyConfig(mode: .screen(scrcpy.screenOptions), windowTitle: "Conduit — Phone"))
    }

    /// scrcpy ended by itself. `status`: 0 when the user closed its window.
    func mirrorEnded(status: Int32) {
        guard status != 0, let wait = mirrorForBrokenScreen.dropped(now: Date()) else { return }
        Task { [weak self] in
            try? await Task.sleep(for: .seconds(wait))
            self?.openMirrorForBrokenScreen()
        }
    }

    private var isStartingMirror = false { didSet { objectWillChange.send() } }

    /// Asked for, and no window is there yet.
    var isMirrorOpening: Bool {
        isStartingMirror || isOpening(.screen)
            || (wireless.isActive(.mirror) && wireless.phase != .streaming)
    }

    /// scrcpy's processes: those whose window is being waited for, and those whose window was there.
    private var awaited: [ScrcpySessionKey: pid_t] = [:]
    private var shown: [ScrcpySessionKey: pid_t] = [:]

    private func isOpening(_ key: ScrcpySessionKey) -> Bool {
        scrcpy.isRunning(key) && (scrcpy.pid(for: key).map { shown[key] != $0 } ?? true)
    }

    private func watchForWindows() {
        for key in [ScrcpySessionKey.screen, .camera] {
            guard let pid = scrcpy.pid(for: key), awaited[key] != pid else { continue }
            awaited[key] = pid
            Task { [weak self] in
                // One on another desktop is never seen: after a while it counts as there.
                let end = ContinuousClock.now + .seconds(10)
                while ContinuousClock.now < end, await ScrcpyWindowLocator.locate(pid: pid) == nil {
                    try? await Task.sleep(for: .milliseconds(200))
                }
                self?.shown[key] = pid
                self?.objectWillChange.send()
            }
        }
    }

    var isCameraOpening: Bool {
        isOpening(.camera)
            || (wireless.isActive(.camera) && wireless.phase != .streaming)
    }

    /// A Mirror closed a moment ago is still ending, and scrcpy refuses a start until then. A second click
    /// meanwhile must not end the start of the first.
    private func startMirror(_ config: ScrcpyConfig) {
        guard !isStartingMirror else { return }
        isStartingMirror = true
        Task {
            defer { isStartingMirror = false }
            guard !scrcpy.isRunning(.screen) else { return }
            await scrcpy.stopAndWait(sessionKey: .screen)
            // `scrcpy.lastError` says why one did not start.
            try? await scrcpy.start(.screen, config: config)
        }
    }

    /// Phone Camera: same routing as Mirror Screen.
    func toggleCamera() {
        if wireless.isActive(.camera) { return wireless.stop() }
        if camera.isRunning { return camera.toggle() }
        // A lit flashlight stays lit: the camera starts with its torch on (opening the lens
        // turns the flashlight off on the phone), and an unlit one starts the camera dark.
        let keepLight = flashlight.isOn
        switch cameraRoute {
        case .wirelessH264:
            wireless.startCamera(torch: keepLight)
        case .usbScrcpy, .bridgeScrcpy:
            camera.torch = keepLight
            camera.toggle()
        case .unavailable: break
        }
    }

    // MARK: Lens

    /// The running camera's lens, while the other one can be had.
    var switchableLens: WirelessLens? {
        if wireless.isActive(.camera) { return camera.hasBothLenses ? wireless.lens : nil }
        guard camera.isRunning, camera.canSwitchLens, !cameraRecording.isActive else { return nil }
        return camera.facing == .back ? .back : .front
    }

    /// Names the lens: asked twice, it switches once.
    func switchCamera(to lens: WirelessLens) {
        guard let now = switchableLens, now != lens else { return }
        if wireless.isActive(.camera) { wireless.flipLens() } else { camera.setFacing(lens == .back ? .back : .front) }
    }

    // MARK: Torch (Mirror tab)

    /// Who drives the Torch tile right now: the running camera, else the phone's flashlight.
    var torchRoute: PhoneTorchRoute {
        PhoneTorchRoute.choose(
            wirelessCameraActive: wireless.isActive(.camera),
            scrcpyCameraRunning: camera.isRunning,
            tunnelActive: tunnel.state == .active
        )
    }

    private var cameraTorchLocked: Bool { cameraRecording.isActive || camera.isRecordingLocked }

    var isTorchOn: Bool {
        switch torchRoute {
        case .wirelessCamera: return wireless.torch && wireless.torchAvailable && wireless.lens == .back
        case .scrcpyCamera: return camera.torch && camera.facing == .back
        case .flashlight: return flashlight.isOn
        case .unavailable: return false
        }
    }

    var canToggleTorch: Bool {
        switch torchRoute {
        case .wirelessCamera: return wireless.torchAvailable && wireless.lens == .back
        case .scrcpyCamera: return camera.facing == .back && !cameraTorchLocked
        case .flashlight: return flashlight.available != false && !flashlight.isBusy
        case .unavailable: return false
        }
    }

    var torchStatus: String {
        switch torchRoute {
        case .wirelessCamera:
            if wireless.lens == .front { return "Available on the back camera only" }
            if !wireless.torchAvailable { return "No flash on this lens" }
            return wireless.torch ? "Camera light on" : "Click to light the camera"
        case .scrcpyCamera:
            if camera.facing == .front { return "Available on the back camera only" }
            if cameraTorchLocked { return "Locked while recording" }
            return camera.torch ? "Camera light on" : "Click to light the camera (restarts the preview)"
        case .flashlight:
            if flashlight.isBusy { return "Switching…" }
            if let problem = flashlight.problem { return problem }
            return flashlight.isOn ? "Phone flashlight on" : "Click to switch on the phone's flashlight"
        case .unavailable:
            return "Connect your phone to use the flashlight"
        }
    }

    func toggleTorch() {
        guard canToggleTorch else { return }
        switch torchRoute {
        case .wirelessCamera: wireless.torch.toggle()
        case .scrcpyCamera: camera.torch.toggle()
        case .flashlight: flashlight.toggle()
        case .unavailable: break
        }
    }

    func notifyChanged() {
        watchTheLink()
        watchForWindows()
        objectWillChange.send()
    }
}
