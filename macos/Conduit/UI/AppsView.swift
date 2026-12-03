import ConduitScrcpy
import SwiftUI

/// PixelOS Apps catalog: ⌘K search pill, filter chips (All / User Apps / System Apps / Running),
/// Refresh pill, cached 96×96 icon grid, Open in Window, Open on Phone, and active Stop pill.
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
    @State private var filter: Filter = .all
    @State private var systemAppsRequested = false
    @State private var actionError: String?
    @FocusState private var searchFocused: Bool

    private var runningCount: Int {
        env.appCatalog.apps.filter { env.scrcpy.isRunning(.app($0.package)) }.count
    }

    private var filteredApps: [AppInfo] {
        var list = env.appCatalog.apps
        switch filter {
        case .all:
            break
        case .user:
            list = list.filter { !$0.isSystem }
        case .system:
            list = list.filter { $0.isSystem }
        case .running:
            list = list.filter { env.scrcpy.isRunning(.app($0.package)) }
        }
        guard !searchText.isEmpty else { return list }
        let q = searchText.lowercased()
        return list.filter {
            $0.label.lowercased().contains(q) || $0.package.lowercased().contains(q)
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            headerBar
            searchAndFilterRow

            if let error = actionError ?? env.appCatalog.lastError {
                errorBanner(error)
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
        .onAppear {
            if env.appCatalog.apps.isEmpty, env.tunnel.state == .active, !env.appCatalog.isLoading {
                env.appCatalog.refresh(device: env.tunnel.deviceModel, includeSystem: systemAppsRequested)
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
                env.appCatalog.refresh(
                    device: env.tunnel.deviceModel,
                    includeSystem: systemAppsRequested || filter == .system
                )
            }
            .disabled(env.tunnel.state != .active || env.appCatalog.isLoading)
        }
    }

    @ViewBuilder
    private var searchAndFilterRow: some View {
        VStack(alignment: .leading, spacing: 12) {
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
                    .buttonStyle(.plain)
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
            .background(palette.surfaceContainerLow, in: Capsule())

            PixelGlideScope("apps.filter") {
                HStack(spacing: 8) {
                    ForEach(Filter.allCases) { f in
                        let badge = chipCount(for: f)
                        PixelFilterChip(f.rawValue, badge: badge, isSelected: filter == f) {
                            filter = f
                            if f == .system && !systemAppsRequested && env.tunnel.state == .active {
                                systemAppsRequested = true
                                env.appCatalog.refresh(device: env.tunnel.deviceModel, includeSystem: true)
                            }
                        }
                    }
                }
            }
        }
    }

    private func chipCount(for f: Filter) -> String? {
        guard !env.appCatalog.apps.isEmpty else { return nil }
        switch f {
        case .all: return "\(env.appCatalog.apps.count)"
        case .user: return "\(env.appCatalog.apps.filter { !$0.isSystem }.count)"
        case .system:
            let count = env.appCatalog.apps.filter { $0.isSystem }.count
            return systemAppsRequested || count > 0 ? "\(count)" : nil
        case .running: return "\(runningCount)"
        }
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
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(palette.errorContainer, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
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
        let sessionKey = ScrcpySessionKey.app(app.package)
        let running = env.scrcpy.isRunning(sessionKey)
        let validPkg = ScrcpyCommandBuilder.isValidPackage(app.package)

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
                    if running {
                        PixelPillButton("Stop", icon: "close", role: .destructive, height: 34, fillWidth: true) {
                            env.scrcpy.stop(sessionKey)
                        }
                    } else {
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
    }

    // MARK: - Actions

    private func openInWindow(_ app: AppInfo) {
        actionError = nil
        let key = ScrcpySessionKey.app(app.package)
        let config = ScrcpyConfig(
            mode: .appWindow(ScrcpyAppWindowOptions(package: app.package)),
            windowTitle: app.label
        )
        Task {
            do {
                try await env.scrcpy.start(key, config: config)
            } catch {
                actionError = error.localizedDescription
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
