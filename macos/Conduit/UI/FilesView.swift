import ConduitHelpers
import SwiftUI
import UniformTypeIdentifiers

/// PixelOS Files & Media browser: horizontal filter chips (Browse + 7 Media categories),
/// Privacy Blur, Transfer History sheet, breadcrumbs, segmented file rows, 20pt rounded
/// media thumbnail grid, drag-and-drop upload, and bottom-right PixelFAB.
struct FilesView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.pixelPalette) private var palette
    @Environment(\.pixelSolidPalette) private var solidPalette
    @Environment(\.pixelGlass) private var glass

    enum FilterTab: Equatable, Hashable {
        case browse
        case media(MediaCategory)
    }

    @State private var selectedTab: FilterTab = .browse
    @State private var showNewFolderSheet = false
    @State private var newFolderName = ""
    @State private var showTransferHistory = false
    @State private var renameItem: FileItem?
    @State private var renameText = ""
    @State private var deleteItem: FileItem?
    @State private var isDropTargeted = false
    /// Focus Search (⌘F) puts the cursor in the search pill (both tabs show one).
    @FocusState private var searchFocused: Bool

    private func focusSearchSoon() {
        DispatchQueue.main.async { searchFocused = true }
    }

    private var isBrowse: Bool { selectedTab == .browse }

    var body: some View {
        ZStack(alignment: .bottomTrailing) {
            VStack(alignment: .leading, spacing: 16) {
                headerBar
                filterChipsRow

                if let s = env.fileBrowser.storage, !s.allFilesAccess, env.tunnel.state == .active {
                    allFilesBanner
                }

                if isBrowse {
                    browseUtilityBar
                    browseContent
                } else {
                    mediaUtilityBar
                    mediaContent
                }
            }
            .padding(.horizontal, 28)
            .padding(.top, 20)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .onReceive(env.commands.requests) { request in
                if request == .focusSearch(.workspace), env.commands.takePendingFocusSearch(in: .workspace) { searchFocused = true }
            }

            if isBrowse && env.tunnel.state == .active {
                HStack(spacing: 12) {
                    PixelFAB(title: "New Folder", icon: "create_new_folder", tonal: true) {
                        showNewFolderSheet = true
                    }
                    PixelFAB(title: "Upload", icon: "upload_file") {
                        env.fileBrowser.upload(to: env.fileBrowser.currentPath)
                    }
                }
                .modifier(SolidSurfaces())
                .padding(.trailing, 28)
                .padding(.bottom, PixelLayout.floatingNavClearance + 4)
                .transition(PixelMotion.reduceMotion
                    ? .opacity
                    : .scale(scale: 0.8, anchor: .bottomTrailing).combined(with: .opacity))
            }
        }
        .animation(PixelMotion.defaultSpatial, value: isBrowse && env.tunnel.state == .active)
        // Privacy Blur cross-fades thumbnails, names and paths on default effects.
        .animation(PixelMotion.defaultEffects, value: env.fileBrowser.privacyBlurEnabled)
        .onDrop(of: [.fileURL], isTargeted: $isDropTargeted) { providers in
            handleDrop(providers)
        }
        .overlay {
            if isDropTargeted {
                RoundedRectangle(cornerRadius: 24, style: .continuous)
                    .strokeBorder(palette.primaryContainer, style: StrokeStyle(lineWidth: 2.5, dash: [8, 6]))
                    .background(palette.primaryContainer.opacity(0.08), in: RoundedRectangle(cornerRadius: 24, style: .continuous))
                    .overlay {
                        VStack(spacing: 8) {
                            PixelIcon("cloud_upload", size: 36, isFilled: true)
                                .foregroundStyle(palette.primaryContainer)
                            Text("Drop files to upload to \(env.fileBrowser.currentPath)")
                                .font(PixelTypography.titleMedium)
                                .foregroundStyle(palette.onSurface)
                        }
                        .padding(24)
                        .background((solidPalette ?? palette).surfaceContainerHigh, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
                    }
                    .padding(20)
                    .allowsHitTesting(false)
            }
        }
        .onAppear {
            // R-43: a tab switch reuses what this session already listed.
            if env.tunnel.state == .active {
                env.fileBrowser.loadIfStale()
                env.fileBrowser.loadStorageSummaryIfStale()
            }
            if env.commands.takePendingFocusSearch(in: .workspace) { focusSearchSoon() }
        }
        .onChange(of: env.fileBrowser.searchFilter) { _ in
            env.fileBrowser.searchQueryChanged(inMedia: !isBrowse)
        }
        .sheet(isPresented: $showNewFolderSheet) { newFolderSheet.modifier(SolidInGlass()) }
        .sheet(isPresented: $showTransferHistory) { transferHistorySheet.modifier(SolidInGlass()) }
        .alert("Rename", isPresented: .init(
            get: { renameItem != nil },
            set: { if !$0 { renameItem = nil } }
        )) {
            TextField("New name", text: $renameText)
            Button("Rename") {
                if let item = renameItem {
                    env.fileBrowser.rename(item: item, to: renameText)
                    renameItem = nil
                }
            }
            Button("Cancel", role: .cancel) { renameItem = nil }
        }
        .alert("Delete", isPresented: .init(
            get: { deleteItem != nil },
            set: { if !$0 { deleteItem = nil } }
        )) {
            Button("Delete", role: .destructive) {
                if let item = deleteItem {
                    env.fileBrowser.delete(item: item)
                    deleteItem = nil
                }
            }
            Button("Cancel", role: .cancel) { deleteItem = nil }
        } message: {
            if let item = deleteItem {
                Text("Delete \"\(item.name)\"? This cannot be undone.")
            }
        }
    }

    // MARK: - Header & Filter Chips

    @ViewBuilder
    private var headerBar: some View {
        HStack(alignment: .center, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Files")
                    .font(PixelTypography.headlineMedium)
                    .foregroundStyle(palette.onSurface)

                if let s = env.fileBrowser.storage {
                    Text("\(FormatHelpers.formatBytes(s.freeBytes)) free of \(FormatHelpers.formatBytes(s.totalBytes))")
                        .font(PixelTypography.numeric(13, weight: .medium))
                        .foregroundStyle(palette.onSurfaceVariant)
                        .pixelNumericTransition(value: s.freeBytes)
                } else {
                    Text(env.tunnel.state == .active ? "Loading storage…" : "Connect your phone to browse storage")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
            }

            Spacer()

            if env.fileBrowser.isTransferring {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.small)
                    Text("Transferring…")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.primary)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .background(palette.surfaceContainerHigh, in: Capsule())
            }

            PixelFilterChip(
                "Privacy Blur",
                icon: env.fileBrowser.privacyBlurEnabled ? "visibility_off" : "visibility",
                isSelected: env.fileBrowser.privacyBlurEnabled,
                showCheckmarkWhenSelected: false
            ) {
                env.fileBrowser.privacyBlurEnabled.toggle()
            }
            .help("Blur thumbnails, filenames, and paths")

            PixelPillButton(
                "Transfer History",
                icon: "history",
                role: .tonal,
                height: 36
            ) {
                showTransferHistory = true
            }

            mountActionPill
        }
    }

    @ViewBuilder
    private var mountActionPill: some View {
        let mounted = env.mounts.mountedURL != nil
        HStack(spacing: 8) {
            PixelPillButton(
                mounted ? "Eject" : "Mount",
                icon: mounted ? "eject" : "folder_shared",
                role: mounted ? .primary : .tonal,
                height: 36
            ) {
                if mounted { env.mounts.unmount() } else { env.mounts.mount() }
            }
            .disabled(env.mounts.isBusy || (!mounted && env.tunnel.state != .active))

            if mounted {
                PixelPillButton("Finder", icon: "folder_open", role: .tonal, height: 36) {
                    env.mounts.openInFinder()
                }
            }
        }
    }

    @ViewBuilder
    private var filterChipsRow: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            PixelGlideScope("files.filter") {
                HStack(spacing: 8) {
                    PixelFilterChip("Browse", icon: "folder_open", isSelected: selectedTab == .browse) {
                        selectedTab = .browse
                        if env.tunnel.state == .active {
                            env.fileBrowser.loadDirectory()
                        }
                        // The query may have changed on a media tab.
                        env.fileBrowser.searchQueryChanged(inMedia: false)
                    }

                    ForEach(mediaCategoryList, id: \.0) { cat, label, icon in
                        PixelFilterChip(label, icon: icon, isSelected: selectedTab == .media(cat)) {
                            selectedTab = .media(cat)
                            env.fileBrowser.mediaCategory = cat
                            env.fileBrowser.loadMedia()
                        }
                    }
                }
                .padding(.vertical, 2)
            }
        }
    }

    @ViewBuilder
    private var allFilesBanner: some View {
        HStack(spacing: 10) {
            PixelIcon("shield", size: 18, isFilled: true)
                .foregroundStyle(palette.onErrorContainer)
            Text("All Files Access is disabled on the phone. Enable it in Conduit on Android to browse files.")
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onErrorContainer)
            Spacer()
            PixelPillButton("Refresh", icon: "refresh", role: .surface, height: 32) {
                env.fileBrowser.refresh()
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .pixelSurface(palette.errorContainer, in: RoundedRectangle(cornerRadius: 18, style: .continuous), tone: .error)
    }

    // MARK: - Browse Mode

    @ViewBuilder
    private var browseUtilityBar: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                breadcrumbs
                Spacer(minLength: 12)
                searchScopeMenu
                searchPill
                sortMenu
                refreshButton {
                    env.fileBrowser.refresh()
                }
            }
            searchStatusLine
        }
    }

    /// Whole Phone (default) asks the phone to walk all of its storage; This Folder filters the
    /// open folder instantly.
    @ViewBuilder
    private var searchScopeMenu: some View {
        let scope = env.fileBrowser.searchScope
        Menu {
            ForEach(FileBrowserStore.SearchScope.allCases, id: \.self) { option in
                Button {
                    env.fileBrowser.setSearchScope(option)
                } label: {
                    if option == scope {
                        Label(option.rawValue, systemImage: "checkmark")
                    } else {
                        Text(option.rawValue)
                    }
                }
            }
        } label: {
            HStack(spacing: 5) {
                PixelIcon(scope == .phone ? "smartphone" : "folder", size: 16)
                Text(scope.rawValue)
                    .font(PixelTypography.labelMedium)
            }
            .foregroundStyle(palette.onSurface)
            .padding(.horizontal, 12)
            .frame(height: 36)
            .pixelSurface(palette.surfaceContainer, in: Capsule(), isControl: true)
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .fixedSize()
        .help("Where to search")
    }

    @ViewBuilder
    private var searchStatusLine: some View {
        let store = env.fileBrowser
        let text: String? = {
            guard store.searchScope == .phone, FileSearch.normalizedQuery(store.searchFilter) != nil else { return nil }
            guard FileSearch.isPhoneQuery(store.searchFilter) else {
                return "Type at least \(FileSearch.minimumQueryLength) characters to search the whole phone. Showing matches in this folder."
            }
            switch store.searchState {
            case .idle: return nil
            case .searching: return "Searching the phone…"
            case .done(let count, let truncated):
                if truncated {
                    return "Showing the first \(count) matches. Type more to narrow the search."
                }
                return count == 1 ? "1 match on the phone" : "\(count) matches on the phone"
            case .unsupported:
                return "Whole-phone search needs the updated Conduit phone app. Showing matches in this folder."
            case .failed(let message):
                return "Search failed: \(message)"
            }
        }()
        if let text {
            HStack(spacing: 8) {
                if store.searchState == .searching {
                    ProgressView().controlSize(.small)
                } else {
                    PixelIcon("search", size: 14)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                Text(text)
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
                    .lineLimit(1)
            }
            .transition(.opacity)
        }
    }

    @ViewBuilder
    private var breadcrumbs: some View {
        let crumbs = FormatHelpers.breadcrumbs(for: env.fileBrowser.currentPath)
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 4) {
                Button {
                    env.fileBrowser.navigateUp()
                } label: {
                    PixelSurfaceFill(palette.surfaceContainerHigh, in: Circle(), isControl: true)
                        .frame(width: 32, height: 32)
                        .overlay {
                            PixelIcon("chevron_left", size: 18)
                                .foregroundStyle(palette.onSurface)
                        }
                }
                .buttonStyle(PixelTactileButtonStyle())
                .disabled(env.fileBrowser.currentPath == "/")
                .opacity(env.fileBrowser.currentPath == "/" ? 0.4 : 1)
                .help("Up")

                ForEach(Array(crumbs.enumerated()), id: \.offset) { index, crumb in
                    if index > 0 {
                        PixelIcon("chevron_right", size: 14)
                            .foregroundStyle(palette.outline)
                    }
                    let isLast = index == crumbs.count - 1
                    Button {
                        env.fileBrowser.navigate(to: crumb.path)
                    } label: {
                        Text(crumb.label)
                            .font(PixelTypography.labelMedium)
                            .foregroundStyle(isLast ? palette.onPrimaryContainer : palette.onSurface)
                            .padding(.horizontal, 12)
                            .frame(height: 30)
                            .background(isLast ? palette.primaryContainer : palette.surfaceContainer, in: Capsule())
                            .blur(radius: (index > 0 && env.fileBrowser.privacyBlurEnabled) ? 6 : 0)
                    }
                    .buttonStyle(PixelTactileButtonStyle())
                }
            }
        }
        .frame(maxWidth: 460, alignment: .leading)
    }

    @ViewBuilder
    private var searchPill: some View {
        HStack(spacing: 8) {
            PixelIcon("search", size: 17)
                .foregroundStyle(palette.onSurfaceVariant)
            TextField(isBrowse && env.fileBrowser.searchScope == .phone ? "Search phone…" : "Search files…", text: Binding(
                get: { env.fileBrowser.searchFilter },
                set: { env.fileBrowser.searchFilter = $0 }
            ))
            .textFieldStyle(.plain)
            .font(PixelTypography.bodyMedium)
            .foregroundStyle(palette.onSurface)
            .focused($searchFocused)
            if !env.fileBrowser.searchFilter.isEmpty {
                Button {
                    env.fileBrowser.clearSearch()
                } label: {
                    PixelIcon("close", size: 15)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                .buttonStyle(PixelPlainButtonStyle(focusShape: .circle))
            }
        }
        .padding(.horizontal, 14)
        .frame(width: 220, height: 36)
        .pixelSurface(palette.surfaceContainerLow, in: Capsule())
    }

    @ViewBuilder
    private var sortMenu: some View {
        Menu {
            ForEach(FileBrowserStore.SortKey.allCases, id: \.self) { key in
                Button {
                    env.fileBrowser.toggleSort(key)
                } label: {
                    if env.fileBrowser.sortKey == key {
                        Text("\(key.rawValue) (\(env.fileBrowser.sortOrder == .ascending ? "↑" : "↓"))")
                    } else {
                        Text(key.rawValue)
                    }
                }
            }
        } label: {
            HStack(spacing: 5) {
                PixelIcon("swap_vert", size: 17)
                Text(env.fileBrowser.sortKey.rawValue)
                    .font(PixelTypography.labelMedium)
            }
            .foregroundStyle(palette.onSurface)
            .padding(.horizontal, 12)
            .frame(height: 36)
            .pixelSurface(palette.surfaceContainer, in: Capsule(), isControl: true)
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .fixedSize()
    }

    @ViewBuilder
    private func refreshButton(action: @escaping () -> Void) -> some View {
        Button(action: action) {
            PixelSurfaceFill(palette.surfaceContainer, in: Circle(), isControl: true)
                .frame(width: 36, height: 36)
                .overlay {
                    PixelIcon("refresh", size: 18)
                        .foregroundStyle(palette.onSurface)
                }
        }
        .buttonStyle(PixelTactileButtonStyle())
        .disabled(env.tunnel.state != .active)
        .opacity(env.tunnel.state == .active ? 1 : 0.45)
        .help("Refresh")
    }

    @ViewBuilder
    private var browseContent: some View {
        if env.tunnel.state != .active {
            PixelEmptyState(
                icon: "link_off",
                title: "Phone Not Connected",
                message: "Connect your phone from Home to browse its storage."
            )
        } else if env.fileBrowser.isLoading && env.fileBrowser.entries.isEmpty {
            VStack(spacing: 12) {
                ProgressView()
                Text("Loading folder…")
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if let error = env.fileBrowser.errorMessage {
            VStack(spacing: 12) {
                PixelIcon("warning", size: 32, isFilled: true)
                    .foregroundStyle(palette.error)
                Text(error)
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
                PixelPillButton("Retry", icon: "refresh", role: .tonal, height: 36) {
                    env.fileBrowser.refresh()
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if env.fileBrowser.displayEntries.isEmpty {
            if env.fileBrowser.showsPhoneResults && env.fileBrowser.searchState == .searching {
                VStack(spacing: 12) {
                    ProgressView()
                    Text("Searching the phone…")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                PixelEmptyState(
                    icon: env.fileBrowser.searchFilter.isEmpty ? "folder" : "search",
                    title: env.fileBrowser.searchFilter.isEmpty ? "Empty Folder" : "No Matching Files",
                    message: env.fileBrowser.searchFilter.isEmpty
                        ? "Drop files anywhere here or tap Upload to send files to your phone."
                        : (env.fileBrowser.showsPhoneResults
                            ? "Nothing on the phone matches. Try a different search."
                            : "Try a different search query.")
                )
            }
        } else {
            let entries = env.fileBrowser.displayEntries
            let showsLocation = env.fileBrowser.showsPhoneResults
            ScrollView {
                PixelSegmentedGroup {
                    ForEach(Array(entries.enumerated()), id: \.element.path) { index, item in
                        let pos = PixelSegmentPosition.position(index: index, count: entries.count)
                        PixelGroupRow(position: pos, useHighestOnHover: true, padding: EdgeInsets(top: 12, leading: 16, bottom: 12, trailing: 14)) {
                            fileRow(item, showsLocation: showsLocation)
                        }
                        .contentShape(Rectangle())
                        .onTapGesture(count: 2) {
                            if item.isDir {
                                env.fileBrowser.navigate(to: item.path)
                            } else {
                                env.fileBrowser.download(item: item)
                            }
                        }
                        .contextMenu {
                            fileContextMenu(item)
                        }
                    }
                }
                // Clears both the FAB row and the floating nav pill.
                .padding(.bottom, PixelLayout.floatingNavClearance + 72)
            }
        }
    }

    @ViewBuilder
    private func fileRow(_ item: FileItem, showsLocation: Bool = false) -> some View {
        HStack(spacing: 14) {
            ZStack {
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .fill(item.isDir ? palette.primaryContainer.opacity(0.20) : palette.surfaceContainerLow)
                    .frame(width: 40, height: 40)
                PixelIcon(item.isDir ? "folder" : fileIconName(for: item.mime), size: 20, isFilled: item.isDir)
                    .foregroundStyle(item.isDir ? palette.primaryContainer : palette.onSurfaceVariant)
            }

            VStack(alignment: .leading, spacing: 2) {
                Text(item.name)
                    .font(PixelTypography.labelLarge)
                    .foregroundStyle(palette.onSurface)
                    .lineLimit(1)
                    .blur(radius: env.fileBrowser.privacyBlurEnabled ? 6 : 0)

                HStack(spacing: 8) {
                    Text(item.isDir ? "Folder" : FormatHelpers.formatBytes(item.size))
                        .font(PixelTypography.numeric(12, weight: .regular))
                        .foregroundStyle(palette.onSurfaceVariant)
                    Text("·")
                        .foregroundStyle(palette.outline)
                    Text(Self.dateFormatter.string(from: Date(timeIntervalSince1970: Double(item.mtimeMs) / 1000)))
                        .font(PixelTypography.numeric(12, weight: .regular))
                        .foregroundStyle(palette.onSurfaceVariant)
                    if showsLocation {
                        Text("·")
                            .foregroundStyle(palette.outline)
                        Text(FileSearch.locationLabel(forPath: item.path))
                            .font(PixelTypography.labelSmall)
                            .foregroundStyle(palette.onSurfaceVariant)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .blur(radius: env.fileBrowser.privacyBlurEnabled ? 6 : 0)
                    }
                }
            }

            Spacer(minLength: 8)

            HStack(spacing: 6) {
                if item.isDir {
                    PixelPillButton("Open", icon: "folder_open", role: .surface, height: 30) {
                        env.fileBrowser.navigate(to: item.path)
                    }
                } else {
                    PixelPillButton("Download", icon: "download", role: .surface, height: 30) {
                        env.fileBrowser.download(item: item)
                    }
                }

                Menu {
                    fileContextMenu(item)
                } label: {
                    Circle()
                        .fill(palette.surfaceContainerLow)
                        .frame(width: 30, height: 30)
                        .overlay {
                            PixelIcon("more_vert", size: 17)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                }
                .menuStyle(.button)
                .buttonStyle(.plain)
                .fixedSize()
            }
        }
    }

    @ViewBuilder
    private func fileContextMenu(_ item: FileItem) -> some View {
        let protected = FormatHelpers.isProtectedRoot(item.path)
        if item.isDir {
            Button("Open") { env.fileBrowser.navigate(to: item.path) }
        } else {
            Button("Download…") { env.fileBrowser.download(item: item) }
        }
        if env.fileBrowser.showsPhoneResults {
            Button("Show in Folder") { env.fileBrowser.navigate(to: FormatHelpers.parentPath(of: item.path)) }
        }
        Divider()
        Button("Rename…") {
            renameText = item.name
            renameItem = item
        }
        .disabled(protected)
        Button("Delete…", role: .destructive) {
            deleteItem = item
        }
        .disabled(protected)
    }

    // MARK: - Media Mode

    @ViewBuilder
    private var mediaUtilityBar: some View {
        HStack(spacing: 10) {
            if env.fileBrowser.mediaTotalCount > 0 {
                Text("\(env.fileBrowser.mediaTotalCount) items")
                    .font(PixelTypography.numeric(13, weight: .medium))
                    .foregroundStyle(palette.onSurfaceVariant)
                    .pixelNumericTransition(value: env.fileBrowser.mediaTotalCount)
            }
            Spacer()
            searchPill
            refreshButton {
                env.fileBrowser.loadMedia()
            }
        }
    }

    @ViewBuilder
    private var mediaContent: some View {
        if env.tunnel.state != .active {
            PixelEmptyState(
                icon: "link_off",
                title: "Phone Not Connected",
                message: "Connect your phone to browse media."
            )
        } else if env.fileBrowser.isLoadingMedia {
            VStack(spacing: 12) {
                ProgressView()
                Text("Loading media…")
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if env.fileBrowser.mediaEntries.isEmpty {
            PixelEmptyState(
                icon: "photo",
                title: "No Media Found",
                message: "No items in this category."
            )
        } else {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 152, maximum: 200), spacing: 14)], spacing: 14) {
                    ForEach(env.fileBrowser.mediaEntries, id: \.path) { item in
                        mediaThumbnailCard(item)
                            .contextMenu {
                                Button("Download…") { env.fileBrowser.download(item: item) }
                                Button("Reveal in Browse") {
                                    selectedTab = .browse
                                    let parent = FormatHelpers.parentPath(of: item.path)
                                    env.fileBrowser.navigate(to: parent)
                                }
                            }
                    }
                }
                .padding(.bottom, PixelLayout.floatingNavClearance)
            }
        }
    }

    @ViewBuilder
    private func mediaThumbnailCard(_ item: FileItem) -> some View {
        let _ = env.fileBrowser.thumbnailRevision
        VStack(alignment: .leading, spacing: 8) {
            Group {
                if let img = env.fileBrowser.thumbnail(for: item.path) {
                    Image(nsImage: img)
                        .resizable()
                        .aspectRatio(contentMode: .fill)
                } else {
                    Rectangle()
                        .fill(palette.surfaceContainerLow)
                        .overlay {
                            PixelIcon(fileIconName(for: item.mime), size: 28)
                                .foregroundStyle(palette.onSurfaceVariant)
                        }
                        .onAppear { env.fileBrowser.loadThumbnail(for: item.path) }
                }
            }
            .frame(height: 120)
            .frame(maxWidth: .infinity)
            .clipShape(RoundedRectangle(cornerRadius: 20, style: .continuous))
            .blur(radius: env.fileBrowser.privacyBlurEnabled ? 12 : 0)

            VStack(alignment: .leading, spacing: 2) {
                Text(item.name)
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.onSurface)
                    .lineLimit(1)
                    .blur(radius: env.fileBrowser.privacyBlurEnabled ? 6 : 0)
                Text(FormatHelpers.formatBytes(item.size))
                    .font(PixelTypography.numeric(11, weight: .regular))
                    .foregroundStyle(palette.onSurfaceVariant)
            }
            .padding(.horizontal, 4)
        }
        .padding(10)
        .pixelSurface(palette.surfaceContainer, in: RoundedRectangle(cornerRadius: 24, style: .continuous))
        .onTapGesture(count: 2) {
            env.fileBrowser.download(item: item)
        }
        // Keyboard: Return / Space downloads, like a double-click.
        .pixelKeyboardFocus(.rounded(24)) { env.fileBrowser.download(item: item) }
    }

    // MARK: - Sheets

    @ViewBuilder
    private var newFolderSheet: some View {
        let palette = glass?.solid ?? self.palette
        VStack(alignment: .leading, spacing: 18) {
            Text("New Folder")
                .font(PixelTypography.titleLarge)
                .foregroundStyle(palette.onSurface)

            TextField("Folder name", text: $newFolderName)
                .textFieldStyle(.plain)
                .font(PixelTypography.bodyMedium)
                .padding(.horizontal, 14)
                .frame(height: 40)
                .background(palette.surfaceContainerHigh, in: Capsule())

            HStack {
                Spacer()
                PixelPillButton("Cancel", role: .tonal, height: 36) {
                    newFolderName = ""
                    showNewFolderSheet = false
                }
                .keyboardShortcut(.cancelAction)

                PixelPillButton("Create", icon: "create_new_folder", role: .primary, height: 36) {
                    env.fileBrowser.createFolder(name: newFolderName)
                    newFolderName = ""
                    showNewFolderSheet = false
                }
                .keyboardShortcut(.defaultAction)
                .disabled(newFolderName.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        }
        .padding(24)
        .frame(width: 340)
        .background(palette.surface)
        .environment(\.pixelPalette, palette)
    }

    @ViewBuilder
    private var transferHistorySheet: some View {
        let palette = glass?.solid ?? self.palette
        VStack(spacing: 0) {
            HStack {
                Text("Transfer History")
                    .font(PixelTypography.titleLarge)
                    .foregroundStyle(palette.onSurface)
                Spacer()
                PixelPillButton("Refresh", icon: "refresh", role: .tonal, height: 34) {
                    env.fileBrowser.refreshTransfers()
                }
                PixelPillButton("Done", role: .primary, height: 34) {
                    showTransferHistory = false
                }
                .keyboardShortcut(.cancelAction)
            }
            .padding(20)

            if env.fileBrowser.transfers.isEmpty {
                PixelEmptyState(
                    icon: "sync_alt",
                    title: "No Transfers Yet",
                    message: "Uploads and downloads during this session appear here."
                )
            } else {
                ScrollView {
                    PixelSegmentedGroup {
                        ForEach(Array(env.fileBrowser.transfers.enumerated()), id: \.offset) { index, item in
                            let pos = PixelSegmentPosition.position(index: index, count: env.fileBrowser.transfers.count)
                            PixelGroupRow(position: pos) {
                                HStack(spacing: 12) {
                                    PixelIcon(item.direction == .toMac ? "arrow_downward" : "arrow_upward", size: 18)
                                        .foregroundStyle(palette.primary)
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(URL(fileURLWithPath: item.remotePath).lastPathComponent)
                                            .font(PixelTypography.labelLarge)
                                            .foregroundStyle(palette.onSurface)
                                            .lineLimit(1)
                                            .blur(radius: env.fileBrowser.privacyBlurEnabled ? 6 : 0)
                                        HStack(spacing: 6) {
                                            Text(item.direction == .toMac ? "To Mac" : "To Phone")
                                                .font(PixelTypography.labelSmall)
                                                .foregroundStyle(palette.onSurfaceVariant)
                                            Text("· \(FormatHelpers.formatBytes(item.bytes))")
                                                .font(PixelTypography.numeric(11, weight: .regular))
                                                .foregroundStyle(palette.onSurfaceVariant)
                                            if !item.succeeded, let err = item.error {
                                                Text("· \(err)")
                                                    .font(PixelTypography.labelSmall)
                                                    .foregroundStyle(palette.error)
                                            }
                                        }
                                    }
                                    Spacer()
                                    if item.succeeded && item.direction == .toMac {
                                        PixelPillButton("Reveal", icon: "folder_open", role: .surface, height: 30) {
                                            NSWorkspace.shared.selectFile(item.localPath, inFileViewerRootedAtPath: "")
                                        }
                                    } else if item.succeeded {
                                        PixelIcon("check_circle", size: 18, isFilled: true)
                                            .foregroundStyle(palette.primaryContainer)
                                    } else {
                                        PixelIcon("error", size: 18, isFilled: true)
                                            .foregroundStyle(palette.error)
                                    }
                                }
                            }
                        }
                    }
                    .padding(20)
                }
            }
        }
        .frame(width: 540, height: 420)
        .background(palette.surface)
        .environment(\.pixelPalette, palette)
        .onAppear { env.fileBrowser.refreshTransfers() }
    }

    // MARK: - Helpers

    private func fileIconName(for mime: String) -> String {
        if mime.hasPrefix("image/") { return "photo" }
        if mime.hasPrefix("video/") { return "movie" }
        if mime.hasPrefix("audio/") { return "audiotrack" }
        if mime.hasPrefix("text/") { return "description" }
        if mime.contains("pdf") { return "picture_as_pdf" }
        if mime.contains("zip") || mime.contains("compressed") { return "folder_zip" }
        return "description"
    }

    private var mediaCategoryList: [(MediaCategory, String, String)] {
        [
            (.recent, "Recent", "schedule"),
            (.images, "Images", "photo"),
            (.videos, "Videos", "movie"),
            (.audio, "Audio", "graphic_eq"),
            (.documents, "Documents", "description"),
            (.whatsApp, "WhatsApp", "chat"),
            (.downloads, "Downloads", "download"),
        ]
    }

    private final class URLCollector: @unchecked Sendable {
        private let lock = NSLock()
        private var urls: [URL] = []

        func append(_ url: URL) {
            lock.lock()
            urls.append(url)
            lock.unlock()
        }

        func snapshot() -> [URL] {
            lock.lock()
            defer { lock.unlock() }
            return urls
        }
    }

    private func handleDrop(_ providers: [NSItemProvider]) -> Bool {
        let group = DispatchGroup()
        let collector = URLCollector()
        for provider in providers {
            if provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
                group.enter()
                provider.loadItem(forTypeIdentifier: UTType.fileURL.identifier) { data, _ in
                    defer { group.leave() }
                    guard let data = data as? Data,
                          let url = URL(dataRepresentation: data, relativeTo: nil) else { return }
                    collector.append(url)
                }
            }
        }
        group.notify(queue: .main) {
            MainActor.assumeIsolated {
                let urls = collector.snapshot()
                if !urls.isEmpty {
                    env.fileBrowser.uploadDroppedFiles(urls, to: env.fileBrowser.currentPath)
                }
            }
        }
        return true
    }

    private static let dateFormatter: DateFormatter = {
        let f = DateFormatter()
        f.dateStyle = .medium
        f.timeStyle = .short
        return f
    }()
}
