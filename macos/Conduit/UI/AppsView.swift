import ConduitScrcpy
import SwiftUI

/// Adaptive grid of launchable phone apps with cached icons, search, system-app filter,
/// Open in Window (`scrcpy --new-display --start-app`), and Open on Phone (`PhoneAppLauncher`).
struct AppsView: View {
    @EnvironmentObject private var env: AppEnvironment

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

    var body: some View {
        VStack(spacing: 0) {
            toolbar
            Divider()
            if let error = actionError ?? env.appCatalog.lastError {
                errorBanner(error)
                Divider()
            }
            content
        }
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

    // MARK: - Toolbar

    @ViewBuilder
    private var toolbar: some View {
        HStack(spacing: 10) {
            TextField("Search apps", text: $searchText)
                .textFieldStyle(.roundedBorder)
                .frame(maxWidth: 240)

            Toggle("Show System Apps", isOn: $showSystemApps)
                .toggleStyle(.checkbox)

            Spacer()

            Text("\(filteredApps.count) apps")
                .font(.caption)
                .foregroundStyle(.secondary)
                .monospacedDigit()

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
            .controlSize(.small)
            .disabled(env.tunnel.state != .active || env.appCatalog.isLoading)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }

    @ViewBuilder
    private func errorBanner(_ message: String) -> some View {
        HStack(spacing: 8) {
            Image(systemName: "exclamationmark.triangle")
                .foregroundStyle(.orange)
            Text(message)
                .font(.caption)
            Spacer()
            Button("Dismiss") { actionError = nil }
                .controlSize(.small)
                .buttonStyle(.borderless)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(Color.orange.opacity(0.08))
    }

    // MARK: - Content

    @ViewBuilder
    private var content: some View {
        if env.tunnel.state != .active && env.appCatalog.apps.isEmpty {
            emptyState(icon: "cable.connector.slash", title: "Phone Not Connected",
                       message: "Connect your phone to load installed apps.")
        } else if env.appCatalog.isLoading && env.appCatalog.apps.isEmpty {
            ProgressView("Loading phone apps…")
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if filteredApps.isEmpty {
            emptyState(icon: "square.grid.2x2",
                       title: searchText.isEmpty ? "No Apps Found" : "No Matching Apps",
                       message: searchText.isEmpty ? "Click Refresh to load phone apps." : "Try a different search term.")
        } else {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 220, maximum: 280), spacing: 12)], spacing: 12) {
                    ForEach(filteredApps, id: \.package) { app in
                        appCard(app)
                    }
                }
                .padding(16)
            }
        }
    }

    @ViewBuilder
    private func appCard(_ app: AppInfo) -> some View {
        let sessionKey = ScrcpySessionKey.app(app.package)
        let running = env.scrcpy.isRunning(sessionKey)
        let validPkg = ScrcpyCommandBuilder.isValidPackage(app.package)

        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                if let icon = env.appCatalog.icons[app.package] {
                    Image(nsImage: icon)
                        .resizable()
                        .interpolation(.high)
                        .frame(width: 48, height: 48)
                        .clipShape(RoundedRectangle(cornerRadius: 10))
                } else {
                    RoundedRectangle(cornerRadius: 10)
                        .fill(Color.secondary.opacity(0.12))
                        .frame(width: 48, height: 48)
                        .overlay {
                            Image(systemName: "app")
                                .font(.title2)
                                .foregroundStyle(.secondary)
                        }
                }

                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 5) {
                        Text(app.label)
                            .font(.subheadline.weight(.semibold))
                            .lineLimit(1)
                        if running {
                            Circle()
                                .fill(Color.green)
                                .frame(width: 7, height: 7)
                                .help("App window running")
                        }
                    }
                    Text(app.versionName.isEmpty ? app.package : "v\(app.versionName)")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
                Spacer(minLength: 0)
            }

            HStack(spacing: 8) {
                if running {
                    Button {
                        env.scrcpy.stop(sessionKey)
                    } label: {
                        Label("Stop", systemImage: "stop.fill")
                    }
                    .controlSize(.small)
                    .tint(.red)
                } else {
                    Button {
                        openInWindow(app)
                    } label: {
                        Label("Open in Window", systemImage: "macwindow")
                    }
                    .controlSize(.small)
                    .disabled(!env.scrcpy.isAvailable || !validPkg)
                }

                Spacer(minLength: 0)

                Button {
                    openOnPhone(app)
                } label: {
                    Label("Phone", systemImage: "iphone")
                }
                .controlSize(.small)
                .disabled(!PhoneAppLauncher.isValidPackage(app.package))
            }
        }
        .padding(12)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 10))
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

    @ViewBuilder
    private func emptyState(icon: String, title: String, message: String) -> some View {
        VStack(spacing: 8) {
            Image(systemName: icon)
                .font(.largeTitle)
                .foregroundStyle(.secondary)
            Text(title)
                .font(.headline)
            Text(message)
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
