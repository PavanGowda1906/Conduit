import ConduitHelpers
import SwiftUI

/// PixelOS Material 3 Expressive workspace shell: full-bleed single-seed Monet canvas with a
/// floating capsule navigation bar and companion status pill pinned above the bottom edge.
struct WorkspaceView: View {
    @EnvironmentObject private var env: AppEnvironment

    typealias Section = WorkspaceSection

    @State private var selection: Section
    /// +1 when moving to a destination further right in the pill, -1 when moving left.
    @State private var navDirection: CGFloat = 1

    /// A2: the view tree is rebuilt each time the window opens; it starts on the last section.
    init(initialSection: Section = .home) {
        _selection = State(initialValue: initialSection)
    }

    var body: some View {
        ZStack(alignment: .bottom) {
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
            .modifier(SolidSurfaces())
            .padding(.bottom, 18)

            CommandBarHost(commands: env.commands)
        }
        .onAppear {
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
            HomeView(onOpenFiles: { select(.files) }, onOpenAlerts: { select(.alerts) },
                     onOpenSettings: { env.commands.openSettings() })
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

extension WorkspaceSection {
    var icon: String {
        switch self {
        case .home: return "home"
        case .files: return "folder"
        case .apps: return "apps"
        case .alerts: return "notifications"
        case .mirror: return "photo_camera"
        case .activity: return "history"
        }
    }
}
