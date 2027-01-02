import Foundation

/// Every UserDefaults key the app uses, in one place (R-46), so a reset or a "clear on unpair"
/// can be written from this list instead of a grep. Raw values are the strings already on disk:
/// nothing is renamed, so no setting is lost. The PC Mode restore journal is recovery state and no
/// longer lives here (`RecoveryJournalFile`).
public enum DefaultsKey: String, CaseIterable, Sendable {
    // Connection
    case transportMode = "conduit.transportMode"
    case lastLanHost = "conduit.pairing.lastLanHost"
    case lastLanHostPeer = "conduit.pairing.lastLanHostPeer"
    /// Every paired phone and which one is in use (`PhoneRoster`, no secrets).
    case pairedPhones = "conduit.pairing.phones"
    /// Zero-click pairing when an adb-authorized phone is plugged in (default on).
    case autoPairOverUsb = "conduit.pairing.autoPairOverUsb"
    /// Switch to another paired phone when the one in use is gone (default off).
    case switchPhoneAutomatically = "conduit.phones.switchAutomatically"
    /// Set once the first launch made its Open at Login decision (`LoginItemPolicy`).
    case loginItemDecided = "conduit.loginItem.decided"
    /// The phones whose setup card on Home is still open, and how far each is (`PhoneReadyController`).
    case phoneSetupCards = "conduit.setup.cards"
    /// Id of the notes shown last (`WhatsNew`).
    case whatsNewSeen = "conduit.whatsNew.seen"
    /// Look for the phone one hop past this Mac's router, when the phone tethers it (default off).
    case findPhoneBehindRouter = "conduit.lan.findPhoneBehindRouter"
    /// Peer id of the phone last found there (`LanEndpointHelpers.hopsForPhone`).
    case phoneBehindRouter = "conduit.lan.phoneBehindRouter"
    /// Connect to the phone over this Mac's network cable even while Wi-Fi is macOS's first choice (default off).
    case useNetworkCable = "conduit.lan.useNetworkCable"
    // Wireless scrcpy
    case wirelessArmedSerialNo = "conduit.wirelessScrcpy.armedSerialNo"
    case wirelessArmedPort = "conduit.wirelessScrcpy.armedPort"
    case wirelessLastBridgeSerial = "conduit.wirelessScrcpy.lastBridgeSerial"
    case wirelessIdleAutoDisarm = "conduit.wirelessScrcpy.idleAutoDisarm"
    /// Arm by itself whenever the phone is plugged in (default on; off once the user turns Wireless scrcpy off).
    case wirelessAutoArm = "conduit.wirelessScrcpy.autoArm"
    /// The phone accepted `persist.adb.tcp.port`, so adbd listens on the shared port after a reboot.
    case wirelessPortPersistent = "conduit.wirelessScrcpy.portPersistent"
    case wirelessUserDisarmed = "conduit.wirelessScrcpy.userDisarmed"
    // Mirror
    /// Serial numbers of phones whose panel a mirror left dark and that have not been lit again yet
    /// (crash, lost link; `DarkPanels`).
    case mirrorPanelDark = "conduit.mirror.panelDark"
    /// Serial numbers of phones whose double-tap setting the Mirror switched off and has not yet
    /// confirmed back on (`DoubleTapTakeover`).
    case mirrorDoubleTapHeld = "conduit.mirror.doubleTapHeld"
    /// Preset, quality and switches of the Mirror page (`SavedMirrorChoices`).
    case mirrorOptions = "conduit.mirror.options"
    /// Phones whose own video encoder does not work (`SoftwareEncoderMemory`).
    case mirrorSoftwareEncoder = "conduit.mirror.softwareEncoder"
    /// Controllers at this Mac also reach the phone. Stored only once switched off.
    case mirrorGamepads = "conduit.mirror.gamepads"
    case streamMeter = "conduit.stream.meter"
    /// Bool, off by default (`LinkQualityController`).
    case mirrorFollowsLink = "conduit.mirror.followsLink"
    /// Bool, off by default (`TrueMouseController`).
    case mirrorTrueMouse = "conduit.mirror.trueMouse"
    /// Calls as a panel, on Home and in the menu bar menu. On until switched off.
    case callAlerts = "conduit.calls.alerts"
    /// Record and Talk on this Mac are offered during a call (`CallSound.isWanted`).
    case callSound = "conduit.calls.sound"
    /// The user has read what recording a call means (`CallSound.question`).
    case callRecordingKnown = "conduit.calls.recordingKnown"
    /// The panel of a running call is only a bar: name, clock, Mute and End.
    case callPanelSmall = "conduit.calls.panelSmall"
    /// `SoundDevice.saved`: what calls on this Mac listen with and play on. Without them it is what macOS uses (`CallDevices`).
    case callMicrophone = "conduit.calls.microphone"
    case callSpeakers = "conduit.calls.speakers"
    /// A speaker was chosen once, so FineTune keeps one for Conduit and has to hear of every change (`CallDevices.tellFineTune`).
    case callSpeakersTold = "conduit.calls.speakersTold"
    /// The Mirror starts when Conduit opens. Bool, off by default (`MirrorWhenAppOpens`).
    case mirrorWhenAppOpens = "conduit.mirror.whenAppOpens"
    /// Peer ids of the phones whose screen is broken (`BrokenScreen`).
    case brokenScreens = "conduit.phones.brokenScreen"
    /// The Mirror starts when its page opens.
    case mirrorStartOnOpen = "conduit.mirror.startOnOpen"
    /// Lens, angle, shape and zoom (`SavedCameraChoices`).
    case cameraOptions = "conduit.camera.options"
    /// `CameraQuality`.
    case cameraQuality = "conduit.camera.quality"
    /// Whether the Options of a card on the Mirror page are open (`MirrorCard`).
    case mirrorOptionsOpen = "conduit.mirror.optionsOpen"
    case pcModeOptionsOpen = "conduit.pcMode.optionsOpen"
    case cameraOptionsOpen = "conduit.camera.optionsOpen"
    // PC Mode
    case pcModeOptions = "conduit.pcMode.options"
    case pcModeAutoTile = "conduit.pcMode.autoTile"
    case pcModePinnedPackages = "conduit.pcMode.pinnedPackages"
    /// `RecentApps`: package names.
    case pcModeRecentPackages = "conduit.pcMode.recentPackages"
    /// `PcModeWallpaper`.
    case pcModeWallpaper = "conduit.pcMode.wallpaper"
    /// Bool, on by default: app icons on the desktop.
    case pcModeDesktopIcons = "conduit.pcMode.desktopIcons"
    /// Bool, off by default (`TrueMouseController`).
    case pcModeTrueMouse = "conduit.pcMode.trueMouse"
    /// Legacy location of the restore journal; read once and moved to `RecoveryJournalFile`.
    case pcModeLegacySettingsJournal = "conduit.pcMode.settingsJournal"
    // Remote PC
    /// Peer ids of the phones that may control this Mac (`ChosenPhones`; none by default).
    case remotePcAllowed = "conduit.remotePc.allowed"
    // Apps and Alerts pages: package names only
    /// Peer id -> pinned packages (`PackagesByPhone`).
    case appsPinned = "conduit.apps.pinned"
    /// Peer id -> packages opened from Conduit, newest first (`PackagesByPhone`).
    case appsRecent = "conduit.apps.recent"
    /// Peer id -> packages among this Mac's apps (`PackagesByPhone`, `PhoneAppLaunchers`).
    case appsOnMac = "conduit.apps.onMac"
    /// `AppSort`.
    case appsSort = "conduit.apps.sort"
    /// Apps whose alerts never pop up on this Mac (`MutedApps`).
    case alertsMuted = "conduit.alerts.muted"
    case alertsByApp = "conduit.alerts.byApp"
    // Features (older bare keys kept as they are)
    case clipboardAutoSync = "clipboardAutoSync"
    case floatingAlerts = "floatingAlertsEnabled"
    case hideSensitiveApps = "hideSensitiveApps"
    case screenshotHandoff = "screenshotHandoffEnabled"
    case screenshotAutoCopy = "screenshotAutoCopyEnabled"
    /// Bool, off by default: `PictureKeeper`.
    case saveNewPictures = "conduit.pictures.saveNew"
    case shortcuts = "conduit.shortcuts.v1"
    case cameraRecording = "conduit.cameraRecording.v1"
    case transferPanelAnchor = "TransferPanel.anchor"
    // Files
    /// Folders as a list or as tiles, and the same for the media tabs: `FilesLayout`.
    case filesLayout = "conduit.files.layout"
    case filesMediaLayout = "conduit.files.mediaLayout"
    /// Bool, off by default: files from the phone go into Downloads itself (`PhoneDownloads`).
    case saveIntoDownloads = "conduit.files.saveIntoDownloads"
    // Paths the user typed for tools on this Mac (`ToolPath`)
    case toolAdbPath = "conduit.tools.adbPath"
    case toolScrcpyPath = "conduit.tools.scrcpyPath"
    // Theme
    /// `InterfaceFont`.
    case interfaceFont = "conduit.look.interfaceFont"
    case themeLegacyPreset = "pixelMonetPreset"
    case themeLegacyDynamicMedia = "pixelDynamicFromNowPlaying"
    case themeAppearance = "pixelAppearancePreference"
    case themeStatic = "pixelThemeStatic"
    case themeDynamicSource = "pixelThemeDynamicSource"
    case themeAccent = "pixelThemeAccent"
    case themePhoneTones = "pixelThemeLastPhoneTones"
    /// Pixel or Liquid Glass surfaces: `AppLook`.
    case look = "conduit.look"
    /// The Glass slider, 0 (Clear) to 1 (Tinted): `GlassTint`.
    case lookGlassTint = "conduit.look.glassTint"
    /// Home's player: `PlayerStyle`.
    case homePlayerStyle = "conduit.home.playerStyle"
    /// The phone's song in this Mac's own Now Playing. On until switched off (`MacNowPlaying`).
    case macNowPlaying = "conduit.nowPlaying.onThisMac"
}

