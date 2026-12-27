import ConduitHelpers
import SwiftUI

/// Behind "More" under Quick Controls: a screenshot, the ringer and Do Not Disturb. What the phone is set to is
/// read when they appear and after each press.
struct MoreQuickControls: View {
    @EnvironmentObject private var env: AppEnvironment
    let columns: Int
    @State private var state = PhoneSystemState()
    @State private var reading: Task<Void, Never>?

    var body: some View {
        let reachable = env.adbReachable
        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: HomeArrangement.tileSpacing), count: columns),
                  spacing: HomeArrangement.tileSpacing) {
            PixelQuickTile(title: "Screenshot", subtitle: reachable ? "To this Mac's clipboard" : hint, icon: "screenshot", isActive: false) {
                env.commands.run(.shortcut(.takeScreenshot))
            }
            .disabled(!reachable)
            PixelQuickTile(title: "Ringer Mode", subtitle: reachable ? state.ringer?.title ?? "Ring, vibrate or mute" : hint,
                           icon: "vibration", isActive: false) {
                env.commands.run(.shortcut(.cycleRinger))
                read(after: .milliseconds(1200))
            }
            .disabled(!reachable)
            PixelQuickTile(title: "Do Not Disturb", subtitle: reachable ? state.doNotDisturb.map { $0 ? "On" : "Off" } ?? "On or off" : hint,
                           icon: "do_not_disturb_on", isActive: reachable && state.doNotDisturb == true) {
                env.commands.run(.shortcut(.toggleDoNotDisturb))
                read(after: .milliseconds(1200))
            }
            .disabled(!reachable)
        }
        .onAppear { read(after: .zero) }
        .onChange(of: reachable) { _ in read(after: .zero) }
        .onDisappear { reading?.cancel() }
    }

    private let hint = "Needs USB or Wireless scrcpy"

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

/// Something on the phone is off that Conduit needs.
struct HomeNoticeRow: View {
    @Environment(\.pixelPalette) private var palette
    let notice: HomeNotice
    let howToFix: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            PixelIcon(notice.icon, size: 18)
                .foregroundStyle(palette.onSurfaceVariant)
            Text(notice.text)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurface)
            Spacer(minLength: 0)
            if notice.isPermission {
                PixelPillButton("How to fix", role: .tonal, height: 32, action: howToFix)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .pixelSurface(palette.surfaceContainer, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
    }
}

extension HomeStep {
    @MainActor
    init(_ env: AppEnvironment) {
        let trouble: Trouble
        switch env.tunnel.connectionProblem {
        case nil: trouble = .none
        case .pausedOnPhone?, .turnedOffOnPhone?: trouble = .endsOnThePhone
        case .localNetworkBlocked?: trouble = .blockedByMacos
        case .authRejected?: trouble = .keyRefused
        case .noLanAddress?, .phoneUnreachable?, .connectionRefused?, .usbUnavailable?, .other?: trouble = .other
        }
        self = .next(isConnected: env.tunnel.state == .active,
                     isPaired: env.pairing.isMetadataLoaded ? env.pairing.isPaired : nil,
                     pairedPhones: env.pairing.phones.count, isStopped: env.tunnel.state == .disconnected, trouble: trouble)
    }
}
