import AppKit
import ConduitHelpers
import ConduitScrcpy
import SwiftUI
import UniformTypeIdentifiers

/// The phone's apps: search, what to list and in which order, and a card per app that opens it in a
/// window or on the phone. The rest is in the card's More menu.
struct AppsView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette

    enum Filter: String, CaseIterable, Identifiable {
        case all = "All"
        case user = "Your apps"
        case system = "System"
        case running = "In a window"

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
    /// Progress or result of app info, uninstall and install (no app content, just names).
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
            if !isAway { searchAndFilterRow }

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
            Text("This removes \(app.label) and its data from the phone. It can't be undone.")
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
            env.phoneApps.refresh()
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

    /// Nothing to show; what was read before stays, also without the phone.
    private var isAway: Bool { env.tunnel.state != .active && env.appCatalog.apps.isEmpty }

    @ViewBuilder
    private var headerBar: some View {
        HStack(alignment: .center, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Apps")
                    .font(PixelTypography.headlineMedium)
                    .foregroundStyle(palette.onSurface)
                    .accessibilityAddTraits(.isHeader)

                if isAway {
                    Text("What is on your phone")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                } else {
                    HStack(spacing: 6) {
                        Text("\(env.appCatalog.apps.count) installed")
                            .font(PixelTypography.numeric(13, weight: .medium))
                            .foregroundStyle(palette.onSurfaceVariant)
                            .pixelNumericTransition(value: env.appCatalog.apps.count)
                        Text("·")
                            .foregroundStyle(palette.outline)
                        Text("\(runningCount) in a window")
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
            }

            Spacer()

            if env.appCatalog.isLoading {
                ProgressView().controlSize(.small)
            }

            // Installing goes over adb, which works without Conduit's own connection.
            if isAway, env.adbReachable { installButton }
            if !isAway {
                sortMenu
                PixelPillButton("Refresh", icon: "refresh", role: .tonal, height: 36, action: refresh)
                    .disabled(env.tunnel.state != .active || env.appCatalog.isLoading)
            }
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
            .frame(height: 36)
            .pixelSurface(palette.surfaceContainer, in: Capsule(), isControl: true)
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .fixedSize()
        .help("Order: \(current.explanation)")
        .accessibilityLabel("Order: \(current.title)")
    }

    private var installButton: some View {
        PixelPillButton(installingName == nil ? "Install an app file" : "Installing…", icon: "upload_file", role: .tonal, height: 44) {
            chooseApkAndInstall()
        }
        .disabled(installingName != nil)
        .help("Installs or updates an app on the phone from an .apk file on this Mac")
    }

    @ViewBuilder
    private var searchAndFilterRow: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 10) {
                searchField
                    .frame(maxWidth: .infinity)

                installButton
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

                TextField("Search apps…", text: $searchText)
                    .textFieldStyle(.plain)
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurface)
                    .focused($searchFocused)

                if !searchText.isEmpty {
                    Button { searchText = "" } label: {
                        PixelIcon("close", size: 16)
                            .foregroundStyle(palette.onSurfaceVariant)
                            .frame(width: 28, height: 28)
                            .contentShape(Circle())
                    }
                    .buttonStyle(PixelPlainButtonStyle(focusShape: .circle))
                    .help("Clear search")
                    .accessibilityLabel("Clear search")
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
        if isAway {
            PhoneAwayPage(icon: "apps", what: "Its apps")
                .padding(.bottom, PixelLayout.floatingNavClearance)
        } else if env.appCatalog.isLoading && env.appCatalog.apps.isEmpty {
            VStack(spacing: 12) {
                ProgressView()
                Text("Loading the phone's apps…")
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .padding(.bottom, PixelLayout.floatingNavClearance)
        } else if filteredApps.isEmpty {
            noApps
                .padding(.bottom, PixelLayout.floatingNavClearance)
        } else {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 264), spacing: 14)], spacing: 14) {
                    ForEach(filteredApps, id: \.package) { app in
                        appCard(app)
                    }
                }
                .padding(.bottom, PixelLayout.floatingNavClearance)
            }
        }
    }

    @ViewBuilder
    private var noApps: some View {
        if !searchText.isEmpty {
            PixelEmptyState(icon: "search", title: "Nothing found", message: "No app here has this name.", button: "Clear search") { searchText = "" }
        } else if filter == .running {
            PixelEmptyState(icon: "desktop_windows", title: "No app is open here",
                            message: "Open one in its own window, and it shows up here.", button: "Show your apps") { filter = .user }
        } else {
            PixelEmptyState(icon: "apps", title: "No apps yet", message: "The phone hasn't listed its apps.",
                            button: env.tunnel.state == .active ? "Refresh" : nil, action: refresh)
        }
    }

    private func refresh() {
        actionError = nil
        env.appCatalog.refresh(device: env.tunnel.deviceModel)
    }

    @ViewBuilder
    private func appCard(_ app: AppInfo) -> some View {
        let windowPhase = env.appWindows.phase(app.package)
        let validPkg = AndroidName.isValidPackage(app.package)

        PixelCard(radius: 24, padding: 18, surfaceColor: palette.surfaceContainerHigh) {
            VStack(alignment: .leading, spacing: 16) {
                HStack(spacing: 12) {
                    if let icon = env.appCatalog.icons[app.package] {
                        Image(nsImage: icon)
                            .resizable()
                            .interpolation(.high)
                            .frame(width: 48, height: 48)
                            .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
                    } else {
                        RoundedRectangle(cornerRadius: 14, style: .continuous)
                            .fill(palette.surfaceContainerLowest)
                            .frame(width: 48, height: 48)
                            .overlay {
                                PixelIcon("apps", size: 24, isFilled: true)
                                    .foregroundStyle(palette.onSurfaceVariant)
                            }
                    }

                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 5) {
                            Text(app.label)
                                .font(PixelTypography.titleMedium)
                                .foregroundStyle(palette.onSurface)
                                .lineLimit(1)
                                .help(app.label)
                            if env.appLibrary.isPinned(app.package) {
                                PixelIcon("push_pin", size: 14, isFilled: true)
                                    .foregroundStyle(palette.primary)
                                    .accessibilityHidden(false)
                                    .accessibilityLabel("Pinned")
                            }
                        }
                        if windowPhase == .open {
                            Text("In a window")
                                .font(PixelTypography.labelMedium)
                                .foregroundStyle(palette.primary)
                        } else if let line = cardLine(app) ?? (app.isSystem ? "System app" : nil) {
                            Text(line)
                                .font(PixelTypography.labelMedium)
                                .foregroundStyle(palette.onSurfaceVariant)
                                .lineLimit(1)
                        }
                    }

                    Spacer(minLength: 0)

                    moreMenu(app)
                }

                HStack(spacing: 8) {
                    switch windowPhase {
                    case .open:
                        let goesBack = env.appWindows.goesBackToPhone(app.package)
                        PixelPillButton(goesBack ? ContinueHere.backToPhone : "Close window", icon: goesBack ? "smartphone" : "close",
                                        role: .surface, height: 34, fillWidth: true) {
                            env.appWindows.stop(package: app.package)
                        }
                    case .opening:
                        PixelPillButton("Opening…", role: .surface, height: 34, fillWidth: true) {}
                            .disabled(true)
                    case .closed:
                        PixelPillButton("Open here", role: .surface, height: 34, fillWidth: true) { openInWindow(app) }
                            .disabled(!env.scrcpy.isAvailable || !validPkg)
                    }

                    PixelPillButton("On phone", role: .surface, height: 34) {
                        openOnPhone(app)
                    }
                    .help("Opens it on the phone's own screen")
                    .accessibilityLabel("Open on phone")
                    .disabled(!PhoneAppLauncher.isValidPackage(app.package))
                }
            }
        }
        .contextMenu { appActions(app) }
    }

    private func cardLine(_ app: AppInfo) -> String? {
        AppDetailsText.cardLine(lastUpdateMs: app.lastUpdateMs, sort: env.appLibrary.sort,
                                total: env.appLibrary.sizes[app.package]?.total, now: Int64(Date().timeIntervalSince1970 * 1000))
    }

    /// Shared by the card's More button and its right-click menu.
    @ViewBuilder
    private func appActions(_ app: AppInfo) -> some View {
        let busy = busyPackages.contains(app.package)
        let validPkg = AndroidName.isValidPackage(app.package)
        if !env.appWindows.isOpen(app.package) {
            Button { open(app, .landscape) } label: { Label("Open in a wide window", systemImage: "rotate.right") }
                .disabled(!env.scrcpy.isAvailable || !validPkg)
        }
        if env.canOpenInPcMode {
            Button { open(app, .pcMode) } label: { Label("Open in PC Mode", systemImage: "desktopcomputer") }
                .disabled(!validPkg)
        }
        Button { togglePin(app) } label: {
            env.appLibrary.isPinned(app.package)
                ? Label("Unpin", systemImage: "pin.slash") : Label("Pin to top", systemImage: "pin")
        }
        .disabled(!validPkg)
        macAppActions(app)
        Divider()
        Button { details = AppDetailsTarget(app: app, peer: env.pairing.pairedPeerId) } label: {
            Label("Details…", systemImage: "list.bullet.rectangle")
        }
        .disabled(!validPkg)
        Button { openAppInfo(app) } label: { Label("App info on the phone", systemImage: "info.circle") }
            .disabled(busy || !AndroidName.isValidPackage(app.package))
        Divider()
        Button(role: .destructive) { pendingUninstall = app } label: {
            Label(uninstallTitle(app), systemImage: "trash")
        }
        .disabled(busy || !PhoneAppCommands.canUninstall(package: app.package, isSystem: app.isSystem))
    }

    /// The phone app among this Mac's own apps.
    @ViewBuilder
    private func macAppActions(_ app: AppInfo) -> some View {
        if env.phoneApps.isOnMac(app.package) {
            Button { env.phoneApps.showInFinder(package: app.package) } label: { Label("Show in Finder, to drag to the Dock", systemImage: "dock.rectangle") }
            Button {
                env.phoneApps.remove(package: app.package)
                actionNotice = "\(app.label) is no longer one of this Mac's apps. It stays on the phone."
            } label: { Label("Remove from this Mac's apps", systemImage: "minus.circle") }
        } else if let sdk = env.tunnel.phoneSdk, sdk < ScrcpyNeeds.ownDisplay {
            Button {} label: { Label("Add to this Mac's apps (needs Android 10)", systemImage: "dock.rectangle") }.disabled(true)
        } else {
            Button { addToMac(app) } label: { Label("Add to this Mac's apps", systemImage: "dock.rectangle") }
                .disabled(!AndroidName.isValidPackage(app.package) || !env.scrcpy.isAvailable || env.phoneApps.busy.contains(app.package))
        }
    }

    private func uninstallTitle(_ app: AppInfo) -> String {
        if app.package == PhoneAppCommands.companionPackage { return "Uninstall (Conduit itself)" }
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
                .background(palette.surfaceContainerLow, in: Circle())
                .contentShape(Circle())
        }
        // Not `.borderlessButton`: that one flattens the label and cuts off the icon font.
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .help("Pin, details, app info, uninstall")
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

    private func addToMac(_ app: AppInfo) {
        actionError = nil
        Task {
            if let problem = await env.phoneApps.add(package: app.package, label: app.label) {
                actionError = problem
            } else {
                actionNotice = "\(app.label) is now one of this Mac's apps. Find it with Spotlight, or drag it from Finder to the Dock."
                env.phoneApps.showInFinder(package: app.package)
            }
        }
    }

    private func openInWindow(_ app: AppInfo, landscape: Bool = false) {
        actionError = nil
        env.appLibrary.noteOpened(app.package)
        env.appWindows.open(package: app.package, label: app.label, landscape: landscape)
    }

    /// These go through adb to the paired phone (the cable, or Screen over Wi-Fi).
    private func adbReady() -> Bool {
        if !env.adbReachable && AdbTarget.shared.streamingSerial == nil {
            actionError = PhoneAppActions.ActionError.noPhone.localizedDescription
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
                actionNotice = "The phone shows its page about \(app.label)."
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
                if env.pairing.pairedPeerId == peer, env.phoneApps.isOnMac(pkg) { env.phoneApps.remove(package: pkg) }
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
        panel.title = "Install an app file on the phone"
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
            actionError = PhoneAppActions.ActionError.noPhone.localizedDescription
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
