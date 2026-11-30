import SwiftUI

/// Top-level workspace layout: `NavigationSplitView` with 6 sidebar sections and a compact footer.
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
            case .settings: return "gear"
            }
        }
    }

    @State private var selection: Section? = .home

    var body: some View {
        NavigationSplitView {
            List(Section.allCases, selection: $selection) { section in
                Label(section.rawValue, systemImage: section.icon)
                    .tag(section)
            }
            .listStyle(.sidebar)
            .navigationSplitViewColumnWidth(min: 180, ideal: 220, max: 280)
            .safeAreaInset(edge: .bottom) {
                sidebarFooter
            }
        } detail: {
            Group {
                switch selection {
                case .home: HomeView()
                case .files: FilesView()
                case .apps: AppsView()
                case .alerts: AlertsView()
                case .mirror: MirrorCameraView()
                case .settings: SettingsView()
                case .none: HomeView()
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    @ViewBuilder
    private var sidebarFooter: some View {
        HStack(spacing: 6) {
            Circle()
                .fill(env.tunnel.state == .active ? Color.green : Color.secondary)
                .frame(width: 8, height: 8)
            VStack(alignment: .leading, spacing: 1) {
                Text(env.tunnel.deviceModel ?? "No device")
                    .font(.caption)
                    .lineLimit(1)
                HStack(spacing: 4) {
                    if let bat = env.telemetry.battery {
                        Text("\(bat.levelPct)%")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                    if env.mounts.mountedURL != nil {
                        Image(systemName: "externaldrive.badge.checkmark")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            Spacer()
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
    }
}
