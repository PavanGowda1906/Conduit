import AppKit
import Combine
import ConduitHelpers
import ConduitScrcpy

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate, NSMenuItemValidation, NSMenuDelegate {
    private let model = TunnelModel()
    private let notifications = NotificationStore()
    private let mounts = MountManager()
    private let telemetry = TelemetryStore()
    private let clipboard = ClipboardController()
    private lazy var screenshotHandoff = ScreenshotHandoffController(clipboard: clipboard)
    private lazy var handoff = HandoffController(clipboard: clipboard)
    private lazy var wireless = WirelessMediaController(clipboard: clipboard)
    private lazy var handOver = makeHandOver()
    private let wirelessScrcpy = WirelessScrcpyController()
    private let scrcpy = ScrcpySessionManager()
    private lazy var pcMode = PcModeController(scrcpy: scrcpy)
    private lazy var appWindows = AppWindowController(scrcpy: scrcpy)
    private lazy var camera = CameraController(manager: scrcpy)
    private lazy var cameraRecording = CameraRecordingController(camera: camera)
    private let appCatalog = AppCatalogStore()
    private let fileBrowser = FileBrowserStore()
    /// Live file-transfer progress and speed graph (uploads, downloads and phone shares).
    private let transferMonitor = TransferMonitor()
    private let activity = ActivityStore()
    private lazy var transferPanel = TransferProgressPanel(monitor: transferMonitor)
    private var transferBlurCancellable: AnyCancellable?
    private let flashlight = PhoneFlashlightController()
    private lazy var remotePc = RemotePcController(
        peer: { [weak self] in self?.pairing.pairedPeerId },
        paired: { [weak self] in self?.pairing.phones.map(\.peerId) ?? [] },
        phoneName: { [weak self] in self?.environment.phoneName ?? self?.pairing.pairedDeviceName ?? "your phone" })
    private lazy var phoneSurfaces = PhoneSurfacesController(
        state: { [unowned self] in self.environment.phoneSurfaces },
        press: { [unowned self] in
            switch $0 {
            case .mirror: self.toggleMirror()
            case .pcMode: self.togglePCMode()
            case .camera: self.toggleCamera()
            }
        },
        switchCamera: { [unowned self] in self.environment.switchCamera(to: $0) })
    private lazy var phoneSound = PhoneSoundController(scrcpy: scrcpy)
    private lazy var pairing: PairingController = PairingController(tunnel: model) { [weak self] in
        // Before the client goes: the phone on the cable is not auto-paired again until replugged.
        self?.autoConnect.userWillUnpair()
        // Over Wi-Fi the phone gets its settings and its screen back through the bridge, so before that goes.
        self?.pcMode.stop()
        await AppDelegate.wait(seconds: 12) { self?.pcMode.isActive != true }
        // Async eject (off the main actor); unmountAll() is for app termination only (F-23).
        await self?.mounts.unmountForUnpair()
        self?.scrcpy.terminateAllNow()
        self?.camera.stop()
        await self?.mirrorLetsGo()
        self?.wirelessScrcpy.forgetPairing()
        self?.lanDiscovery.updatePairing(peerId: nil, lastKnownHost: nil)
    }
    private lazy var lanDiscovery = LanDiscoveryController(tunnel: model)
    /// Open at Login and zero-click USB pairing: the "no setup" layer.
    private lazy var autoConnect: AutoConnectController = AutoConnectController(tunnel: model, pairing: pairing)

    private lazy var environment: AppEnvironment = AppEnvironment(
        tunnel: model,
        pairing: pairing,
        lanDiscovery: lanDiscovery,
        notifications: notifications,
        mounts: mounts,
        clipboard: clipboard,
        screenshotHandoff: screenshotHandoff,
        handoff: handoff,
        wireless: wireless,
        wirelessScrcpy: wirelessScrcpy,
        telemetry: telemetry,
        scrcpy: scrcpy,
        pcMode: pcMode,
        appWindows: appWindows,
        camera: camera,
        cameraRecording: cameraRecording,
        appCatalog: appCatalog,
        fileBrowser: fileBrowser,
        flashlight: flashlight,
        remotePc: remotePc,
        phoneSound: phoneSound,
        theme: PixelThemeStore.shared,
        activity: activity,
        autoConnect: autoConnect
    )
    private lazy var workspaceController = WorkspaceWindowController(environment: environment)
    private lazy var settingsController = {
        let settings = SettingsWindowController(environment: environment)
        settings.workspace = { [weak self] in self?.workspaceController.window }
        return settings
    }()
    private lazy var pcModeTiling = PcModeTilingController(pcMode: pcMode)
    private lazy var pcModeTaskbar = PcModeTaskbarController(environment: environment, tiling: pcModeTiling)
    private lazy var phoneActions = PhoneQuickActions(environment: environment)
    private lazy var callToast = CallToastController(environment: environment)
    private lazy var shortcuts = ShortcutCoordinator(
        environment: environment,
        workspace: { [unowned self] in self.workspaceController },
        settings: { [unowned self] in self.settingsController },
        taskbar: pcModeTaskbar,
        phone: phoneActions
    )

    /// What the command search (⌘K) lists and does.
    private lazy var commandCenter = CommandCenter(environment: environment, shortcuts: shortcuts, hooks: CommandCenter.Hooks(
        toggleConnection: { [weak self] in self?.toggleConnection() },
        pairViaCode: { [weak self] in self?.pairViaCode() },
        quit: { [weak self] in self?.quit() }
    ))

    /// Every store handed the Rust client, with its matching release (R-01).
    private let clientAttachments = ClientAttachments<ConduitClient>()

    private var themeSyncCancellable: AnyCancellable?
    private var statusItem: NSStatusItem?
    /// Task 11: the status menu is rebuilt only when it opens (`menuNeedsUpdate`) and live while
    /// it stays open; closed, store changes do not touch it.
    private var statusMenuOpen = false
    /// The status item's title is set only when it changes.
    private var statusTitle: String?

    private lazy var statusItems: [StatusMenu: NSMenuItem] = {
        let actions: [StatusMenu: Selector] = [
            .connect: #selector(toggleConnection), .open: #selector(openWorkspace),
            .screen: #selector(toggleMirror), .continueHere: #selector(continueHere), .pcMode: #selector(togglePCMode), .camera: #selector(toggleCamera),
            .send: #selector(sendToPhone), .ring: #selector(toggleRing), .quit: #selector(quit),
            .sharedClipboard: #selector(toggleAutoSync), .screenshots: #selector(toggleScreenshotHandoff),
            .copyScreenshots: #selector(toggleScreenshotAutoCopy), .floatingAlerts: #selector(toggleFloatingAlerts),
            .hideSensitive: #selector(toggleHideSensitive), .finder: #selector(toggleMount),
            .screenOverWifi: #selector(toggleWirelessScrcpyArm), .recordCamera: #selector(toggleCameraRecording),
            .disconnect: #selector(toggleConnection),
        ]
        var items: [StatusMenu: NSMenuItem] = [:]
        for part in StatusMenu.allCases {
            let item = NSMenuItem(title: part.title(), action: actions[part], keyEquivalent: part == .quit ? "q" : "")
            item.target = actions[part] == nil ? nil : self
            items[part] = item
        }
        items[.settings] = shortcutItem(.openSettings, title: StatusMenu.settings.title())
        items[.phones] = menuExtras.phonesItem
        return items
    }()
    /// A call, remote control, a recording and the other phones.
    private lazy var menuExtras = StatusMenuExtras(environment: environment)

    /// R-06: explicit sleep and wake handling (see `SleepWakePolicy`).
    private func observeSleepAndWake() {
        let center = NSWorkspace.shared.notificationCenter
        for (name, event) in [(NSWorkspace.willSleepNotification, SleepWakePolicy.Event.willSleep),
                              (NSWorkspace.didWakeNotification, SleepWakePolicy.Event.didWake)] {
            center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.handle(event) }
            }
        }
    }

    private func handle(_ event: SleepWakePolicy.Event) {
        for action in SleepWakePolicy.actions(for: event, pcModeActive: pcMode.isActive) {
            switch action {
            case .stopPcMode: pcMode.stop()
            case .probeTunnel: model.probeNow()
            case .refreshDiscovery: lanDiscovery.refreshMetadataAndPush()
            }
        }
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        environment.whatsNew.launched()
        // A click on a phone app in the Dock started Conduit: that app is wanted, not the Mirror.
        if handedOver.isEmpty { environment.appOpened() }
        Dialogs.workspace = { [weak self] in self?.workspaceController.window }
        PixelFonts.registerIfNeeded()
        setupMainMenu()
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)

        menuExtras.openHome = { [weak self] in
            self?.environment.commands.show(.home)
            self?.openWorkspace()
        }
        let menu = statusMenu(StatusMenu.main)
        menu.delegate = self
        statusItems[.options]?.submenu = statusMenu(StatusMenu.submenu)
        item.menu = menu
        statusItem = item

        // Status menu items show (and, while the menu is open, take) the same shortcuts as the menu bar.
        let shortcutOf: [StatusMenu: ShortcutAction] = [
            .open: .toggleWorkspace, .finder: .toggleMount, .screen: .toggleMirror, .pcMode: .togglePcMode,
            .camera: .toggleCamera, .recordCamera: .toggleCameraRecording, .sharedClipboard: .toggleClipboardSync,
        ]
        for (part, action) in shortcutOf { statusItems[part].map { shortcuts.bind($0, to: action) } }

        let help: [StatusMenu: String] = [
            .wirelessOff: "On the phone, open Conduit › Connect and turn on Wi-Fi, so this Mac can switch to Wi-Fi (or the phone's hotspot) when you unplug the cable.",
            .sharedClipboard: "What you copy on the phone or on this Mac can be pasted on the other.",
            .continueHere: ContinueHere.detail + ". Closing its window sends it back.",
            .screenshots: "A new photo or screenshot of the phone appears here as a preview.",
            .copyScreenshots: "Each new photo or screenshot of the phone is in this Mac's clipboard at once.",
            .hideSensitive: "Alerts of banks, wallets, authenticators and password managers show without their text.",
            .screenOverWifi: WirelessScrcpyStatus.menuHelp,
            .recordCamera: "Records it to a file on this Mac. The folder, format and sound are on the Mirror page.",
        ]
        for (part, text) in help { statusItems[part]?.toolTip = text }

        observeSleepAndWake()

        model.onChange = { [weak self] in
            guard let self else { return }
            self.mounts.tunnelStateChanged(self.model.state)
            let active = self.model.state == .active
            self.clipboard.connectionChanged(active: active)
            self.screenshotHandoff.connectionChanged(active: active)
            self.handoff.connectionChanged(active: active)
            self.wireless.connectionChanged(active: active)
            self.updateWirelessScrcpy()
            self.pcMode.recoverIfNeeded()
            self.phoneActions.mirrorPanel.recoverIfNeeded()
            self.phoneActions.doubleTap.recoverIfNeeded()
            self.camera.connectionChanged(active: active)
            self.fileBrowser.connectionChanged(active: active)
            self.transferMonitor.connectionChanged(active: active)
            self.flashlight.connectionChanged(active: active)
            self.remotePc.connectionChanged(active: active)
            self.phoneSurfaces.connectionChanged(active: active)
            self.lanDiscovery.connectionChanged(active: active)
            self.pairing.tunnelDidChange()
            self.autoConnect.evaluate()
            self.environment.phoneAppUpdate.look()
            self.storeDidChange()
        }
        // Typed session edges from the snapshot (R-02 / R-04), after `onChange` for the same
        // snapshot: no `wasActive` / last-epoch bookkeeping here.
        model.onSessionEdge = { [weak self] edge in
            guard let self else { return }
            switch edge {
            case .started:
                self.pairing.phoneSeen()
                self.notifications.sessionStarted()
            case .replaced:
                // Auto mode moved the live session onto USB without leaving Active: the phone
                // dropped what it kept for the old one.
                self.sessionReplaced()
            case .peerIdentified:
                // The icon cache is per phone model, which only `sys.hello` tells: refresh once
                // it is in the snapshot, never with a nil model at the Active edge.
                self.appCatalog.refresh(device: self.model.deviceModel)
                self.mounts.peerIdentified()
            case .ended:
                self.pairing.phoneLeft()
            }
            // These ran inside `onChange` before its trailing refresh; keep the UI in step.
            self.storeDidChange()
        }
        model.onLanRouteConnected = { [weak self] host in
            guard let self else { return }
            self.lanDiscovery.updateLastKnownHost(host)
            // UserDefaults only, bound to the paired peer: never rewrites the Keychain (F-02).
            let peerId = self.pairing.pairedPeerId
            Task.detached(priority: .utility) {
                SessionSecretStore.updateLastLanHost(host, expectedPeerId: peerId)
            }
        }
        transferMonitor.activity = activity
        handoff.activity = activity
        screenshotHandoff.activity = activity
        screenshotHandoff.onPreviewChange = { [weak self] preview in self?.transferPanel.avoid(preview) }
        handoff.onFilesReceived = { [weak self] receipt in self?.transferMonitor.showReceipt(receipt) }
        transferMonitor.jobs = fileBrowser.jobs
        fileBrowser.jobs.onSaved = { [weak self] receipt in self?.transferMonitor.showReceipt(receipt) }
        transferMonitor.onVisibleChange = { [weak self] visible in
            self?.transferPanel.update(visible: visible)
        }
        transferBlurCancellable = fileBrowser.$privacyBlurEnabled.sink { [weak self] blur in
            self?.transferMonitor.privacyBlur = blur
            CopyNotice.hidesNames = blur
            // The new value is there a moment later.
            Task { self?.callToast.update() }
        }
        registerClientAttachments()
        model.onClientCreated = { [weak self] client in
            self?.clientAttachments.attachAll(client)
        }
        // R-01: after Unpair or a re-pair the old client is shut down; every store lets go of it.
        model.onClientDestroyed = { [weak self] in
            self?.clientAttachments.detachAll()
        }
        // Keep the phone companion's "Match Mac" theme in step with every Mac theme change.
        themeSyncCancellable = PixelThemeStore.shared.objectWillChange.sink { [weak self] _ in
            // objectWillChange fires before the new value lands: read it on the next main-queue turn.
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    self?.telemetry.syncMacTheme(PixelThemeStore.shared.companionThemeInfo)
                }
            }
        }
        // Now Playing feeds the theme only; the media card observes its own model (Task 11).
        telemetry.onMediaChange = { [weak self] in
            self?.environment.nowPlayingChanged()
        }
        telemetry.onChange = { [weak self] in
            guard let self else { return }
            self.environment.nowPlayingChanged()
            PixelThemeStore.shared.updateFromPhone(
                self.telemetry.phoneTheme,
                telemetrySynced: self.telemetry.battery != nil
            )
            self.telemetry.syncMacTheme(PixelThemeStore.shared.companionThemeInfo)
            self.storeDidChange()
        }
        model.onUsbDetached = { [weak self] in self?.lanDiscovery.usbDetached() }
        pairing.onChange = { [weak self] in
            self?.phoneInUseChanged()
            self?.autoConnect.evaluate()
            self?.storeDidChange()
        }
        pairing.onPairingCompleted = { [weak self] peerId, remoteHost in
            self?.lanDiscovery.restartAfterPairing(peerId: peerId, remoteHost: remoteHost)
        }
        pairing.handover = PairingController.Handover(
            leave: { [weak self] quietly in await self?.leavePhone(quietly: quietly) },
            enter: { [weak self] arm in
                // The other phone's clips stay with it.
                self?.clipboard.recent.clear()
                self?.wirelessScrcpy.enterPhone(arm)
            }
        )
        pairing.onWillUnpairOther = { [weak self] peerId in self?.autoConnect.userWillUnpair(other: peerId) }
        model.onCableProven = { [weak self] serial in self?.pairing.cableProven(serial: serial) }
        wirelessScrcpy.onSerialReported = { [weak self] serial in self?.pairing.serialReported(serial) }
        pairing.onRequestPairViaCode = { [weak self] in
            self?.pairViaCode()
        }
        environment.setMirrorPanel = { [weak self] off in self?.phoneActions.setMirrorPanel(off: off) ?? false }
        environment.openInPcMode = { [weak self] in self?.pcModeTaskbar.launchFromDrawer($0) }
        environment.appLibrary.onChange = { [weak self] in self?.storeDidChange() }
        environment.pcMode.lightMirrorPanel = { [weak self] in self?.phoneActions.mirrorPanel.lightIfDark() ?? false }
        lanDiscovery.onChange = { [weak self] in self?.storeDidChange() }
        model.localNetworkDenied = { [weak self] in self?.lanDiscovery.localNetworkDenied ?? false }
        lanDiscovery.start()
        clipboard.onChange = { [weak self] in self?.storeDidChange() }
        _ = commandCenter
        screenshotHandoff.onChange = { [weak self] in self?.storeDidChange() }
        handoff.onChange = { [weak self] in self?.storeDidChange() }
        wireless.onChange = { [weak self] in self?.storeDidChange() }
        wireless.hasBothLenses = { [weak self] in self?.camera.hasBothLenses ?? true }
        wirelessScrcpy.onChange = { [weak self] in
            self?.pcMode.recoverIfNeeded()
            self?.phoneActions.mirrorPanel.recoverIfNeeded()
            self?.phoneActions.doubleTap.recoverIfNeeded()
            self?.storeDidChange()
        }
        scrcpy.bridgeIsWired = { [weak self] in
            guard let self else { return false }
            return self.lanDiscovery.isWiredToPhone(over: self.wirelessScrcpy.bridgeInterface)
        }
        scrcpy.bridgeLeavesByCable = { [weak self] in
            LanEndpointHelpers.routeMedium(interface: self?.wirelessScrcpy.bridgeInterface,
                                           wifiInterfaceNames: LanHostInspector.cachedWifiInterfaceNames()) == .ethernet
        }
        wirelessScrcpy.activityProbe = { [weak self] in self?.scrcpy.hasActiveSessions ?? false }
        wirelessScrcpy.cleanupStaleEntry()
        notifications.onChange = { [weak self] in self?.storeDidChange() }
        notifications.screenshotsAreShown = { [weak self] in self?.environment.screenshotHandoff.enabled ?? false }
        mounts.onChange = { [weak self] in self?.storeDidChange() }
        mounts.deviceName = { [weak self] in self?.model.deviceModel }
        camera.onChange = { [weak self] in self?.storeDidChange() }
        cameraRecording.onChange = { [weak self] in self?.storeDidChange() }
        environment.screenRecording.onChange = { [weak self] in self?.storeDidChange() }
        // Only the open menu follows the 1 s tick; the card observes the controller itself.
        cameraRecording.onTick = { [weak self] in self?.refreshWhileMenuOpenSoon() }
        scrcpy.onChange = { [weak self] in
            guard let self else { return }
            self.wirelessScrcpy.scrcpyActivity(self.scrcpy.hasActiveSessions || self.environment.callSound.sound.isActive)
            self.appWindows.sessionsChanged()
            self.handOver.windowsChanged()
            // The Mirror Mode shortcuts follow the Mirror window.
            self.shortcuts.updateScope()
            self.phoneActions.mirrorSessionChanged(running: self.scrcpy.isRunning(.screen))
            self.storeDidChange()
        }
        scrcpy.soundHasItsOwnStream = { [weak self] in self?.phoneSound.hasItsOwnStream ?? false }
        phoneSound.isReachable = { [weak self] in self?.environment.streamRoute.isScrcpy ?? false }
        phoneSound.whyNot = { [weak self] in self?.environment.screenNeed?.sentence }
        let callSound = environment.callSound
        callSound.folder = { [weak self] in self?.cameraRecording.directoryURL ?? FileManager.default.temporaryDirectory }
        callSound.command = { [weak self] in self?.telemetry.callCommand($0) }
        callSound.phoneButtons = { [weak self] in self?.telemetry.callControls.map(CallButtons.init) }
        callSound.onSaved = { [weak self] in self?.transferMonitor.showReceipt($0) }
        callSound.onChange = { [weak self] in
            guard let self else { return }
            self.wirelessScrcpy.scrcpyActivity(self.scrcpy.hasActiveSessions || self.environment.callSound.sound.isActive)
            self.storeDidChange()
        }
        let callStarter = environment.callStarter
        callStarter.phase = { [weak self] in self?.telemetry.call.map { .init($0.phase) } }
        callStarter.showsCalls = { [weak self] in
            CallMenu.isWanted() && self?.telemetry.call.map { $0.supported && $0.permissionGranted && $0.enabled } ?? false
        }
        callStarter.onChange = { [weak self] in self?.storeDidChange() }
        callStarter.find = { [weak self] text in
            guard let self else { return .failed }
            let answer = await self.telemetry.findContacts(text)
            // Names nobody asked for don't belong on a screen others can see.
            if case .people = answer, text.isEmpty, self.environment.fileBrowser.privacyBlurEnabled { return .people([]) }
            return answer
        }
        phoneSound.onProblem = { [weak self] in self?.storeDidChange() }
        scrcpy.onPanelReport = { [weak self] key, on in
            if key == .screen { self?.phoneActions.mirrorPanel.reported(on: on) }
        }
        scrcpy.onDoubleClick = { [weak self] key in
            if key == .screen { self?.phoneActions.doubleTap.doubleClicked() }
        }
        scrcpy.onWokePhone = { [weak self] in self?.phoneActions.doubleTap.wokePhone() }
        scrcpy.onHandOver = { [weak self] key, notice in self?.handOver.reported(key, notice) }
        wireless.onHandOver = { [weak self] source in self?.handOver.paste(source) { self?.wireless.pasteOnPhone() } }
        scrcpy.onInputRefused = { [weak self] in
            self?.phoneActions.toast.show(icon: "touch_app", title: ScrcpyNotice.inputRefusedTitle, detail: ScrcpyNotice.inputRefusedDetail, seconds: 15)
        }
        scrcpy.onRestart = { [weak self] key in
            if key == .desktop { self?.pcMode.displayRestarting() }
        }
        phoneActions.mirrorPanel.onChange = { [weak self] in self?.storeDidChange() }
        environment.gameMode.isPanelDark = { [weak self] in self?.phoneActions.mirrorPanel.isOff ?? false }
        environment.gameMode.announce = { [weak self] title, detail in
            self?.phoneActions.toast.show(icon: "sports_esports", title: title, detail: detail)
        }
        appCatalog.onChange = { [weak self] in self?.storeDidChange() }
        scrcpy.onUnexpectedExit = { [weak self] key, status, message in
            if key == .camera {
                self?.camera.sessionEnded(status: status, message: message)
            }
            if key == .screen {
                self?.environment.mirrorEnded(status: status)
            }
            if key == .desktop {
                self?.pcMode.sessionEnded()
            }
            if key == .sound {
                self?.phoneSound.streamEnded(message: message)
            }
            if case .app(let package) = key {
                self?.appWindows.sessionEnded(package: package, status: status, message: message)
            }
            self?.storeDidChange()
        }
        pcMode.onChange = { [weak self] in self?.storeDidChange() }
        appWindows.onChange = { [weak self] in self?.storeDidChange() }
        environment.continueHere.showWholeScreen = { [weak self] in self?.showMirror() }
        environment.continueHere.label = { [weak self] in self?.appName($0) ?? $0 }
        environment.continueHere.say = { [weak self] in self?.phoneActions.toast.show(icon: $0, title: $1, detail: $2, seconds: 5) }
        // Every window poll: tiling bookkeeping, and the windowed taskbar follows scrcpy's window.
        pcMode.onWindowsChanged = { [weak self] windows, startedAt in
            guard let self else { return }
            self.pcModeTiling.windowsChanged(windows, pollStartedAt: startedAt)
            self.pcModeTaskbar.windowsPolled()
        }
        // Quick Settings' Settings button and the gear on Home open the Settings window.
        pcModeTaskbar.onOpenSettings = { [weak self] in self?.settingsController.show() }
        environment.commands.openSettings = { [weak self] in self?.settingsController.show() }
        updateStatusTitle()
        connectIfPaired()
        autoConnect.start()
        pcMode.recoverIfNeeded()
        phoneActions.mirrorPanel.recoverIfNeeded()
        phoneActions.doubleTap.recoverIfNeeded()
        preparePhoneApps()
    }

    // MARK: Phone apps in the Dock

    /// What was clicked before Conduit was ready.
    private var handedOver: [URL] = []
    private var isReady = false

    func application(_ application: NSApplication, open urls: [URL]) {
        if isReady { environment.phoneApps.open(urls) } else { handedOver += urls }
    }

    private func preparePhoneApps() {
        let apps = environment.phoneApps
        apps.onChange = { [weak self] in self?.storeDidChange() }
        apps.surroundings = .init(
            isPaired: { [weak self] in
                guard let pairing = self?.pairing, pairing.isMetadataLoaded else { return nil }
                return pairing.isPaired
            },
            connect: { [weak self] in
                guard let self else { return false }
                if self.model.state == .disconnected { self.model.connect() }
                return self.model.state == .active
            },
            hasNoWay: { [weak self] in
                guard let self else { return true }
                return !self.model.usbAdbAttached && !self.wirelessScrcpy.isEnabled
            },
            label: { [weak self] package in
                self?.appCatalog.apps.first { $0.package == package }.map(\.label).flatMap { $0.isEmpty ? nil : $0 }
            },
            icon: { [weak self] package in
                if let known = self?.appCatalog.icon(of: package) { return known }
                return await self?.appCatalog.fetchIcon(of: package)
            },
            knownIcon: { [weak self] in self?.appCatalog.icon(of: $0) },
            isOnPhone: { [weak self] in await self?.appCatalog.lists($0, device: self?.model.deviceModel) },
            say: { [weak self] in self?.phoneActions.toast.show(icon: $0, title: $1, detail: $2, seconds: $3) })
        scrcpy.windowIcon = { [weak apps] in await apps?.windowIcon($0) }
        apps.refresh()
        isReady = true
        if !handedOver.isEmpty { apps.open(handedOver) }
        handedOver = []
    }

    /// What is kept for one phone goes with it. Says nothing new most of the time.
    private func phoneInUseChanged() {
        for move in SessionSecretStore.takeMoves() {
            environment.appLibrary.phoneMoved(move.old, to: move.new)
            environment.phoneMoved(move.old, to: move.new)
        }
        environment.appLibrary.phoneInUse(pairing.pairedPeerId, paired: pairing.phones.map(\.peerId))
        notifications.phoneInUse(pairing.pairedPeerId)
        environment.callStarter.phoneInUse(pairing.pairedPeerId)
    }

    /// As the phone shows it; made from the package when the list has not come yet.
    private func appName(_ package: String) -> String {
        let label = appCatalog.apps.first { $0.package == package }?.label ?? ""
        return label.isEmpty ? PcModeTaskbarController.fallbackLabel(package) : label
    }

    private func makeHandOver() -> HandOverController {
        HandOverController(scrcpy: scrcpy, surroundings: .init(
            appName: { [unowned self] in self.appName($0) },
            pcMode: { [unowned self] in self.pcMode.phase.display.map { (self.pcMode.windows, $0.width, $0.height) } },
            focus: { try await PhoneTaskClient().focusWindow(serial: $0, window: $1, display: $2) },
            say: { [unowned self] in self.phoneActions.toast.show(icon: $0.icon, title: $0.title, detail: $0.detail, seconds: 8) },
            askToInstall: { [unowned self] names, install in
                let title = names.count == 1 ? "Install this app on the phone?" : "Install \(names.count) apps on the phone?"
                let shown = names.prefix(3).joined(separator: "\n") + (names.count > 3 ? "\nand \(names.count - 3) more" : "")
                self.phoneActions.toast.ask(icon: "download", title: title,
                                            detail: "\(shown)\nOnly install apps from people and pages you trust.", button: "Install", action: install)
            }))
    }

    /// One attach/detach pair per store, so none can keep the client after it is shut down.
    private func registerClientAttachments() {
        let a = clientAttachments
        // First of all: the old phone's alerts are gone before the new one's come in.
        a.register(attach: { [unowned self] _ in self.phoneInUseChanged() }, detach: {})
        a.register(attach: { [unowned self] in self.notifications.attach($0) }, detach: { [unowned self] in self.notifications.detach() })
        a.register(attach: { [unowned self] in self.mounts.attach($0) }, detach: { [unowned self] in self.mounts.detach() })
        a.register(attach: { [unowned self] in self.telemetry.attach($0) }, detach: { [unowned self] in self.telemetry.detach() })
        a.register(attach: { [unowned self] in self.clipboard.attach($0) }, detach: { [unowned self] in self.clipboard.detach() })
        a.register(attach: { [unowned self] in self.screenshotHandoff.attach($0) }, detach: { [unowned self] in self.screenshotHandoff.detach() })
        a.register(attach: { [unowned self] in self.handoff.attach($0) }, detach: { [unowned self] in self.handoff.detach() })
        a.register(attach: { [unowned self] in self.handOver.attach($0) }, detach: { [unowned self] in self.handOver.detach() })
        a.register(attach: { [unowned self] in self.wireless.attach($0) }, detach: { [unowned self] in self.wireless.detach() })
        a.register(attach: { [unowned self] in self.wirelessScrcpy.attach($0) }, detach: { [unowned self] in self.wirelessScrcpy.detach() })
        a.register(attach: { [unowned self] in self.camera.attach($0) }, detach: { [unowned self] in self.camera.detach() })
        a.register(attach: { [unowned self] in self.lanDiscovery.attach($0) }, detach: { [unowned self] in self.lanDiscovery.detach() })
        a.register(attach: { [unowned self] in self.appCatalog.attach($0) }, detach: { [unowned self] in self.appCatalog.detach() })
        a.register(attach: { [unowned self] in self.fileBrowser.attach($0) }, detach: { [unowned self] in self.fileBrowser.detach() })
        a.register(attach: { [unowned self] in self.transferMonitor.attach($0) }, detach: { [unowned self] in self.transferMonitor.detach() })
        a.register(attach: { [unowned self] in self.flashlight.attach($0) }, detach: { [unowned self] in self.flashlight.detach() })
        a.register(attach: { [unowned self] in self.remotePc.attach($0) }, detach: { [unowned self] in self.remotePc.detach() })
        a.register(attach: { [unowned self] in self.phoneSurfaces.attach($0) }, detach: { [unowned self] in self.phoneSurfaces.detach() })
    }

    /// A paired Mac reconnects on launch (USB or encrypted Wi-Fi) without a click.
    private func connectIfPaired() {
        let event = NSAppleEventManager.shared().currentAppleEvent
        let atLogin = event?.eventID == kAEOpenApplication
            && event?.paramDescriptor(forKeyword: keyAEPropData)?.enumCodeValue == keyAELaunchedAsLogInItem
        Task { [weak self] in
            let paired = await Task.detached(priority: .utility) {
                (try? SessionSecretStore.loadCredentials()) != nil
            }.value
            guard let self else { return }
            // Nothing in the menu bar tells a new user what to do; at login Conduit stays quiet all the same.
            if !paired, !atLogin { self.workspaceController.show() }
            guard paired, self.model.state == .disconnected else { return }
            self.model.connect()
        }
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag {
            workspaceController.show()
            environment.appOpened()
        }
        return true
    }

    /// A camera recording is finalized (SIGINT, then checked) before Conduit quits: scrcpy logs to
    /// Conduit's pipes, so it must not outlive them mid-recording.
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        let screen = environment.screenRecording
        let call = environment.callSound
        guard cameraRecording.isActive || screen.isActive || call.sound.isActive else { return .terminateNow }
        Task { @MainActor in
            async let screenSaved: Void = screen.finishForTermination()
            async let callSaved: Void = call.finishForTermination()
            await self.cameraRecording.finishForTermination()
            await screenSaved
            await callSaved
            NSApp.reply(toApplicationShouldTerminate: true)
        }
        return .terminateLater
    }

    func applicationWillTerminate(_ notification: Notification) {
        // The `adb track-devices` children would otherwise outlive the app.
        model.stopUsbWatch()
        // Nothing the phone holds down may outlive the app.
        remotePc.shutdown()
        autoConnect.stop()
        lanDiscovery.stop()
        mounts.unmountAll()
        shortcuts.tearDown()
        pcModeTaskbar.tearDown()
        callToast.hide()
        environment.macNowPlaying.shutdown()
        // Needs adb, so before scrcpy and Wireless scrcpy shut down.
        phoneActions.restoreScreenBlocking()
        phoneActions.doubleTap.restoreBlocking()
        scrcpy.terminateAllNow()
        try? FileManager.default.removeItem(at: scrcpy.handOverMark)
        // Needs adb (and the bridge), so before Wireless scrcpy shuts down.
        pcMode.terminateNow()
        // adb disconnect before the bridge goes, so no offline 127.0.0.1 entry is left behind.
        wirelessScrcpy.shutdownNow()
        camera.stop()
        screenshotHandoff.shutdown()
        handoff.shutdown()
        wireless.shutdown()
        model.disconnect()
    }

    private func setupMainMenu() {
        let mainMenu = NSMenu()

        let appMenuItem = NSMenuItem()
        let appMenu = NSMenu()
        appMenu.addItem(withTitle: "Open Conduit", action: #selector(openWorkspace), keyEquivalent: "")
        appMenu.addItem(shortcutItem(.openSettings, title: "Settings…"))
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Hide Conduit", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        let hideOthers = NSMenuItem(title: "Hide Others", action: #selector(NSApplication.hideOtherApplications(_:)), keyEquivalent: "h")
        hideOthers.keyEquivalentModifierMask = [.command, .option]
        appMenu.addItem(hideOthers)
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Quit Conduit", action: #selector(quit), keyEquivalent: "q")
        appMenuItem.submenu = appMenu
        mainMenu.addItem(appMenuItem)

        let editMenuItem = NSMenuItem()
        let editMenu = NSMenu(title: "Edit")
        editMenu.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
        editMenu.addItem(withTitle: "Redo", action: Selector(("redo:")), keyEquivalent: "Z")
        editMenu.addItem(.separator())
        editMenu.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        editMenu.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        editMenu.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        editMenu.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        editMenuItem.submenu = editMenu
        mainMenu.addItem(editMenuItem)

        // Every App Navigation and Actions & Toggles shortcut is a menu item, so its key
        // equivalent follows ShortcutStore live (ShortcutCoordinator.bind).
        mainMenu.addItem(shortcutMenu("Go", [
            WorkspaceSection.allCases.map(\.shortcutAction),
            [.openCommands, .focusSearch, .refreshView],
            [.showPhones, .toggleWorkspace],
        ]))
        mainMenu.addItem(shortcutMenu("Phone", [
            [.toggleMirror, .toggleCamera, .toggleCameraRecording, .togglePcMode],
            [.toggleMount, .toggleClipboardSync, .takeScreenshot, .togglePhoneScreenOff],
            [.toggleWifi, .toggleMobileData, .toggleBluetooth, .toggleDoNotDisturb, .cycleRinger, .toggleLocation],
        ]))

        let windowMenuItem = NSMenuItem()
        let windowMenu = NSMenu(title: "Window")
        // ⌘M is Toggle Mirror's default shortcut.
        windowMenu.addItem(withTitle: "Minimize", action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "")
        windowMenu.addItem(withTitle: "Close", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        windowMenuItem.submenu = windowMenu
        mainMenu.addItem(windowMenuItem)

        NSApp.mainMenu = mainMenu
        NSApp.windowsMenu = windowMenu
    }

    /// A menu item that performs `action` and carries its current shortcut.
    private func shortcutItem(_ action: ShortcutAction, title: String? = nil) -> NSMenuItem {
        let item = NSMenuItem(title: title ?? action.title, action: #selector(performShortcut(_:)), keyEquivalent: "")
        item.target = self
        item.representedObject = action.rawValue
        shortcuts.bind(item, to: action)
        return item
    }

    private func shortcutMenu(_ title: String, _ groups: [[ShortcutAction]]) -> NSMenuItem {
        let menu = NSMenu(title: title)
        for (index, group) in groups.enumerated() {
            if index > 0 { menu.addItem(.separator()) }
            group.forEach { menu.addItem(shortcutItem($0)) }
        }
        let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        item.submenu = menu
        return item
    }

    /// Per-session phone state after a seamless session swap: the camera's orientation watch, a
    /// wireless stream that was still starting (live ones block the swap), the flashlight and
    /// the Files view. Screenshot handoff re-arms itself in Rust.
    private func sessionReplaced() {
        camera.connectionChanged(active: false)
        camera.connectionChanged(active: true)
        wireless.connectionChanged(active: false)
        wireless.connectionChanged(active: true)
        flashlight.sessionReplaced()
        remotePc.sessionReplaced()
        phoneSurfaces.sessionReplaced()
        fileBrowser.refresh()
    }

    private func storeDidChange() {
        environment.phones.stateChanged()
        environment.mirrorIfJustOpened()
        environment.openMirrorForBrokenScreen()
        flashlight.cameraRunningChanged(environment.isCameraRunning)
        phoneSound.update()
        // Never move the tunnel from Wi-Fi to USB under a live stream: scrcpy over the Wi-Fi
        // bridge, or the encrypted Wi-Fi H.264 mirror/camera (a static screen can go seconds
        // without a frame, so the tunnel's own media check is not enough).
        model.setRouteHold(scrcpy.hasBridgeSessions || wireless.phase != .idle || environment.callSound.isOnBridge)
        updateStatusTitle()
        // Closed, the menu is rebuilt when it next opens (menuNeedsUpdate).
        if StatusMenuPolicy.rebuildOnStoreChange(menuOpen: statusMenuOpen) { refresh() }
        pcModeTaskbar.refresh()
        environment.followCall()
        callToast.update()
        phoneSurfaces.changed()
        environment.notifyChanged()
    }

    /// The hub icon (filled while connected, outlined otherwise), or the `Conduit ●` title when the
    /// asset catalog has no icon; assigned only on a change of state.
    private func updateStatusTitle() {
        let connected = model.state == .active
        let title = StatusMenuPolicy.title(connected: connected)
        guard title != statusTitle, let button = statusItem?.button else { return }
        statusTitle = title
        if let image = NSImage(named: StatusMenuPolicy.imageName(connected: connected)) {
            image.isTemplate = true
            image.accessibilityDescription = title
            button.image = image
            button.title = ""
        } else {
            button.image = nil
            button.title = title
        }
        button.toolTip = connected ? "Conduit: connected" : "Conduit: not connected"
    }

    // MARK: NSMenuDelegate (status menu)

    func menuNeedsUpdate(_ menu: NSMenu) {
        guard menu === statusItem?.menu else { return }
        refresh()
    }

    func menuWillOpen(_ menu: NSMenu) {
        guard menu === statusItem?.menu else { return }
        statusMenuOpen = true
        refresh()
        // The header's latency and battery are live while the menu is open.
        statusMenuLiveCancellables = [
            model.latency.objectWillChange.sink { [weak self] _ in self?.refreshWhileMenuOpenSoon() },
            telemetry.batteryModel.objectWillChange.sink { [weak self] _ in self?.refreshWhileMenuOpenSoon() },
            notifications.running.objectWillChange.sink { [weak self] _ in self?.refreshWhileMenuOpenSoon() },
            // `.common`: the menu holds the run loop in its own mode.
            Timer.publish(every: 1, on: .main, in: .common).autoconnect().sink { [weak self] _ in
                if self?.menuExtras.hasClock == true { self?.refreshWhileMenuOpenSoon() }
            },
        ]
    }

    func menuDidClose(_ menu: NSMenu) {
        guard menu === statusItem?.menu else { return }
        statusMenuOpen = false
        statusMenuLiveCancellables = []
    }

    private var statusMenuLiveCancellables: [AnyCancellable] = []

    private func refreshWhileMenuOpenSoon() {
        // objectWillChange fires before the new value lands: read it on the next main-queue turn
        // (the main queue is serviced while the menu tracks events).
        DispatchQueue.main.async { [weak self] in
            MainActor.assumeIsolated {
                guard let self, self.statusMenuOpen else { return }
                self.refresh()
            }
        }
    }

    private func statusMenu(_ groups: [[StatusMenu]]) -> NSMenu {
        let menu = NSMenu()
        for (index, group) in groups.enumerated() {
            if index > 0 { menu.addItem(.separator()) }
            for part in group {
                if part == .live { menuExtras.liveItems.forEach(menu.addItem) } else { statusItems[part].map(menu.addItem) }
            }
        }
        return menu
    }

    private func refresh() {
        updateStatusTitle()

        statusItems[.state]?.title = statusLine
        statusItems[.localNetworkBlocked]?.isHidden = !(lanDiscovery.localNetworkDenied || model.localNetworkBlocked)
        statusItems[.wirelessOff]?.isHidden = !(model.state == .active && lanDiscovery.phoneLan?.wirelessEnabled == false)
        statusItems[.connect]?.isHidden = !pairing.isPaired || model.state != .disconnected
        statusItems[.disconnect]?.isHidden = model.state == .disconnected
        menuExtras.refresh()

        let isOn: [StatusMenu: Bool] = [
            .screen: environment.isMirroring, .pcMode: pcMode.isActive, .camera: environment.isCameraRunning,
            .ring: telemetry.isRinging, .finder: mounts.mountedURL != nil,
        ]
        for (part, on) in isOn { statusItems[part]?.title = part.title(isOn: on) }
        statusItems[.screenOverWifi]?.title = wirelessScrcpy.status.menuTitle

        let switches: [StatusMenu: Bool] = [
            .sharedClipboard: clipboard.autoSyncEnabled, .screenshots: screenshotHandoff.enabled,
            .copyScreenshots: screenshotHandoff.autoCopyEnabled, .floatingAlerts: notifications.floatingAlertsEnabled,
            .hideSensitive: notifications.hideSensitiveApps, .recordCamera: cameraRecording.isActive,
        ]
        for (part, on) in switches { statusItems[part]?.state = on ? .on : .off }
    }

    private var statusLine: String {
        guard model.state == .active else {
            if !pairing.isPaired { return "No phone yet" }
            switch model.state {
            case .disconnected, .active: return "Not connected"
            case .reconnecting: return "Reconnecting…"
            case .ensuringForward, .startingService, .connecting, .handshaking: return "Connecting…"
            }
        }
        var parts = [environment.phoneName ?? "Phone", model.isWifiRoute ? model.routeShortName : "Cable"]
        if let battery = telemetry.battery { parts.append("\(battery.levelPct)%") }
        return parts.joined(separator: " · ")
    }

    func validateMenuItem(_ item: NSMenuItem) -> Bool {
        switch item.action {
        case #selector(performShortcut(_:)):
            guard let id = item.representedObject as? String, let action = ShortcutAction(rawValue: id) else { return false }
            if action == .toggleCameraRecording {
                item.state = cameraRecording.isActive ? .on : .off
            }
            return shortcuts.canPerform(action)
        case #selector(toggleMount):
            return !mounts.isBusy && (mounts.mountedURL != nil || model.state == .active)
        case #selector(toggleRing):
            return model.state == .active
        case #selector(toggleMirror):
            return environment.isMirroring || Self.routeUsable(environment.streamRoute)
        case #selector(continueHere):
            return environment.streamRoute.isScrcpy
        case #selector(togglePCMode):
            return pcMode.isActive || environment.streamRoute.isScrcpy
        case #selector(toggleWirelessScrcpyArm):
            let status = wirelessScrcpy.status
            return status.offersDisarm ? status.canDisarm : status.canArm
        case #selector(toggleCamera):
            return environment.isCameraRunning || Self.routeUsable(environment.streamRoute)
        case #selector(toggleCameraRecording):
            return cameraRecording.canToggle
        case #selector(sendToPhone):
            return model.state == .active
        default:
            return true
        }
    }

    // MARK: Actions

    @objc private func openWorkspace() {
        workspaceController.show()
    }

    @objc private func continueHere() {
        environment.continueHere.start()
    }

    @objc private func performShortcut(_ sender: NSMenuItem) {
        guard let id = sender.representedObject as? String, let action = ShortcutAction(rawValue: id) else { return }
        shortcuts.perform(action)
    }

    @objc private func toggleConnection() {
        if model.state == .disconnected {
            model.connect()
        } else {
            model.disconnect()
        }
    }

    @objc private func sendToPhone() {
        workspaceController.show()
        environment.commands.sheet = .sendToPhone
    }

    private func pairViaCode() {
        activateForDialog()
        let alert = NSAlert()
        alert.messageText = "Pair with a code"
        alert.informativeText = "Paste the code that Conduit shows on your phone. It works once."
        alert.addButton(withTitle: "Pair")
        alert.addButton(withTitle: "Cancel")

        let input = NSTextField(frame: NSRect(x: 0, y: 0, width: 360, height: 24))
        input.placeholderString = "conduit://pair?v=1&..."
        alert.accessoryView = input

        Task { [weak self] in
            guard await Dialogs.ask(alert) == .alertFirstButtonReturn, let self else { return }
            let code = input.stringValue
            let result = await self.pairing.pair(uri: code)
            self.activateForDialog()
            let done = NSAlert()
            switch result {
            case .success(let creds):
                done.messageText = "Paired with \(creds.deviceName)"
                done.informativeText = "Security code: \(creds.sasCode)"
            case .failure(let error):
                done.alertStyle = .warning
                done.messageText = "That didn't work"
                done.informativeText = error.localizedDescription
            }
            done.addButton(withTitle: "OK")
            _ = await Dialogs.ask(done)
        }
    }

    /// Ends everything that runs on the phone in use, so another one can take its place: windows
    /// and PC Mode close the normal way (the phone gets its settings and its screen back), the
    /// Finder volume is ejected, the bridge goes. Nil: the user stays, or something did not end.
    /// `quietly`: Conduit switches by itself, so nothing is asked or shown and nothing that runs is ended.
    private func leavePhone(quietly: Bool) async -> WirelessArm? {
        var running: [String] = []
        if pcMode.isActive { running.append("PC Mode") }
        if cameraRecording.isActive || environment.screenRecording.isActive { running.append("the recording") }
        if scrcpy.hasOpenWindows { running.append("the phone's windows") }
        if await model.activeTransferCount() > 0 { running.append("the file transfer") }
        if !running.isEmpty {
            guard !quietly else { return nil }
            activateForDialog()
            let alert = NSAlert()
            alert.messageText = "Switch phones?"
            alert.informativeText = "This ends \(running.formatted(.list(type: .and))) on \(pairing.pairedDeviceName ?? "this phone")."
            alert.addButton(withTitle: "End and switch")
            alert.addButton(withTitle: "Stay")
            guard await Dialogs.ask(alert) == .alertFirstButtonReturn else { return nil }
        }
        await cameraRecording.finishForTermination()
        await environment.screenRecording.finishForTermination()
        pcMode.stop()
        await Self.wait(seconds: 12) { !self.pcMode.isActive }
        guard !pcMode.isActive else {
            if !quietly { await showSwitchFailed("PC Mode is still closing. Try again in a moment.") }
            return nil
        }
        await scrcpy.stopAllAndWait()
        await mirrorLetsGo()
        camera.stop()
        await mounts.unmountForUnpair()
        guard let arm = await wirelessScrcpy.leavePhone() else {
            if !quietly { await showSwitchFailed("Screen over Wi-Fi is still being turned off. Try again in a moment.") }
            return nil
        }
        lanDiscovery.updatePairing(peerId: nil, lastKnownHost: nil)
        return arm
    }

    private func showSwitchFailed(_ why: String) async {
        activateForDialog()
        let alert = NSAlert()
        alert.messageText = "Couldn't switch phones"
        alert.informativeText = why
        _ = await Dialogs.ask(alert)
    }

    /// Once scrcpy has ended, the Mirror lights the phone's screen again and gives double-tap back over adb.
    private func mirrorLetsGo() async {
        // A note of another phone is not answered by this one, however long this waits.
        let own = wirelessScrcpy.armedSerialNo
        await Self.wait(seconds: 6) {
            let held = UserDefaults.standard.stringArray(forKey: DefaultsKey.mirrorDoubleTapHeld.rawValue) ?? []
            return !self.phoneActions.mirrorPanel.owesLight && !held.contains { own == nil || $0 == own }
        }
    }

    private static func wait(seconds: Int, until done: @MainActor () -> Bool) async {
        for _ in 0..<(seconds * 10) where !done() { try? await Task.sleep(for: .milliseconds(100)) }
    }

    private func activateForDialog() {
        if #available(macOS 14.0, *) {
            NSApp.activate()
        } else {
            NSApp.activate(ignoringOtherApps: true)
        }
    }

    @objc private func toggleMount() {
        if mounts.mountedURL != nil { mounts.unmount() } else { mounts.mount() }
    }

    @objc private func toggleMirror() {
        environment.toggleMirror(ScrcpyConfig(mode: .screen(scrcpy.screenOptions), windowTitle: "Conduit — Phone"))
    }

    private func showMirror() {
        if environment.isMirroring { scrcpy.bringToFront(.screen) } else { toggleMirror() }
    }

    private static func routeUsable(_ route: PhoneStreamRoute) -> Bool {
        if case .unavailable = route { return false }
        return true
    }

    @objc private func togglePCMode() {
        pcMode.toggle()
    }

    @objc private func toggleCamera() {
        environment.toggleCamera()
    }

    @objc private func toggleCameraRecording() {
        cameraRecording.toggle()
    }

    @objc private func toggleWirelessScrcpyArm() {
        if wirelessScrcpy.status.offersDisarm { wirelessScrcpy.disarm() } else { wirelessScrcpy.arm() }
    }

    /// Feeds tunnel route and USB presence to Wireless scrcpy, which starts or stops the bridge.
    private func updateWirelessScrcpy() {
        var host: String?
        if case .wifi(let h, _) = model.activeRoute { host = h }
        wirelessScrcpy.update(
            tunnelActive: model.state == .active,
            wifiHost: host,
            via: model.routeInterface,
            usbSerial: model.usbAdbAttached ? AdbTarget.shared.serial : nil,
            peerKnown: model.peer != nil,
            phoneSdk: model.phoneSdk
        )
    }

    @objc private func toggleRing() {
        telemetry.toggleRing()
    }

    @objc private func toggleAutoSync() {
        clipboard.autoSyncEnabled.toggle()
    }

    @objc private func toggleScreenshotHandoff() {
        screenshotHandoff.toggle()
    }

    @objc private func toggleScreenshotAutoCopy() {
        screenshotHandoff.autoCopyEnabled.toggle()
    }

    @objc private func toggleFloatingAlerts() {
        notifications.floatingAlertsEnabled.toggle()
    }

    @objc private func toggleHideSensitive() {
        notifications.hideSensitiveApps.toggle()
    }

    @objc private func quit() {
        NSApp.terminate(nil)
    }
}
