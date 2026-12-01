import SwiftUI

/// Top-level workspace layout: unified Tahoe toolbar, translucent `NavigationSplitView` sidebar
/// (~210pt), crisp theme-reactive selection pills, Zen-style theme studio popover, and compact live footer.
struct WorkspaceView: View {
    @EnvironmentObject private var env: AppEnvironment

    enum Section: String, CaseIterable, Identifiable {
        case home = "Home"
        case files = "Files"
        case apps = "Apps"
        case alerts = "Alerts"
        case mirror = "Mirror & Camera"
        case settings = "Settings"

        var id: String { rawValue }

        var icon: String {
            switch self {
            case .home: return "house"
            case .files: return "folder"
            case .apps: return "square.grid.2x2"
            case .alerts: return "bell"
            case .mirror: return "display"
            case .settings: return "gearshape"
            }
        }
    }

    @StateObject private var theme = ThemeStore()
    @State private var columnVisibility: NavigationSplitViewVisibility = .all
    @State private var selection: Section = .home
    @State private var hoveredSection: Section?
    @State private var showThemePopover = false

    private var palette: ConduitPalette { theme.palette }

    var body: some View {
        NavigationSplitView(columnVisibility: $columnVisibility) {
            sidebar
                .navigationSplitViewColumnWidth(min: 196, ideal: 214, max: 246)
        } detail: {
            ZStack {
                ConduitCanvasBackground()
                detailContent
            }
            .frame(minWidth: 440, maxWidth: .infinity, maxHeight: .infinity)
            .toolbar {
                toolbarContent
            }
        }
        .navigationSplitViewStyle(.balanced)
        .environmentObject(theme)
        .environment(\.conduitPalette, palette)
        .tint(palette.accent)
        .preferredColorScheme(palette.isLight ? .light : .dark)
    }

    // MARK: - Sidebar

