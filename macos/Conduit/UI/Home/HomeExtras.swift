import ConduitHelpers
import SwiftUI

/// A tile on Home. While something is missing it says what to do next, and a click explains it.
struct HomeTile: View {
    @EnvironmentObject private var env: AppEnvironment
    let title: String
    let line: String
    let icon: String
    var isActive = false
    var need: ScreenNeed?
    /// Room at its end for a button of its own.
    var endRoom: CGFloat = 0
    let action: () -> Void

    var body: some View {
        PixelQuickTile(title: title, subtitle: need?.step ?? line, icon: icon, isActive: isActive, isWaiting: need != nil, endRoom: endRoom) {
            guard let need else { return action() }
            if let part = need.explained { env.commands.showSettings(part) }
        }
        .disabled(need != nil && need?.explained == nil)
    }
}

/// On the camera's tile while it runs: one click for the other camera.
struct SwitchCameraButton: View {
    static let size: CGFloat = 36

    @Environment(\.pixelPalette) private var palette
    @State private var isHovered = false
    let isFront: Bool
    let action: () -> Void

    var body: some View {
        Button {
            PixelHaptics.tap()
            action()
        } label: {
            PixelIcon("cameraswitch", size: 19, isFilled: false)
                .foregroundStyle(palette.strong.text)
                .rotationEffect(.degrees(isFront ? 180 : 0))
                .animation(PixelMotion.defaultSpatial, value: isFront)
                .frame(width: Self.size, height: Self.size)
                .background(palette.strong.text.opacity(isHovered ? 0.24 : 0.14), in: Circle())
                .contentShape(Circle())
        }
        .buttonStyle(PixelTactileButtonStyle(pressedScale: 0.92, focusShape: .rounded(Self.size / 2)))
        .onHover { isHovered = $0 }
        .help(isFront ? "Switch to back camera" : "Switch to front camera")
        .accessibilityLabel(isFront ? "Switch to back camera" : "Switch to front camera")
    }
}

/// Behind "More" under the quick controls: the open app, the phone's sound, a call, a screenshot, the ringer and Do not disturb. What the
/// phone is set to is read when they appear and after each press.
struct MoreQuickControls: View {
    @EnvironmentObject private var env: AppEnvironment
    let columns: Int
    @State private var state = PhoneSystemState()
    @State private var reading: Task<Void, Never>?

    var body: some View {
        let reachable = env.adbReachable
        let need = reachable ? nil : env.screenNeed ?? .cable
        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: HomeArrangement.tileSpacing), count: columns),
                  spacing: HomeArrangement.tileSpacing) {
            let isMoving = env.continueHere.isBusy
            HomeTile(title: ContinueHere.title, line: isMoving ? ContinueHere.moving : ContinueHere.line,
                     icon: "open_in_new", need: need) {
                env.commands.run(.continueHere)
            }
            .disabled(isMoving)
            .help(env.continueHere.movesApps ? ContinueHere.detail : ContinueHere.wholeScreenLine)
            Observing(env.phoneSound) { sound in
                let isHere = sound.output == .mac
                HomeTile(title: "Phone sound here",
                         line: sound.isCarried ? "On, with the phone's window" : isHere ? "On, click to stop" : "Instead of on the phone",
                         icon: "volume_up", isActive: isHere, need: isHere ? nil : need) {
                    sound.choose(isHere ? .phone : .mac)
                }
                // A window that was opened with its own sound keeps it until it closes.
                .disabled(sound.isCarried)
            }
            HomeTile(title: "Call a number", line: "The phone dials it", icon: "call", need: need) {
                env.commands.run(.callNumber)
            }
            HomeTile(title: "Screenshot", line: "To this Mac's clipboard", icon: "screenshot", need: need) {
                env.commands.run(.shortcut(.takeScreenshot))
            }
            HomeTile(title: "Ringer", line: state.ringer?.title ?? "Ring, vibrate or mute", icon: "vibration", need: need) {
                env.commands.run(.shortcut(.cycleRinger))
                read(after: .milliseconds(1200))
            }
            HomeTile(title: "Do Not Disturb", line: state.doNotDisturb.map { $0 ? "On" : "Off" } ?? "On or off",
                     icon: "do_not_disturb_on", isActive: reachable && state.doNotDisturb == true, need: need) {
                env.commands.run(.shortcut(.toggleDoNotDisturb))
                read(after: .milliseconds(1200))
            }
        }
        .onAppear { read(after: .zero) }
        .onChange(of: reachable) { _ in read(after: .zero) }
        .onDisappear { reading?.cancel() }
    }

    private func read(after delay: Duration) {
        reading?.cancel()
        reading = Task {
            try? await Task.sleep(for: delay)
            // A newer reading took over: what is shown stays until that one is done.
            guard !Task.isCancelled else { return }
            guard let serial = AdbTarget.shared.streamingSerial else { return state = PhoneSystemState() }
            let now = try? await PhoneTaskClient().systemState(serial: serial)
            // One question the phone did not answer in time says nothing about its settings.
            if !Task.isCancelled, let now { state = now }
        }
    }
}

