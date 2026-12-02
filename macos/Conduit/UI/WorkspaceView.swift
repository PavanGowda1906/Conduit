import SwiftUI

/// PixelOS Material 3 Expressive workspace shell with a full-height collapsible Navigation Rail
/// and seamless single-seed Monet canvas.
struct WorkspaceView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.colorScheme) private var systemColorScheme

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
            case .home: return "home"
            case .files: return "folder"
            case .apps: return "apps"
            case .alerts: return "notifications"
            case .mirror: return "photo_camera"
            case .settings: return "settings"
            }
        }
    }

    @State private var selection: Section = .home
    @State private var railExpanded: Bool = false
    @Namespace private var navNamespace

    private var activePalette: PixelPalette {
        env.theme.palette(forSystemColorScheme: systemColorScheme)
    }

    private var preferredScheme: ColorScheme? {
        switch env.theme.appearance {
        case .dark: return .dark
        case .light: return .light
        case .system: return nil
        }
    }

    var body: some View {
        let palette = activePalette
        HStack(spacing: 0) {
            navigationRail(palette: palette)

            ZStack(alignment: .topLeading) {
                palette.surface.ignoresSafeArea()

                Group {
                    switch selection {
                    case .home:
                        HomeView(onOpenFiles: { select(.files) }, onOpenAlerts: { select(.alerts) })
                    case .files:
                        FilesView()
                    case .apps:
                        AppsView()
                    case .alerts:
                        AlertsView()
                    case .mirror:
                        MirrorCameraView()
                    case .settings:
                        SettingsView()
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .background(palette.surface)
        .environment(\.pixelPalette, palette)
        .preferredColorScheme(preferredScheme)
        .onChange(of: env.theme.appearance) { _ in
            env.theme.applyWindowAppearances()
        }
        .onChange(of: env.theme.preset) { _ in
            env.theme.applyWindowAppearances()
        }
        .onChange(of: env.theme.dynamicFromNowPlaying) { enabled in
            if enabled {
                env.theme.updateFromMedia(isPlaying: env.telemetry.isPlaying, artworkJpeg: env.telemetry.media?.artworkJpeg)
            }
            env.theme.applyWindowAppearances()
        }
        .onAppear {
            PixelFonts.registerIfNeeded()
            env.theme.applyWindowAppearances()
        }
    }

    private func select(_ target: Section) {
        withAnimation(PixelMotion.spatial) {
            selection = target
        }
    }

    // MARK: - Pixel Navigation Rail

    @ViewBuilder
    private func navigationRail(palette: PixelPalette) -> some View {
        let width: CGFloat = railExpanded ? 216 : 84

        VStack(spacing: 0) {
            // Clear macOS window traffic lights cleanly in fullSizeContentView
            Spacer().frame(height: 38)

            // App mark + expand/collapse toggle
            HStack(spacing: 10) {
                ZStack {
                    Circle()
                        .fill(palette.surfaceContainer)
                        .frame(width: 40, height: 40)
                    PixelIcon("hub", size: 20, isFilled: true, weight: .medium)
                        .foregroundStyle(palette.primary)
                }

                if railExpanded {
                    Text("Conduit")
                        .font(PixelTypography.titleMedium)
                        .foregroundStyle(palette.onSurface)
                        .lineLimit(1)
                    Spacer(minLength: 0)
                }
            }
            .padding(.horizontal, railExpanded ? 16 : 0)
            .frame(maxWidth: .infinity, alignment: railExpanded ? .leading : .center)

            Button {
                withAnimation(PixelMotion.spatial) {
                    railExpanded.toggle()
                }
            } label: {
                HStack(spacing: 6) {
                    PixelIcon(railExpanded ? "left_panel_close" : "left_panel_open", size: 16, weight: .medium)
                    if railExpanded {
                        Text("Collapse")
                            .font(PixelTypography.labelSmall)
                    }
                }
                .foregroundStyle(palette.onSurfaceVariant)
                .padding(.horizontal, 10)
                .frame(height: 26)
                .background(palette.surfaceContainer, in: Capsule())
            }
            .buttonStyle(PixelTactileButtonStyle())
            .help(railExpanded ? "Collapse Navigation Rail" : "Expand Navigation Rail")
            .padding(.top, 10)
            .padding(.bottom, 16)

            // 6 Stacked Destinations
            VStack(spacing: railExpanded ? 6 : 12) {
                ForEach(Section.allCases) { item in
                    railItem(item, palette: palette)
                }
            }
            .padding(.horizontal, railExpanded ? 12 : 8)

            Spacer(minLength: 12)

            // Compact live battery & connection pill pinned at bottom
            railFooterPill(palette: palette)
                .padding(.horizontal, railExpanded ? 14 : 8)
                .padding(.bottom, 18)
        }
        .frame(width: width)
        .frame(maxHeight: .infinity)
        .background(palette.surfaceContainerLow)
    }

    @ViewBuilder
    private func railItem(_ item: Section, palette: PixelPalette) -> some View {
        let isSelected = selection == item
        let alertCount = item == .alerts ? env.notifications.active.count : 0

        Button {
            select(item)
        } label: {
            if railExpanded {
                HStack(spacing: 12) {
                    ZStack(alignment: .topTrailing) {
                        PixelIcon(item.icon, size: 20, isFilled: isSelected, weight: .medium)
                        if alertCount > 0 && !isSelected {
                            Circle()
                                .fill(palette.primaryContainer)
                                .frame(width: 7, height: 7)
                                .offset(x: 3, y: -2)
                        }
                    }
                    Text(item.rawValue)
                        .font(PixelTypography.labelLarge)
                        .lineLimit(1)
                    Spacer(minLength: 0)
                    if alertCount > 0 {
                        Text("\(alertCount)")
                            .font(PixelTypography.numeric(11, weight: .semibold))
                            .foregroundStyle(isSelected ? palette.onPrimaryContainer : palette.onSurfaceVariant)
                            .padding(.horizontal, 7)
                            .padding(.vertical, 2)
                            .background(
                                isSelected ? palette.onPrimaryContainer.opacity(0.14) : palette.surfaceContainerHigh,
                                in: Capsule()
                            )
                    }
                }
                .foregroundStyle(isSelected ? palette.onPrimaryContainer : palette.onSurfaceVariant)
                .padding(.horizontal, 14)
                .frame(height: 44)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background {
                    if isSelected {
                        Capsule()
                            .fill(palette.primaryContainer)
                            .matchedGeometryEffect(id: "navPill", in: navNamespace)
                    }
                }
            } else {
                VStack(spacing: 4) {
                    ZStack {
                        if isSelected {
                            Capsule()
                                .fill(palette.primaryContainer)
                                .frame(width: 56, height: 32)
                                .matchedGeometryEffect(id: "navPill", in: navNamespace)
                        }
                        ZStack(alignment: .topTrailing) {
                            PixelIcon(item.icon, size: 20, isFilled: isSelected, weight: .medium)
                                .foregroundStyle(isSelected ? palette.onPrimaryContainer : palette.onSurfaceVariant)
                            if alertCount > 0 && !isSelected {
                                Circle()
                                    .fill(palette.primaryContainer)
                                    .frame(width: 7, height: 7)
                                    .offset(x: 4, y: -2)
                            }
                        }
                    }
                    .frame(width: 56, height: 32)

                    Text(item.rawValue)
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(isSelected ? palette.onSurface : palette.onSurfaceVariant)
                        .multilineTextAlignment(.center)
                        .lineLimit(2)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .frame(maxWidth: .infinity)
            }
        }
        .buttonStyle(.plain)
        .contentShape(Rectangle())
    }

    @ViewBuilder
    private func railFooterPill(palette: PixelPalette) -> some View {
        let active = env.tunnel.state == .active
        let mounted = env.mounts.mountedURL != nil

        Group {
            if railExpanded {
                HStack(spacing: 8) {
                    Circle()
                        .fill(active ? palette.primaryContainer : palette.outline)
                        .frame(width: 8, height: 8)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(env.tunnel.deviceModel ?? (active ? "Connected" : "Offline"))
                            .font(PixelTypography.labelMedium)
                            .foregroundStyle(palette.onSurface)
                            .lineLimit(1)
                        HStack(spacing: 6) {
                            if let bat = env.telemetry.battery {
                                Text("\(bat.levelPct)%")
                                    .font(PixelTypography.numeric(11, weight: .medium))
                                    .foregroundStyle(palette.onSurfaceVariant)
                            } else {
                                Text(active ? "Tunnel active" : "Disconnected")
                                    .font(PixelTypography.labelSmall)
                                    .foregroundStyle(palette.onSurfaceVariant)
                            }
                            if mounted {
                                PixelIcon("folder_shared", size: 13, isFilled: true)
                                    .foregroundStyle(palette.primaryContainer)
                            }
                        }
                    }
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .background(palette.surfaceContainerHigh, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
            } else {
                HStack(spacing: 4) {
                    if let bat = env.telemetry.battery {
                        PixelIcon(bat.isCharging ? "battery_charging_full" : "battery_full", size: 15, isFilled: true)
                            .foregroundStyle(palette.primary)
                        Text("\(bat.levelPct)%")
                            .font(PixelTypography.numeric(11, weight: .semibold))
                            .foregroundStyle(palette.onSurface)
                    } else {
                        PixelIcon(active ? "link" : "link_off", size: 15, isFilled: active)
                            .foregroundStyle(active ? palette.primary : palette.outline)
                        Text(active ? "Live" : "Off")
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.onSurfaceVariant)
                    }
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 7)
                .background(palette.surfaceContainerHigh, in: Capsule())
            }
        }
    }
}
