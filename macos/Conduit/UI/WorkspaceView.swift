import SwiftUI

/// PixelOS Material 3 Expressive workspace shell: full-bleed single-seed Monet canvas with a
/// floating capsule navigation bar and companion status pill pinned above the bottom edge.
struct WorkspaceView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.colorScheme) private var systemColorScheme
    @ObservedObject private var display = DisplayRefreshObserver.shared

    enum Section: String, CaseIterable, Identifiable {
        case home = "Home"
        case files = "Files"
        case apps = "Apps"
        case alerts = "Alerts"
        case activity = "Activity"
        case mirror = "Mirror & Camera"
        case settings = "Settings"

        var id: String { rawValue }

        var icon: String {
            switch self {
            case .home: return "home"
            case .files: return "folder"
            case .apps: return "apps"
            case .alerts: return "notifications"
            case .activity: return "history"
            case .mirror: return "photo_camera"
            case .settings: return "settings"
            }
        }

        var order: Int { Self.allCases.firstIndex(of: self) ?? 0 }
    }

    @State private var selection: Section
    /// +1 when moving to a destination further right in the pill, -1 when moving left.
    @State private var navDirection: CGFloat = 1

    /// A2: the view tree is rebuilt each time the window opens; it starts on the last section.
    init(initialSection: Section = .home) {
        _selection = State(initialValue: initialSection)
    }

    private var activePalette: PixelPalette {
        env.theme.palette(forSystemColorScheme: systemColorScheme)
    }

    private var preferredScheme: ColorScheme? {
        env.theme.preferredColorScheme
    }

    var body: some View {
        let palette = activePalette
        ZStack(alignment: .bottom) {
            palette.surface.ignoresSafeArea()

            ZStack {
                sectionContent(selection)
                    .id(selection)
                    .transition(tabTransition)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)

            PixelFloatingNavPill(
                selection: selection,
                alertCount: env.notifications.alerting.count,
                onSelect: select
            )
            .padding(.bottom, 18)
        }
        .background(palette.surface)
        .environment(\.pixelPalette, palette)
        .environment(\.pixelMotion, PixelMotionContext(
            isWindowVisible: display.isWindowVisible,
            reduceMotion: display.reduceMotion
        ))
        // Monet seed swatches and "Dynamic from Now Playing" hue shifts cross-fade every surface.
        .animation(PixelMotion.defaultEffects, value: palette)
        .preferredColorScheme(preferredScheme)
        .onChange(of: env.theme.dynamicSource) { source in
            if source == .nowPlaying {
                env.theme.updateFromMedia(isPlaying: env.telemetry.isPlaying, artworkJpeg: env.telemetry.media?.artworkJpeg)
            }
        }
        .onAppear {
            PixelFonts.registerIfNeeded()
            env.theme.applyWindowAppearances()
            PixelKeyboardModality.shared.installIfNeeded()
            env.commands.sectionDidAppear(selection)
            // A Go menu shortcut that opened the window.
            if let section = env.commands.takePendingSection() { select(section) }
        }
        // ⌘1–⌘6 and the other Go menu shortcuts while the window exists.
        .onReceive(env.commands.sectionRequests) { _ in
            if let section = env.commands.takePendingSection() { select(section) }
        }
    }

    @ViewBuilder
    private func sectionContent(_ section: Section) -> some View {
        switch section {
        case .home:
            HomeView(onOpenFiles: { select(.files) }, onOpenAlerts: { select(.alerts) })
        case .files:
            FilesView()
        case .apps:
            AppsView()
        case .alerts:
            AlertsView()
        case .activity:
            ActivityView(store: env.activity)
        case .mirror:
            MirrorCameraView()
        case .settings:
            SettingsView()
        }
    }

    /// Directional 10pt slide + cross-fade in, subtle depth fade out.
    private var tabTransition: AnyTransition {
        if PixelMotion.reduceMotion { return .opacity }
        return .asymmetric(
            insertion: .offset(x: 10 * navDirection).combined(with: .opacity),
            removal: .scale(scale: 0.985).combined(with: .opacity)
        )
    }

    private func select(_ target: Section) {
        guard target != selection else { return }
        env.commands.sectionDidAppear(target)
        navDirection = target.order >= selection.order ? 1 : -1
        withAnimation(PixelMotion.slowSpatial) {
            selection = target
        }
    }
}
