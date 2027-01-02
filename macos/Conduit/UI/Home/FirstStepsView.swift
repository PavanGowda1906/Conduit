import ConduitHelpers
import SwiftUI

/// Home until a phone is paired: three steps with the cable, and the way without one below them.
struct FirstStepsView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette
    @ObservedObject var guide: FirstStepsController
    @ObservedObject var autoConnect: AutoConnectController
    @State private var showsWireless = false
    @State private var showsBroken = false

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
            broken
        }
        .frame(maxWidth: 720, alignment: .leading)
        .frame(maxWidth: .infinity, alignment: .leading)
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
                    HStack(spacing: 8) {
                        PixelPillButton(button, icon: icon(action), role: .primary, height: 40) {
                            if action == .download { showWireless() }
                            guide.run(action)
                        }
                        if row.hasOtherWay {
                            PixelPillButton("Another way", icon: icon(.download), role: .surface, height: 40) { showWireless() }
                        }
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

    private func showWireless() { withAnimation(PixelMotion.defaultSpatial) { showsWireless = true } }

    private func badge(_ row: FirstSteps.Row) -> some View {
        Group {
            switch row.progress {
            case .done: PixelIcon("check", size: 19).foregroundStyle(palette.primary)
            case .now where row.isProblem: PixelIcon("warning", size: 19, isFilled: true).foregroundStyle(palette.error)
            default:
                Text("\(row.step.rawValue + 1)")
                    .font(PixelTypography.numeric(15, weight: .semibold))
                    .foregroundStyle(row.progress == .now ? palette.strong.text : palette.onSurfaceVariant)
            }
        }
        .frame(width: 40, height: 40)
        .background(row.progress == .now && !row.isProblem ? palette.strong.color : palette.surfaceContainerLow, in: Circle())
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
        case .showScreen: return "smartphone"
        }
    }

    // MARK: A broken screen

    @ViewBuilder
    private var broken: some View {
        PixelPillButton(FirstSteps.brokenTitle, icon: "mobile_off", role: .tonal, height: 38) {
            withAnimation(PixelMotion.defaultSpatial) { showsBroken.toggle() }
        }
        .accessibilityValue(showsBroken ? "Open" : "Closed")
        if showsBroken {
            VStack(alignment: .leading, spacing: 12) {
                quietText(FirstSteps.brokenIntro)
                ForEach(FirstSteps.brokenCases, id: \.self) { line in
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text("•").foregroundStyle(palette.onSurfaceVariant).accessibilityHidden(true)
                        Text(line).foregroundStyle(palette.onSurface).fixedSize(horizontal: false, vertical: true)
                    }
                    .font(PixelTypography.bodyMedium)
                }
                quietText(FirstSteps.brokenLater)
            }
            .padding(18)
            .frame(maxWidth: .infinity, alignment: .leading)
            .pixelSurface(palette.surfaceContainer, in: RoundedRectangle(cornerRadius: 24, style: .continuous))
        }
    }

    private func quietText(_ text: String) -> some View {
        Text(text)
            .font(PixelTypography.bodyMedium)
            .foregroundStyle(palette.onSurfaceVariant)
            .fixedSize(horizontal: false, vertical: true)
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
                              "Open Conduit on the phone, tap Scan the code and point the phone at the pairing code."])
                    quietText("Android then asks you for each permission on the phone. With the cable, this Mac does that for you.")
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

/// After a pairing: what works now, what needs a yes, and what only the phone's owner can do.
struct PhoneReadyCard: View {
    @Environment(\.pixelPalette) private var palette
    @ObservedObject var ready: PhoneReadyController
    let phone: String
    /// The phone's own switch for calls; nil while it has not said.
    let calls: Bool?
    @State private var showsAll = false

