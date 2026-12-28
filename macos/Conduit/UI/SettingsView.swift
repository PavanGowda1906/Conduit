import ConduitHelpers
import SwiftUI

/// PixelOS Settings: Wallpaper & Style Monet engine, live phone permissions checklist,
/// continuity preferences, local tools detection, and clean local-only About card.
struct SettingsView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette
    @AppStorage(DefaultsKey.homePlayerStyle.rawValue) private var savedPlayerStyle: String?
    /// The phone in use when the question was asked.
    @State private var unpairingInUse: String?
    @AppStorage(DefaultsKey.callAlerts.rawValue) private var showsCalls = true
    @State private var searchQuery = ""
    @FocusState private var searchFocused: Bool
    @State private var showsWhatsNew = false
    /// Also the permissions the phone already gave.
    @State private var showsAllGrants = false
    /// The row the search jumped to, marked for a moment.
    @State private var foundRow: String?
    /// The phone (not in use) the user is asked about.
    @State private var unpairing: PairedPhone?
    @StateObject private var phoneSetup = PhoneSetupController()

    private static let topID = "settings.top"

    private static let localNetworkSettingsURL = URL(
        string: "x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork"
    )

    private var appVersion: String {
        Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0.1.0"
    }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    headerBar { jump(to: $0, proxy) }.id(Self.topID)
                    pairingSection.id(SettingsPart.phones)
                    phoneSetupSection.id(SettingsPart.phoneSetup)
                    remotePcSection.id(SettingsPart.controlPc)
                    wirelessScrcpySection.id(SettingsPart.wirelessMirroring)
                    ThemeStudioCard().id(SettingsPart.look)
                    permissionsSection.id(SettingsPart.permissions)
                    preferencesSection.id(SettingsPart.preferences)
                    MirrorPreferencesSection(gameMode: env.gameMode, meter: env.streamMeter, link: env.linkQuality, mouse: env.trueMouse).id(SettingsPart.mirror)
                    pcModeSection.id(SettingsPart.pcMode)
                    KeyboardShortcutsSection().id(SettingsPart.shortcuts)
                    ThisMacSection().id(SettingsPart.tools)
                    aboutCard.id(SettingsPart.about)
                }
                .padding(.horizontal, 28)
                .padding(.top, 20)
                .padding(.bottom, 28)
            }
            // Focus Search (⌘F): the search at the top.
            .onReceive(env.commands.requests) { request in
                guard request == .focusSearch(.settings), env.commands.takePendingFocusSearch(in: .settings) else { return }
                withAnimation(PixelMotion.defaultSpatial) { proxy.scrollTo(Self.topID, anchor: .bottom) }
                searchFocused = true
            }
            // The command search (⌘K) jumps to a part.
            .onReceive(env.commands.settingsRequests) { _ in
                guard let part = env.commands.takePendingSettingsPart() else { return }
                withAnimation(PixelMotion.defaultSpatial) { proxy.scrollTo(part, anchor: .top) }
            }
            .onAppear {
                if let part = env.commands.takePendingSettingsPart() {
                    DispatchQueue.main.async { proxy.scrollTo(part, anchor: .top) }
                }
                // A ⌘F asked for before this view existed (A2).
                if env.commands.takePendingFocusSearch(in: .settings) {
                    DispatchQueue.main.async { searchFocused = true }
                }
            }
        }
        .environment(\.settingsFound, foundRow)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onAppear {
            // R-43: asked once per session (Refresh and the session start ask again).
            if env.tunnel.state == .active {
                env.notifications.refreshPermissionsIfStale()
            }
        }
    }

    // MARK: - Header

    @ViewBuilder
    private func headerBar(_ pick: @escaping (SettingsEntry) -> Void) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text("Settings")
                    .font(PixelTypography.headlineMedium)
                    .foregroundStyle(palette.onSurface)
                Spacer()
                SettingsSearchField(query: $searchQuery, focused: $searchFocused, pick: pick)
            }
            Text("Pairing & wireless, wallpaper & style, phone permissions, continuity toggles, keyboard shortcuts & local tools")
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurfaceVariant)
            if !searchQuery.trimmingCharacters(in: .whitespaces).isEmpty {
                SettingsSearchResults(query: searchQuery, pick: pick)
                    .padding(.top, 10)
            }
        }
    }

    /// To the part first: the row may not be there right now.
    private func jump(to entry: SettingsEntry, _ proxy: ScrollViewProxy) {
        searchQuery = ""
        // After the results are gone, so the target is measured where it will be.
        DispatchQueue.main.async {
            withAnimation(PixelMotion.defaultSpatial) {
                proxy.scrollTo(entry.part, anchor: .top)
                proxy.scrollTo(entry.id, anchor: .center)
            }
            foundRow = entry.id
            Task {
                try? await Task.sleep(for: .milliseconds(1600))
                if foundRow == entry.id { foundRow = nil }
            }
        }
    }

    // MARK: - Device Pairing & Wireless

    @ViewBuilder
    private var pairingSection: some View {
        let pairing = env.pairing
        VStack(alignment: .leading, spacing: 10) {
            Text("DEVICE PAIRING & WIRELESS")
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)

            PixelSegmentedGroup {
                PixelGroupRow(position: .first) {
                    HStack(spacing: 14) {
                        circularBadge("smartphone", highlighted: pairing.isPaired)
                        VStack(alignment: .leading, spacing: 3) {
                            Text(pairing.isPaired ? (pairing.pairedDeviceName ?? "Paired phone")
                                 : pairing.isMetadataLoaded ? "No phone paired" : "Reading this Mac's pairing…")
                                .font(PixelTypography.titleMedium)
                                .foregroundStyle(palette.onSurface)
                            if let peerId = pairing.pairedPeerId {
                                HStack(spacing: 10) {
                                    detailLabel("Peer", AdbDeviceList.truncatedPeerId(peerId))
                                        .help(peerId)
                                    detailLabel("Last LAN", pairing.lastLanHost ?? "None yet")
                                }
                            } else {
                                Text(pairing.isWaitingForKeychain
                                     ? "macOS is asking for your password: choose Always Allow"
                                     : "Plug in your phone with USB to pair automatically, or pair via QR over Wi-Fi")
                                    .font(PixelTypography.bodyMedium)
                                    .foregroundStyle(palette.onSurfaceVariant)
                            }
                        }
                        Spacer()
                        Observing(env.tunnel.latency) { _ in
                            if let route = env.tunnel.routeBadge {
                                statusChip(route, positive: true, isError: false)
                            } else {
                                statusChip(pairing.isPairing ? "Pairing…" : (pairing.isPaired ? "Paired" : pairing.isMetadataLoaded ? "Not paired" : "Waiting"),
                                           positive: false, isError: false)
                            }
                        }
                        if let phone = env.phones.phones.first(where: \.isInUse) { PhoneMoreMenu(phone: phone, showsUnpair: false) }
                    }
                }
                .settingsRow("Rename a phone")

                ForEach(pairing.otherPhones) { phone in
                    PixelGroupRow(position: .middle) { otherPhoneRow(phone) }
                }
                if !pairing.otherPhones.isEmpty {
                    Observing(env.phones) { phones in
                        preferenceRow("Switch Automatically", subtitle: "When this phone is gone and another one is nearby",
                                      icon: "swap_vert", position: .middle,
                                      isOn: Binding(get: { phones.switchesAutomatically }, set: { phones.switchesAutomatically = $0 }))
                    }
                }

                PixelGroupRow(position: .middle) {
                    HStack(spacing: 14) {
                        circularBadge("sync_alt", highlighted: true)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Connection Mode")
                                .font(PixelTypography.titleMedium)
                                .foregroundStyle(palette.onSurface)
                            Text(connectionModeSubtitle)
                                .font(PixelTypography.bodyMedium)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                        Spacer()
                        transportModePicker
                    }
                }
                .settingsRow("Connection Mode")

                if env.lanDiscovery.localNetworkDenied || env.tunnel.localNetworkBlocked {
                    PixelGroupRow(position: .middle, baseColor: palette.errorContainer) {
                        HStack(spacing: 14) {
                            PixelIcon("warning", size: 20, isFilled: true)
                                .foregroundStyle(palette.onErrorContainer)
                                .frame(width: 40, height: 40)
                            VStack(alignment: .leading, spacing: 2) {
                                Text("Local Network access denied")
                                    .font(PixelTypography.titleMedium)
                                    .foregroundStyle(palette.onErrorContainer)
                                Text("macOS is refusing Conduit's connections to your phone on this network. Allow Conduit under Privacy & Security › Local Network, then it reconnects by itself.")
                                    .font(PixelTypography.bodyMedium)
                                    .foregroundStyle(palette.onErrorContainer)
                            }
                            Spacer()
                            PixelPillButton("Open Settings", icon: "open_in_new", role: .surface, height: 34) {
                                if let url = Self.localNetworkSettingsURL {
                                    NSWorkspace.shared.open(url)
                                }
                            }
                        }
                    }
                }

                PixelGroupRow(position: .last) {
                    HStack(spacing: 10) {
                        PixelPillButton(pairing.isPairing ? "QR Pairing Open" : (pairing.isPaired ? "Pair Another via QR" : "Pair via QR"),
                                        icon: "qr_code_2", role: .primary, height: 38) {
                            pairing.presentQrPairing()
                        }
                        PixelPillButton("Pair via Code", icon: "key", role: .tonal, height: 38) {
                            pairing.requestPairViaCode()
                        }
                        .disabled(pairing.isPairing)
                        Spacer()
                        if pairing.isPaired {
                            PixelPillButton("Unpair", icon: "link_off", role: .destructive, height: 38) {
                                unpairingInUse = pairing.pairedPeerId
                            }
                            .disabled(pairing.isPairing || pairing.isSwitching)
                        }
                    }
                }
                .settingsRow("Pair via QR")
            }
            if let err = pairing.lastError, !err.isEmpty {
                Text(err)
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.error)
                    .padding(.horizontal, 4)
            }
        }
        .alert("Unpair \(unpairingInUse.map { pairing.name(of: $0) } ?? "phone")?",
               isPresented: Binding(get: { unpairingInUse != nil }, set: { if !$0 { unpairingInUse = nil } }),
               presenting: unpairingInUse) { peerId in
            Button("Unpair", role: .destructive) { pairing.unpair(peerId) }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("Removes this phone's session key from Keychain and disconnects it. Other paired phones stay paired.")
        }
        .alert("Unpair \(unpairing.map { pairing.name(of: $0.peerId) } ?? "phone")?",
               isPresented: Binding(get: { unpairing != nil }, set: { if !$0 { unpairing = nil } }),
               presenting: unpairing) { phone in
            Button("Unpair", role: .destructive) { pairing.unpair(other: phone.peerId) }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("Removes that phone's session key from Keychain. The phone in use stays connected.")
        }
    }

    /// A paired phone that is not in use.
    private func otherPhoneRow(_ phone: PairedPhone) -> some View {
        let pairing = env.pairing
        return HStack(spacing: 14) {
            circularBadge("smartphone", highlighted: false)
            VStack(alignment: .leading, spacing: 2) {
                Text(pairing.name(of: phone.peerId))
                    .font(PixelTypography.titleMedium)
                    .foregroundStyle(palette.onSurface)
                Text(otherPhoneStatus(phone))
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
            }
            Spacer()
            if let entry = env.phones.others.first(where: { $0.peerId == phone.peerId }) { PhoneMoreMenu(phone: entry, showsUnpair: false) }
            PixelPillButton("Unpair", icon: "link_off", role: .surface, height: 34) { unpairing = phone }
                .disabled(pairing.isBusy)
            PixelPillButton(pairing.isSwitching ? "Switching…" : "Use This Phone", icon: "swap_vert", role: .tonal, height: 34) {
                Task { await pairing.switchPhone(to: phone.peerId) }
            }
            .disabled(pairing.isBusy)
        }
    }

    private func otherPhoneStatus(_ phone: PairedPhone) -> String {
        if SessionSecretStore.roster.owner(of: env.tunnel.cable) == .stored(phone.peerId) { return "Paired · on the USB cable" }
        if env.lanDiscovery.nearbyPhones.contains(phone.peerId) { return "Paired · nearby" }
        guard let seen = phone.lastSeen else { return "Paired" }
        return "Paired · last seen \(PhoneSwitching.ago(-seen.timeIntervalSinceNow))"
    }

    // MARK: - Phone setup

    /// Everything Android would otherwise send the user into Developer options or Special app
    /// access for, granted over adb with one click and read back.
    @ViewBuilder
    private var phoneSetupSection: some View {
        let s = phoneSetup
        VStack(alignment: .leading, spacing: 10) {
            Text("SET UP YOUR PHONE")
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)

            PixelSegmentedGroup {
                PixelGroupRow(position: .first) {
                    HStack(spacing: 14) {
                        circularBadge("smartphone", highlighted: s.reachable && s.missing.isEmpty)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Phone permissions")
                                .font(PixelTypography.titleMedium)
                                .foregroundStyle(palette.onSurface)
                            Text(phoneSetupDetail(s))
                                .font(PixelTypography.bodyMedium)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                        Spacer()
                        statusChip(s.busy ? "Checking…" : (!s.reachable ? "Phone offline"
                                   : (s.missing.isEmpty ? "All set" : "\(s.missing.count) to do")),
                                   positive: s.reachable && s.missing.isEmpty, isError: false)
                    }
                }
                // Only what is left to do: nine rows that say "fine" come and go with the connection.
                ForEach(PhoneSetup.Grant.allCases) { grant in
                    if let ok = s.granted[grant], showsAllGrants || !ok {
                        PixelGroupRow(position: .middle) {
                            HStack(spacing: 10) {
                                Text(ok ? "✓" : "•")
                                    .font(PixelTypography.titleMedium)
                                    .foregroundStyle(ok ? palette.primary : palette.onSurfaceVariant)
                                Text(grant.rawValue)
                                    .font(PixelTypography.bodyMedium)
                                    .foregroundStyle(palette.onSurface)
                                Spacer()
                                if !ok {
                                    // What it is for.
                                    Text(PhoneReady.feature(of: grant))
                                        .font(PixelTypography.labelSmall)
                                        .foregroundStyle(palette.onSurfaceVariant)
                                }
                            }
                        }
                    }
                }
                // Not one of the permissions above: "Set up everything" leaves it alone.
                if let on = s.staysAllowed {
                    preferenceRow(StaysAllowed.title, subtitle: on ? StaysAllowed.whenOn : StaysAllowed.whenOff, icon: "schedule",
                                  position: .middle, isOn: Binding(get: { on }, set: { s.setStaysAllowed($0) }))
                        .disabled(s.busy)
                }
                PixelGroupRow(position: .last) {
                    HStack(spacing: 10) {
                        PixelPillButton("Set up everything", icon: "auto_awesome", role: .primary, height: 38) {
                            s.setUpEverything()
                        }
                        .disabled(s.busy || !s.reachable || s.missing.isEmpty)
                        .help("Grants what is missing over the encrypted link and checks each one: notifications, files, background, Bluetooth finder, screen wake, Wireless debugging keeper, the camera, and remote control (mirror without a tap, control and typing from the Mac).")
                        PixelPillButton("Check again", icon: "refresh", role: .tonal, height: 38) {
                            s.refresh()
                        }
                        .disabled(s.busy)
                        Spacer()
                        if !s.granted.isEmpty {
                            PixelPillButton(showsAllGrants ? "Hide allowed" : "Show all", role: .tonal, height: 38) {
                                withAnimation(PixelMotion.defaultSpatial) { showsAllGrants.toggle() }
                            }
                        }
                    }
                }
            }
            if let m = s.message {
                Text(m)
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .padding(.horizontal, 4)
            }
        }
        .onAppear { phoneSetup.refresh() }
        .onChange(of: AdbTarget.shared.streamingSerial) { _ in phoneSetup.refresh() }
    }

    private func phoneSetupDetail(_ s: PhoneSetupController) -> String {
        if !s.reachable {
            return "Connect the phone (USB, or Wi-Fi with Wireless scrcpy on) to check what it still needs."
        }
        if s.missing.isEmpty { return "Everything Conduit needs is allowed. Nothing to do in the phone's settings." }
        return "No digging through the phone's settings: Conduit can allow these for you, then checks each one."
    }

    // MARK: - Remote PC

    /// The phone as this Mac's touchpad and keyboard. Off until the user allows the phone in use.
    @ViewBuilder
    private var remotePcSection: some View {
        let r = env.remotePc
        let on = r.isAllowed
        VStack(alignment: .leading, spacing: 10) {
            Text("CONTROL THIS MAC")
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)

            PixelSegmentedGroup {
                preferenceRow(
                    "Allow this phone to control this Mac",
                    subtitle: "Touchpad, keyboard, media keys and a view of this screen on the phone, under Control PC in its Conduit app",
                    icon: "touch_app",
                    position: on ? .first : .single,
                    isOn: Binding(get: { on }, set: { r.setAllowed($0) })
                )
                .disabled(env.pairing.pairedPeerId == nil)
                if on {
                    macPermissionRow("Pointer and keyboard", granted: r.canControl, icon: "keyboard", position: .middle,
                                     missing: "macOS asks once: switch Conduit on under Accessibility") { r.requestControl() }
                    macPermissionRow("This Mac's screen", granted: r.canShow, icon: "screen_share", position: .last,
                                     missing: r.askedToShow
                                         ? "Switched on already? Quit Conduit and open it again"
                                         : "macOS asks once: switch Conduit on under Screen Recording") { r.requestShow() }
                }
            }
        }
        .onAppear { r.refreshPermissions() }
    }

    private func macPermissionRow(_ title: String, granted: Bool, icon: String, position: PixelSegmentPosition,
                                  missing: String, allow: @escaping () -> Void) -> some View {
        PixelGroupRow(position: position) {
            HStack(spacing: 14) {
                circularBadge(icon, highlighted: granted)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                    Text(granted ? "Allowed on this Mac" : missing)
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                Spacer()
                if granted {
                    statusChip("Allowed", positive: true, isError: false)
                } else {
                    PixelPillButton("Allow…", icon: "shield", role: .primary, height: 38, action: allow)
                }
            }
        }
    }

    // MARK: - Wireless scrcpy

    @ViewBuilder
    private var wirelessScrcpySection: some View {
        let w = env.wirelessScrcpy
        let status = w.status
        VStack(alignment: .leading, spacing: 10) {
            Text("WIRELESS SCRCPY")
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)

            PixelSegmentedGroup {
                PixelGroupRow(position: .first) {
                    HStack(spacing: 14) {
                        circularBadge("wifi_tethering", highlighted: w.isReady)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Wireless scrcpy")
                                .font(PixelTypography.titleMedium)
                                .foregroundStyle(palette.onSurface)
                            Text(status.detail)
                                .font(PixelTypography.bodyMedium)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                        Spacer()
                        statusChip(status.label, positive: w.statusIsPositive, isError: w.lastError != nil)
                        PixelSwitch(isOn: Binding(
                            get: { w.isEnabled },
                            set: { w.setEnabled($0) }
                        ))
                        .disabled(!status.canToggle)
                    }
                }
                .settingsRow("Wireless scrcpy")

                PixelGroupRow(position: .middle) {
                    HStack(spacing: 10) {
                        PixelPillButton(status.armLabel, icon: status.armsOverWifi ? "wifi" : "usb", role: .primary, height: 38) {
                            w.arm()
                        }
                        .disabled(!status.canArm)
                        .help("Turns on adb on port 5555 (shared with Shizuku) and tells the phone to forward only to it. Over USB when plugged in, otherwise through the phone's Wireless debugging on this network (Android 11 or later).")
                        PixelPillButton("Disarm", icon: "link_off", role: .tonal, height: 38) {
                            w.disarm()
                        }
                        .disabled(!status.canDisarm)
                        .help(WirelessScrcpyStatus.disarmHelp)
                        Spacer()
                        if let serial = w.bridgeSerial {
                            detailLabel("adb", serial)
                        }
                    }
                }

                PixelGroupRow(position: .last) {
                    HStack(spacing: 14) {
                        circularBadge("timer", highlighted: w.idleAutoDisarm != .off)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Idle Auto-Disarm")
                                .font(PixelTypography.titleMedium)
                                .foregroundStyle(palette.onSurface)
                            Text("Stop the encrypted bridge after no scrcpy use. adb stays on port 5555 for Shizuku; plugging the phone in re-arms.")
                                .font(PixelTypography.bodyMedium)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                        Spacer()
                        PixelSegmentedButtons(
                            IdleAutoDisarm.allCases.map { PixelSegment($0, $0.label) },
                            selection: Binding(
                                get: { w.idleAutoDisarm },
                                set: { w.idleAutoDisarm = $0 }
                            ),
                            fillWidth: false,
                            height: 34,
                            trackColor: palette.surfaceContainerLow
                        )
                    }
                }
                .settingsRow("Idle Auto-Disarm")
            }

            if let err = w.lastError {
                Text(err)
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.error)
                    .padding(.horizontal, 4)
            } else if let notice = w.notice {
                Text(notice)
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .padding(.horizontal, 4)
            }
            Text("All scrcpy traffic stays inside the encrypted Conduit tunnel. Once armed, the phone's adb port 5555 (shared with Shizuku) stays open on every network it joins until it restarts; other devices can only ask the phone to approve them for USB debugging. After a phone restart Conduit turns it on again by itself while Wireless debugging is on in the phone's Developer options; otherwise plug the phone in for a few seconds.")
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)
                .padding(.horizontal, 4)
        }
    }

    private var behindRouterSubtitle: String {
        let lan = env.lanDiscovery
        guard lan.findPhoneBehindRouter else {
            return "For a phone that tethers your router (Ethernet or USB). Leave off on networks you don't own"
        }
        if case .wifi(let host, _) = env.tunnel.activeRoute, lan.upstreamHopHosts.contains(host) {
            return "Phone found behind the router at \(host)"
        }
        switch lan.upstreamHopHosts.count {
        case 0: return "Looking behind this Mac's router…"
        case 1: return "Trying 1 address behind this Mac's router…"
        case let n: return "Trying \(n) addresses behind this Mac's router…"
        }
    }

    private var networkCableSubtitle: String {
        let tunnel = env.tunnel
        return CableChoice.subtitle(on: env.lanDiscovery.useNetworkCable, cable: tunnel.networkCable?.interface,
                                    routeInterface: tunnel.routeInterface, connectedOverLan: tunnel.isWifiRoute)
    }

    private var connectionModeSubtitle: String {
        switch env.tunnel.transportMode {
        case .auto: return "USB when plugged in, otherwise encrypted Wi-Fi"
        case .usbOnly: return "Only connect through adb forward over USB"
        case .wifiOnly: return "Only connect over the encrypted local network"
        }
    }

    private var transportModePicker: some View {
        PixelSegmentedButtons(
            [
                PixelSegment(TransportMode.auto, "Auto"),
                PixelSegment(TransportMode.usbOnly, "USB Only"),
                PixelSegment(TransportMode.wifiOnly, "Wi-Fi Only"),
            ],
            selection: Binding(
                get: { env.tunnel.transportMode },
                set: { env.tunnel.setTransportMode($0) }
            ),
            fillWidth: false,
            height: 34,
            trackColor: palette.surfaceContainerLow
        )
    }

    private func detailLabel(_ label: String, _ value: String) -> some View {
        HStack(spacing: 4) {
            Text(label)
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)
            Text(value)
                .font(PixelTypography.numeric(12, weight: .medium))
                .foregroundStyle(palette.onSurface)
                .lineLimit(1)
                .textSelection(.enabled)
        }
    }

    // MARK: - Permissions

    @ViewBuilder
    private var permissionsSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("PHONE PERMISSIONS")
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(palette.onSurfaceVariant)
                Spacer()
                if env.notifications.isRefreshingPermissions {
                    ProgressView().controlSize(.small)
                }
                PixelPillButton("Refresh", icon: "refresh", role: .tonal, height: 32) {
                    env.notifications.refreshPermissions()
                }
                .disabled(env.tunnel.state != .active || env.notifications.isRefreshingPermissions)
            }

            if let error = env.notifications.permissionsError {
                // R-41: the last good answer stays below; say why it may be out of date.
                Text(env.notifications.permissions == nil
                     ? "Could not read permissions: \(error)"
                     : "Could not refresh (\(error)). Showing the last answer from the phone.")
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.error)
            }

            PixelSegmentedGroup {
                if let perms = env.notifications.permissions {
                    permissionRow(
                        "Notification Access",
                        subtitle: "Read posted alerts and verification codes from phone",
                        icon: "notifications_active",
                        granted: perms.notificationListenerGranted,
                        position: .first,
                        grant: .notificationAccess
                    )
                    permissionRow(
                        "Notification Listener Bound",
                        subtitle: perms.notificationListenerBound || !perms.notificationListenerGranted
                            ? "Android listener service actively bound to Conduit" : PhoneSetup.listenerHint,
                        icon: "link",
                        granted: perms.notificationListenerBound,
                        position: .middle
                    )
                    permissionRow(
                        "Post Notifications",
                        subtitle: "Show local companion foreground service status",
                        icon: "chat",
                        granted: perms.postNotificationsGranted,
                        position: .middle,
                        grant: .postNotifications
                    )
                    permissionRow(
                        "All Files Access",
                        subtitle: "Browse, upload, and mount shared storage over WebDAV",
                        icon: "folder_shared",
                        granted: perms.allFilesAccess,
                        position: .middle,
                        grant: .allFilesAccess
                    )
                } else {
                    PixelGroupRow(position: .first) {
                        HStack(spacing: 12) {
                            circularBadge("shield", highlighted: false)
                            VStack(alignment: .leading, spacing: 2) {
                                Text("Phone Permissions")
                                    .font(PixelTypography.titleMedium)
                                    .foregroundStyle(palette.onSurface)
                                Text(env.tunnel.state == .active ? "Tap Refresh to query permissions" : "Phone not connected")
                                    .font(PixelTypography.bodyMedium)
                                    .foregroundStyle(palette.onSurfaceVariant)
                            }
                            Spacer()
                        }
                    }
                }

                callAwarenessRow
            }
        }
    }

    @ViewBuilder
    private func permissionRow(_ title: String, subtitle: String, icon: String, granted: Bool, position: PixelSegmentPosition,
                               grant: PhoneSetup.Grant? = nil) -> some View {
        PixelGroupRow(position: position) {
            HStack(spacing: 14) {
                circularBadge(icon, highlighted: granted)

                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                    Text(granted ? subtitle : grant?.onPhone ?? subtitle)
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }

                Spacer()

                if !granted, let grant { PermissionFixButton(title: title, grant: grant) }

                HStack(spacing: 5) {
                    PixelIcon(granted ? "check_circle" : "warning", size: 15, isFilled: true)
                    Text(granted ? "Granted" : "Not Granted")
                        .font(PixelTypography.labelSmall)
                }
                .foregroundStyle(granted ? palette.onPrimaryContainer : palette.onErrorContainer)
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .background(granted ? palette.primaryContainer : palette.errorContainer, in: Capsule())
            }
        }
        .settingsRow(title)
    }

    @ViewBuilder
    private var callAwarenessRow: some View {
        PixelGroupRow(position: .last) {
            HStack(spacing: 14) {
                let call = env.telemetry.call
                let isEnabled = call?.enabled == true && call?.permissionGranted == true
                circularBadge("call", highlighted: isEnabled)

                VStack(alignment: .leading, spacing: 2) {
                    Text("Call Awareness")
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                    Text("Detect incoming/active calls and answer or end from Mac")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }

                Spacer()

                if let call {
                    if !call.supported {
                        statusChip("Unsupported", positive: false, isError: false)
                    } else if !call.permissionGranted {
                        statusChip("Permission Missing", positive: false, isError: true)
                    } else if !call.enabled {
                        statusChip("Disabled on Phone", positive: false, isError: false)
                    } else {
                        // The phone offers answer and hang up only while there is a call.
                        statusChip("Enabled", positive: true, isError: false)
                    }
                } else {
                    statusChip(env.tunnel.state == .active ? "Waiting for telemetry…" : "Phone not connected", positive: false, isError: false)
                }
            }
        }
        .settingsRow("Call Awareness")
    }

    @ViewBuilder
    private func statusChip(_ label: String, positive: Bool, isError: Bool) -> some View {
        Text(label)
            .font(PixelTypography.labelSmall)
            .pixelNumericTransition(value: label)
            .foregroundStyle(positive ? palette.onPrimaryContainer : (isError ? palette.onErrorContainer : palette.onSurfaceVariant))
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .background(positive ? palette.primaryContainer : (isError ? palette.errorContainer : palette.surfaceContainerLow), in: Capsule())
    }

    // MARK: - Preferences

    @ViewBuilder
    private var preferencesSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("PREFERENCES")
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)

            PixelSegmentedGroup {
                playerStyleRow.settingsRow("Now Playing on Home")
                InterfaceFontRow(position: .middle)
                preferenceRow(
                    "Open at Login",
                    subtitle: env.autoConnect.launchAtLoginNeedsApproval
                        ? "Allow Conduit in System Settings › General › Login Items"
                        : "Start quietly in the menu bar and reconnect to your phone by itself",
                    icon: "power_settings_new",
                    position: .middle,
                    isOn: Binding(
                        get: { env.autoConnect.launchAtLogin },
                        set: { env.autoConnect.setLaunchAtLogin($0) }
                    )
                )
                preferenceRow(
                    "Pair Automatically over USB",
                    subtitle: env.autoConnect.lastAutoPairSummary
                        ?? "Plugging in your phone pairs it with no QR code (USB debugging must allow this Mac)",
                    icon: "usb",
                    position: .middle,
                    isOn: Binding(
                        get: { env.autoConnect.autoPairOverUsb },
                        set: { env.autoConnect.setAutoPairOverUsb($0) }
                    )
                )
                preferenceRow(
                    "Find Phone Behind a Router",
                    subtitle: behindRouterSubtitle,
                    icon: "router",
                    position: .middle,
                    isOn: Binding(
                        get: { env.lanDiscovery.findPhoneBehindRouter },
                        set: { env.lanDiscovery.setFindPhoneBehindRouter($0) }
                    )
                )
                preferenceRow(
                    "Use the Network Cable",
                    subtitle: networkCableSubtitle,
                    icon: "lan",
                    position: .middle,
                    isOn: Binding(
                        get: { env.lanDiscovery.useNetworkCable },
                        set: { env.lanDiscovery.setUseNetworkCable($0) }
                    )
                )
                preferenceRow(
                    "Auto-Sync Clipboard",
                    subtitle: "Duplex sync between Mac and phone while connected",
                    icon: "content_paste",
                    position: .middle,
                    isOn: Binding(
                        get: { env.clipboard.autoSyncEnabled },
                        set: { env.clipboard.autoSyncEnabled = $0 }
                    )
                )
                preferenceRow(
                    "Floating Alerts",
                    subtitle: "Show non-activating Pixel toast panels for incoming alerts",
                    icon: "flip_to_front",
                    position: .middle,
                    isOn: Binding(
                        get: { env.notifications.floatingAlertsEnabled },
                        set: { env.notifications.floatingAlertsEnabled = $0 }
                    )
                )
                preferenceRow("Call Alerts", subtitle: "A panel while a call rings, and calls on Home and in the menu bar menu, with Answer, Decline and End. The phone never shares who is calling",
                              icon: "call", position: .middle, isOn: $showsCalls)
                    // A panel that is up goes at once.
                    .onChange(of: showsCalls) { _ in env.telemetry.onChange?() }
                preferenceRow(
                    "Hide Sensitive Apps",
                    subtitle: "Redact banking, wallet, authenticator, and password-manager alerts",
                    icon: "visibility_off",
                    position: .middle,
                    isOn: Binding(
                        get: { env.notifications.hideSensitiveApps },
                        set: { env.notifications.hideSensitiveApps = $0 }
                    )
                )
                preferenceRow(
                    "Screenshot Handoff",
                    subtitle: "Show floating preview panel immediately when you capture on phone",
                    icon: "screenshot",
                    position: .middle,
                    isOn: Binding(
                        get: { env.screenshotHandoff.enabled },
                        set: { env.screenshotHandoff.setEnabled($0) }
                    )
                )
                preferenceRow(
                    "Auto-Copy Screenshots",
                    subtitle: "Automatically copy full-resolution phone screenshots to Mac clipboard",
                    icon: "content_copy",
                    position: .last,
                    isOn: Binding(
                        get: { env.screenshotHandoff.autoCopyEnabled },
                        set: { env.screenshotHandoff.autoCopyEnabled = $0 }
                    )
                )
            }
        }
    }

    private var playerStyleRow: some View {
        PixelGroupRow(position: .first) {
            HStack(spacing: 14) {
                circularBadge("music_note", highlighted: true)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Now Playing on Home")
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                    Text("Horizontal: across the top. Vertical: a tall card at the side.")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                Spacer()
                PixelSegmentedButtons(
                    [PixelSegment(PlayerStyle.horizontal, "Horizontal"), PixelSegment(PlayerStyle.vertical, "Vertical")],
                    selection: Binding(
                        get: { PlayerStyle(saved: savedPlayerStyle) },
                        set: { savedPlayerStyle = $0.rawValue }
                    ),
                    fillWidth: false,
                    height: 34,
                    trackColor: palette.surfaceContainerLow
                )
            }
        }
    }

    // MARK: - PC Mode

    @ViewBuilder
    private var pcModeSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("PC MODE")
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)

            PixelSegmentedGroup {
                preferenceRow(
                    "Move Apps to Phone When PC Mode Closes",
                    subtitle: "Off: apps on the PC Mode desktop close with it and the phone screen is untouched. Applies from the next PC Mode start.",
                    icon: "desktop_windows",
                    position: .first,
                    isOn: Binding(
                        get: { env.pcMode.settings.moveAppsToPhoneOnClose },
                        set: { env.pcMode.settings.moveAppsToPhoneOnClose = $0 }
                    )
                )
                if env.trueMouse.isAvailable { TrueMouseRow(mouse: env.trueMouse) }
                PixelGroupRow(position: .last) {
                    HStack(spacing: 14) {
                        circularBadge("mouse", highlighted: true)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Right-Click")
                                .font(PixelTypography.titleMedium)
                                .foregroundStyle(palette.onSurface)
                            Text(pcModeRightClickSubtitle)
                                .font(PixelTypography.bodyMedium)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                        Spacer()
                        PixelSegmentedButtons(
                            PcModeRightClick.allCases.map { PixelSegment($0, $0.title) },
                            selection: Binding(
                                get: { env.pcMode.settings.rightClick },
                                set: { env.pcMode.settings.rightClick = $0 }
                            ),
                            fillWidth: false,
                            height: 34,
                            trackColor: palette.surfaceContainerLow
                        )
                    }
                }
                .settingsRow("Right-Click")
            }
        }
    }

    private var pcModeRightClickSubtitle: String {
        switch env.pcMode.settings.rightClick {
        case .contextMenu:
            return "Opens app context menus (Brave, Firefox). Shift-click for Back. Applies from the next PC Mode start."
        case .back:
            return "Right-click is Android Back, middle-click Home. Shift-click for context menus. Applies from the next PC Mode start."
        }
    }

    @ViewBuilder
    private func preferenceRow(_ title: String, subtitle: String, icon: String, position: PixelSegmentPosition, isOn: Binding<Bool>) -> some View {
        PixelGroupRow(position: position) {
            HStack(spacing: 14) {
                circularBadge(icon, highlighted: isOn.wrappedValue)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                    Text(subtitle)
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                Spacer()
                PixelSwitch(isOn: isOn)
            }
        }
        .settingsRow(title)
    }

    // MARK: - About Conduit

    private var connectionLine: String {
        guard env.tunnel.state == .active else { return "Not connected" }
        return env.tunnel.isWifiRoute ? "Encrypted \(env.tunnel.routeShortName)" : env.tunnel.routeShortName
    }

    @ViewBuilder
    private var aboutCard: some View {
        PixelCard(radius: 28, padding: 22, surfaceColor: palette.surfaceContainerHigh) {
            VStack(alignment: .leading, spacing: 18) {
                HStack(spacing: 14) {
                    ZStack {
                        Circle()
                            .fill(palette.primaryContainer)
                            .frame(width: 48, height: 48)
                        PixelIcon("smartphone", size: 24, isFilled: true)
                            .foregroundStyle(palette.onPrimaryContainer)
                    }

                    VStack(alignment: .leading, spacing: 2) {
                        Text("About Conduit")
                            .font(PixelTypography.titleLarge)
                            .foregroundStyle(palette.onSurface)
                        Text("100% local continuity suite · Zero accounts · Zero telemetry")
                            .font(PixelTypography.bodyMedium)
                            .foregroundStyle(palette.onSurfaceVariant)
                    }

                    Spacer()

                    HStack(spacing: 6) {
                        PixelIcon("lock", size: 15, isFilled: true)
                            .foregroundStyle(palette.primary)
                        Text("Local Only")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.onSurface)
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
                    .background(palette.surfaceContainerLow, in: Capsule())
                }

                LazyVGrid(columns: [GridItem(.adaptive(minimum: 200), spacing: 12)], spacing: 12) {
                    aboutCell(label: "APPLICATION", value: "Conduit v2")
                    aboutCell(label: "VERSION", value: appVersion)
                    aboutCell(label: "CONNECTION", value: connectionLine)
                    aboutCell(label: "CONNECTED PEER", value: env.tunnel.peerDescription ?? "Not connected")
                }

                if env.whatsNew.notes != nil {
                    PixelPillButton("What's New", icon: "auto_awesome", role: .tonal, height: 38) { showsWhatsNew = true }
                        .settingsRow("What's New")
                        .sheet(isPresented: $showsWhatsNew) {
                            WhatsNewSheet().environmentObject(env).modifier(SolidInGlass())
                        }
                }
            }
        }
    }

    @ViewBuilder
    private func aboutCell(label: String, value: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label)
                .font(PixelTypography.labelSmall)
                .foregroundStyle(palette.onSurfaceVariant)
            Text(value)
                .font(PixelTypography.titleMedium)
                .foregroundStyle(palette.onSurface)
                .lineLimit(1)
                .minimumScaleFactor(0.8)
                .help(value)
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(palette.surfaceContainerLow, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
    }

    @ViewBuilder
    private func circularBadge(_ icon: String, highlighted: Bool) -> some View {
        ZStack {
            Circle()
                .fill(palette.surfaceContainerLow)
                .frame(width: 40, height: 40)
            PixelIcon(icon, size: 19, isFilled: highlighted)
                .foregroundStyle(highlighted ? palette.primary : palette.onSurfaceVariant)
        }
    }
}
