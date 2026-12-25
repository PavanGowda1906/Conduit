import AppKit
import ConduitHelpers
import SwiftUI

/// One App Drawer tile.
struct AppDrawerEntry: Identifiable, Equatable {
    let package: String
    let label: String
    let icon: NSImage?
    /// Preinstalled (FLAG_SYSTEM): Settings, File Manager, Camera, Clock, ...
    let isSystem: Bool
    let category: AppCategory
    /// Computed once per catalog change.
    let searchKey: AppSearchKey

    var id: String { package }

    static func == (a: AppDrawerEntry, b: AppDrawerEntry) -> Bool {
        a.package == b.package && a.label == b.label && a.isSystem == b.isSystem && a.category == b.category
            && a.searchKey == b.searchKey
            && a.icon === b.icon
    }
}

/// What the App Drawer's tiles do. Implemented by `PcModeTaskbarController`.
@MainActor
protocol AppDrawerActions: AnyObject {
    /// Opens the app as a freeform window, or focuses its window when it already runs.
    func launchFromDrawer(_ package: String)
    func togglePinFromDrawer(_ package: String)
    func toggleDesktopIcon(_ package: String)
}

/// State the App Drawer renders. Values are only assigned when they change.
@MainActor
final class AppDrawerModel: ObservableObject {
    /// Launchable phone apps, label order.
    @Published var apps: [AppDrawerEntry] = []
    /// `AppCatalogStore.apps.count`.
    @Published var installedCount = 0
    @Published var query = ""
    /// All (user and system apps), Pinned, or System.
    @Published var filter: AppDrawerFilter = .all
    /// One group of apps within the filter.
    @Published var category: AppCategory?
    /// Latest first (`RecentApps`).
    @Published var recent: [String] = []
    @Published var pinned: Set<String> = []
    @Published var pinnedFull = false
    /// Apps with an icon on the desktop; nil where there are no icons.
    @Published var onDesktop: Set<String>?
    @Published var isLoading = false
    /// The catalog's last error (not connected, phone too old, ...).
    @Published var catalogError: String?
    /// The drawer's shortcut (`⌃⌥Space` by default); nil hides the key chip.
    @Published var shortcutLabel: String?
    /// The drawer's shortcut could not be registered; the key chip says why.
    @Published var shortcutNote: String?
    /// Drawer size: about 80% x 75% of the PC Mode area, capped at 1040 x 680.
    @Published var size = CGSize(width: 960, height: 640)
    /// Bumped on every open, so the search field takes focus again.
    @Published var openCount = 0

    weak var actions: AppDrawerActions?

    func set<Value: Equatable>(_ keyPath: ReferenceWritableKeyPath<AppDrawerModel, Value>, _ value: Value) {
        if self[keyPath: keyPath] != value { self[keyPath: keyPath] = value }
    }

    /// The tiles for the current query and filter, the best match first.
    var visibleApps: [AppDrawerEntry] {
        let filter = self.filter
        let pinned = self.pinned
        let category = self.category
        let shown = filter == .all && category == nil ? apps : apps.filter {
            filter.includes(isPinned: pinned.contains($0.package), isSystem: $0.isSystem)
                && (category == nil || $0.category == category)
        }
        return AppDrawerSearch.search(shown, query: query, recent: recent, key: \.searchKey, package: \.package)
    }

    /// The groups that have apps.
    var categories: [AppCategory] {
        let present = Set(apps.map(\.category))
        return AppCategory.allCases.filter(present.contains)
    }

    /// Above the whole list only: a search or a filter shows what was asked for.
    var recentApps: [AppDrawerEntry] {
        guard filter == .all, category == nil, AppDrawerSearch.terms(query).isEmpty else { return [] }
        return recent.compactMap { package in apps.first { $0.package == package } }
    }

    /// Apps the System chip shows.
    var systemCount: Int { apps.reduce(0) { $0 + ($1.isSystem ? 1 : 0) } }
}

/// The Stitch App Drawer: "All Apps · N installed" and the search pill on top, an All / Pinned /
/// System filter (All lists user and system apps), and a grid of the phone's apps. Click opens an
/// app (Return opens the best match), right-click pins it to the taskbar. Shown in a key-capable
/// `TaskbarPopoverPanel` centred over the PC Mode area; Esc or a click outside closes it. Observes
/// only `AppDrawerModel`.
struct AppDrawerView: View {
    @ObservedObject var model: AppDrawerModel
    @FocusState private var searchFocused: Bool

