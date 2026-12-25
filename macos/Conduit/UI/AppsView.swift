import AppKit
import ConduitHelpers
import ConduitScrcpy
import SwiftUI
import UniformTypeIdentifiers

/// PixelOS Apps catalog: ⌘K search pill with Install APK beside it, filter chips (All / User Apps /
/// System Apps / Running), Refresh pill, cached 96×96 icon grid, Open in Window, Open on Phone, a
/// More menu (App Info, Uninstall…), and active Stop pill.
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
    @State private var busyPackages: Set<String> = []
    @State private var installingName: String?
    @FocusState private var searchFocused: Bool

    private var runningCount: Int {
        env.appCatalog.apps.filter { env.appWindows.isOpen($0.package) }.count
    }

    private struct AppFilterKey: Equatable {
        let catalogVersion: UInt64
        let filter: Filter
        let query: String
        /// Only for the Running filter; empty otherwise.
        let running: Set<String>
    }

    private var filteredApps: [AppInfo] {
        let catalog = env.appCatalog
        let running = filter == .running ? Set(catalog.apps.map(\.package).filter(env.appWindows.isOpen)) : []
        let key = AppFilterKey(catalogVersion: catalog.appsVersion, filter: filter, query: appliedQuery, running: running)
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
            guard !terms.isEmpty else { return list }
            return list.filter { SearchDebounce.matches(terms: terms, fields: [$0.label, $0.package]) }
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
        .background {
            Button("") { searchFocused = true }
                .keyboardShortcut("k", modifiers: .command)
                .opacity(0)
                .frame(width: 0, height: 0)
        }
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
        }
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
                }
            }

            Spacer()

            if env.appCatalog.isLoading {
                ProgressView().controlSize(.small)
            }

            PixelPillButton("Refresh", icon: "refresh", role: .tonal, height: 38) {
                actionError = nil
                env.appCatalog.refresh(device: env.tunnel.deviceModel)
            }
            .disabled(env.tunnel.state != .active || env.appCatalog.isLoading)
        }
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

                Text("⌘K")
                    .font(PixelTypography.numeric(11, weight: .semibold))
                    .foregroundStyle(palette.onSurfaceVariant)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                    .background(palette.surfaceContainerHigh, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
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
                title: searchText.isEmpty ? "No Apps Found" : "No Matching Apps",
                message: searchText.isEmpty ? "Tap Refresh to load phone apps." : "Try a different search term."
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
                    Text(app.label)
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                        .lineLimit(1)
                    Text(app.versionName.isEmpty ? app.package : "v\(app.versionName) · \(app.package)")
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
                        PixelPillButton("Open in Window", icon: "desktop_windows", role: .primary, height: 34, fillWidth: true) {
                            openInWindow(app)
                        }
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

    /// App Info and Uninstall…, shared by the card's More button and its right-click menu.
    @ViewBuilder
    private func appActions(_ app: AppInfo) -> some View {
        let busy = busyPackages.contains(app.package)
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
        .help("App Info, Uninstall")
        .accessibilityLabel("More actions for \(app.label)")
    }

    // MARK: - Actions

    private func openInWindow(_ app: AppInfo) {
        actionError = nil
        env.appWindows.open(package: app.package, label: app.label)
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
        busyPackages.insert(pkg)
        actionNotice = "Uninstalling \(app.label)…"
        Task {
            defer { busyPackages.remove(pkg) }
            do {
                try await PhoneAppActions.uninstall(package: pkg)
                actionNotice = "Uninstalled \(app.label)."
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
        guard panel.runModal() == .OK, let url = panel.url else { return }
        let name = url.lastPathComponent
        installingName = name
        actionNotice = "Installing \(name) on the phone…"
        Task {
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
        Task {
            do {
                try await PhoneAppLauncher.launch(package: pkg, adbPath: TunnelModel.locateADB())
            } catch {
                actionError = error.localizedDescription
            }
        }
    }
}
