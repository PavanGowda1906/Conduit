import ConduitHelpers
import SwiftUI

/// The Settings window: its groups on one page, a list of them at the side, and the search above.
struct SettingsView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette
    @AppStorage(DefaultsKey.homePlayerStyle.rawValue) private var savedPlayerStyle: String?
    /// The phone in use when the question was asked.
    @State private var unpairingInUse: String?
    @AppStorage(DefaultsKey.callAlerts.rawValue) private var showsCalls = true
    @AppStorage(DefaultsKey.saveIntoDownloads.rawValue) private var savesIntoDownloads = false
    @State private var searchQuery = ""
    @FocusState private var searchFocused: Bool
    @State private var showsWhatsNew = false
    @State private var open: Set<SettingsFold> = []
    @State private var explainsWireless = false
    /// The group at the top of the page.
    @State private var current = SettingsGroup.phone
    @State private var pageHeight = 0.0
    /// While the page scrolls to a group that was picked, those it passes are not marked.
    @State private var keepsCurrentUntil = Date.distantPast
    /// The row the search jumped to, marked for a moment.
    @State private var foundRow: String?
    /// The phone (not in use) the user is asked about.
    @State private var unpairing: PairedPhone?
    @StateObject private var phoneSetup = PhoneSetupController()

    private static let topID = "settings.top"
    private static let page = "settings.page"

    private static let localNetworkSettingsURL = URL(
        string: "x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork"
    )

    private var appVersion: String {
        Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0.1.0"
    }

    var body: some View {
        ScrollViewReader { proxy in
            VStack(spacing: 14) {
                headerBar { found($0, proxy) }
                HStack(alignment: .top, spacing: 24) {
                    sideList(proxy)
                    page(proxy)
                }
            }
            // Focus Search (⌘F): the search at the top.
            .onReceive(env.commands.requests) { request in
                guard request == .focusSearch(.settings), env.commands.takePendingFocusSearch(in: .settings) else { return }
                searchFocused = true
            }
            // The command search (⌘K) and "How to fix" jump to a part.
            .onReceive(env.commands.settingsRequests) { _ in
                if let part = env.commands.takePendingSettingsPart() { land(on: part, proxy) }
            }
            .onAppear {
                if let part = env.commands.takePendingSettingsPart() { land(on: part, proxy) }
                // A ⌘F asked for before this view existed (A2).
                if env.commands.takePendingFocusSearch(in: .settings) {
                    DispatchQueue.main.async { searchFocused = true }
                }
            }
        }
        .environment(\.settingsFound, foundRow)
        .padding(.horizontal, 28)
        .padding(.top, 20)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onAppear {
            // R-43: asked once per session (Refresh and the session start ask again).
            if env.tunnel.state == .active {
                env.notifications.refreshPermissionsIfStale()
            }
        }
    }

    // MARK: - Header and list

    private func headerBar(_ pick: @escaping (SettingsEntry) -> Void) -> some View {
        HStack {
            Text("Settings")
                .font(PixelTypography.headlineMedium)
                .foregroundStyle(palette.onSurface)
                .accessibilityAddTraits(.isHeader)
            Spacer()
            SettingsSearchField(query: $searchQuery, focused: $searchFocused, pick: pick)
        }
    }

    private func sideList(_ proxy: ScrollViewProxy) -> some View {
        VStack(spacing: 2) {
            ForEach(SettingsGroup.allCases, id: \.self) { group in
                SettingsGroupButton(group: group, isCurrent: current == group) { land(group, anchor: group, proxy) }
            }
        }
        .frame(width: 220)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Settings groups")
    }

    private func page(_ proxy: ScrollViewProxy) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 34) {
                if !searchQuery.trimmingCharacters(in: .whitespaces).isEmpty {
                    SettingsSearchResults(query: searchQuery) { found($0, proxy) }.id(Self.topID)
                }
                group(.phone) {
                    pairingSection.id(SettingsPart.phones)
                    phoneSetupSection.id(SettingsPart.phoneSetup)
                    phoneDetails
                }
                group(.alerts) { alertsSection.id(SettingsPart.preferences) }
                group(.files) { filesSection }
                group(.mirror) {
                    wirelessScrcpySection.id(SettingsPart.wirelessMirroring)
                    MirrorPreferencesSection(gameMode: env.gameMode, meter: env.streamMeter, link: env.linkQuality, mouse: env.trueMouse).id(SettingsPart.mirror)
                    pcModeSection.id(SettingsPart.pcMode)
                }
                group(.look) {
                    ThemeStudioCard().id(SettingsPart.look)
                    lookSection
                }
                group(.shortcuts) { shortcutsSection.id(SettingsPart.shortcuts) }
                group(.thisMac) {
                    startSection
                    remotePcSection.id(SettingsPart.controlPc)
                    ThisMacSection(showsPrograms: isOpen(.programs)).id(SettingsPart.tools)
                }
                group(.about) { aboutCard.id(SettingsPart.about) }
            }
            // Room for the scroll bar.
            .padding(.trailing, 14)
            .padding(.bottom, 28)
            .background {
                GeometryReader { box in
                    Color.clear.preference(key: SettingsGroupTops.self, value: .init(end: box.frame(in: .named(Self.page)).maxY))
                }
            }
        }
        .coordinateSpace(name: Self.page)
        .background {
            GeometryReader { box in
                Color.clear
                    .onAppear { pageHeight = box.size.height }
                    .onChange(of: box.size.height) { pageHeight = $0 }
            }
        }
        .onPreferenceChange(SettingsGroupTops.self) { now in
            guard Date() > keepsCurrentUntil else { return }
            current = .current(tops: now.tops, isAtEnd: pageHeight > 0 && now.end <= pageHeight + 1)
        }
        // The results stand at the top.
        .onChange(of: searchQuery) { if !$0.isEmpty { proxy.scrollTo(Self.topID, anchor: .top) } }
    }

    private func group(_ group: SettingsGroup, @ViewBuilder content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 18) {
            Text(group.title)
                .font(PixelTypography.titleLarge)
                .foregroundStyle(palette.onSurface)
                .accessibilityAddTraits(.isHeader)
            content()
        }
        .background {
            GeometryReader { box in
                Color.clear.preference(key: SettingsGroupTops.self, value: .init(tops: [group: box.frame(in: .named(Self.page)).minY]))
            }
        }
        .id(group)
    }

    /// What a card or a list of rows is about, above it.
    private func heading(_ text: String) -> some View {
        Text(text)
            .font(PixelTypography.labelLarge)
            .foregroundStyle(palette.onSurfaceVariant)
            .accessibilityAddTraits(.isHeader)
    }

    // MARK: - Landing on something

    private func found(_ entry: SettingsEntry, _ proxy: ScrollViewProxy) {
        searchQuery = ""
        land(entry.group, opening: entry.fold, anchor: entry.group, row: entry.id, proxy)
    }

    private func land(on part: SettingsPart, _ proxy: ScrollViewProxy) {
        land(part.group, opening: part.fold, anchor: part, proxy)
    }

    /// The one way to a place on the page. `row`: may not be there right now, then the group has to do.
    private func land(_ group: SettingsGroup, opening fold: SettingsFold? = nil, anchor: some Hashable, row: String? = nil,
                      _ proxy: ScrollViewProxy) {
        if let fold { open.insert(fold) }
        current = group
        keepsCurrentUntil = Date().addingTimeInterval(0.8)
        // After what was closed is open and the results are gone, so the target is measured where it will be.
        DispatchQueue.main.async {
            withAnimation(PixelMotion.reduceMotion ? nil : PixelMotion.defaultSpatial) {
                proxy.scrollTo(anchor, anchor: .top)
                if let row { proxy.scrollTo(row, anchor: .center) }
            }
            guard let row else { return }
            foundRow = row
            Task {
                try? await Task.sleep(for: .milliseconds(1600))
                if foundRow == row { foundRow = nil }
            }
        }
    }

    private func isOpen(_ fold: SettingsFold) -> Binding<Bool> {
        Binding(get: { open.contains(fold) }, set: { if $0 { open.insert(fold) } else { open.remove(fold) } })
    }

    // MARK: - Phone

    @ViewBuilder
    private var pairingSection: some View {
        let pairing = env.pairing
        VStack(alignment: .leading, spacing: 10) {
            PixelSegmentedGroup {
                PixelGroupRow(position: .first) {
                    HStack(spacing: 14) {
                        circularBadge("smartphone", highlighted: pairing.isPaired)
                        VStack(alignment: .leading, spacing: 3) {
                            Text(pairing.isPaired ? (pairing.pairedDeviceName ?? "Paired phone")
                                 : pairing.isMetadataLoaded ? "No phone paired" : "Reading this Mac's pairing…")
                                .font(PixelTypography.titleMedium)
                                .foregroundStyle(palette.onSurface)
                            Text(phoneLine)
                                .font(PixelTypography.bodyMedium)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                        Spacer()
                        if let phone = env.phones.phones.first(where: \.isInUse) { PhoneMoreMenu(phone: phone, showsUnpair: false) }
                    }
                }
                .settingsRow("Rename a phone")

                ForEach(pairing.otherPhones) { phone in
                    PixelGroupRow(position: .middle) { otherPhoneRow(phone) }
                }
                if !pairing.otherPhones.isEmpty {
                    Observing(env.phones) { phones in
                        preferenceRow("Switch by itself", subtitle: "To another paired phone nearby, when this one is gone",
                                      icon: "swap_vert", position: .middle,
                                      isOn: Binding(get: { phones.switchesAutomatically }, set: { phones.switchesAutomatically = $0 }))
                    }
                }

                PixelGroupRow(position: .middle) {
                    HStack(spacing: 14) {
                        circularBadge("sync_alt", highlighted: true)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Connection mode")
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
                .settingsRow("Connection mode")

                if env.lanDiscovery.localNetworkDenied || env.tunnel.localNetworkBlocked {
                    PixelGroupRow(position: .middle, baseColor: palette.errorContainer) {
                        HStack(spacing: 14) {
                            PixelIcon("warning", size: 20, isFilled: true)
                                .foregroundStyle(palette.onErrorContainer)
                                .frame(width: 40, height: 40)
                            VStack(alignment: .leading, spacing: 2) {
                                Text("macOS blocks the way to your phone")
                                    .font(PixelTypography.titleMedium)
                                    .foregroundStyle(palette.onErrorContainer)
                                Text("Allow Conduit under Privacy & Security › Local Network. Then it connects by itself.")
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

                preferenceRow(
                    "Pair by plugging in",
                    subtitle: env.autoConnect.lastAutoPairSummary
                        ?? "A phone that allows this Mac over USB is paired as soon as it is plugged in, without a QR code",
                    icon: "usb",
                    position: .middle,
                    isOn: Binding(
                        get: { env.autoConnect.autoPairOverUsb },
                        set: { env.autoConnect.setAutoPairOverUsb($0) }
                    )
                )

                PixelGroupRow(position: .last) {
                    HStack(spacing: 10) {
                        PixelPillButton(pairing.isPairing ? "Pairing…" : "Pair a phone",
                                        icon: "qr_code_2", role: pairing.isPaired ? .surface : .primary, height: 38) {
                            pairing.presentQrPairing()
                        }
                        PixelPillButton("Pair with a code", icon: "key", role: .surface, height: 38) {
                            pairing.requestPairViaCode()
                        }
                        .disabled(pairing.isPairing)
                        Spacer()
                        if pairing.isPaired {
                            // What still runs on the phone is ended first, which may take a few seconds.
                            PixelPillButton(pairing.isUnpairing ? "Unpairing…" : "Unpair…", icon: "link_off", role: .surface, height: 38) {
                                unpairingInUse = pairing.pairedPeerId
                            }
                            .disabled(pairing.isPairing || pairing.isSwitching || pairing.isUnpairing)
                        }
                    }
                }
                .settingsRow("Pair a phone")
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
            Text("This Mac forgets the phone and disconnects it. To use it again, pair it again. Other paired phones stay paired.")
        }
        .alert("Unpair \(unpairing.map { pairing.name(of: $0.peerId) } ?? "phone")?",
               isPresented: Binding(get: { unpairing != nil }, set: { if !$0 { unpairing = nil } }),
               presenting: unpairing) { phone in
            Button("Unpair", role: .destructive) { pairing.unpair(other: phone.peerId) }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("This Mac forgets that phone. The phone in use stays connected.")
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
            PixelPillButton("Unpair…", icon: "link_off", role: .surface, height: 34) { unpairing = phone }
                .disabled(pairing.isBusy)
            PixelPillButton(pairing.isSwitching ? "Switching…" : "Use this phone", icon: "swap_vert", role: .surface, height: 34) {
                Task { await pairing.switchPhone(to: phone.peerId) }
            }
            .disabled(pairing.isBusy)
        }
    }

    private func otherPhoneStatus(_ phone: PairedPhone) -> String {
        if SessionSecretStore.roster.owner(of: env.tunnel.cable) == .stored(phone.peerId) { return "Paired · on the cable" }
        if env.lanDiscovery.nearbyPhones.contains(phone.peerId) { return "Paired · nearby" }
        guard let seen = phone.lastSeen else { return "Paired" }
        return "Paired · last seen \(PhoneSwitching.ago(-seen.timeIntervalSinceNow))"
    }

    private var phoneLine: String {
        let pairing = env.pairing
        guard pairing.isPaired else {
            if pairing.isWaitingForKeychain { return "macOS is asking for your password: choose Always Allow" }
            return pairing.isPairing ? "Pairing…" : "Plug it in with a USB cable, or pair it over Wi-Fi with a QR code"
        }
        if pairing.isUnpairing { return "Unpairing…" }
        guard env.tunnel.state == .active else { return "Paired, not connected" }
        return env.tunnel.isWifiRoute ? "Connected over \(env.tunnel.routeShortName)" : "Connected by cable"
    }

    /// For somebody who looks for a fault.
    @ViewBuilder
    private var phoneDetails: some View {
        PixelSegmentedGroup {
            PixelGroupRow(position: open.contains(.details) ? .first : .single) {
                OpensBelow(title: "Details", detail: "Network options, ids and addresses", isOpen: isOpen(.details)) {
                    VStack(alignment: .leading, spacing: 8) {
                        if let peerId = env.pairing.pairedPeerId {
                            detail("Phone's id", AdbDeviceList.truncatedPeerId(peerId)).help(peerId)
                            detail("Last address in the network", env.pairing.lastLanHost ?? "None yet")
                        }
                        Observing(env.tunnel.latency) { _ in
                            detail("Connection", env.tunnel.routeBadge ?? "None")
                        }
                        if let serial = env.wirelessScrcpy.bridgeSerial { detail("adb over Wi-Fi", serial) }
                        if let peer = env.tunnel.peerDescription { detail("Phone and app", peer) }
                    }
                }
            }
            .settingsRow("Details")
            if open.contains(.details) {
                preferenceRow(
                    "Find the phone behind a router",
                    subtitle: behindRouterSubtitle,
                    icon: "router",
                    position: .middle,
                    isOn: Binding(
                        get: { env.lanDiscovery.findPhoneBehindRouter },
                        set: { env.lanDiscovery.setFindPhoneBehindRouter($0) }
                    )
                )
                preferenceRow(
                    "Use the network cable",
                    subtitle: networkCableSubtitle,
                    icon: "lan",
                    position: .last,
                    isOn: Binding(
                        get: { env.lanDiscovery.useNetworkCable },
                        set: { env.lanDiscovery.setUseNetworkCable($0) }
                    )
                )
            }
        }
    }

    private func detail(_ label: String, _ value: String) -> some View {
        HStack {
            Text(label)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurfaceVariant)
            Spacer(minLength: 12)
            Text(value)
                .font(PixelTypography.numeric(13, weight: .medium))
                .foregroundStyle(palette.onSurface)
                .lineLimit(1)
                .truncationMode(.middle)
                .textSelection(.enabled)
        }
        .accessibilityElement(children: .combine)
    }

    // MARK: - Phone setup

    /// The one list of what the phone allows: read over adb and granted there with one click, and what the phone says itself.
    @ViewBuilder
    private var phoneSetupSection: some View {
        let s = phoneSetup
        let store = env.notifications
        let list = PhonePermission.list(adb: s.granted, said: store.permissions.map {
            .init(readsAlerts: $0.notificationListenerGranted, alertsArrive: $0.notificationListenerBound,
                  showsNotifications: $0.postNotificationsGranted, allFiles: $0.allFilesAccess)
        }, sdk: env.tunnel.phoneSdk)
        let missing = list.count { !$0.isAllowed }
        let canSetUp = PhonePermission.canSetUp(list, reachable: s.reachable, missingOverAdb: s.missing.count)
        let isBusy = s.busy || store.isRefreshingPermissions
        VStack(alignment: .leading, spacing: 10) {
            heading("Set up your phone")

            PixelSegmentedGroup {
                PixelGroupRow(position: .first) {
                    HStack(spacing: 14) {
                        circularBadge("verified_user", highlighted: !list.isEmpty && missing == 0)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Phone permissions")
                                .font(PixelTypography.titleMedium)
                                .foregroundStyle(palette.onSurface)
                            Text(PhonePermission.summary(list, reachable: s.reachable, canSetUp: canSetUp))
                                .font(PixelTypography.bodyMedium)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                        Spacer()
                        statusChip(isBusy ? "Checking…" : list.isEmpty ? "Not connected" : missing == 0 ? "All set" : "\(missing) to do",
                                   positive: !list.isEmpty && missing == 0, isError: false)
                    }
                }
                .settingsRow("Phone permissions")
                .id(SettingsPart.permissions)
                ForEach(list) { permission in
                    if !permission.isAllowed || open.contains(.allowed) { permissionRow(permission).settingsRow(permission.grant.rawValue) }
                }
                // None of these is one of the permissions above: "Set up everything" leaves them alone.
                if env.pairing.pairedPeerId != nil {
                    let on = env.isScreenBroken
                    preferenceRow(BrokenScreen.title, subtitle: on ? BrokenScreen.whenOn(staysAllowed: s.staysAllowed) : BrokenScreen.whenOff,
                                  icon: "mobile_off", position: .middle, isOn: Binding(get: { on }, set: { env.setScreenBroken($0) }))
                }
                if let on = s.staysAllowed {
                    preferenceRow(StaysAllowed.title, subtitle: on ? StaysAllowed.whenOn : StaysAllowed.whenOff, icon: "schedule",
                                  position: .middle, isOn: Binding(get: { on }, set: { s.setStaysAllowed($0) }))
                        .disabled(s.busy)
                }
                if let on = s.handsOverCalls {
                    preferenceRow(CallHandover.title, subtitle: on ? CallHandover.whenOn : CallHandover.whenOff, icon: "dialpad",
                                  position: .middle, isOn: Binding(get: { on }, set: { s.setHandsOverCalls($0) }))
                        .disabled(s.busy)
                }
                PixelGroupRow(position: .last) {
                    HStack(spacing: 10) {
                        if canSetUp {
                            PixelPillButton("Set up everything", icon: "auto_awesome", role: .primary, height: 38) {
                                s.setUpEverything()
                            }
                            .disabled(s.busy)
                            .help("Allows what is missing and checks each one: notifications, files, running in the background, finding the phone over Bluetooth, waking its screen, Wireless debugging, the camera, and seeing and controlling the phone from this Mac.")
                        }
                        PixelPillButton("Check again", icon: "refresh", role: .surface, height: 38) {
                            s.refresh()
                            store.refreshPermissions()
                        }
                        .disabled(isBusy || env.tunnel.state != .active && !env.adbReachable)
                        Spacer()
                        if list.contains(where: \.isAllowed) {
                            PixelPillButton(open.contains(.allowed) ? "Hide allowed" : "Show all", role: .surface, height: 38) {
                                withAnimation(PixelMotion.defaultSpatial) { isOpen(.allowed).wrappedValue.toggle() }
                            }
                        }
                    }
                }
            }
            if let m = s.message { note(m) }
            if let error = store.permissionsError {
                // R-41: the last good answer stays above; say why it may be out of date.
                note(store.permissions == nil ? "The phone didn't say what it allows: \(error)" : "This may be out of date: \(error)", isError: true)
            }
        }
        .onAppear { phoneSetup.refresh() }
        .onChange(of: AdbTarget.shared.streamingSerial) { _ in phoneSetup.refresh() }
    }

    private func permissionRow(_ permission: PhonePermission) -> some View {
        PixelGroupRow(position: .middle) {
            HStack(spacing: 14) {
                PixelIcon(permission.isAllowed ? "check_circle" : "warning", size: 19, isFilled: true)
                    .foregroundStyle(permission.isAllowed ? palette.primary : palette.error)
                    .frame(width: 40)
                VStack(alignment: .leading, spacing: 2) {
                    Text(permission.grant.rawValue)
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(palette.onSurface)
                    Text(permission.detail)
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                Spacer()
                // Those that the phone app reports itself: only it turns the row green.
                if !permission.isAllowed, [.notificationAccess, .postNotifications, .allFilesAccess].contains(permission.grant) {
                    PermissionFixButton(title: permission.grant.rawValue, grant: permission.grant)
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("\(permission.grant.rawValue), \(permission.isAllowed ? "allowed" : "missing")")
    }

    private func note(_ text: String, isError: Bool = false) -> some View {
        Text(text)
            .font(PixelTypography.labelMedium)
            .foregroundStyle(isError ? palette.error : palette.onSurfaceVariant)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, 4)
    }

    // MARK: - Remote PC

    /// The phone as this Mac's touchpad and keyboard. Off until the user allows the phone in use.
    @ViewBuilder
    private var remotePcSection: some View {
        let r = env.remotePc
        let on = r.isAllowed
        VStack(alignment: .leading, spacing: 10) {
            heading("The phone as this Mac's touchpad")

            PixelSegmentedGroup {
                preferenceRow(
                    "Let this phone control this Mac",
                    subtitle: "Touchpad, keyboard, media keys and a view of this screen, under Control the computer in the phone's Conduit app",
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

    // MARK: - Screen over Wi-Fi

    @ViewBuilder
    private var wirelessScrcpySection: some View {
        let w = env.wirelessScrcpy
        let status = w.status
        VStack(alignment: .leading, spacing: 10) {
            heading("Without the cable")

            PixelSegmentedGroup {
                PixelGroupRow(position: .first) {
                    HStack(spacing: 14) {
                        circularBadge("wifi_tethering", highlighted: w.isReady)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Screen over Wi-Fi")
                                .font(PixelTypography.titleMedium)
                                .foregroundStyle(palette.onSurface)
                            Text(status.detail)
                                .font(PixelTypography.bodyMedium)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                        Spacer()
                        // The switch says that already.
                        if status.label != "Off" { statusChip(status.label, positive: w.statusIsPositive, isError: w.lastError != nil) }
                        PixelSwitch("Screen over Wi-Fi", isOn: Binding(
                            get: { w.isEnabled },
                            set: { w.setEnabled($0) }
                        ))
                        .disabled(!status.canToggle)
                        .help(w.isEnabled ? WirelessScrcpyStatus.disarmHelp : "")
                    }
                }
                .settingsRow("Screen over Wi-Fi")

                if status.needsTurnOn || status.canClosePort {
                    PixelGroupRow(position: .middle) {
                        HStack(spacing: 10) {
                            if status.needsTurnOn {
                                PixelPillButton("Turn on", icon: status.armsOverWifi ? "wifi" : "usb", role: .primary, height: 38) { w.arm() }
                                    .help("Opens the phone's adb port 5555, which Shizuku uses too, for Conduit's encrypted connection. By cable when it is plugged in, otherwise through the phone's Wireless debugging (Android 11 or later).")
                            } else {
                                PixelPillButton(status.menuTitle, icon: "link_off", role: .surface, height: 38) { w.disarm() }
                            }
                            Spacer()
                        }
                    }
                }

                PixelGroupRow(position: .last) {
                    HStack(spacing: 14) {
                        circularBadge("timer", highlighted: w.idleAutoDisarm != .off)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Turn off when unused")
                                .font(PixelTypography.titleMedium)
                                .foregroundStyle(palette.onSurface)
                            Text("After this long without a window of the phone. Plugging the phone in turns it on again")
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
                .settingsRow("Turn off when unused")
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
            VStack(alignment: .leading, spacing: 2) {
                Text("Everything is encrypted. The phone stays ready for it until it restarts, on every network it joins.")
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
                OpensBelow(title: "What that means", isOpen: $explainsWireless) {
                    Text("Everything goes through Conduit's encrypted connection. Once this was on, the phone's adb port 5555, which Shizuku uses too, stays open on every network the phone joins until it restarts. Other devices can only ask the phone to allow them for USB debugging. After a restart Conduit turns it on again by itself while Wireless debugging is on in the phone's Developer options. Otherwise plug the phone in for a few seconds.")
                        .font(PixelTypography.labelMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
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
        case .auto: return "By cable when it is plugged in, otherwise over Wi-Fi"
        case .usbOnly: return "Never over Wi-Fi"
        case .wifiOnly: return "Never over the cable, even when it is plugged in"
        }
    }

    private var transportModePicker: some View {
        PixelSegmentedButtons(
            [
                PixelSegment(TransportMode.auto, "Auto"),
                PixelSegment(TransportMode.usbOnly, "Cable only"),
                PixelSegment(TransportMode.wifiOnly, "Wi-Fi only"),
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

    @ViewBuilder
    private func statusChip(_ label: String, positive: Bool, isError: Bool) -> some View {
        Text(label)
            .font(PixelTypography.labelSmall)
            .pixelNumericTransition(value: label)
            .foregroundStyle(positive ? palette.strong.text : (isError ? palette.onErrorContainer : palette.onSurfaceVariant))
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .background(positive ? palette.strong.color : (isError ? palette.errorContainer : palette.surfaceContainerLow), in: Capsule())
    }

    // MARK: - Alerts, clipboard and files, look, start

    private var alertsSection: some View {
        PixelSegmentedGroup {
            preferenceRow(
                "Floating alerts",
                subtitle: "Each new alert from the phone shows in a corner of the screen. What you are typing goes on",
                icon: "flip_to_front",
                position: .first,
                isOn: Binding(
                    get: { env.notifications.floatingAlertsEnabled },
                    set: { env.notifications.floatingAlertsEnabled = $0 }
                )
            )
            preferenceRow("Call alerts", subtitle: callsLine, icon: "call", position: .middle, isOn: $showsCalls)
                // A panel that is up goes at once.
                .onChange(of: showsCalls) { _ in env.telemetry.onChange?() }
            CallSoundSettingsRow(here: env.callSound) { env.cameraRecording.openFolder() }
            CallDevicesSettingsRow(here: env.callSound)
            preferenceRow(
                "Hide sensitive apps",
                subtitle: "Alerts of banks, wallets, authenticators and password managers show without their text",
                icon: "visibility_off",
                position: .last,
                isOn: Binding(
                    get: { env.notifications.hideSensitiveApps },
                    set: { env.notifications.hideSensitiveApps = $0 }
                )
            )
        }
    }

    /// What it does, or what on the phone is in its way.
    private var callsLine: String {
        guard let call = env.telemetry.call, showsCalls else {
            return Self.callsDo
        }
        if !call.supported { return "This phone doesn't report its calls" }
        if !call.permissionGranted { return "The phone doesn't let Conduit see calls yet. On the phone, open Conduit › Setup" }
        if !call.enabled { return "Calls are switched off in Conduit on the phone" }
        return Self.callsDo
    }

    private static let callsDo = "A panel from the first ring to the end: who is calling when the phone tells, Answer, Mute and End"

    private var filesSection: some View {
        PixelSegmentedGroup {
            preferenceRow(
                "Shared clipboard",
                subtitle: "What you copy on the phone or on this Mac can be pasted on the other",
                icon: "content_paste",
                position: .first,
                isOn: Binding(
                    get: { env.clipboard.autoSyncEnabled },
                    set: { env.clipboard.autoSyncEnabled = $0 }
                )
            )
            preferenceRow(
                "Photos and screenshots",
                subtitle: "New ones of the phone appear here as a preview",
                icon: "screenshot",
                position: .middle,
                isOn: Binding(
                    get: { env.screenshotHandoff.enabled },
                    set: { env.screenshotHandoff.setEnabled($0) }
                )
            )
            preferenceRow(
                "Copy photos and screenshots by itself",
                subtitle: "Each one is in this Mac's clipboard at once, in full size",
                icon: "content_copy",
                position: .middle,
                isOn: Binding(
                    get: { env.screenshotHandoff.autoCopyEnabled },
                    set: { env.screenshotHandoff.autoCopyEnabled = $0 }
                )
            )
            preferenceRow(
                "Save new photos and screenshots by itself",
                subtitle: "Each one taken while the phone is connected also goes into Pictures › Conduit",
                icon: "photo",
                position: .middle,
                isOn: Binding(
                    get: { env.screenshotHandoff.savesNew },
                    set: { env.screenshotHandoff.savesNew = $0 }
                )
            )
            preferenceRow(
                "Save straight into Downloads",
                subtitle: savesIntoDownloads
                    ? "Files from the phone go into Downloads itself. Island apps that watch it show their names"
                    : "Files from the phone go into the folder Conduit in Downloads",
                icon: "download",
                position: .last,
                isOn: $savesIntoDownloads
            )
        }
    }

    private var lookSection: some View {
        PixelSegmentedGroup {
            playerStyleRow.settingsRow("Now playing on Home")
            preferenceRow(
                "Phone's music on this Mac",
                subtitle: "Control Center, the play key and island apps show and control the phone's song. Other apps on this Mac can see its title",
                icon: "laptop_mac",
                position: .middle,
                isOn: Binding(
                    get: { env.macNowPlaying.isOn },
                    set: { env.macNowPlaying.isOn = $0 }
                )
            )
            InterfaceFontRow(position: .last)
        }
    }

    private var startSection: some View {
        PixelSegmentedGroup {
            preferenceRow(
                "Open at login",
                subtitle: env.autoConnect.launchAtLoginNeedsApproval
                    ? "Allow Conduit in System Settings › General › Login Items"
                    : "Conduit starts in the menu bar and connects to your phone by itself",
                icon: "power_settings_new",
                position: .single,
                isOn: Binding(
                    get: { env.autoConnect.launchAtLogin },
                    set: { env.autoConnect.setLaunchAtLogin($0) }
                )
            )
        }
    }

    private var shortcutsSection: some View {
        PixelGroupRow(position: .single) {
            OpensBelow(title: open.contains(.shortcuts) ? "All shortcuts" : "Show all shortcuts", detail: "See and change every one", isOpen: isOpen(.shortcuts)) {
                KeyboardShortcutsSection()
            }
        }
        .settingsRow("Keyboard shortcuts")
    }

    private var playerStyleRow: some View {
        PixelGroupRow(position: .first) {
            HStack(spacing: 14) {
                circularBadge("music_note", highlighted: true)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Now playing on Home")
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
            heading("PC Mode")

            PixelSegmentedGroup {
                preferenceRow(
                    "Keep apps open on the phone when PC Mode ends",
                    subtitle: "Off: they close with PC Mode, and the phone's own screen stays as it is. Works from the next time you open PC Mode",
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
                            Text("Right-click in PC Mode")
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
                .settingsRow("Right-click in PC Mode")
            }
        }
    }

    private var pcModeRightClickSubtitle: String {
        switch env.pcMode.settings.rightClick {
        case .contextMenu:
            return "Opens the menus of apps that have them. Shift-click for Back. Works from the next time you open PC Mode"
        case .back:
            return "Goes back, and a middle-click goes home. Shift-click for menus. Works from the next time you open PC Mode"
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
                PixelSwitch(title, isOn: isOn)
            }
        }
        .settingsRow(title)
    }

    // MARK: - About Conduit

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
                        Text("Version \(appVersion). Only between your phone and this Mac: no account, no server, nothing measured")
                            .font(PixelTypography.bodyMedium)
                            .foregroundStyle(palette.onSurfaceVariant)
                    }
                }

                if env.whatsNew.notes != nil {
                    PixelPillButton("What's new", icon: "auto_awesome", role: .surface, height: 38) { showsWhatsNew = true }
                        .settingsRow("What's new")
                        .sheet(isPresented: $showsWhatsNew) {
                            WhatsNewSheet().environmentObject(env).modifier(SolidInGlass())
                        }
                }
            }
        }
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

private struct SettingsGroupTops: PreferenceKey {
    struct Value: Equatable {
        var tops: [SettingsGroup: Double] = [:]
        /// Where the page ends.
        var end = Double.infinity
    }

    static let defaultValue = Value()
    static func reduce(value: inout Value, nextValue: () -> Value) {
        let next = nextValue()
        value.tops.merge(next.tops) { $1 }
        value.end = min(value.end, next.end)
    }
}

private struct SettingsGroupButton: View {
    @Environment(\.pixelPalette) private var palette
    @State private var hovering = false
    let group: SettingsGroup
    let isCurrent: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                PixelIcon(group.icon, size: 18, isFilled: isCurrent)
                Text(group.title)
                    .font(PixelTypography.labelLarge)
                    .lineLimit(1)
                Spacer(minLength: 0)
            }
            .foregroundStyle(isCurrent ? palette.onSecondaryContainer : palette.onSurface)
            .padding(.horizontal, 14)
            .frame(height: 38)
            .background(isCurrent ? palette.secondaryContainer : palette.onSurface.opacity(hovering ? 0.06 : 0), in: Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(PixelPlainButtonStyle(focusShape: .capsule))
        .onHover { hovering = $0 }
        .accessibilityAddTraits(isCurrent ? .isSelected : [])
    }
}

/// What the phone in use lets this Mac do with its calls, or why not. Both start only with a click during the call.
private struct CallSoundSettingsRow: View {
    @ObservedObject var here: CallSoundController
    @AppStorage(DefaultsKey.callSound.rawValue) private var isOn = true
    @AppStorage(DefaultsKey.callAlerts.rawValue) private var showsCalls = true
    let openFolder: () -> Void
    @Environment(\.pixelPalette) private var palette

    var body: some View {
        let ability = here.ability
        let isThere = isOn && showsCalls && ability.map { $0.canRecord || $0.canTalk } ?? false
        PixelGroupRow(position: .middle) {
            HStack(spacing: 14) {
                ZStack {
                    Circle().fill(palette.surfaceContainerLow).frame(width: 40, height: 40)
                    PixelIcon("mic", size: 19, isFilled: isThere).foregroundStyle(isThere ? palette.primary : palette.onSurfaceVariant)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text("Record calls, talk through this Mac")
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                    Text(!isOn ? CallSoundAbility.off : !showsCalls ? CallSoundAbility.noAlerts : ability?.line ?? CallSoundAbility.unknown)
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                Spacer()
                PixelPillButton("Recordings", icon: "folder_open", role: .surface, height: 38, action: openFolder)
                    .help("Open \(here.folderName)")
                PixelSwitch("Record calls, talk through this Mac", isOn: $isOn)
            }
        }
        .settingsRow("Record calls, talk through this Mac")
        .onChange(of: isOn) { _ in here.switched() }
        .onAppear { here.check(again: true) }
        .onChange(of: AdbTarget.shared.streamingSerial) { _ in here.check(again: true) }
    }
}

/// For calls through this Mac only. Everything else keeps the sound macOS has.
private struct CallDevicesSettingsRow: View {
    @ObservedObject var here: CallSoundController
    @AppStorage(DefaultsKey.callSound.rawValue) private var isOn = true
    @AppStorage(DefaultsKey.callAlerts.rawValue) private var showsCalls = true
    @Environment(\.pixelPalette) private var palette

    var body: some View {
        // A phone that lets no computer talk needs no microphone.
        if isOn, showsCalls, here.ability?.canTalk ?? true {
            PixelGroupRow(position: .middle) {
                VStack(alignment: .leading, spacing: 12) {
                    HStack(spacing: 14) {
                        ZStack {
                            Circle().fill(palette.surfaceContainerLow).frame(width: 40, height: 40)
                            PixelIcon("headphones", size: 19).foregroundStyle(palette.onSurfaceVariant)
                        }
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Sound of calls on this Mac")
                                .font(PixelTypography.titleMedium)
                                .foregroundStyle(palette.onSurface)
                            Text("What you talk and listen with. You can also change it during the call")
                                .font(PixelTypography.bodyMedium)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                        Spacer()
                    }
                    CallDeviceMenus(devices: here.devices)
                        .padding(.leading, 54)
                }
            }
            .settingsRow("Sound of calls on this Mac")
        }
    }
}