    var body: some View {
        let card = PhoneReady(phone: phone, granted: ready.granted, isAway: ready.isAway, isBusy: ready.isBusy,
                              kind: ready.kind, asked: ready.asked, calls: calls,
                              staysAllowed: ready.staysAllowed, staysTrouble: ready.staysTrouble)
        let lines = showsAll ? card.lines : card.open
        // Done, the one row has the button that shows them.
        let hasMore = card.lines.count > card.open.count && !card.isDone
        PixelSegmentedGroup {
            PixelGroupRow(position: lines.isEmpty && !hasMore ? .single : .first) { head(card) }
            ForEach(lines) { line in
                PixelGroupRow(position: line.id == lines.last?.id && !hasMore ? .last : .middle) {
                    row(symbol(line.mark), stands: line.mark == .yourYes || line.mark == .onPhone) {
                        VStack(alignment: .leading, spacing: 4) {
                            Text(line.title)
                                .font(PixelTypography.titleMedium)
                                .foregroundStyle(palette.onSurface)
                            detail(line.detail, stands: line.mark == .yourYes || line.mark == .onPhone)
                        }
                        .accessibilityElement(children: .combine)
                        if let button = line.button {
                            PixelPillButton(button, role: .surface, height: 32) { ready.keepAllowed() }
                                .disabled(ready.isBusy)
                                .padding(.top, 4)
                        }
                    }
                }
            }
            if hasMore {
                PixelGroupRow(position: .last) {
                    HStack {
                        detail(card.works ?? "There is more about this phone", stands: false)
                        Spacer(minLength: 12)
                        HomeTextButton(title: showsAll ? "Show fewer" : "Show all", isFilled: true) { toggleAll() }
                    }
                }
            }
        }
        .animation(PixelMotion.defaultSpatial, value: card)
        .task {
            ready.lookAgain()
            // Whether adb reaches the phone is not announced; this only reads two variables.
            while !Task.isCancelled {
                ready.goOn()
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    private func toggleAll() { withAnimation(PixelMotion.defaultSpatial) { showsAll.toggle() } }

    @ViewBuilder
    private func head(_ card: PhoneReady) -> some View {
        if card.isDone {
            HStack(alignment: .center, spacing: 10) {
                row("check_circle", stands: true) { headline(card) }
                if card.lines.count > card.open.count {
                    PixelPillButton(showsAll ? "Show fewer" : "Show all", role: .surface, height: 38) { toggleAll() }
                }
                PixelPillButton("Done", role: .primary, height: 38) { close() }
            }
        } else {
            row("smartphone", stands: true) {
                headline(card)
                ForEach(Array(card.toDo.enumerated()), id: \.offset) { index, line in
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text("\(index + 1).")
                            .font(PixelTypography.numeric(13, weight: .medium))
                            .foregroundStyle(palette.onSurfaceVariant)
                        detail(line, stands: true)
                    }
                }
                HStack(spacing: 10) {
                    if let button = card.button {
                        PixelPillButton(ready.isBusy ? "Setting up…" : button, icon: "touch_app", role: .primary, height: 38) {
                            ready.allowEverything()
                        }
                        .disabled(ready.isBusy)
                    }
                    PixelPillButton("Not now", role: .surface, height: 38) { close() }
                    if ready.isBusy { ProgressView().controlSize(.small) }
                }
                .padding(.top, 6)
            }
        }
    }

    @ViewBuilder
    private func headline(_ card: PhoneReady) -> some View {
        Text(card.title)
            .font(PixelTypography.titleMedium)
            .foregroundStyle(palette.onSurface)
            .accessibilityAddTraits(.isHeader)
        detail(card.detail, stands: false)
    }

    private func close() { withAnimation(PixelMotion.defaultSpatial) { ready.close() } }

    private func row(_ icon: String, stands: Bool, @ViewBuilder _ words: () -> some View) -> some View {
        HStack(alignment: .top, spacing: 14) {
            PixelIcon(icon, size: 19, isFilled: stands)
                .foregroundStyle(stands ? palette.strong.text : palette.primary)
                .frame(width: 36, height: 36)
                .background(stands ? palette.strong.color : palette.surfaceContainerLow, in: Circle())
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4, content: words)
                .frame(minHeight: 36, alignment: .center)
            Spacer(minLength: 0)
        }
    }

    private func detail(_ text: String, stands: Bool) -> some View {
        Text(text)
            .font(PixelTypography.bodyMedium)
            .foregroundStyle(stands ? palette.onSurface : palette.onSurfaceVariant)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func symbol(_ mark: PhoneReady.Mark) -> String {
        switch mark {
        case .ready: return "check"
        case .yourYes: return "touch_app"
        case .onPhone: return "warning"
        case .optional: return "info"
        }
    }
}
