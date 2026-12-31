import AppKit
import ConduitHelpers
import SwiftUI

/// The Now Playing pill's track (memory only, from `TelemetryStore.media`).
struct QuickSettingsNowPlaying: Equatable {
    var title: String
    var artist: String
    var isPlaying: Bool
    var canPrevious: Bool
    var canNext: Bool
}

enum QuickSettingsMountState: Equatable {
    /// Not connected: nothing to mount.
    case unavailable
    case unmounted
    case busy
    case mounted
}

enum QuickSettingsScreenshotState: Equatable {
    case idle
    case capturing
    /// Shows a checkmark for a moment.
    case copied
}

/// A phone change that would end a PC Mode session running over the Wi-Fi bridge; Quick Settings
/// asks first.
enum QuickSettingsConfirmation: Equatable {
    case wifiOff
    case airplaneOn

    var message: String {
        switch self {
        case .wifiOff: return "PC Mode reaches the phone over Wi-Fi. Turning Wi-Fi off ends this session."
        case .airplaneOn: return "PC Mode reaches the phone over Wi-Fi. Airplane mode ends this session."
        }
    }

    var confirmTitle: String {
        switch self {
        case .wifiOff: return "Turn Off Wi-Fi"
        case .airplaneOn: return "Turn On Airplane Mode"
        }
    }
}

/// What Quick Settings' controls do. Implemented by `PcModeTrayController`; every action returns
/// at once and runs its phone or file work in a Task.
@MainActor
protocol QuickSettingsActions: AnyObject {
    func openConduitSettings()
    func showShortcutList()
    func stopPcMode()
    func mediaPrevious()
    func mediaPlayPause()
    func mediaNext()
    func toggleSystem(_ toggle: PhoneSystemToggle)
    func cycleRinger()
    func confirmPendingChange()
    func cancelPendingChange()
    func takeScreenshot()
    func toggleClipboardSync()
    func toggleMount()
    func toggleScreenOff()
    func toggleAutoTile()
    func toggleFloatingAlerts()
    func openQrScanner()
    func setLevel(_ kind: LevelKind, to level: PhoneLevel)
    func setWallpaper(_ wallpaper: PcModeWallpaper)
    func toggleDesktopIcons()
    func toggleGameMode()
    func toggleTrueMouse()
}

/// State the Quick Settings panel renders. Values are only assigned when they change; controls
/// update it optimistically so rapid clicks never wait on the phone.
@MainActor
final class QuickSettingsModel: ObservableObject {
    @Published var deviceModel = "Phone"
    /// `Cable · 60 Hz · 82%`.
    @Published var statusLine = ""
    /// nil: nothing playing.
    @Published var nowPlaying: QuickSettingsNowPlaying?
    @Published var isConnected = false
    @Published var routeIcon = "link_off"
    /// `USB · 2 ms`, or `Offline`.
    @Published var routeText = "Not connected"
    @Published var routeHelp: String?
    /// `2928 × 1744`.
    @Published var displayLine: String?
    /// The phone's Wi-Fi, data, Bluetooth, airplane, ringer, DND and location, as last read back.
    @Published var system = PhoneSystemState()
    /// The phone has been read at least once this session (tiles are disabled until then).
    @Published var systemLoaded = false
    /// Changes sent but not confirmed by a read-back yet: the tile shows the requested state.
    @Published var pendingToggles: [PhoneSystemToggle: Bool] = [:]
    @Published var pendingRinger: PhoneRingerMode?
    /// A Wi-Fi off / airplane on request waiting for the user's OK (Wi-Fi bridge sessions).
    @Published var confirmation: QuickSettingsConfirmation?
    @Published var clipboardSync = false
    @Published var mount: QuickSettingsMountState = .unavailable
    @Published var screenOff = false
    @Published var autoTile = true
    @Published var floatingAlerts = true
    /// nil: the app on the phone draws only its first picture.
    @Published var wallpaper: PcModeWallpaper?
    /// nil: it draws no icons.
    @Published var desktopIcons: Bool?
    /// nil: this scrcpy can't.
    @Published var trueMouse: Bool?
    @Published var gameMode = false
    /// Why Game Mode can't be switched on; nil: it can.
    @Published var gameModeProblem: String?
    /// The phone app the QR Scanner tile opens (Google Lens or a camera); nil when none is listed.
    @Published var qrScannerLabel: String?
    @Published var qrScannerAvailable = false
    @Published var screenshot: QuickSettingsScreenshotState = .idle
    /// nil until the phone reported it.
    @Published var volume: PhoneLevel?
    @Published var brightness: PhoneLevel?
    /// A short status ("Screenshot copied") or error, cleared after a few seconds.
    @Published var message: String?

