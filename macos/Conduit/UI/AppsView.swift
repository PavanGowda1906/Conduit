import ConduitScrcpy
import SwiftUI

/// Adaptive launcher grid matching `Conduit — Apps` with search, system-app filter,
/// cached 96×96 launcher icons, Open in Window (`scrcpy --new-display --start-app`),
/// Open on Phone (`PhoneAppLauncher`), and live active window indicators.
struct AppsView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.conduitPalette) private var palette

    @State private var searchText = ""
    @State private var showSystemApps = false
    @State private var actionError: String?

    private var filteredApps: [AppInfo] {
        let list = env.appCatalog.apps
        guard !searchText.isEmpty else { return list }
        let query = searchText.lowercased()
        return list.filter {
            $0.label.lowercased().contains(query) || $0.package.lowercased().contains(query)
        }
    }

    private var runningWindowCount: Int {
        env.appCatalog.apps.filter { env.scrcpy.isRunning(.app($0.package)) }.count
    }

    var body: some View {
        VStack(spacing: ConduitTheme.spaceMd) {
            controlHeaderCard

            if let error = actionError ?? env.appCatalog.lastError {
                ConduitBanner(
                    message: error,
                    tone: .warning,
                    actionTitle: actionError != nil ? "Dismiss" : nil
                ) {
                    actionError = nil
                }
            }

            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .padding(ConduitTheme.spaceXl)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .onAppear {
            if env.appCatalog.apps.isEmpty, env.tunnel.state == .active, !env.appCatalog.isLoading {
                env.appCatalog.refresh(device: env.tunnel.deviceModel, includeSystem: showSystemApps)
            }
        }
        .onChange(of: showSystemApps) { newValue in
            if env.tunnel.state == .active {
                env.appCatalog.refresh(device: env.tunnel.deviceModel, includeSystem: newValue)
            }
        }
    }

    // MARK: - Header Bar

    @ViewBuilder
    private var controlHeaderCard: some View {
        ConduitCard(padding: 12) {
            HStack(spacing: 12) {
                ConduitSearchField(
                    placeholder: "Search apps or packages…",
                    text: $searchText,
                    minWidth: 160,
                    maxWidth: 250
                )

                Toggle("System Apps", isOn: $showSystemApps)
                    .toggleStyle(.switch)
                    .controlSize(.small)
                    .font(ConduitTheme.bodySubtext)
                    .fixedSize()
                    .help("Show system apps")

                Spacer(minLength: 8)

                HStack(spacing: 8) {
                    StatusPill(
                        text: "\(filteredApps.count) Installed",
                        dotColor: palette.accent,
                        tint: palette.accent
                    )
                    if runningWindowCount > 0 {
                        StatusPill(
                            text: "\(runningWindowCount) Running",
                            dotColor: palette.accent,
                            tint: palette.accent
                        )
                    }
                }

                if env.appCatalog.isLoading {
                    ProgressView()
                        .controlSize(.small)
                }

                Button {
                    actionError = nil
                    env.appCatalog.refresh(device: env.tunnel.deviceModel, includeSystem: showSystemApps)
                } label: {
                    Label("Refresh", systemImage: "arrow.clockwise")
                }
                .buttonStyle(ConduitButtonStyle(variant: .secondary, compact: true))
                .disabled(env.tunnel.state != .active || env.appCatalog.isLoading)
            }
        }
    }

    // MARK: - Content

    @ViewBuilder
    private var content: some View {
        if env.tunnel.state != .active && env.appCatalog.apps.isEmpty {
            ConduitCard {
                ConduitEmptyState(
                    icon: "cable.connector.slash",
                    title: "Phone Not Connected",
                    message: "Connect your phone to browse installed apps and launch them in virtual Mac windows.",
                    actionTitle: env.tunnel.state == .disconnected ? "Connect Phone" : nil
                ) {
                    env.tunnel.connect()
                }
            }
        } else if env.appCatalog.isLoading && env.appCatalog.apps.isEmpty {
            ConduitCard {
                ProgressView("Loading phone apps…")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        } else if filteredApps.isEmpty {
            ConduitCard {
                ConduitEmptyState(
                    icon: "square.grid.2x2",
                    title: searchText.isEmpty ? "No Apps Found" : "No Matching Apps",
                    message: searchText.isEmpty ? "Click Refresh to load apps from your phone." : "Try a different app name or package query."
                )
            }
        } else {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 236, maximum: 280), spacing: 14)], spacing: 14) {
                    ForEach(filteredApps, id: \.package) { app in
                        appCard(app)
                    }
                }
                .padding(.bottom, 8)
            }
        }
    }

    @ViewBuilder
    private func appCard(_ app: AppInfo) -> some View {
        let sessionKey = ScrcpySessionKey.app(app.package)
        let running = env.scrcpy.isRunning(sessionKey)
        let validPkg = ScrcpyCommandBuilder.isValidPackage(app.package)

        ConduitCard(
            borderColor: running ? palette.accent.opacity(0.6) : nil,
            padding: 14
        ) {
            VStack(alignment: .center, spacing: 12) {
                HStack {
                    if running {
                        StatusPill(
                            text: "Live Window",
                            dotColor: palette.accent,
                            tint: palette.accent
                        )
                    } else if app.isSystem {
                        StatusPill(
                            text: "System",
                            tint: palette.textTertiary
                        )
                    } else {
                        Color.clear.frame(height: 22)
                    }
                    Spacer()
                }

                Group {
                    if let icon = env.appCatalog.icons[app.package] {
                        Image(nsImage: icon)
                            .resizable()
                            .interpolation(.high)
                            .aspectRatio(contentMode: .fill)
                    } else {
                        ZStack {
                            palette.surfaceDim
                            Image(systemName: "app.fill")
                                .font(.system(size: 36))
                                .foregroundStyle(palette.textTertiary)
                        }
                    }
                }
                .frame(width: 96, height: 96)
                .clipShape(RoundedRectangle(cornerRadius: 20, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: 20, style: .continuous)
                        .strokeBorder(palette.borderProminent, lineWidth: 0.75)
                )

                VStack(spacing: 3) {
                    Text(app.label)
                        .font(ConduitTheme.headlineSm)
                        .foregroundStyle(palette.textPrimary)
                        .lineLimit(1)
                    Text(app.versionName.isEmpty ? app.package : "v\(app.versionName) · \(app.package)")
                        .font(ConduitTheme.labelCaption)
                        .foregroundStyle(palette.textTertiary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }

                HStack(spacing: 8) {
                    if running {
                        Button {
                            env.scrcpy.stop(sessionKey)
                        } label: {
                            Label("Stop Window", systemImage: "stop.fill")
                                .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(ConduitButtonStyle(variant: .destructive, compact: true))
                    } else {
                        Button {
                            openInWindow(app)
                        } label: {
                            Label("Open in Window", systemImage: "macwindow")
                                .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(ConduitButtonStyle(variant: .primary, compact: true))
                        .disabled(!env.scrcpy.isAvailable || !validPkg)
                    }

                    Button {
                        openOnPhone(app)
                    } label: {
                        Image(systemName: "iphone")
                    }
                    .buttonStyle(ConduitButtonStyle(variant: .secondary, compact: true, iconOnly: true))
                    .disabled(!PhoneAppLauncher.isValidPackage(app.package))
                    .help("Open on Phone")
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
