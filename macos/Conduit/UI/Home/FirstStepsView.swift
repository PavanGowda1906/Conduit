import ConduitHelpers
import SwiftUI

/// Home until a phone is paired: three steps with the cable, and the way without one below them.
struct FirstStepsView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette
    @ObservedObject var guide: FirstStepsController
    @ObservedObject var autoConnect: AutoConnectController
    @State private var showsWireless = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Set up your phone")
                .font(PixelTypography.titleLarge)
                .foregroundStyle(palette.onSurface)
                .accessibilityAddTraits(.isHeader)
            PixelSegmentedGroup {
                let rows = guide.steps.rows
                ForEach(rows) { row in
                    PixelGroupRow(position: row.id == 0 ? .first : row.id == rows.count - 1 ? .last : .middle) { step(row) }
                }
            }
            .animation(PixelMotion.defaultSpatial, value: guide.steps)
            wireless
        }
        .frame(maxWidth: 720, alignment: .leading)
        .frame(maxWidth: .infinity)
        .onAppear { guide.appeared() }
        .onDisappear { guide.disappeared() }
    }

    private func step(_ row: FirstSteps.Row) -> some View {
        HStack(alignment: .top, spacing: 14) {
            badge(row)
            VStack(alignment: .leading, spacing: 6) {
                Text(row.title)
                    .font(PixelTypography.titleMedium)
                    .foregroundStyle(row.progress == .later ? palette.onSurfaceVariant : palette.onSurface)
                if !row.detail.isEmpty {
                    Text(row.detail)
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                }
                numbered(row.toDo)
                if let button = row.button, let action = row.action {
                    PixelPillButton(button, icon: icon(action), role: .primary, height: 40) {
                        if action == .download { withAnimation(PixelMotion.defaultSpatial) { showsWireless = true } }
                        guide.run(action)
                    }
                    .padding(.top, 4)
                }
            }
            .frame(minHeight: 40, alignment: .center)
            Spacer(minLength: 0)
            if row.isBusy { ProgressView().controlSize(.small).padding(.top, 10) }
        }
        .accessibilityElement(children: .contain)
    }

    private func badge(_ row: FirstSteps.Row) -> some View {
        Group {
            switch row.progress {
            case .done: PixelIcon("check", size: 19).foregroundStyle(palette.primary)
            case .now where row.isProblem: PixelIcon("warning", size: 19, isFilled: true).foregroundStyle(palette.error)
            default:
                Text("\(row.step.rawValue + 1)")
                    .font(PixelTypography.numeric(15, weight: .semibold))
                    .foregroundStyle(row.progress == .now ? palette.onPrimaryContainer : palette.onSurfaceVariant)
            }
        }
        .frame(width: 40, height: 40)
        .background(row.progress == .now && !row.isProblem ? palette.primaryContainer : palette.surfaceContainerLow, in: Circle())
        .accessibilityLabel(row.progress == .done ? "Done" : "Step \(row.step.rawValue + 1)")
    }

    @ViewBuilder
    private func numbered(_ lines: [String]) -> some View {
        if !lines.isEmpty {
            VStack(alignment: .leading, spacing: 5) {
                ForEach(Array(lines.enumerated()), id: \.offset) { index, line in
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text("\(index + 1).")
                            .font(PixelTypography.numeric(13, weight: .medium))
                            .foregroundStyle(palette.onSurfaceVariant)
                            .frame(width: 18, alignment: .trailing)
                        Text(line)
                            .font(PixelTypography.bodyMedium)
                            .foregroundStyle(palette.onSurface)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            .padding(.top, 2)
        }
    }

    private func icon(_ action: FirstSteps.Action) -> String {
        switch action {
        case .checkAgain: return "refresh"
        case .install: return "download"
        case .pair: return "link"
        case .download: return "qr_code_2"
        }
    }

    // MARK: Without a cable

    @ViewBuilder
    private var wireless: some View {
        PixelPillButton(showsWireless ? "Hide the way without a cable" : "No cable? Set up over Wi-Fi", icon: "wifi", role: .tonal, height: 38) {
            withAnimation(PixelMotion.defaultSpatial) { showsWireless.toggle() }
        }
        if showsWireless {
            HStack(alignment: .top, spacing: 20) {
                if let code = QrCodeRenderer.makeCGImage(from: FirstStepsController.downloadPage) {
                    Image(decorative: code, scale: 1)
                        .interpolation(.none)
                        .resizable()
                        .frame(width: 132, height: 132)
                        .padding(8)
                        .background(Color.white, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                        .accessibilityElement()
                        .accessibilityLabel("QR code of Conduit's download page")
                }
                VStack(alignment: .leading, spacing: 12) {
                    numbered(["Scan this code with the phone's camera, download Conduit-Companion and open it to install.",
                              "Put the phone on the same Wi-Fi as this Mac.",
                              "Open Conduit on the phone, tap Pair with your computer and scan the pairing code."])
                    Text("Android then asks you for each permission on the phone. With the cable, this Mac does that for you.")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .fixedSize(horizontal: false, vertical: true)
                    PixelPillButton(env.pairing.isPairing ? "Pairing…" : "Show the pairing code", icon: "qr_code_2", role: .primary, height: 38) {
                        env.pairing.presentQrPairing()
                    }
                }
            }
            .padding(18)
            .frame(maxWidth: .infinity, alignment: .leading)
            .pixelSurface(palette.surfaceContainer, in: RoundedRectangle(cornerRadius: 24, style: .continuous))
        }
    }
}

/// Right after the first pairing over the cable: what is allowed by now, and the two things that need a yes.
struct PhoneReadyCard: View {
    @Environment(\.pixelPalette) private var palette
    @StateObject private var setup = PhoneSetupController()
    @State private var gaveUp = false
    let phone: String
    let close: () -> Void

    var body: some View {
        let asks = setup.missing.filter(\.needsExplicitConsent)
        // Until the phone has answered, nothing is known to be left or done.
        let isKnown = !setup.granted.isEmpty
        HStack(alignment: .top, spacing: 14) {
            PixelIcon("check_circle", size: 22, isFilled: true)
                .foregroundStyle(palette.primary)
                .frame(width: 40, height: 40)
                .background(palette.surfaceContainerLow, in: Circle())
            VStack(alignment: .leading, spacing: 8) {
                Text("\(phone.isEmpty ? "Your phone" : phone) is ready")
                    .font(PixelTypography.titleMedium)
                    .foregroundStyle(palette.onSurface)
                Text(setup.message ?? (!isKnown
                    ? (gaveUp ? "To see what it still needs, open Settings and press Set up everything." : "Looking at what it still needs…")
                    : asks.isEmpty
                    ? "You can unplug it: Conduit goes on over Wi-Fi."
                    : "One more yes: may this Mac show the phone's screen without asking there each time, and click and type on it?"))
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 10) {
                    if !asks.isEmpty {
                        PixelPillButton(setup.busy ? "Allowing…" : "Allow both", icon: "touch_app", role: .primary, height: 38) {
                            setup.setUpEverything()
                        }
                        .disabled(setup.busy)
                    }
                    PixelPillButton(!isKnown ? "Close" : asks.isEmpty ? "Done" : "Not now", role: .tonal, height: 38, action: close)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(18)
        .pixelSurface(palette.surfaceContainer, in: RoundedRectangle(cornerRadius: 24, style: .continuous))
        .task {
            // The Mac still allows the rest by itself, and the link only just came up.
            for _ in 0..<10 where setup.granted.isEmpty {
                setup.refresh()
                try? await Task.sleep(for: .seconds(2))
                if Task.isCancelled { return }
            }
            gaveUp = setup.granted.isEmpty
        }
    }
}
