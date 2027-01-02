import ConduitHelpers
import SwiftUI

/// The phone's panel: every paired phone with what it is doing, one click to use it, the numbers behind the link, and
/// Disconnect. Behind the phone's name on Home and the pill at the bottom, and as a sheet for the shortcut. The number
/// keys pick a phone while it is open.
struct PhoneListView: View {
    /// A sheet does not close with a click beside it, as the popover does.
    var isSheet = false
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette
    let close: () -> Void

    var body: some View {
        let phones = env.phones.phones
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text("Phones")
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                if isSheet {
                    Button(action: close) {
                        PixelIcon("close", size: 16)
                            .foregroundStyle(palette.onSurface)
                            .frame(width: 28, height: 28)
                            .background(palette.surfaceContainerLow, in: Circle())
                            .contentShape(Circle())
                    }
                    .buttonStyle(PixelPlainButtonStyle(focusShape: .circle))
                    .help("Close")
                    .accessibilityLabel("Close")
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 4)
            ForEach(Array(phones.enumerated()), id: \.element.id) { index, phone in
                PhoneListRow(phone: phone, line: phone.isInUse && env.tunnel.state == .active ? env.linkWay.connected : env.phones.line(phone),
                             close: close)
                    .background { numberKey(index + 1) }
            }
            if env.tunnel.cable == .several {
                HStack(spacing: 8) {
                    PixelIcon(HomeNotice.severalPhones.icon, size: 16)
                    Text(HomeNotice.severalPhones.text)
                        .font(PixelTypography.labelMedium)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .foregroundStyle(palette.onSurfaceVariant)
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
            }
            HStack(spacing: 8) {
                PixelPillButton("Pair a phone", icon: "add", role: .surface, height: 32) {
                    close()
                    env.pairing.presentQrPairing()
                }
                Spacer(minLength: 8)
                let stopped = env.tunnel.state == .disconnected
                PixelPillButton(stopped ? "Connect" : "Disconnect", icon: stopped ? "link" : "link_off", role: .surface, height: 32) {
                    close()
                    if stopped { env.tunnel.connect() } else { env.tunnel.disconnect() }
                }
                .disabled(!env.pairing.isPaired)
            }
            .padding(.top, 6)
        }
        .padding(10)
        .frame(width: 348)
        .background(palette.surfaceContainerHigh)
    }

    @ViewBuilder
    private func numberKey(_ n: Int) -> some View {
        if n <= 9 {
            Button("") { if env.phones.use(number: n) { close() } }
                .buttonStyle(.plain)
                .keyboardShortcut(KeyEquivalent(Character("\(n)")), modifiers: [])
                .opacity(0)
                .accessibilityHidden(true)
        }
    }
}