    @ViewBuilder
    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 0) {
            sidebarHeader
                .padding(.horizontal, 14)
                .padding(.top, 8)
                .padding(.bottom, 16)

            ConduitSectionLabel(title: "Device")
                .padding(.horizontal, 16)
                .padding(.bottom, 8)

            ScrollView {
                VStack(spacing: 3) {
                    ForEach(Section.allCases) { section in
                        sidebarRow(section)
                    }
                }
                .padding(.horizontal, 10)
            }

            Spacer(minLength: 10)

            sidebarFooter
                .padding(10)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(palette.surfaceSidebar.opacity(0.60))
    }

    @ViewBuilder
    private var sidebarHeader: some View {
        HStack(spacing: 10) {
            ZStack {
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .fill(
                        LinearGradient(
                            colors: [palette.accent.opacity(0.32), palette.accentSecondary.opacity(0.16)],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        )
                    )
                    .frame(width: 30, height: 30)
                    .overlay(
                        RoundedRectangle(cornerRadius: 8, style: .continuous)
                            .strokeBorder(palette.accent.opacity(0.45), lineWidth: 0.75)
                    )
                Image(systemName: "laptopcomputer.and.iphone")
                    .font(.system(size: 13.5, weight: .semibold))
                    .foregroundStyle(palette.textPrimary)
            }
            VStack(alignment: .leading, spacing: 1) {
                Text("Conduit")
                    .font(.system(size: 14, weight: .bold))
                    .foregroundStyle(palette.textPrimary)
                Text(theme.activePresetName.uppercased())
                    .font(.system(size: 9.5, weight: .semibold, design: .monospaced))
                    .tracking(0.6)
                    .foregroundStyle(palette.accent)
                    .lineLimit(1)
            }
            Spacer()
        }
    }

    @ViewBuilder
    private func sidebarRow(_ section: Section) -> some View {
        let isSelected = selection == section
        let isHovered = hoveredSection == section
        let alertCount = section == .alerts ? env.notifications.active.count : 0
        let rowShape = RoundedRectangle(cornerRadius: 8, style: .continuous)

        Button {
            selection = section
        } label: {
            HStack(spacing: 9) {
                Image(systemName: isSelected ? filledIcon(for: section) : section.icon)
                    .font(.system(size: 13, weight: isSelected ? .semibold : .medium))
                    .frame(width: 18)
                    .foregroundStyle(isSelected ? palette.accentForeground : palette.textSecondary)

                Text(section.rawValue)
                    .font(.system(size: 13, weight: isSelected ? .semibold : .medium))
                    .foregroundStyle(isSelected ? palette.accentForeground : palette.textSecondary)
                    .lineLimit(1)

                Spacer()

                if alertCount > 0 {
                    Text("\(alertCount)")
                        .font(.system(size: 10, weight: .semibold, design: .monospaced))
                        .foregroundStyle(isSelected ? palette.accent : palette.textPrimary)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(
                            Capsule()
                                .fill(isSelected ? palette.accentForeground : palette.textPrimary.opacity(0.12))
                        )
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                rowShape.fill(
                    isSelected
                        ? AnyShapeStyle(
                            LinearGradient(
                                colors: [palette.accent, palette.accent.opacity(0.84)],
                                startPoint: .top,
                                endPoint: .bottom
                            )
                        )
                        : AnyShapeStyle(palette.textPrimary.opacity(isHovered ? 0.06 : 0))
                )
            )
            .overlay(
                rowShape.strokeBorder(isSelected ? palette.accentForeground.opacity(0.20) : Color.clear, lineWidth: 0.75)
            )
            .contentShape(rowShape)
        }
        .buttonStyle(.plain)
        .onHover { inside in
            hoveredSection = inside ? section : (hoveredSection == section ? nil : hoveredSection)
        }
    }

    private func filledIcon(for section: Section) -> String {
        switch section {
        case .home: return "house.fill"
        case .files: return "folder.fill"
        case .apps: return "square.grid.2x2.fill"
        case .alerts: return "bell.fill"
        case .mirror: return "display"
        case .settings: return "gearshape.fill"
        }
    }

    // MARK: - Sidebar Footer

    @ViewBuilder
    private var sidebarFooter: some View {
        let active = env.tunnel.state == .active
        let mounted = env.mounts.mountedURL != nil
        let footerShape = RoundedRectangle(cornerRadius: 10, style: .continuous)

        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Circle()
                    .fill(statusDotColor)
                    .frame(width: 7, height: 7)
                Text(env.tunnel.deviceModel ?? "No Device")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(palette.textPrimary)
                    .lineLimit(1)
                Spacer()
                if mounted {
                    Text("Mounted")
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(palette.accent)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(palette.accent.opacity(0.14), in: Capsule())
                        .overlay(Capsule().strokeBorder(palette.accent.opacity(0.32), lineWidth: 0.5))
                }
            }

            HStack(spacing: 6) {
                if active {
                    if let ms = env.tunnel.lastPingMillis {
                        Text("\(ms) ms")
                            .font(ConduitTheme.metricMono)
                            .foregroundStyle(palette.textSecondary)
                            .monospacedDigit()
                    } else {
                        Text("Connected")
                            .font(ConduitTheme.labelCaption)
                            .foregroundStyle(palette.textSecondary)
                    }
                } else {
                    Text(shortStateLabel(env.tunnel.state))
                        .font(ConduitTheme.labelCaption)
                        .foregroundStyle(palette.textTertiary)
                        .lineLimit(1)
                }

                Spacer()

                if let bat = env.telemetry.battery {
                    HStack(spacing: 3) {
                        if bat.isCharging {
                            Image(systemName: "bolt.fill")
                                .font(.system(size: 9))
                                .foregroundStyle(palette.accent)
                        }
                        Text("\(bat.levelPct)%")
                            .font(ConduitTheme.metricMono)
                            .foregroundStyle(bat.levelPct <= 15 ? ConduitTheme.systemRed : palette.accent)
                            .monospacedDigit()
                    }
                }
            }
        }
        .padding(.horizontal, 11)
        .padding(.vertical, 9)
        .background(footerShape.fill(palette.surfaceDim.opacity(0.75)))
        .overlay(footerShape.strokeBorder(palette.borderHairline, lineWidth: 0.75))
    }

    // MARK: - Detail & Toolbar

    @ViewBuilder
    private var detailContent: some View {
        switch selection {
        case .home: HomeView()
        case .files: FilesView()
        case .apps: AppsView()
        case .alerts: AlertsView()
        case .mirror: MirrorCameraView()
        case .settings: SettingsView()
        }
    }

    @ToolbarContentBuilder
    private var toolbarContent: some ToolbarContent {
        ToolbarItem(placement: .navigation) {
            Text(selection.rawValue)
                .font(ConduitTheme.windowTitle)
                .foregroundStyle(palette.textPrimary)
                .fixedSize(horizontal: true, vertical: false)
                .padding(.horizontal, 4)
        }

        ToolbarItem(placement: .automatic) {
            HStack(spacing: 6) {
                Circle()
                    .fill(statusDotColor)
                    .frame(width: 6, height: 6)
                Text(toolbarStatusText)
                    .font(ConduitTheme.labelCaption)
                    .foregroundStyle(env.tunnel.state == .active ? palette.accent : palette.textSecondary)
                    .lineLimit(1)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 4)
            .fixedSize(horizontal: true, vertical: false)
        }

        ToolbarItemGroup(placement: .primaryAction) {
            Button {
                showThemePopover.toggle()
            } label: {
                Image(systemName: "paintpalette.fill")
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(palette.accent)
            }
            .help("Customize workspace theme & presets")
            .popover(isPresented: $showThemePopover, arrowEdge: .bottom) {
                ThemeEditorView()
                    .environmentObject(theme)
                    .environment(\.conduitPalette, palette)
            }

            if env.tunnel.state == .active {
                Button {
                    env.tunnel.ping()
                } label: {
                    HStack(spacing: 5) {
                        Image(systemName: "waveform.path.ecg")
                            .font(.system(size: 11, weight: .semibold))
                        Text(env.tunnel.lastPingMillis.map { "\($0) ms" } ?? "Ping")
                            .font(ConduitTheme.labelCaption.weight(.medium))
                            .monospacedDigit()
                    }
                    .padding(.horizontal, 4)
                }
                .help("Measure round-trip latency to phone")
            }

            if env.tunnel.state == .disconnected {
                Button {
                    env.tunnel.connect()
                } label: {
                    HStack(spacing: 5) {
                        Image(systemName: "bolt.horizontal.fill")
                            .font(.system(size: 11, weight: .semibold))
                        Text("Connect")
                            .font(ConduitTheme.labelCaption.weight(.semibold))
                    }
                    .padding(.horizontal, 6)
                }
                .buttonStyle(.borderedProminent)
                .tint(palette.accent)
            } else {
                Button {
                    env.tunnel.disconnect()
                } label: {
                    HStack(spacing: 5) {
                        Image(systemName: "eject")
                            .font(.system(size: 11, weight: .semibold))
                        Text("Disconnect")
                            .font(ConduitTheme.labelCaption.weight(.medium))
                    }
                    .padding(.horizontal, 4)
                }
            }
        }
    }

    private var toolbarStatusText: String {
        if env.tunnel.state == .active {
            let name = env.tunnel.deviceModel ?? "Phone"
            return "\(name) · Connected"
        }
        return shortStateLabel(env.tunnel.state)
    }

    private var statusDotColor: Color {
        switch env.tunnel.state {
        case .active: return palette.accent
        case .disconnected: return palette.textQuaternary
        default: return ConduitTheme.systemOrange
        }
    }

    private func shortStateLabel(_ s: ConnState) -> String {
        switch s {
        case .disconnected: return "Disconnected"
        case .ensuringForward: return "ADB Forward…"
        case .startingService: return "Starting Service…"
        case .connecting: return "Connecting…"
        case .handshaking: return "Authenticating…"
        case .active: return "Connected"
        case .reconnecting: return "Reconnecting…"
        }
    }
}