    enum Metrics {
        static let searchWidth: CGFloat = 320
        /// In a small drawer.
        static let searchMinimum: CGFloat = 150
        static let searchHeight: CGFloat = 40
        static let tile: CGFloat = 56
        static let icon: CGFloat = 36
        /// 7 columns at the 1040 pt cap, as in the Stitch grid.
        static let columnMinimum: CGFloat = 112
        static let columnSpacing: CGFloat = PcModeStyle.spaceLG
        static let rowSpacing: CGFloat = PcModeStyle.spaceXL
    }

    /// Stitch's drawer scrim (`bg-surface/80` over the wallpaper): a near-black fill over the
    /// panel's single blur, so the #18181B tiles and search pill keep their Stitch contrast.
    private static let surfaceFill = PcModeStyle.surface.opacity(0.9)

    var body: some View {
        let visible = model.visibleApps
        VStack(alignment: .leading, spacing: PcModeStyle.spaceXL) {
            header(firstMatch: visible.first)
            if !model.apps.isEmpty { categoryChips }
            content(visible)
        }
        .padding(PcModeStyle.spaceXL)
        .frame(width: model.size.width, height: model.size.height, alignment: .topLeading)
        .background(Self.surfaceFill)
        .clipShape(RoundedRectangle(cornerRadius: PcModeStyle.radiusXL, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: PcModeStyle.radiusXL, style: .continuous)
                .strokeBorder(PcModeStyle.outline, lineWidth: 1)
        )
        .environment(\.colorScheme, .dark)
        .onAppear { focusSearch() }
        .onChange(of: model.openCount) { _ in focusSearch() }
    }

    private func focusSearch() {
        searchFocused = true
        // The panel becomes key in the same turn it is shown; try again once it is.
        Task { @MainActor in searchFocused = true }
    }

    // MARK: Header

    private func header(firstMatch: AppDrawerEntry?) -> some View {
        HStack(spacing: PcModeStyle.spaceLG) {
            HStack(alignment: .firstTextBaseline, spacing: PcModeStyle.spaceSM) {
                Text("All Apps")
                    .font(PcModeStyle.titleMd)
                    .foregroundColor(PcModeStyle.onSurface)
                Text("·")
                    .font(PcModeStyle.monoSm)
                    .foregroundColor(PcModeStyle.onSurfaceVariant)
                Text("\(model.installedCount) installed")
                    .font(PcModeStyle.monoSm)
                    .foregroundColor(PcModeStyle.onSurfaceVariant)
            }
            .fixedSize()
            Spacer(minLength: PcModeStyle.spaceLG)
            filterChips
            searchPill(firstMatch: firstMatch)
        }
    }

    private var filterChips: some View {
        HStack(spacing: PcModeStyle.spaceXS) {
            ForEach(AppDrawerFilter.allCases, id: \.self) { filter in
                AppDrawerChip(title: chipTitle(filter), isActive: model.filter == filter) { model.filter = filter }
            }
        }
        .padding(PcModeStyle.spaceXS)
        .frame(height: Metrics.searchHeight)
        .background(Capsule().fill(PcModeStyle.container))
        .overlay(Capsule().strokeBorder(PcModeStyle.outline, lineWidth: 1))
        .fixedSize()
        .animation(PixelMotion.defaultEffects, value: model.filter)
    }