    weak var actions: QuickSettingsActions?

    func set<Value: Equatable>(_ keyPath: ReferenceWritableKeyPath<QuickSettingsModel, Value>, _ value: Value) {
        if self[keyPath: keyPath] != value { self[keyPath: keyPath] = value }
    }

    /// The state a tile shows: a pending request, else the phone's last answer.
    func displayed(_ toggle: PhoneSystemToggle) -> Bool? {
        pendingToggles[toggle] ?? system[toggle]
    }

    var displayedRinger: PhoneRingerMode? { pendingRinger ?? system.ringer }
}

/// Stitch's Quick Settings card, wired only to what Conduit can really do: device header with
/// Settings and Stop PC Mode, Now Playing and Route pills, an inner rounded card of circular
/// toggles (white when on) in three groups (phone connectivity, modes and sound, Conduit tools),
/// and sliders for the media volume and the phone's brightness. Phone tiles read back the phone's real state. Shown
/// 10 pt above the taskbar, 16 pt from its right end, on the panel's single NSVisualEffectView.
/// Observes only `QuickSettingsModel`.
struct QuickSettingsPanelView: View {
    @ObservedObject var model: QuickSettingsModel

    static let width: CGFloat = 384

    var body: some View {
        VStack(alignment: .leading, spacing: PcModeStyle.spaceMD) {
            header
            HStack(spacing: PcModeStyle.spaceSM) {
                nowPlayingPill
                routePill
            }
            toggleCard
            if let confirmation = model.confirmation {
                confirmationCard(confirmation)
                    .transition(.opacity)
            }
            VStack(spacing: PcModeStyle.spaceSM) {
                levelRow(.volume, model.volume)
                levelRow(.brightness, model.brightness)
            }
            if let wallpaper = model.wallpaper { wallpaperRow(wallpaper) }
            if let message = model.message {
                Text(message)
                    .font(PcModeStyle.labelSm)
                    .foregroundColor(PcModeStyle.onSurfaceVariant)
                    .lineLimit(3)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, PcModeStyle.spaceXS)
                    .transition(.opacity)
            }
        }
        .padding(PcModeStyle.spaceLG)
        .frame(width: Self.width)
        .background(PcModeStyle.container.opacity(0.95))
        .clipShape(RoundedRectangle(cornerRadius: PcModeStyle.radiusXL, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: PcModeStyle.radiusXL, style: .continuous)
                .strokeBorder(PcModeStyle.outline, lineWidth: 1)
        )
        .environment(\.colorScheme, .dark)
        .animation(PixelMotion.defaultEffects, value: model.message)
        .animation(PixelMotion.defaultEffects, value: model.confirmation)
    }

    // MARK: Header

    private var header: some View {
        HStack(spacing: PcModeStyle.spaceSM) {
            PixelIcon("smartphone", size: 16)
                .foregroundColor(PcModeStyle.onSurface)
                .frame(width: 32, height: 32)
                .background(Circle().fill(PcModeStyle.containerHigh))
                .overlay(Circle().strokeBorder(PcModeStyle.outline, lineWidth: 1))
            VStack(alignment: .leading, spacing: 1) {
                Text(model.deviceModel)
                    .font(PcModeStyle.titleSm)
                    .foregroundColor(PcModeStyle.onSurface)
                    .lineLimit(1)
                if !model.statusLine.isEmpty {
                    Text(model.statusLine)
                        .font(PcModeStyle.monoSm)
                        .foregroundColor(PcModeStyle.onSurfaceVariant)
                        .lineLimit(1)
                }
            }
            Spacer(minLength: PcModeStyle.spaceSM)
            QuickSettingsCircleButton(icon: "keyboard", title: "Keyboard shortcuts") {
                model.actions?.showShortcutList()
            }
            QuickSettingsCircleButton(icon: "settings", title: "Settings") {
                model.actions?.openConduitSettings()
            }
            Button { model.actions?.stopPcMode() } label: {
                Text("Stop")
                    .font(PcModeStyle.labelMd)
                    .foregroundColor(PcModeStyle.onSurface)
                    .padding(.horizontal, PcModeStyle.spaceMD)
                    .frame(height: 32)
            }
            .buttonStyle(PcModeFlatButtonStyle(resting: PcModeStyle.containerHigh))
            .help("Ends PC Mode. The phone stays on")
            .accessibilityLabel("Close PC Mode")
        }
    }

    // MARK: Wide pills

    private var nowPlayingPill: some View {
        let track = model.nowPlaying
        return HStack(spacing: PcModeStyle.spaceSM) {
            Button {
                model.actions?.mediaPlayPause()
            } label: {
                PixelIcon(track?.isPlaying == true ? "pause" : "play_arrow", size: 16, isFilled: true)
                    .foregroundColor(track == nil ? PcModeStyle.onSurfaceVariant : PcModeStyle.onActive)
                    .frame(width: 32, height: 32)
                    .background(Circle().fill(track == nil ? PcModeStyle.container : PcModeStyle.active))
            }
            .buttonStyle(.plain)
            .disabled(track == nil)
            .help(track?.isPlaying == true ? "Pause" : "Play")
            .accessibilityLabel(track?.isPlaying == true ? "Pause" : "Play")

            VStack(alignment: .leading, spacing: 0) {
                Text(track?.title ?? "Nothing playing")
                    .font(PcModeStyle.labelMd)
                    .foregroundColor(track == nil ? PcModeStyle.onSurfaceVariant : PcModeStyle.onSurface)
                    .lineLimit(1)
                    .truncationMode(.tail)
                if let artist = track?.artist, !artist.isEmpty {
                    Text(artist)
                        .font(PcModeStyle.labelSm)
                        .foregroundColor(PcModeStyle.onSurfaceVariant)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            if let track {
                HStack(spacing: 0) {
                    mediaButton("skip_previous", title: "Previous", enabled: track.canPrevious) {
                        model.actions?.mediaPrevious()
                    }
                    mediaButton("skip_next", title: "Next", enabled: track.canNext) {
                        model.actions?.mediaNext()
                    }
                }
            }
        }
        .padding(PcModeStyle.spaceXS)
        .padding(.trailing, track == nil ? PcModeStyle.spaceMD - PcModeStyle.spaceXS : 0)
        .frame(maxWidth: .infinity)
        .background(Capsule().fill(PcModeStyle.containerHigh))
        .overlay(Capsule().strokeBorder(PcModeStyle.outline, lineWidth: 1))
    }

    private func mediaButton(_ icon: String, title: String, enabled: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            PixelIcon(icon, size: 16, isFilled: true)
                .foregroundColor(enabled ? PcModeStyle.onSurface : PcModeStyle.onSurfaceVariant.opacity(0.5))
                .frame(width: 28, height: 28)
        }
        .buttonStyle(PcModeFlatButtonStyle())
        .disabled(!enabled)
        .help(title)
        .accessibilityLabel(title)
    }

    private var routePill: some View {
        HStack(spacing: PcModeStyle.spaceSM) {
            PixelIcon(model.routeIcon, size: 16, isFilled: true)
                .foregroundColor(model.isConnected ? PcModeStyle.onActive : PcModeStyle.onSurfaceVariant)
                .frame(width: 32, height: 32)
                .background(Circle().fill(model.isConnected ? PcModeStyle.active : PcModeStyle.container))
            VStack(alignment: .leading, spacing: 0) {
                Text(model.routeText)
                    .font(PcModeStyle.labelMd)
                    .foregroundColor(model.isConnected ? PcModeStyle.onSurface : PcModeStyle.onSurfaceVariant)
                    .lineLimit(1)
                if let line = model.displayLine {
                    Text(line)
                        .font(PcModeStyle.monoSm)
                        .foregroundColor(PcModeStyle.onSurfaceVariant)
                        .lineLimit(1)
                        .minimumScaleFactor(0.7)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(PcModeStyle.spaceXS)
        .padding(.trailing, PcModeStyle.spaceMD - PcModeStyle.spaceXS)
        .frame(maxWidth: .infinity)
        .background(Capsule().fill(PcModeStyle.containerHigh))
        .overlay(Capsule().strokeBorder(PcModeStyle.outline, lineWidth: 1))
        .help(model.routeHelp ?? model.routeText)
        .accessibilityElement(children: .combine)
    }

    // MARK: Toggle card

    private var toggleCard: some View {
        VStack(alignment: .leading, spacing: PcModeStyle.spaceMD) {
            section("Connections") {
                systemToggle(.wifi, on: "wifi", off: "wifi_off")
                systemToggle(.mobileData, on: "signal_cellular_alt", off: "mobiledata_off")
                systemToggle(.bluetooth, on: "bluetooth", off: "bluetooth_disabled")
                systemToggle(.airplane, on: "airplanemode_active", off: "airplanemode_inactive", title: "Airplane mode")
            }
            section("Sound and modes") {
                ringerToggle
                systemToggle(.doNotDisturb, on: "do_not_disturb_on", off: "do_not_disturb_on")
                systemToggle(.location, on: "location_on", off: "location_off")
            }
            section("Conduit") {
                QuickSettingsToggle(icon: model.screenshot == .copied ? "check" : "screenshot", title: "Screenshot",
                                    isOn: model.screenshot == .copied, isBusy: model.screenshot == .capturing,
                                    isToggle: false, help: "Copy the PC Mode screen to the Mac clipboard") {
                    model.actions?.takeScreenshot()
                }
                QuickSettingsToggle(icon: "mobile_off", title: "Phone's screen off", isOn: model.screenOff,
                                    help: model.screenOff ? "Turns the phone's screen on again"
                                        : "The phone's own screen stays dark while PC Mode runs") {
                    model.actions?.toggleScreenOff()
                }
                QuickSettingsToggle(icon: "content_paste", title: "Shared clipboard", isOn: model.clipboardSync,
                                    help: model.clipboardSync ? "What you copy on one can be pasted on the other" : "Off: phone and Mac keep their own clipboards") {
                    model.actions?.toggleClipboardSync()
                }
                QuickSettingsToggle(icon: model.mount == .mounted ? "eject" : "folder", title: "Show in Finder",
                                    isOn: model.mount == .mounted, isBusy: model.mount == .busy,
                                    isEnabled: model.mount != .unavailable, help: mountHelp) {
                    model.actions?.toggleMount()
                }
                QuickSettingsToggle(icon: "auto_awesome_mosaic", title: "Arrange by itself", isOn: model.autoTile,
                                    help: "Arranges windows by itself when one opens, closes or is minimized, while a layout is chosen in the taskbar") {
                    model.actions?.toggleAutoTile()
                }
                QuickSettingsToggle(icon: "qr_code_scanner", title: "QR scanner", isOn: false,
                                    isEnabled: model.qrScannerAvailable, isToggle: false,
                                    help: model.qrScannerLabel.map { "Open \($0) on the PC Mode desktop" }
                                        ?? "No QR scanner or camera app found on the phone") {
                    model.actions?.openQrScanner()
                }
                QuickSettingsToggle(icon: model.floatingAlerts ? "notifications_active" : "notifications_off",
                                    title: "Floating alerts", isOn: model.floatingAlerts,
                                    help: model.floatingAlerts ? "New alerts from the phone show in a corner" : "Off: alerts are only listed under the bell") {
                    model.actions?.toggleFloatingAlerts()
                }
                QuickSettingsToggle(icon: "apps", title: "Desktop icons", isOn: model.desktopIcons ?? false,
                                    isEnabled: model.desktopIcons != nil,
                                    help: model.desktopIcons == nil ? "Update the Conduit app on the phone to have app icons on the desktop"
                                        : "App icons on the desktop") {
                    model.actions?.toggleDesktopIcons()
                }
                if let on = model.trueMouse {
                    QuickSettingsToggle(icon: "mouse", title: "Drag selects text", isOn: on,
                                        help: on ? "Dragging with the mouse selects text" : "Off: dragging scrolls, as a finger does") {
                        model.actions?.toggleTrueMouse()
                    }
                }
                QuickSettingsToggle(icon: "sports_esports", title: "Game mode", isOn: model.gameMode,
                                    isEnabled: model.gameMode || model.gameModeProblem == nil,
                                    help: model.gameMode ? GameModeController.howToLeave
                                        : model.gameModeProblem ?? "For games that take a mouse and keyboard: both act as if plugged into the phone, and the pointer stays in the window") {
                    model.actions?.toggleGameMode()
                }
            }
        }
        .padding(PcModeStyle.spaceMD)
        .background(RoundedRectangle(cornerRadius: PcModeStyle.radiusLG, style: .continuous)
            .fill(PcModeStyle.containerHigh.opacity(0.7)))
        .overlay(RoundedRectangle(cornerRadius: PcModeStyle.radiusLG, style: .continuous)
            .strokeBorder(PcModeStyle.outline, lineWidth: 1))
    }

    private func section<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        let columns = Array(repeating: GridItem(.flexible(), spacing: PcModeStyle.spaceSM, alignment: .top), count: 4)
        return VStack(alignment: .leading, spacing: PcModeStyle.spaceSM) {
            Text(title)
                .font(PcModeStyle.labelSm)
                .foregroundColor(PcModeStyle.onSurfaceVariant)
                .padding(.leading, PcModeStyle.spaceXS)
            LazyVGrid(columns: columns, alignment: .center, spacing: PcModeStyle.spaceMD) {
                content()
            }
        }
    }

    private func systemToggle(_ toggle: PhoneSystemToggle, on: String, off: String, title: String? = nil) -> some View {
        let value = model.displayed(toggle)
        let known = model.systemLoaded && value != nil
        let name = title ?? toggle.title
        return QuickSettingsToggle(icon: value == false ? off : on, title: name, isOn: value == true,
                                   isPending: model.pendingToggles[toggle] != nil, isEnabled: known,
                                   help: known ? "\(name) is \(value == true ? "on" : "off") on the phone"
                                       : model.systemLoaded ? "Couldn't read \(name) from the phone" : "Reading the phone…") {
            model.actions?.toggleSystem(toggle)
        }
    }

    /// Ring -> Vibrate -> Mute -> Ring. White while the phone makes sound or vibrates.
    private var ringerToggle: some View {
        let mode = model.displayedRinger
        let icon: String
        switch mode {
        case .vibrate: icon = "vibration"
        case .silent: icon = "volume_off"
        case .normal, nil: icon = "ring_volume"
        }
        let known = model.systemLoaded && mode != nil
        return QuickSettingsToggle(icon: icon, title: mode?.title ?? "Ringer", isOn: mode == .normal || mode == .vibrate,
                                   isPending: model.pendingRinger != nil, isEnabled: known,
                                   help: mode.map { "Ringer: \($0.title). Click for \($0.next.title)." }
                                       ?? (model.systemLoaded ? "Couldn't read the ringer from the phone" : "Reading the phone…")) {
            model.actions?.cycleRinger()
        }
    }

    private var mountHelp: String {
        switch model.mount {
        case .unavailable: return "Connect the phone to see its files in Finder"
        case .unmounted: return "The phone as a folder in Finder"
        case .busy: return "Working…"
        case .mounted: return "Hides the phone from Finder"
        }
    }

    // MARK: Wallpaper

    private func wallpaperRow(_ current: PcModeWallpaper) -> some View {
        HStack(spacing: PcModeStyle.spaceSM) {
            Text("Wallpaper")
                .font(PcModeStyle.labelMd)
                .foregroundColor(PcModeStyle.onSurface)
            Spacer(minLength: 0)
            ForEach(PcModeWallpaper.allCases, id: \.self) { picture in
                Button { model.actions?.setWallpaper(picture) } label: {
                    WallpaperSwatch(wallpaper: picture)
                        .frame(width: 36, height: 24)
                        .clipShape(RoundedRectangle(cornerRadius: PcModeStyle.radiusSM, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: PcModeStyle.radiusSM, style: .continuous)
                            .strokeBorder(picture == current ? PcModeStyle.active : PcModeStyle.outline,
                                          lineWidth: picture == current ? 2 : 1))
                }
                .buttonStyle(.plain)
                .help("\(picture.title) wallpaper")
                .accessibilityLabel("\(picture.title) wallpaper")
                .accessibilityAddTraits(picture == current ? .isSelected : [])
            }
        }
        .padding(.horizontal, PcModeStyle.spaceXS)
    }

    // MARK: Confirmation

    private func confirmationCard(_ confirmation: QuickSettingsConfirmation) -> some View {
        VStack(alignment: .leading, spacing: PcModeStyle.spaceSM) {
            HStack(alignment: .top, spacing: PcModeStyle.spaceSM) {
                PixelIcon("warning", size: 16, isFilled: true)
                    .foregroundColor(PcModeStyle.onSurface)
                Text(confirmation.message)
                    .font(PcModeStyle.labelMd)
                    .foregroundColor(PcModeStyle.onSurface)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: PcModeStyle.spaceSM) {
                Spacer(minLength: 0)
                Button {
                    model.actions?.cancelPendingChange()
                } label: {
                    Text("Cancel")
                        .font(PcModeStyle.labelMd)
                        .foregroundColor(PcModeStyle.onSurface)
                        .padding(.horizontal, PcModeStyle.spaceMD)
                        .frame(height: 28)
                }
                .buttonStyle(PcModeFlatButtonStyle(resting: PcModeStyle.container))
                Button {
                    model.actions?.confirmPendingChange()
                } label: {
                    Text(confirmation.confirmTitle)
                        .font(PcModeStyle.labelMd)
                        .foregroundColor(PcModeStyle.onActive)
                        .padding(.horizontal, PcModeStyle.spaceMD)
                        .frame(height: 28)
                }
                .buttonStyle(PcModeFlatButtonStyle(resting: PcModeStyle.active, showsHover: false))
            }
        }
        .padding(PcModeStyle.spaceMD)
        .background(RoundedRectangle(cornerRadius: PcModeStyle.radiusLG, style: .continuous).fill(PcModeStyle.containerHigh))
        .overlay(RoundedRectangle(cornerRadius: PcModeStyle.radiusLG, style: .continuous)
            .strokeBorder(PcModeStyle.outline, lineWidth: 1))
    }

    private func levelRow(_ kind: LevelKind, _ level: PhoneLevel?) -> some View {
        QuickSettingsLevelRow(kind: kind, level: level) { model.actions?.setLevel(kind, to: $0) }
    }
}

// MARK: - Pieces

/// A slider for a level of the phone, disabled until it is known. Drag or click it, use the left and right
/// arrow keys, or VoiceOver's up and down.
private struct QuickSettingsLevelRow: View {
    let kind: LevelKind
    let level: PhoneLevel?
    let set: (PhoneLevel) -> Void
    /// Under the pointer while it is dragged: the phone's answers don't move it then.
    @GestureState private var dragged: PhoneLevel?

    private static let thumb: CGFloat = 18

    var body: some View {
        let shown = dragged ?? level
        let percent = shown.map { Int(($0.fraction * 100).rounded()) }
        HStack(spacing: PcModeStyle.spaceMD) {
            PixelIcon(kind.icon(off: shown?.isOff ?? false), size: 16, isFilled: true)
                .foregroundColor(PcModeStyle.onActive)
                .frame(width: 32, height: 32)
                .background(Circle().fill(PcModeStyle.active))
            GeometryReader { proxy in
                let span = max(proxy.size.width - Self.thumb, 1)
                let filled = span * CGFloat(shown?.fraction ?? 0)
                ZStack(alignment: .leading) {
                    Capsule().fill(PcModeStyle.outline).frame(height: 6)
                    Capsule().fill(PcModeStyle.active).frame(width: filled + Self.thumb / 2, height: 6)
                    Circle().fill(PcModeStyle.active).frame(width: Self.thumb, height: Self.thumb).offset(x: filled)
                }
                .frame(height: proxy.size.height)
                .contentShape(Rectangle())
                .gesture(DragGesture(minimumDistance: 0).updating($dragged) { drag, value, _ in
                    value = level?.at(fraction: Double((drag.location.x - Self.thumb / 2) / span))
                })
            }
            .frame(height: 24)
            .animation(dragged != nil || PixelMotion.reduceMotion ? nil : PixelMotion.fastEffects, value: level)
            .pixelKeyboardFocus(.capsule, onHorizontalMove: step)
            Text(percent.map { "\($0)%" } ?? "—")
                .font(PcModeStyle.monoSm)
                .foregroundColor(PcModeStyle.onSurfaceVariant)
                .frame(width: 36, alignment: .trailing)
        }
        .padding(PcModeStyle.spaceXS)
        .padding(.trailing, PcModeStyle.spaceMD - PcModeStyle.spaceXS)
        .background(Capsule().fill(PcModeStyle.containerHigh))
        .overlay(Capsule().strokeBorder(PcModeStyle.outline, lineWidth: 1).allowsHitTesting(false))
        .opacity(level == nil ? 0.5 : 1)
        .disabled(level == nil)
        .help(kind.title)
        .onChange(of: dragged) { if let new = $0, new != level { set(new) } }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(kind.title)
        .accessibilityValue(percent.map { "\($0) percent" } ?? "unknown")
        .accessibilityAdjustableAction { step(up: $0 == .increment) }
    }

    private func step(up: Bool) {
        if let level { set(level.stepped(up: up)) }
    }
}

/// A 32 pt circular header button (#242428 with a hairline; hover brightens the fill).
private struct QuickSettingsCircleButton: View {
    let icon: String
    let title: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            PixelIcon(icon, size: 16)
                .foregroundColor(PcModeStyle.onSurface)
                .frame(width: 32, height: 32)
        }
        .buttonStyle(PcModeFlatButtonStyle(resting: PcModeStyle.containerHigh))
        .overlay(Circle().strokeBorder(PcModeStyle.outline, lineWidth: 1).allowsHitTesting(false))
        .help(title)
        .accessibilityLabel(title)
    }
}

