import AppKit
import ConduitHelpers
import ConduitScrcpy
import SwiftUI
import UniformTypeIdentifiers

/// PixelOS Apps catalog: search pill with Install APK beside it, filter chips (All / User Apps /
/// System Apps / Running), order menu, Refresh pill, cached 96×96 icon grid, Open in Window, Open on
/// Phone, a More menu (landscape window, PC Mode, pin, App Info, Details…, Uninstall…), and active
/// Stop pill.
struct AppsView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette

    enum Filter: String, CaseIterable, Identifiable {
        case all = "All"
        case user = "User Apps"
        case system = "System Apps"
        case running = "Running"

        var id: String { rawValue }
    }

    enum OpenWay {
        case window, landscape, phone, pcMode
    }

    static let pinsAreFull = "You can pin up to \(PackageList.maxPinned) apps."

    @State private var searchText = ""
    /// `searchText` once typing pauses (Task 12); the list filters on this.
    @State private var appliedQuery = ""
    @State private var debounceTask: Task<Void, Never>?
    /// The filtered list, recomputed only when the catalog, filter, query or open windows change.
    @State private var filterCache = Memoized<AppFilterKey, [AppInfo]>()
    @State private var filter: Filter = .all
    @State private var actionError: String?
    /// Progress or result of App Info / Uninstall / Install (no app content, just names).
    @State private var actionNotice: String?
    @State private var pendingUninstall: AppInfo?
    @State private var details: AppDetailsTarget?
    /// Runs once the Details sheet is gone (a question cannot open over a closing sheet).
    @State private var afterDetails: (() -> Void)?
    @State private var busyPackages: Set<String> = []
    @State private var installingName: String?
    @FocusState private var searchFocused: Bool
    @ObservedObject private var shortcuts = ShortcutStore.shared

    private var runningCount: Int {
        env.appCatalog.apps.filter { env.appWindows.isOpen($0.package) }.count
    }

    private struct AppFilterKey: Equatable {
        let catalogVersion: UInt64
        let libraryVersion: UInt64
        let filter: Filter
        let query: String
        /// Only for the Running filter; empty otherwise.
        let running: Set<String>
    }

    private var filteredApps: [AppInfo] {
        let catalog = env.appCatalog
        let running = filter == .running ? Set(catalog.apps.map(\.package).filter(env.appWindows.isOpen)) : []
        let library = env.appLibrary
        let key = AppFilterKey(catalogVersion: catalog.appsVersion, libraryVersion: library.version, filter: filter,
                               query: appliedQuery, running: running)
        return filterCache.value(for: key) {
            var list = catalog.apps
            switch filter {
            case .all:
                break
            case .user:
                list = list.filter { !$0.isSystem }
            case .system:
                list = list.filter { $0.isSystem }
            case .running:
                list = list.filter { running.contains($0.package) }
            }
            let terms = SearchDebounce.terms(appliedQuery)
            if !terms.isEmpty {
                list = list.filter { SearchDebounce.matches(terms: terms, fields: [$0.label, $0.package]) }
            }
            return AppListOrder.sorted(list, by: library.sort, recents: library.recents,
                                       totals: library.sort == .size ? library.sizes.mapValues(\.total) : [:],
                                       pinned: library.pinned) {
                AppSortKey(package: $0.package, label: $0.label, lastUpdateMs: $0.lastUpdateMs)
            }
        }
    }

    /// Applies the typed query after a short pause; kept in `WorkspaceCommands` across window close.
    private func searchTextChanged(_ text: String) {
        env.commands.appSearchText = text
        debounceTask?.cancel()
        let delay = SearchDebounce.delay(for: text)
        guard delay > .zero else {
            appliedQuery = text
            return
        }
        debounceTask = Task { @MainActor in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled else { return }
            appliedQuery = text
        }
    }

    private func focusSearchSoon() {
        DispatchQueue.main.async { searchFocused = true }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            headerBar
            searchAndFilterRow

            if let error = actionError ?? env.appWindows.lastError ?? env.appCatalog.lastError {
                errorBanner(error)
            } else if let actionNotice {
                noticeBanner(actionNotice)
            }

            content
        }
        .padding(.horizontal, 28)
        .padding(.top, 20)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onReceive(env.commands.requests) { request in
            if request == .focusSearch(.workspace), env.commands.takePendingFocusSearch(in: .workspace) { searchFocused = true }
        }
        .onChange(of: searchText) { searchTextChanged($0) }
        .confirmationDialog(
            pendingUninstall.map { "Uninstall \($0.label)?" } ?? "",
            isPresented: Binding(get: { pendingUninstall != nil }, set: { if !$0 { pendingUninstall = nil } }),
            titleVisibility: .visible,
            presenting: pendingUninstall
        ) { app in
            Button("Uninstall", role: .destructive) { uninstall(app) }
            Button("Cancel", role: .cancel) { pendingUninstall = nil }
        } message: { app in
            Text("This removes \(app.label) (\(app.package)) and its data from the phone. This can't be undone.")
        }
        .sheet(item: $details, onDismiss: {
            afterDetails?()
            afterDetails = nil
        }) { target in
            AppDetailsSheet(target: target,
                            open: { way in afterDetails = { open(target.app, way) } },
                            openAppInfo: { afterDetails = { openAppInfo(target.app) } },
                            uninstall: { afterDetails = { pendingUninstall = target.app } })
                .environmentObject(env)
                .modifier(SolidInGlass())
        }
        // A question or a sheet about the phone that was left must not reach the new one.
        .onChange(of: env.pairing.pairedPeerId) { _ in
            pendingUninstall = nil
            afterDetails = nil
            details = nil
        }
        .onChange(of: env.appCatalog.appsVersion) { _ in measureIfNeeded() }
        .onAppear {
            // A2: the search survives the Workspace closing; a ⌘F that opened it focuses the field.
            if searchText.isEmpty, !env.commands.appSearchText.isEmpty {
                searchText = env.commands.appSearchText
                appliedQuery = searchText
            }
            if env.commands.takePendingFocusSearch(in: .workspace) { focusSearchSoon() }
            if (env.appCatalog.apps.isEmpty || !env.appCatalog.includesSystemApps), env.tunnel.state == .active,
               !env.appCatalog.isLoading {
                env.appCatalog.refresh(device: env.tunnel.deviceModel)
            }
            measureIfNeeded()
        }
    }

    /// Sizes are read only for what shows them: this order, and Details.
    private func measureIfNeeded() {
        guard env.appLibrary.sort == .size, !env.appCatalog.apps.isEmpty else { return }
        env.appLibrary.measure(list: env.appCatalog.appsVersion)
    }

    // MARK: - Header & Controls

    @ViewBuilder
    private var headerBar: some View {
        HStack(alignment: .center, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Apps")
                    .font(PixelTypography.headlineMedium)
                    .foregroundStyle(palette.onSurface)

                HStack(spacing: 6) {
                    Text("\(env.appCatalog.apps.count) installed")
                        .font(PixelTypography.numeric(13, weight: .medium))
                        .foregroundStyle(palette.onSurfaceVariant)
                        .pixelNumericTransition(value: env.appCatalog.apps.count)
                    Text("·")
                        .foregroundStyle(palette.outline)
                    Text("\(runningCount) running")
                        .font(PixelTypography.numeric(13, weight: .medium))
                        .foregroundStyle(runningCount > 0 ? palette.primary : palette.onSurfaceVariant)
                        .pixelNumericTransition(value: runningCount)
                    if let sizesLine {
                        Text("· \(sizesLine)")
                            .font(PixelTypography.numeric(13, weight: .medium))
                            .foregroundStyle(palette.onSurfaceVariant)
                    }
                }
            }

            Spacer()

            if env.appCatalog.isLoading {
                ProgressView().controlSize(.small)
            }

            sortMenu

            PixelPillButton("Refresh", icon: "refresh", role: .tonal, height: 38) {
                actionError = nil
                env.appCatalog.refresh(device: env.tunnel.deviceModel)
            }
            .disabled(env.tunnel.state != .active || env.appCatalog.isLoading)
        }
    }

    private var sizesLine: String? {
        guard env.appLibrary.sort == .size else { return nil }
        switch env.appLibrary.sizesState {
        case .loading: return "measuring sizes…"
        case .failed: return "sizes unavailable"
        case .notLoaded, .loaded: return nil
        }
    }

    @ViewBuilder
    private var sortMenu: some View {
        let current = env.appLibrary.sort
        Menu {
            ForEach(AppSort.allCases, id: \.self) { sort in
                Button {
                    env.appLibrary.setSort(sort)
                    measureIfNeeded()
                } label: {
                    if sort == current {
                        Label(sort.title, systemImage: "checkmark")
                    } else {
                        Text(sort.title)
                    }
                }
                .help(sort.explanation)
            }
        } label: {
            HStack(spacing: 5) {
                PixelIcon("swap_vert", size: 17)
                Text(current.title)
                    .font(PixelTypography.labelMedium)
            }
            .foregroundStyle(palette.onSurface)
            .padding(.horizontal, 12)
            .frame(height: 38)
            .pixelSurface(palette.surfaceContainer, in: Capsule(), isControl: true)
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .fixedSize()
        .help("Order: \(current.explanation)")
        .accessibilityLabel("Order: \(current.title)")
    }

    @ViewBuilder
    private var searchAndFilterRow: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 10) {
                searchField
                    .frame(maxWidth: .infinity)

                PixelPillButton(installingName == nil ? "Install APK" : "Installing…", icon: "upload_file",
                                role: .primary, height: 44) {
                    chooseApkAndInstall()
                }
                .disabled(installingName != nil)
                .help("Install or update an .apk on the phone (needs USB or Wireless scrcpy)")
            }

            PixelGlideScope("apps.filter") {
                HStack(spacing: 8) {
                    ForEach(Filter.allCases) { f in
                        let badge = chipCount(for: f)
                        PixelFilterChip(f.rawValue, badge: badge, isSelected: filter == f) {
                            filter = f
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private var searchField: some View {
            HStack(spacing: 10) {
                PixelIcon("search", size: 19)
                    .foregroundStyle(palette.onSurfaceVariant)

                TextField("Search installed apps or packages…", text: $searchText)
                    .textFieldStyle(.plain)
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurface)
                    .focused($searchFocused)

                if !searchText.isEmpty {
                    Button { searchText = "" } label: {
                        PixelIcon("close", size: 16)
                            .foregroundStyle(palette.onSurfaceVariant)
                    }
                    .buttonStyle(PixelPlainButtonStyle(focusShape: .circle))
                }

                if let keys = shortcuts.combo(for: .focusSearch) {
                    Text(keys.displayString)
                        .font(PixelTypography.numeric(11, weight: .semibold))
                        .foregroundStyle(palette.onSurfaceVariant)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 4)
                        .background(palette.surfaceContainerHigh, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                }
            }
            .padding(.horizontal, 16)
            .frame(height: 44)
            .pixelSurface(palette.surfaceContainerLow, in: Capsule())
    }

    private func chipCount(for f: Filter) -> String? {
        guard !env.appCatalog.apps.isEmpty else { return nil }
        switch f {
        case .all: return "\(env.appCatalog.apps.count)"
        case .user: return "\(env.appCatalog.apps.filter { !$0.isSystem }.count)"
        case .system:
            let count = env.appCatalog.apps.filter { $0.isSystem }.count
            return "\(count)"
        case .running: return "\(runningCount)"
        }
    }

    @ViewBuilder
    private func noticeBanner(_ message: String) -> some View {
        HStack(spacing: 10) {
            if installingName != nil || !busyPackages.isEmpty {
                ProgressView().controlSize(.small)
            } else {
                PixelIcon("info", size: 18)
                    .foregroundStyle(palette.primary)
            }
            Text(message)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onSurface)
            Spacer()
            PixelPillButton("Dismiss", role: .surface, height: 30) {
                actionNotice = nil
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .pixelSurface(palette.surfaceContainerHigh, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
    }

    @ViewBuilder
    private func errorBanner(_ message: String) -> some View {
        HStack(spacing: 10) {
            PixelIcon("warning", size: 18, isFilled: true)
                .foregroundStyle(palette.onErrorContainer)
            Text(message)
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onErrorContainer)
            Spacer()
            PixelPillButton("Dismiss", role: .surface, height: 30) {
                actionError = nil
                env.appWindows.clearError()
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .pixelSurface(palette.errorContainer, in: RoundedRectangle(cornerRadius: 18, style: .continuous), tone: .error)
    }

    // MARK: - Grid

    @ViewBuilder
    private var content: some View {
        if env.tunnel.state != .active && env.appCatalog.apps.isEmpty {
            PixelEmptyState(
                icon: "link_off",
                title: "Phone Not Connected",
                message: "Connect your phone to load installed apps."
            )
            .padding(.bottom, PixelLayout.floatingNavClearance)
        } else if env.appCatalog.isLoading && env.appCatalog.apps.isEmpty {
            VStack(spacing: 12) {
                ProgressView()
                Text("Loading phone apps…")
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .padding(.bottom, PixelLayout.floatingNavClearance)
        } else if filteredApps.isEmpty {
            PixelEmptyState(
                icon: "apps",
                title: !searchText.isEmpty ? "No Matching Apps" : filter == .running ? "No App Windows Open" : "No Apps Found",
                message: !searchText.isEmpty ? "Try a different search term."
                    : filter == .running ? "Open an app from the list in its own window, and it shows up here."
                    : "Tap Refresh to load phone apps."
            )
            .padding(.bottom, PixelLayout.floatingNavClearance)
        } else {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 250, maximum: 320), spacing: 14)], spacing: 14) {
                    ForEach(filteredApps, id: \.package) { app in
                        appCard(app)
                    }
                }
                .padding(.bottom, PixelLayout.floatingNavClearance)
            }
        }
    }

    @ViewBuilder
    private func appCard(_ app: AppInfo) -> some View {
        let windowPhase = env.appWindows.phase(app.package)
        let running = windowPhase != .closed
        let validPkg = AndroidName.isValidPackage(app.package)

        PixelCard(radius: 24, padding: 18, surfaceColor: palette.surfaceContainer) {
            VStack(alignment: .leading, spacing: 16) {
                HStack(alignment: .top, spacing: 12) {
                    if let icon = env.appCatalog.icons[app.package] {
                        Image(nsImage: icon)
                            .resizable()
                            .interpolation(.high)
                            .frame(width: 52, height: 52)
                            .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
                    } else {
                        RoundedRectangle(cornerRadius: 14, style: .continuous)
                            .fill(palette.surfaceContainerLowest)
                            .frame(width: 52, height: 52)
                            .overlay {
                                PixelIcon("apps", size: 24, isFilled: true)
                                    .foregroundStyle(palette.onSurfaceVariant)
                            }
                    }

                    Spacer(minLength: 0)

                    HStack(spacing: 6) {
                        if running {
                            HStack(spacing: 5) {
                                Circle()
                                    .fill(palette.primaryContainer)
                                    .frame(width: 7, height: 7)
                                Text("Running")
                                    .font(PixelTypography.labelSmall)
                                    .foregroundStyle(palette.primary)
                            }
                            .padding(.horizontal, 9)
                            .padding(.vertical, 4)
                            .background(palette.surfaceContainerLowest, in: Capsule())
                        }
                        if app.isSystem {
                            Text("System")
                                .font(PixelTypography.labelSmall)
                                .foregroundStyle(palette.onSurfaceVariant)
                                .padding(.horizontal, 8)
                                .padding(.vertical, 4)
                                .background(palette.surfaceContainerHighest, in: Capsule())
                        }
                        moreMenu(app)
                    }
                }

                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 5) {
                        Text(app.label)
                            .font(PixelTypography.titleMedium)
                            .foregroundStyle(palette.onSurface)
                            .lineLimit(1)
                        if env.appLibrary.isPinned(app.package) {
                            PixelIcon("push_pin", size: 14, isFilled: true)
                                .foregroundStyle(palette.primary)
                                .accessibilityLabel("Pinned")
                        }
                    }
                    Text(cardLine(app))
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .lineLimit(1)
                }

                HStack(spacing: 8) {
                    switch windowPhase {
                    case .open:
                        PixelPillButton("Stop", icon: "close", role: .destructive, height: 34, fillWidth: true) {
                            env.appWindows.stop(package: app.package)
                        }
                    case .opening:
                        PixelPillButton("Opening…", icon: "desktop_windows", role: .primary, height: 34, fillWidth: true) {}
                            .disabled(true)
                    case .closed:
                        // Whole words also on a narrow card.
                        ViewThatFits(in: .horizontal) {
                            openInWindowButton("Open in Window", app)
                            openInWindowButton("Window", app)
                        }
                        .help("Open in Window")
                        .disabled(!env.scrcpy.isAvailable || !validPkg)
                    }

                    PixelPillButton("Phone", icon: "smartphone", role: .surface, height: 34) {
                        openOnPhone(app)
                    }
                    .disabled(!PhoneAppLauncher.isValidPackage(app.package))
                }
            }
        }
        .contextMenu { appActions(app) }
    }

    private func openInWindowButton(_ title: String, _ app: AppInfo) -> some View {
        PixelPillButton(title, icon: "desktop_windows", role: .primary, height: 34, fillWidth: true) { openInWindow(app) }
            .accessibilityLabel("Open in Window")
    }

    private func cardLine(_ app: AppInfo) -> String {
        AppDetailsText.cardLine(package: app.package, version: app.versionName, lastUpdateMs: app.lastUpdateMs,
                                sort: env.appLibrary.sort, total: env.appLibrary.sizes[app.package]?.total,
                                now: Int64(Date().timeIntervalSince1970 * 1000))
    }

    /// Shared by the card's More button and its right-click menu.
    @ViewBuilder
    private func appActions(_ app: AppInfo) -> some View {
        let busy = busyPackages.contains(app.package)
        let validPkg = AndroidName.isValidPackage(app.package)
        if !env.appWindows.isOpen(app.package) {
            Button { open(app, .landscape) } label: { Label("Open in Landscape Window", systemImage: "rotate.right") }
                .disabled(!env.scrcpy.isAvailable || !validPkg)
        }
        if env.canOpenInPcMode {
            Button { open(app, .pcMode) } label: { Label("Open in PC Mode", systemImage: "desktopcomputer") }
                .disabled(!validPkg)
        }
        Button { togglePin(app) } label: {
            env.appLibrary.isPinned(app.package)
                ? Label("Unpin", systemImage: "pin.slash") : Label("Pin to Top", systemImage: "pin")
        }
        .disabled(!validPkg)
        Divider()
        Button { details = AppDetailsTarget(app: app, peer: env.pairing.pairedPeerId) } label: {
            Label("Details…", systemImage: "list.bullet.rectangle")
        }
        .disabled(!validPkg)
        Button { openAppInfo(app) } label: { Label("App Info", systemImage: "info.circle") }
            .disabled(busy || !AndroidName.isValidPackage(app.package))
        Divider()
        Button(role: .destructive) { pendingUninstall = app } label: {
            Label(uninstallTitle(app), systemImage: "trash")
        }
        .disabled(busy || !PhoneAppCommands.canUninstall(package: app.package, isSystem: app.isSystem))
    }

    private func uninstallTitle(_ app: AppInfo) -> String {
        if app.package == PhoneAppCommands.companionPackage { return "Uninstall (Conduit companion)" }
        return app.isSystem ? "Uninstall (system app)" : "Uninstall…"
    }

    @ViewBuilder
    private func moreMenu(_ app: AppInfo) -> some View {
        Menu {
            appActions(app)
        } label: {
            // The circle belongs to the label: only the label takes clicks.
            PixelIcon("more_vert", size: 18)
                .foregroundStyle(palette.onSurface)
                .frame(width: 30, height: 30)
                .background(palette.surfaceContainerHigh, in: Circle())
                .contentShape(Circle())
        }
        // Not `.borderlessButton`: that one flattens the label and cuts off the icon font.
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .help("Pin, Details, App Info, Uninstall")
        .accessibilityLabel("More actions for \(app.label)")
    }

    // MARK: - Actions

    private func open(_ app: AppInfo, _ way: OpenWay) {
        switch way {
        case .window: openInWindow(app)
        case .landscape: openInWindow(app, landscape: true)
        case .phone: openOnPhone(app)
        case .pcMode:
            actionError = nil
            env.appLibrary.noteOpened(app.package)
            env.openInPcMode?(app.package)
        }
    }

    private func togglePin(_ app: AppInfo) {
        if !env.appLibrary.togglePin(app.package) { actionNotice = Self.pinsAreFull }
    }

    private func openInWindow(_ app: AppInfo, landscape: Bool = false) {
        actionError = nil
        env.appLibrary.noteOpened(app.package)
        env.appWindows.open(package: app.package, label: app.label, landscape: landscape)
    }

    /// App Info / Uninstall / Install go through adb to the paired phone (USB or Wireless scrcpy).
    private func adbReady() -> Bool {
        if !env.adbReachable && AdbTarget.shared.streamingSerial == nil {
            actionError = "This needs the phone on USB or Wireless scrcpy (arm it in Settings)."
            return false
        }
        return true
    }

    private func openAppInfo(_ app: AppInfo) {
        actionError = nil
        guard adbReady() else { return }
        let pkg = app.package
        busyPackages.insert(pkg)
        Task {
            defer { busyPackages.remove(pkg) }
            do {
                try await PhoneAppActions.openAppInfo(package: pkg)
                actionNotice = "Opened App info for \(app.label) on the phone."
            } catch {
                actionError = error.localizedDescription
            }
        }
    }

    private func uninstall(_ app: AppInfo) {
        pendingUninstall = nil
        actionError = nil
        guard adbReady() else { return }
        let pkg = app.package
        let peer = env.pairing.pairedPeerId
        busyPackages.insert(pkg)
        actionNotice = "Uninstalling \(app.label)…"
        Task {
            defer { busyPackages.remove(pkg) }
            do {
                try await PhoneAppActions.uninstall(package: pkg)
                actionNotice = "Uninstalled \(app.label)."
                if env.pairing.pairedPeerId == peer, env.appLibrary.isPinned(pkg) { env.appLibrary.togglePin(pkg) }
                if env.appWindows.isOpen(pkg) { env.appWindows.stop(package: pkg) }
                env.appCatalog.refresh(device: env.tunnel.deviceModel)
            } catch {
                actionNotice = nil
                actionError = "Couldn't uninstall \(app.label): \(error.localizedDescription)"
            }
        }
    }

    private func chooseApkAndInstall() {
        actionError = nil
        guard adbReady() else { return }
        let panel = NSOpenPanel()
        panel.title = "Install APK on Phone"
        panel.prompt = "Install"
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        if let apk = UTType(filenameExtension: "apk") { panel.allowedContentTypes = [apk] }
        let phone = env.pairing.pairedPeerId
        Task {
            guard await Dialogs.choose(panel, on: .workspace), let url = panel.url else { return }
            guard phone == env.pairing.pairedPeerId else {
                actionError = FileBrowserStore.otherPhone
                return
            }
            let name = url.lastPathComponent
            installingName = name
            actionNotice = "Installing \(name) on the phone…"
            defer { installingName = nil }
            do {
                try await PhoneAppActions.install(apkPath: url.path)
                actionNotice = "Installed \(name)."
                env.appCatalog.refresh(device: env.tunnel.deviceModel)
            } catch {
                actionNotice = nil
                actionError = "Couldn't install \(name): \(error.localizedDescription)"
            }
        }
    }

    private func openOnPhone(_ app: AppInfo) {
        actionError = nil
        if env.tunnel.isWifiRoute && !env.adbReachable {
            actionError = "Opening apps on the phone needs USB or Wireless scrcpy (arm it in Settings)."
            return
        }
        let pkg = app.package
        env.appLibrary.noteOpened(pkg)
        Task {
            do {
                try await PhoneAppLauncher.launch(package: pkg, adbPath: TunnelModel.locateADB())
            } catch {
                actionError = error.localizedDescription
            }
        }
    }
}