    /// One line that scrolls sideways. A second click on a group shows all apps again.
    private var categoryChips: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: PcModeStyle.spaceXS) {
                ForEach(model.categories, id: \.self) { category in
                    AppDrawerChip(title: category.title, isActive: model.category == category) {
                        model.category = model.category == category ? nil : category
                    }
                }
            }
        }
        .padding(.top, -PcModeStyle.spaceSM)
        .animation(PixelMotion.defaultEffects, value: model.category)
    }

    private func chipTitle(_ filter: AppDrawerFilter) -> String {
        switch filter {
        case .all: return filter.title
        case .pinned: return model.pinned.isEmpty ? filter.title : "\(filter.title) \(model.pinned.count)"
        case .system:
            let n = model.systemCount
            return n == 0 ? filter.title : "\(filter.title) \(n)"
        }
    }

    private func searchPill(firstMatch: AppDrawerEntry?) -> some View {
        HStack(spacing: PcModeStyle.spaceSM) {
            PixelIcon("search", size: 18)
                .foregroundColor(PcModeStyle.onSurfaceVariant)
            TextField("Search apps…", text: $model.query,
                      prompt: Text("Search apps…").foregroundColor(PcModeStyle.onSurfaceVariant))
                .textFieldStyle(.plain)
                .font(PcModeStyle.bodyMd)
                .foregroundColor(PcModeStyle.onSurface)
                .focused($searchFocused)
                .onSubmit {
                    if let firstMatch { model.actions?.launchFromDrawer(firstMatch.package) }
                }
                .accessibilityLabel("Search apps")
            if !model.query.isEmpty {
                Button {
                    model.query = ""
                    searchFocused = true
                } label: {
                    PixelIcon("close", size: 14)
                        .foregroundColor(PcModeStyle.onSurfaceVariant)
                        .frame(width: 20, height: 20)
                }
                .buttonStyle(PcModeFlatButtonStyle())
                .help("Clear search")
                .accessibilityLabel("Clear search")
            }
            if let shortcut = model.shortcutLabel {
                Text(shortcut)
                    .font(PcModeStyle.monoSm)
                    .foregroundColor(PcModeStyle.onSurfaceVariant)
                    .padding(.horizontal, PcModeStyle.spaceSM)
                    .padding(.vertical, 2)
                    .background(Capsule().fill(PcModeStyle.containerHigh))
                    .overlay(Capsule().strokeBorder(PcModeStyle.outline, lineWidth: 1))
                    .opacity(model.shortcutNote == nil ? 1 : 0.45)
                    .fixedSize()
                    .help(model.shortcutNote ?? "Open or close the App Drawer")
            }
        }
        .padding(.horizontal, PcModeStyle.spaceMD)
        .frame(minWidth: Metrics.searchMinimum, maxWidth: Metrics.searchWidth)
        .frame(height: Metrics.searchHeight)
        .background(Capsule().fill(PcModeStyle.container))
        .overlay(Capsule().strokeBorder(PcModeStyle.outline, lineWidth: 1))
    }

    // MARK: Grid and empty states

    @ViewBuilder
    private func content(_ visible: [AppDrawerEntry]) -> some View {
        if model.apps.isEmpty {
            if model.isLoading {
                AppDrawerEmptyState(title: "Loading the phone's apps…", detail: nil, showsProgress: true)
            } else {
                AppDrawerEmptyState(title: "Connect Conduit on the phone to list its apps",
                                    detail: model.catalogError, showsProgress: false)
            }
        } else if visible.isEmpty {
            let noQuery = AppDrawerSearch.terms(model.query).isEmpty
            if let category = model.category, noQuery, model.filter != .all {
                AppDrawerEmptyState(title: "No \(model.filter.title.lowercased()) apps in \(category.title)", detail: nil,
                                    showsProgress: false)
            } else if model.filter == .pinned && noQuery {
                AppDrawerEmptyState(title: "No pinned apps yet",
                                    detail: "Right-click an app and choose Pin to Taskbar.", showsProgress: false)
            } else if model.filter == .system && noQuery {
                AppDrawerEmptyState(title: "No system apps listed",
                                    detail: "Refresh the app list from the Apps tab.", showsProgress: false)
            } else {
                AppDrawerEmptyState(title: "No apps match “\(model.query.trimmingCharacters(in: .whitespaces))”",
                                    detail: model.category.map { "Only \($0.title) is shown." }
                                        ?? (model.filter == .pinned ? "Only pinned apps are shown."
                                        : model.filter == .system ? "Only system apps are shown." : nil),
                                    showsProgress: false)
            }
        } else {
            let recent = model.recentApps
            ScrollView(.vertical, showsIndicators: false) {
                VStack(alignment: .leading, spacing: PcModeStyle.spaceLG) {
                    if !recent.isEmpty {
                        sectionTitle("Recent")
                        grid(Array(recent.prefix(recentColumns)))
                        sectionTitle("All")
                    }
                    grid(visible)
                }
                .padding(.vertical, PcModeStyle.spaceXS)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    /// One row: as many columns as the grid makes in this width.
    private var recentColumns: Int {
        let width = model.size.width - 2 * PcModeStyle.spaceXL
        return max(1, Int((width + Metrics.columnSpacing) / (Metrics.columnMinimum + Metrics.columnSpacing)))
    }

    private func sectionTitle(_ title: String) -> some View {
        Text(title)
            .font(PcModeStyle.labelMd)
            .foregroundColor(PcModeStyle.onSurfaceVariant)
    }

    private func grid(_ entries: [AppDrawerEntry]) -> some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: Metrics.columnMinimum), spacing: Metrics.columnSpacing)],
                  spacing: Metrics.rowSpacing) {
            ForEach(entries) { entry in
                AppDrawerTile(entry: entry, isPinned: model.pinned.contains(entry.package),
                              pinnedFull: model.pinnedFull,
                              isOnDesktop: model.onDesktop.map { $0.contains(entry.package) }, actions: model.actions)
            }
        }
    }
}