/// Something is off that Conduit needs, or it is busy putting that right.
struct HomeNoticeRow: View {
    @Environment(\.pixelPalette) private var palette
    let icon: String
    let text: String
    let button: String?
    var isBusy = false
    let action: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            PixelIcon(icon, size: 18)
                .foregroundStyle(palette.accent)
            Text(text)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurface)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            if isBusy { ProgressView().controlSize(.small) }
            if let button { PixelPillButton(button, role: .surface, height: 32, action: action) }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .pixelSurface(palette.surfaceContainerHigh, in: RoundedRectangle(cornerRadius: 24, style: .continuous))
    }
}

/// A word to click in a heading's row or on a card.
struct HomeTextButton: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.isEnabled) private var isEnabled
    @State private var hovering = false
    let title: String
    var icon: String?
    /// On a card it has a shape of its own.
    var isFilled = false
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 2) {
                Text(title)
                    .font(PixelTypography.labelMedium)
                if let icon {
                    PixelIcon(icon, size: 16)
                }
            }
            .foregroundStyle(!isEnabled ? palette.onSurfaceVariant : isFilled ? palette.onSurface : palette.primary)
            .padding(.horizontal, isFilled ? 12 : 8)
            .frame(height: isFilled ? 34 : 28)
            .background(isFilled ? hovering && isEnabled ? palette.surfaceContainerHighest : palette.surfaceContainerLow
                : palette.onSurface.opacity(hovering && isEnabled ? 0.06 : 0), in: Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(PixelTactileButtonStyle())
        .onHover { hovering = $0 }
        .animation(PixelMotion.fastEffects, value: hovering)
    }
}

extension HomeStep.Trouble {
    @MainActor
    init(_ env: AppEnvironment) {
        switch env.tunnel.connectionProblem {
        case nil: self = .none
        case .pausedOnPhone?, .turnedOffOnPhone?: self = .endsOnThePhone
        // Refused by macOS, or the saved address simply isn't on this network.
        case .localNetworkBlocked?: self = env.tunnel.localNetworkBlocked ? .blockedByMacos : .notThere
        case .authRejected?: self = .keyRefused
        case .noLanAddress?, .phoneUnreachable?, .usbUnavailable?: self = .notThere
        case .connectionRefused?, .other?: self = .other
        }
    }
}

extension HomeStep {
    @MainActor
    init(_ env: AppEnvironment) {
        self = .next(isConnected: env.tunnel.state == .active,
                     isPaired: env.pairing.isMetadataLoaded ? env.pairing.isPaired : nil,
                     pairedPhones: env.pairing.phones.count,
                     isStopped: env.tunnel.state == .disconnected && !env.pairing.isSwitching, trouble: .init(env))
    }
}