/// One toggle of the grid: a 40 pt circle (white with a dark glyph when on, #18181B with a
/// hairline and a grey glyph when off) over a label-sm caption. Hover only changes the off fill. A
/// change the phone has not confirmed yet shows a thin ring around the circle.
private struct QuickSettingsToggle: View {
    let icon: String
    let title: String
    let isOn: Bool
    var isBusy = false
    var isPending = false
    var isEnabled = true
    /// Screenshot and QR Scanner are actions, not on/off switches.
    var isToggle = true
    let help: String
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            VStack(spacing: PcModeStyle.spaceXS) {
                ZStack {
                    Circle().fill(isOn ? PcModeStyle.active : (hovering && isEnabled ? PcModeStyle.containerHover : PcModeStyle.container))
                    if !isOn {
                        Circle().strokeBorder(PcModeStyle.outline, lineWidth: 1)
                    }
                    if isPending {
                        Circle()
                            .strokeBorder(PcModeStyle.onSurfaceVariant, style: StrokeStyle(lineWidth: 1.5, dash: [3, 3]))
                            .padding(-3)
                    }
                    if isBusy {
                        ProgressView()
                            .controlSize(.small)
                    } else {
                        PixelIcon(icon, size: 18, isFilled: isOn)
                            .foregroundColor(isOn ? PcModeStyle.onActive
                                : (hovering && isEnabled || !isToggle ? PcModeStyle.onSurface : PcModeStyle.onSurfaceVariant))
                    }
                }
                .frame(width: 40, height: 40)
                Text(title)
                    .font(PcModeStyle.labelSm)
                    .foregroundColor(isOn || !isToggle ? PcModeStyle.onSurface : PcModeStyle.onSurfaceVariant)
                    .multilineTextAlignment(.center)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity)
            .contentShape(Rectangle())
            .opacity(isEnabled ? 1 : 0.5)
        }
        .buttonStyle(.plain)
        .disabled(!isEnabled || isBusy)
        .onHover { hovering = $0 }
        .animation(PixelMotion.fastEffects, value: hovering)
        .animation(PixelMotion.defaultEffects, value: isOn)
        .animation(PixelMotion.defaultEffects, value: isPending)
        .help(help)
        .accessibilityLabel(title)
        .accessibilityValue(isToggle ? (isOn ? "On" : "Off") : "")
    }
}
