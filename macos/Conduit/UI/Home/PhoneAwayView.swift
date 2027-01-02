import ConduitHelpers
import SwiftUI

/// Home while the phone in use isn't connected: what Conduit does about it, and what works without it.
struct PhoneAwayView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette

    var body: some View {
        VStack(alignment: .leading, spacing: HomeArrangement.sectionSpacing) {
            card
            HStack(spacing: HomeArrangement.tileSpacing) {
                PixelQuickTile(title: "Recent clips", subtitle: "What went over the clipboard", icon: "content_paste_search", isActive: false) {
                    env.commands.sheet = .recentClips
                }
                PixelQuickTile(title: "Activity", subtitle: "What was sent and received", icon: "history", isActive: false) {
                    env.commands.show(.activity)
                }
            }
        }
    }

    private var card: some View {
        let step = HomeStep(env)
        let away = AwayCard(name: env.phoneInUse, step: step, trouble: .init(env), ways: ways,
                            isHere: env.phones.phones.first(where: \.isInUse)?.isHere ?? false,
                            isStopped: env.tunnel.state == .disconnected && !env.pairing.isSwitching, problem: env.tunnel.lastError)
        return HStack(alignment: .top, spacing: 16) {
            PixelIcon("smartphone", size: 24)
                .foregroundStyle(palette.onSurfaceVariant)
                .frame(width: 48, height: 48)
                .background(palette.surfaceContainerLow, in: Circle())
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 10) {
                    Text(away.title)
                        .font(PixelTypography.titleLarge)
                        .foregroundStyle(palette.onSurface)
                        .accessibilityAddTraits(.isHeader)
                    if away.isSearching {
                        ProgressView()
                            .controlSize(.small)
                            .accessibilityHidden(true)
                    }
                }
                Text(away.text)
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                if let problem = away.problem {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        PixelIcon("warning", size: 16, isFilled: true)
                            .foregroundStyle(palette.error)
                        Text(problem)
                            .font(PixelTypography.bodyMedium)
                            .foregroundStyle(palette.onSurface)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(.top, 4)
                }
                button(step)
                    .padding(.top, 8)
            }
            Spacer(minLength: 0)
        }
        .padding(20)
        .frame(maxWidth: .infinity, alignment: .leading)
        .pixelSurface(palette.surfaceContainerHigh, in: RoundedRectangle(cornerRadius: 28, style: .continuous))
        .animation(PixelMotion.defaultEffects, value: away)
    }

    @ViewBuilder
    private func button(_ step: HomeStep) -> some View {
        if HomeStep.Trouble(env) == .blockedByMacos {
            LocalNetworkButton(role: .primary)
        } else if let title = step.button {
            // Conduit is trying already: only what it can't do by itself stands out.
            PixelPillButton(title, role: step == .tryNow ? .surface : .primary, height: 38) {
                switch step {
                case .connect: env.tunnel.connect()
                case .pairAgain: env.pairing.pairedPeerId.map(env.phones.pairAgain)
                default: env.tunnel.probeNow()
                }
            }
        }
    }

    private var ways: AwayCard.Ways {
        switch env.tunnel.transportMode {
        case .auto: return .any
        case .usbOnly: return .cableOnly
        case .wifiOnly: return .wifiOnly
        }
    }
}

/// To macOS's own switch for the local network.
struct LocalNetworkButton: View {
    let role: PixelPillButton.Role

    var body: some View {
        PixelPillButton("Open System Settings", icon: "open_in_new", role: role, height: 38) {
            if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork") {
                NSWorkspace.shared.open(url)
            }
        }
    }
}
