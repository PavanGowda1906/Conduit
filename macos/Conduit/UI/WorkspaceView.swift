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

    /// Only the guide is of use until a phone is paired, whatever was open before.
    private var isNew: Bool { env.homePage == .guide }

    var body: some View {
        let section = isNew ? .home : selection
        ZStack(alignment: .bottom) {
            ZStack {
                sectionContent(section)
                    .id(section)
                    .transition(tabTransition)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)

            if env.pairing.isPaired {
                PixelFloatingNavPill(
                    selection: section,
                    alertCount: env.notifications.alerting.count,
                    onSelect: select
                )
                .modifier(SolidSurfaces())
                .padding(.horizontal, 12)
                .padding(.bottom, 18)
                .transition(PixelMotion.reduceMotion ? .opacity : .move(edge: .bottom).combined(with: .opacity))
            }

            CommandBarHost(commands: env.commands)
        }
        .animation(PixelMotion.defaultSpatial, value: env.pairing.isPaired)
        .onChange(of: isNew) { if $0 { select(.home) } }
        .onAppear {
            env.commands.sectionDidAppear(isNew ? .home : selection)
            // A Go menu shortcut that opened the window.
            if let section = env.commands.takePendingSection() { select(section) }
        }
        // After an update, once the window stands.
        .task {
            guard env.whatsNew.isDue else { return }
            try? await Task.sleep(for: .milliseconds(700))
            if !Task.isCancelled, env.commands.sheet == nil { env.commands.sheet = .whatsNew }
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
    /// The old page is gone before the new one shows: two pages of text through each other cannot be read.
    private var tabTransition: AnyTransition {
        let leave = AnyTransition.opacity.animation(.easeOut(duration: 0.07))
        let arrive = AnyTransition.opacity.animation(.easeOut(duration: 0.16).delay(0.07))
        guard !PixelMotion.reduceMotion else { return .asymmetric(insertion: arrive, removal: leave) }
        return .asymmetric(insertion: .offset(x: 10 * navDirection).combined(with: arrive), removal: leave)
    }

    private func select(_ target: Section) {
        guard target != selection, !isNew || target == .home else { return }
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
        case .mirror: return "smartphone"
        case .activity: return "history"
        }
    }
}