/// Recovery state written atomically to its own file (R-46): `Application Support/Conduit/<name>`,
/// mode 0600. A failed write is reported, never silently dropped.
public struct RecoveryJournalFile: Sendable {
    public let url: URL

    public init(url: URL) {
        self.url = url
    }

    /// `Application Support/Conduit/pcmode-restore-journal.json`.
    public static func pcModeJournal(appSupport: URL) -> RecoveryJournalFile {
        RecoveryJournalFile(url: appSupport.appendingPathComponent("Conduit", isDirectory: true)
            .appendingPathComponent("pcmode-restore-journal.json", isDirectory: false))
    }

    public func read() -> Data? {
        try? Data(contentsOf: url)
    }

    /// `nil` removes the file.
    public func write(_ data: Data?) throws {
        guard let data else {
            if FileManager.default.fileExists(atPath: url.path) { try FileManager.default.removeItem(at: url) }
            return
        }
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try data.write(to: url, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
    }

    /// Moves a journal an older build kept in UserDefaults into the file once (the file wins when
    /// both exist), then forgets the old copy.
    public func adoptLegacy(from defaults: UserDefaults, key: DefaultsKey) {
        guard let legacy = defaults.data(forKey: key.rawValue) else { return }
        if read() == nil {
            guard (try? write(legacy)) != nil else { return }
        }
        defaults.removeObject(forKey: key.rawValue)
    }
}