private struct PhoneListRow: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette
    let phone: PhoneEntry
    let line: String
    let close: () -> Void
    @State private var hovering = false

    private var isConnected: Bool { phone.isInUse && env.tunnel.state == .active }

    var body: some View {
        HStack(spacing: 12) {
            Button {
                close()
                if !phone.isInUse { env.phones.use(phone.peerId) }
            } label: {
                HStack(spacing: 12) {
                    PixelIcon(phone.isInUse ? "check" : "smartphone", size: 18, isFilled: phone.isInUse)
                        .foregroundStyle(phone.isInUse ? palette.strong.text : palette.onSurfaceVariant)
                        .frame(width: 34, height: 34)
                        .background(phone.isInUse ? palette.strong.color : palette.surfaceContainerLow, in: Circle())
                    VStack(alignment: .leading, spacing: 1) {
                        Text(phone.name)
                            .font(PixelTypography.labelLarge)
                            .foregroundStyle(palette.onSurface)
                            .lineLimit(1)
                        Text(line)
                            .font(PixelTypography.labelMedium)
                            .foregroundStyle(palette.onSurfaceVariant)
                            .lineLimit(1)
                        if isConnected { PhoneNumbers() }
                    }
                    Spacer(minLength: 0)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(PixelPlainButtonStyle(focusShape: .rounded(12)))
            .disabled(!phone.isInUse && env.pairing.isBusy)
            .accessibilityLabel(phone.isInUse ? "\(phone.name), in use, \(line)" : "Switch to \(phone.name), \(line)")
            PhoneMoreMenu(phone: phone, willAct: close)
        }
        .padding(8)
        .background(palette.onSurface.opacity(hovering ? 0.06 : 0), in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .onHover { hovering = $0 }
        .animation(PixelMotion.fastEffects, value: hovering)
    }
}

/// The delay, the phone's temperature and its Android: nowhere else in the window.
private struct PhoneNumbers: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette

    var body: some View {
        Observing(env.tunnel.latency) { _ in
            Observing(env.telemetry.batteryModel) { battery in
                let line = PhoneLine.details(delay: env.tunnel.lastPingMillis,
                                             temperature: battery.battery.map { FormatHelpers.formatTemperature($0.tempTenthsC) },
                                             android: env.tunnel.phoneSdk.map(AppDetailsText.android))
                if !line.isEmpty {
                    Text(line)
                        .font(PixelTypography.numeric(12, weight: .regular))
                        .foregroundStyle(palette.onSurfaceVariant)
                        .lineLimit(1)
                        .help("Delay of the link, temperature of the battery, version of Android")
                }
            }
        }
    }
}

/// Rename, pair again, unpair: behind the three dots of a phone's row.
struct PhoneMoreMenu: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette
    let phone: PhoneEntry
    var showsUnpair = true
    var willAct: () -> Void = {}

    var body: some View {
        Menu {
            Button("Rename…") { act { env.phones.askRename(phone.peerId) } }
            Button("Pair again…") { act { env.phones.pairAgain(phone.peerId) } }
            if showsUnpair {
                Divider()
                Button("Unpair…", role: .destructive) { act { env.phones.askUnpair(phone.peerId) } }
            }
        } label: {
            PixelIcon("more_horiz", size: 18)
                .foregroundStyle(palette.onSurface)
                .frame(width: 30, height: 30)
                .background(palette.surfaceContainerLow, in: Circle())
                .contentShape(Circle())
        }
        // Not `.borderlessButton`: that one flattens the label and cuts off the icon font.
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .disabled(env.pairing.isBusy)
        .help("Rename, pair again")
        .accessibilityLabel("More for \(phone.name)")
    }

    /// The menu and the popover are gone before a dialog opens.
    private func act(_ body: @escaping @MainActor () -> Void) {
        willAct()
        // Not on the main queue: a dialog there holds up everything else on it.
        RunLoop.main.perform { MainActor.assumeIsolated { body() } }
    }
}

/// The bottom pill's right-click menu.
struct PhonePillMenu: View {
    @EnvironmentObject private var env: AppEnvironment

    var body: some View {
        ForEach(env.phones.others) { phone in
            Button("Switch to \(PhoneSwitching.menuTitle(phone))") { env.phones.use(phone.peerId) }
                .disabled(env.pairing.isBusy)
        }
        if let phone = env.phones.phones.first(where: \.isInUse) {
            Divider()
            Button("Rename \u{201C}\(phone.name)\u{201D}…") { env.phones.askRename(phone.peerId) }
            Button("Pair again…") { env.phones.pairAgain(phone.peerId) }
        }
        Button("Pair a phone…") { env.pairing.presentQrPairing() }
    }
}

/// The phone's name at the top of Home. It opens the phone's panel.
struct HomePhoneTitle: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette
    @State private var isOpen = false

    var body: some View {
        if env.pairing.isPaired {
            Button { isOpen.toggle() } label: {
                HStack(spacing: 6) {
                    title
                    PixelIcon("expand_more", size: 22)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(PixelPlainButtonStyle(focusShape: .rounded(8)))
            .help("Connection, other phones, Disconnect")
            .popover(isPresented: $isOpen, arrowEdge: .bottom) {
                PhoneListView { isOpen = false }
                    .environmentObject(env)
                    .modifier(SolidInGlass())
            }
        } else {
            title
        }
    }

    private var title: some View {
        Text(env.pairing.isPaired ? env.phoneInUse : env.pairing.isMetadataLoaded ? "Welcome to Conduit" : "Conduit")
            .font(PixelTypography.displaySmall)
            .foregroundStyle(palette.onSurface)
            .lineLimit(1)
            .accessibilityAddTraits(.isHeader)
    }
}