// MARK: - Pieces

/// All / Pinned filter chip: white pill when active, flat otherwise.
private struct AppDrawerChip: View {
    let title: String
    let isActive: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(PcModeStyle.labelMd)
                .foregroundColor(isActive ? PcModeStyle.onActive : PcModeStyle.onSurfaceVariant)
                .padding(.horizontal, PcModeStyle.spaceMD)
                .frame(height: 32)
        }
        .buttonStyle(PcModeFlatButtonStyle(resting: isActive ? PcModeStyle.active : .clear, showsHover: !isActive))
        .accessibilityAddTraits(isActive ? .isSelected : [])
    }
}

/// A 56 pt rounded tile with the app's launcher icon and its label. Hover changes only the tile's
/// fill (no scaling). A small white dot marks apps pinned to the taskbar.
private struct AppDrawerTile: View {
    let entry: AppDrawerEntry
    let isPinned: Bool
    let pinnedFull: Bool
    /// nil: the desktop has no icons.
    let isOnDesktop: Bool?
    weak var actions: AppDrawerActions?
    @State private var hovering = false

    var body: some View {
        Button {
            actions?.launchFromDrawer(entry.package)
        } label: {
            VStack(spacing: PcModeStyle.spaceSM) {
                TaskbarAppIcon(icon: entry.icon, size: AppDrawerView.Metrics.icon)
                    .frame(width: AppDrawerView.Metrics.tile, height: AppDrawerView.Metrics.tile)
                    .background(
                        RoundedRectangle(cornerRadius: PcModeStyle.radiusLG, style: .continuous)
                            .fill(hovering ? PcModeStyle.containerHover : PcModeStyle.container)
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: PcModeStyle.radiusLG, style: .continuous)
                            .strokeBorder(PcModeStyle.outline, lineWidth: 1)
                    )
                    .overlay(alignment: .topTrailing) {
                        if isPinned {
                            Circle()
                                .fill(PcModeStyle.active)
                                .frame(width: 6, height: 6)
                                .padding(6)
                        }
                    }
                Text(entry.label)
                    .font(PcModeStyle.labelMd)
                    .foregroundColor(PcModeStyle.onSurface)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .frame(maxWidth: .infinity)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .animation(PixelMotion.fastEffects, value: hovering)
        .help(isPinned ? "\(entry.label) (pinned to the taskbar)" : entry.label)
        .accessibilityLabel(isPinned ? "\(entry.label), pinned" : entry.label)
        .contextMenu { menu }
    }

    @ViewBuilder private var menu: some View {
        if isPinned {
            Button("Unpin from Taskbar") { actions?.togglePinFromDrawer(entry.package) }
        } else if pinnedFull {
            Button("Pinned apps full") {}
                .disabled(true)
        } else {
            Button("Pin to Taskbar") { actions?.togglePinFromDrawer(entry.package) }
        }
        if let isOnDesktop {
            Button(isOnDesktop ? "Remove from Desktop" : "Add to Desktop") { actions?.toggleDesktopIcon(entry.package) }
        }
    }
}

private struct AppDrawerEmptyState: View {
    let title: String
    let detail: String?
    let showsProgress: Bool

    var body: some View {
        VStack(spacing: PcModeStyle.spaceSM) {
            if showsProgress {
                ProgressView()
                    .controlSize(.small)
                    .padding(.bottom, PcModeStyle.spaceXS)
            } else {
                PixelIcon("apps", size: 28)
                    .foregroundColor(PcModeStyle.onSurfaceVariant)
                    .padding(.bottom, PcModeStyle.spaceXS)
            }
            Text(title)
                .font(PcModeStyle.titleSm)
                .foregroundColor(PcModeStyle.onSurface)
                .multilineTextAlignment(.center)
            if let detail, !detail.isEmpty {
                Text(detail)
                    .font(PcModeStyle.bodyMd)
                    .foregroundColor(PcModeStyle.onSurfaceVariant)
                    .multilineTextAlignment(.center)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
