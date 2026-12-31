import ConduitHelpers
import QuickLook
import SwiftUI
import UniformTypeIdentifiers

/// The phone's files: its folders, or its media by kind, as a list or as tiles (`UI/Files`), with
/// drag-and-drop both ways. Nothing lies over the list but what a selection or a finished copy brings.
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
    @State private var renameItem: FileItem?
    @State private var renameText = ""
    @State private var deleteItems: [FileItem] = []
    @State private var isDropTargeted = false
    /// The step of the path bar something is dragged over.
    @State private var targetCrumb: String?
    @State private var browseLayout = FilesLayout.stored(.filesLayout, in: .standard, fallback: .list)
    @State private var mediaLayout = FilesLayout.stored(.filesMediaLayout, in: .standard, fallback: .tiles)
    /// Focus Search (⌘F) puts the cursor in the search pill (both tabs show one).
    @FocusState private var searchFocused: Bool

    private func focusSearchSoon() {
        DispatchQueue.main.async { searchFocused = true }
    }

    private var isBrowse: Bool { selectedTab == .browse }

    /// The files on the page, in its order; none while something else is shown there.
    private var shownFiles: [FileItem] {
        guard env.tunnel.state == .active else { return [] }
        if isBrowse { return env.fileBrowser.errorMessage == nil ? env.fileBrowser.displayEntries : [] }
        return env.fileBrowser.isLoadingMedia ? [] : env.fileBrowser.mediaEntries
    }

    private var isHere: Bool { env.tunnel.state == .active }

    private var layout: FilesLayout { isBrowse ? browseLayout : mediaLayout }

    var body: some View {
        ZStack(alignment: .bottomLeading) {
            VStack(alignment: .leading, spacing: 16) {
                headerBar
                if isHere { filterRow }

                if let s = env.fileBrowser.storage, !s.allFilesAccess, isHere {
                    allFilesBanner
                }

                if !isHere {
                    PhoneAwayPage(icon: "folder", what: "Its files")
                } else if isBrowse {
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

            FilesBottomBar(
                selection: env.fileBrowser.selection, jobs: env.fileBrowser.jobs, files: shownFiles,
                hasMore: !isBrowse && shownFiles.count < Int(env.fileBrowser.mediaTotalCount),
                isBlurred: env.fileBrowser.privacyBlurEnabled,
                download: { env.fileBrowser.download($0) }, delete: { deleteItems = $0 }
            )
            .modifier(SolidSurfaces())
            .padding(.leading, 28)
            .padding(.bottom, PixelLayout.floatingNavClearance + 4)
        }
        .background {
            FilesKeys(context: {
                .init(hasItems: !shownFiles.isEmpty, hasSelection: !env.fileBrowser.selection.picked.isEmpty)
            }, action: pressed)
        }
        .modifier(FileQuickLook(look: env.fileBrowser.look))
        .animation(PixelMotion.defaultSpatial, value: isBrowse && isHere)
        // Privacy Blur cross-fades thumbnails, names and paths on default effects.
        .animation(PixelMotion.defaultEffects, value: env.fileBrowser.privacyBlurEnabled)
        .onDrop(of: [.fileURL], isTargeted: $isDropTargeted) { providers in
            handleDrop(providers)
        }
        .overlay {
            if isDropTargeted {
                RoundedRectangle(cornerRadius: 24, style: .continuous)
                    .strokeBorder(palette.accent, style: StrokeStyle(lineWidth: 2.5, dash: [8, 6]))
                    .background(palette.primaryContainer.opacity(0.08), in: RoundedRectangle(cornerRadius: 24, style: .continuous))
                    .overlay {
                        VStack(spacing: 8) {
                            PixelIcon("cloud_upload", size: 36, isFilled: true)
                                .foregroundStyle(palette.accent)
                            Text("Drop to upload to \(FormatHelpers.breadcrumbs(for: env.fileBrowser.currentPath).last?.label ?? "your phone")")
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
        .onDisappear {
            env.fileBrowser.selection.clear()
            env.fileBrowser.look.close()
        }
        .onChange(of: selectedTab) { _ in env.fileBrowser.selection.clear() }
        // Questions about another phone's files are void.
        .onChange(of: env.fileBrowser.phoneGeneration) { _ in
            renameItem = nil
            deleteItems = []
            showNewFolderSheet = false
        }
        .onChange(of: env.fileBrowser.searchFilter) { _ in
            env.fileBrowser.searchQueryChanged(inMedia: !isBrowse)
        }
        .sheet(isPresented: $showNewFolderSheet) { newFolderSheet.modifier(SolidInGlass()) }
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
            get: { !deleteItems.isEmpty },
            set: { if !$0 { deleteItems = [] } }
        )) {
            Button("Delete", role: .destructive) {
                if !deleteItems.isEmpty {
                    env.fileBrowser.delete(deleteItems)
                    deleteItems = []
                }
            }
            Button("Cancel", role: .cancel) { deleteItems = [] }
        } message: {
            if !deleteItems.isEmpty {
                Text(PhoneFiles.deleteQuestion(deleteItems))
            }
        }
    }

    // MARK: - Files

    private func pressed(_ key: FilesKey) {
        let store = env.fileBrowser
        let picked = shownFiles.filter { store.selection.picked.contains($0.path) }
        switch key {
        case .selectAll: store.selection.selectAll(shownFiles.map(\.path))
        case .clearSelection: store.selection.clear()
        case .quickLook: if picked.count == 1, !picked[0].isDir { store.look.show(picked[0]) }
        case .delete: if PhoneFiles.mayDelete(picked) { deleteItems = picked }
        }
    }

    /// A double-click, or the button of a row.
    private func activate(_ item: FileItem) {
        if item.isDir {
            env.fileBrowser.navigate(to: item.path)
        } else {
            env.fileBrowser.download([item])
        }
    }

    private func toggleLayout() {
        if isBrowse {
            browseLayout = browseLayout.other
            browseLayout.store(.filesLayout, in: .standard)
        } else {
            mediaLayout = mediaLayout.other
            mediaLayout.store(.filesMediaLayout, in: .standard)
        }
    }

    private func browse() {
        selectedTab = .browse
        if env.tunnel.state == .active { env.fileBrowser.loadDirectory() }
        // The query may have changed on a media tab.
        env.fileBrowser.searchQueryChanged(inMedia: false)
    }

    private func showMedia(_ category: MediaCategory) {
        selectedTab = .media(category)
        env.fileBrowser.mediaCategory = category
        env.fileBrowser.loadMedia()
    }

    // MARK: - Header & Filter Chips

    @ViewBuilder
    private var headerBar: some View {
        HStack(alignment: .center, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Files")
                    .font(PixelTypography.headlineMedium)
                    .foregroundStyle(palette.onSurface)
                    .accessibilityAddTraits(.isHeader)

                if let s = env.fileBrowser.storage {
                    FilesStorageLine(storage: s, overview: env.fileBrowser.overview, show: showMedia)
                } else {
                    Text("What is on your phone")
                        .font(PixelTypography.bodyMedium)
                        .foregroundStyle(palette.onSurfaceVariant)
                }
            }

            Spacer()

            FileJobsPill(jobs: env.fileBrowser.jobs, isBlurred: env.fileBrowser.privacyBlurEnabled)

            finderButtons
            if isBrowse, isHere {
                PixelPillButton("New folder", icon: "create_new_folder", role: .tonal, height: 36) { showNewFolderSheet = true }
                PixelPillButton("Upload", icon: "upload_file", role: .primary, height: 36, action: upload)
                    .help("Choose files on this Mac and send them to this folder. Dropping them here works too")
            }
        }
    }

    private func upload() {
        env.fileBrowser.upload(to: env.fileBrowser.currentPath)
    }

    @ViewBuilder
    private var finderButtons: some View {
        if env.mounts.mountedURL != nil {
            PixelPillButton("Open in Finder", icon: "folder_open", role: .tonal, height: 36) { env.mounts.openInFinder() }
            FilesRoundButton(icon: "eject", label: "Hide from Finder") { env.mounts.unmount() }
                .disabled(env.mounts.isBusy)
        } else {
            PixelPillButton("Show in Finder", icon: "folder_shared", role: .tonal, height: 36) { env.mounts.mount() }
                .disabled(env.mounts.isBusy || env.tunnel.state != .active)
                .help("The phone as a folder")
        }
    }

    private var filterRow: some View {
        HStack(spacing: 8) {
            filterChipsRow
            FilesRoundButton(icon: env.fileBrowser.privacyBlurEnabled ? "visibility_off" : "visibility", label: "Blur names and pictures",
                             isOn: env.fileBrowser.privacyBlurEnabled) { env.fileBrowser.privacyBlurEnabled.toggle() }
            FilesRoundButton(icon: "history", label: "Transfer history") { env.commands.show(.activity) }
        }
    }

    @ViewBuilder
    private var filterChipsRow: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            PixelGlideScope("files.filter") {
                HStack(spacing: 8) {
                    PixelFilterChip("Browse", icon: "folder_open", isSelected: selectedTab == .browse, action: browse)

                    ForEach(mediaCategoryList, id: \.0) { cat, label, icon in
                        PixelFilterChip(label, icon: icon, isSelected: selectedTab == .media(cat)) {
                            showMedia(cat)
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
            Text("Conduit can't see the phone's files yet. On the phone, open Conduit › Setup and allow All files access.")
                .font(PixelTypography.bodyMedium)
                .foregroundStyle(palette.onErrorContainer)
            Spacer()
            PixelPillButton("Check again", icon: "refresh", role: .surface, height: 32) {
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
                layoutButton
                FilesRoundButton(icon: "refresh", label: "Refresh") { env.fileBrowser.refresh() }
                    .disabled(env.tunnel.state != .active)
            }
            searchStatusLine
        }
    }

    /// The whole phone (default) is searched by the phone itself; "This folder" filters the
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
                        Label(option.title, systemImage: "checkmark")
                    } else {
                        Text(option.title)
                    }
                }
            }
        } label: {
            HStack(spacing: 5) {
                PixelIcon(scope == .phone ? "smartphone" : "folder", size: 16)
                Text(scope.title)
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
                FilesRoundButton(icon: "chevron_left", label: "Up") { env.fileBrowser.navigateUp() }
                    .disabled(env.fileBrowser.currentPath == "/")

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
                            .fontWeight(isLast ? .bold : nil)
                            .foregroundStyle(isLast ? palette.onSurface : palette.onSurfaceVariant)
                            .padding(.horizontal, isLast ? 8 : 12)
                            .frame(height: 30)
                            // Where one is needs no button.
                            .background(isLast ? .clear : palette.surfaceContainer, in: Capsule())
                            .blur(radius: (index > 0 && env.fileBrowser.privacyBlurEnabled) ? 6 : 0)
                            .overlay {
                                if targetCrumb == crumb.path { Capsule().strokeBorder(palette.primary, lineWidth: 2) }
                            }
                    }
                    .buttonStyle(PixelTactileButtonStyle())
                    .background {
                        FolderDrop(folder: crumb.path, jobs: env.fileBrowser.jobs, isTarget: Binding(
                            get: { targetCrumb == crumb.path },
                            set: { targetCrumb = $0 ? crumb.path : targetCrumb == crumb.path ? nil : targetCrumb }
                        ))
                    }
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
                        .frame(width: 28, height: 28)
                        .contentShape(Circle())
                }
                .buttonStyle(PixelPlainButtonStyle(focusShape: .circle))
                .help("Clear search")
                .accessibilityLabel("Clear search")
            }
        }
        .padding(.horizontal, 14)
        .frame(width: 220, height: 36)
        .pixelSurface(palette.surfaceContainerLow, in: Capsule())
    }

    @ViewBuilder
    private var sortMenu: some View {
        Menu {
            ForEach(FileSort.Key.allCases, id: \.self) { key in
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

    /// Shows what a click switches to.
    private var layoutButton: some View {
        FilesRoundButton(icon: layout == .list ? "grid_view" : "view_list", label: layout == .list ? "Show as tiles" : "Show as list", action: toggleLayout)
    }

    @ViewBuilder
    private var browseContent: some View {
        if env.fileBrowser.isLoading && env.fileBrowser.entries.isEmpty {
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
                PixelPillButton("Try again", icon: "refresh", role: .tonal, height: 36) {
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
                if env.fileBrowser.searchFilter.isEmpty {
                    PixelEmptyState(icon: "folder", title: "This folder is empty", message: "Drop files here to send them to the phone.",
                                    button: "Upload files…", action: upload)
                } else {
                    PixelEmptyState(icon: "search", title: "Nothing found",
                                    message: env.fileBrowser.showsPhoneResults ? "No file on the phone has this name." : "No file in this folder has this name.",
                                    button: "Clear search") { env.fileBrowser.clearSearch() }
                }
            }
        } else {
            FilesListing(
                selection: env.fileBrowser.selection, store: env.fileBrowser, files: env.fileBrowser.displayEntries,
                layout: browseLayout, showsLocation: env.fileBrowser.showsPhoneResults,
                // Clears the bar of a selection and the pill below it.
                bottomSpace: PixelLayout.floatingNavClearance + 72, activate: activate, menu: fileMenu
            )
        }
    }

    /// For one file, or for all that are selected.
    @ViewBuilder
    private func fileMenu(_ items: [FileItem]) -> some View {
        if items.count == 1, let item = items.first {
            let protected = FormatHelpers.isProtectedRoot(item.path)
            if item.isDir {
                Button("Open") { env.fileBrowser.navigate(to: item.path) }
                Button("Download") { env.fileBrowser.download([item]) }
            } else {
                Button("Open") { env.fileBrowser.open(item, mountedAt: env.mounts.mountedURL) }
                Button("Quick Look") { env.fileBrowser.look.show(item) }
                Button("Download…") { env.fileBrowser.download([item]) }
            }
            if !isBrowse {
                Button("Show in folder") {
                    selectedTab = .browse
                    env.fileBrowser.navigate(to: FormatHelpers.parentPath(of: item.path))
                }
            } else if env.fileBrowser.showsPhoneResults {
                Button("Show in folder") { env.fileBrowser.navigate(to: FormatHelpers.parentPath(of: item.path)) }
            }
            Divider()
            Button("Rename…") {
                renameText = item.name
                renameItem = item
            }
            .disabled(protected)
            Button("Delete…", role: .destructive) {
                deleteItems = [item]
            }
            .disabled(protected)
        } else {
            Button("Download \(PhoneFiles.grouped(items.count)) items") { env.fileBrowser.download(items) }
            Divider()
            Button("Delete \(PhoneFiles.grouped(items.count)) items…", role: .destructive) { deleteItems = items }
                .disabled(!PhoneFiles.mayDelete(items))
        }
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
            layoutButton
            FilesRoundButton(icon: "refresh", label: "Refresh") { env.fileBrowser.loadMedia() }
                .disabled(env.tunnel.state != .active)
        }
    }

    @ViewBuilder
    private var mediaContent: some View {
        if env.fileBrowser.isLoadingMedia {
            VStack(spacing: 12) {
                ProgressView()
                Text("Loading media…")
                    .font(PixelTypography.bodyMedium)
                    .foregroundStyle(palette.onSurfaceVariant)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if env.fileBrowser.mediaEntries.isEmpty {
            if env.fileBrowser.searchFilter.isEmpty {
                PixelEmptyState(icon: "photo", title: "Nothing here", message: "The phone has no files of this kind.",
                                button: "Browse folders", action: browse)
            } else {
                PixelEmptyState(icon: "search", title: "Nothing found", message: "No file of this kind has this name.",
                                button: "Clear search") { env.fileBrowser.clearSearch() }
            }
        } else {
            FilesListing(
                selection: env.fileBrowser.selection, store: env.fileBrowser, files: env.fileBrowser.mediaEntries,
                layout: mediaLayout, showsLocation: true,
                bottomSpace: PixelLayout.floatingNavClearance + 72, isLoadingMore: env.fileBrowser.mediaPaging.isLoading,
                onNearEnd: env.fileBrowser.loadMoreMedia, activate: activate, menu: fileMenu
            )
        }
    }

    // MARK: - Sheets

    @ViewBuilder
    private var newFolderSheet: some View {
        let palette = glass?.solid ?? self.palette
        VStack(alignment: .leading, spacing: 18) {
            Text("New folder")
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

    // MARK: - Helpers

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
                    env.fileBrowser.upload(urls, to: env.fileBrowser.currentPath)
                }
            }
        }
        return true
    }
}

/// The Mac's Quick Look on the temporary copy.
private struct FileQuickLook: ViewModifier {
    @ObservedObject var look: FileLook

    func body(content: Content) -> some View { content.quickLookPreview($look.url) }
}

private struct FilesRoundButton: View {
    @Environment(\.pixelPalette) private var palette
    @Environment(\.isEnabled) private var isEnabled
    let icon: String
    let label: String
    var isOn = false
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            PixelSurfaceFill(isOn ? palette.secondaryContainer : palette.surfaceContainer, in: Circle(), isControl: true)
                .frame(width: 36, height: 36)
                .overlay {
                    PixelIcon(icon, size: 18, isFilled: isOn)
                        .foregroundStyle(isOn ? palette.onSecondaryContainer : palette.onSurface)
                }
        }
        .buttonStyle(PixelTactileButtonStyle(focusShape: .circle))
        .opacity(isEnabled ? 1 : 0.45)
        .help(label)
        .accessibilityLabel(label)
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}
