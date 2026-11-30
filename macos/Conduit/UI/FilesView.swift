import ConduitHelpers
import SwiftUI
import UniformTypeIdentifiers

/// Phone file browser with Browse/Media modes, breadcrumbs, search, sorting, upload, download,
/// context menus, privacy blur, transfer history, and drag-and-drop.
struct FilesView: View {
    @EnvironmentObject private var env: AppEnvironment

    enum Mode: String, CaseIterable { case browse = "Browse", media = "Media" }
    @State private var mode: Mode = .browse
    @State private var selectedFileIDs: Set<String> = []
    @State private var showNewFolderSheet = false
    @State private var newFolderName = ""
    @State private var showTransferHistory = false
    @State private var renameItem: FileItem?
    @State private var renameText = ""
    @State private var deleteItem: FileItem?

    var body: some View {
        VStack(spacing: 0) {
            toolbar
            Divider()
            if let s = env.fileBrowser.storage, !s.allFilesAccess, env.tunnel.state == .active {
                allFilesBanner
                Divider()
            }
            if mode == .browse {
                browseContent
            } else {
                mediaContent
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .onAppear {
            if env.tunnel.state == .active {
                env.fileBrowser.loadDirectory()
                env.fileBrowser.loadStorageSummary()
            }
        }
        .onChange(of: env.fileBrowser.searchFilter) { _ in
            if mode == .media {
                env.fileBrowser.loadMedia()
            }
        }
        .sheet(isPresented: $showNewFolderSheet) { newFolderSheet }
        .sheet(isPresented: $showTransferHistory) { transferHistorySheet }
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

    // MARK: - Banners

    @ViewBuilder
    private var allFilesBanner: some View {
        HStack(spacing: 8) {
            Image(systemName: "lock.shield")
                .foregroundStyle(.orange)
            Text("All Files Access is disabled on the phone. Enable it in Conduit on Android to browse files.")
                .font(.caption)
            Spacer()
            Button("Refresh") { env.fileBrowser.refresh() }
                .controlSize(.small)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(Color.orange.opacity(0.08))
    }

    // MARK: - Toolbar

    @ViewBuilder
    private var toolbar: some View {
        HStack(spacing: 8) {
            Picker("Mode", selection: $mode) {
                ForEach(Mode.allCases, id: \.self) { Text($0.rawValue) }
            }
            .pickerStyle(.segmented)
            .frame(width: 150)

            if mode == .browse {
                breadcrumbs
            }

            Spacer()

            if env.fileBrowser.isTransferring {
                ProgressView()
                    .controlSize(.small)
                    .help("Transfer in progress")
            }

            TextField("Search", text: Binding(
                get: { env.fileBrowser.searchFilter },
                set: { env.fileBrowser.searchFilter = $0 }
            ))
            .textFieldStyle(.roundedBorder)
            .frame(width: 150)

            if mode == .browse {
                Menu {
                    ForEach(FileBrowserStore.SortKey.allCases, id: \.self) { key in
                        Button {
                            env.fileBrowser.toggleSort(key)
                        } label: {
                            if env.fileBrowser.sortKey == key {
                                Label(key.rawValue, systemImage: env.fileBrowser.sortOrder == .ascending ? "chevron.up" : "chevron.down")
                            } else {
                                Text(key.rawValue)
                            }
                        }
                    }
                } label: {
                    Image(systemName: "arrow.up.arrow.down")
                }
                .menuStyle(.borderlessButton)
                .frame(width: 28)
                .help("Sort files")
            }

            Button {
                if mode == .browse {
                    env.fileBrowser.refresh()
                } else {
                    env.fileBrowser.loadMedia()
                }
            } label: {
                Image(systemName: "arrow.clockwise")
            }
            .help("Refresh")
            .disabled(env.tunnel.state != .active)

            Toggle(isOn: Binding(
                get: { env.fileBrowser.privacyBlurEnabled },
                set: { env.fileBrowser.privacyBlurEnabled = $0 }
            )) {
                Image(systemName: env.fileBrowser.privacyBlurEnabled ? "eye.slash.fill" : "eye.slash")
            }
            .toggleStyle(.button)
            .help("Privacy Hide — blur thumbnails, filenames, and paths")

            if mode == .browse {
                Button { showNewFolderSheet = true } label: {
                    Image(systemName: "folder.badge.plus")
                }
                .help("New Folder")
                .disabled(env.tunnel.state != .active)

                Button { env.fileBrowser.upload(to: env.fileBrowser.currentPath) } label: {
                    Image(systemName: "square.and.arrow.up")
                }
                .help("Upload Files")
                .disabled(env.tunnel.state != .active)
            }

            Button { showTransferHistory = true } label: {
                Image(systemName: "clock.arrow.circlepath")
            }
            .help("Transfer History")

            Divider().frame(height: 16)

            mountToolbar
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
    }

    @ViewBuilder
    private var breadcrumbs: some View {
        let crumbs = FormatHelpers.breadcrumbs(for: env.fileBrowser.currentPath)
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 2) {
                Button { env.fileBrowser.navigateUp() } label: {
                    Image(systemName: "chevron.left")
                }
                .disabled(env.fileBrowser.currentPath == "/")
                .buttonStyle(.borderless)
                .help("Up")

                ForEach(Array(crumbs.enumerated()), id: \.offset) { index, crumb in
                    if index > 0 {
                        Image(systemName: "chevron.right")
                            .font(.caption2)
                            .foregroundStyle(.tertiary)
                    }
                    Button(crumb.label) {
                        env.fileBrowser.navigate(to: crumb.path)
                    }
                    .buttonStyle(.borderless)
                    .font(.caption)
                    .blur(radius: (index > 0 && env.fileBrowser.privacyBlurEnabled) ? 6 : 0)
                }
            }
        }
        .frame(maxWidth: 320, alignment: .leading)
    }

    @ViewBuilder
    private var mountToolbar: some View {
        let mounted = env.mounts.mountedURL != nil
        Button {
            if mounted { env.mounts.unmount() } else { env.mounts.mount() }
        } label: {
            Label(mounted ? "Eject" : "Mount", systemImage: mounted ? "eject" : "externaldrive")
        }
        .controlSize(.small)
        .disabled(env.mounts.isBusy || (!mounted && env.tunnel.state != .active))

        if mounted {
            Button { env.mounts.openInFinder() } label: {
                Image(systemName: "folder")
            }
            .help("Open in Finder")
        }
    }

    // MARK: - Browse Content

    @ViewBuilder
    private var browseContent: some View {
        Group {
            if env.tunnel.state != .active {
                emptyState(icon: "cable.connector.slash", title: "Phone Not Connected",
                           message: "Connect your phone from Home to browse its storage.")
            } else if env.fileBrowser.isLoading && env.fileBrowser.entries.isEmpty {
                ProgressView("Loading…")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if let error = env.fileBrowser.errorMessage {
                VStack(spacing: 8) {
                    Image(systemName: "exclamationmark.triangle")
                        .font(.largeTitle)
                        .foregroundStyle(.secondary)
                    Text(error)
                        .foregroundStyle(.secondary)
                    Button("Retry") { env.fileBrowser.refresh() }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if env.fileBrowser.displayEntries.isEmpty {
                emptyState(
                    icon: "folder",
                    title: env.fileBrowser.searchFilter.isEmpty ? "Empty Folder" : "No Matching Files",
                    message: env.fileBrowser.searchFilter.isEmpty ? "Drop files here or click Upload to add files." : "Try a different search query."
                )
            } else {
                Table(env.fileBrowser.displayEntries, selection: $selectedFileIDs) {
                    TableColumn("Name") { item in
                        HStack(spacing: 6) {
                            Image(systemName: item.isDir ? "folder.fill" : fileIcon(for: item.mime))
                                .foregroundStyle(item.isDir ? .blue : .secondary)
                            Text(item.name)
                                .blur(radius: env.fileBrowser.privacyBlurEnabled ? 6 : 0)
                                .lineLimit(1)
                        }
                        .contentShape(Rectangle())
                        .onTapGesture(count: 2) {
                            if item.isDir {
                                env.fileBrowser.navigate(to: item.path)
                            } else {
                                env.fileBrowser.download(item: item)
                            }
                        }
                    }
                    .width(min: 220, ideal: 340)

                    TableColumn("Size") { item in
                        Text(item.isDir ? "—" : FormatHelpers.formatBytes(item.size))
                            .foregroundStyle(.secondary)
                            .monospacedDigit()
                    }
                    .width(90)

                    TableColumn("Modified") { item in
                        Text(Self.dateFormatter.string(from: Date(timeIntervalSince1970: Double(item.mtimeMs) / 1000)))
                            .foregroundStyle(.secondary)
                    }
                    .width(150)
                }
                .contextMenu(forSelectionType: String.self) { ids in
                    if let id = ids.first,
                       let item = env.fileBrowser.displayEntries.first(where: { $0.path == id }) {
                        if item.isDir {
                            Button("Open") { env.fileBrowser.navigate(to: item.path) }
                        } else {
                            Button("Download…") { env.fileBrowser.download(item: item) }
                        }
                        Divider()
                        Button("Rename…") {
                            renameText = item.name
                            renameItem = item
                        }
                        .disabled(FormatHelpers.isProtectedRoot(item.path))
                        Button("Delete…", role: .destructive) {
                            deleteItem = item
                        }
                        .disabled(FormatHelpers.isProtectedRoot(item.path))
                    }
                } primaryAction: { ids in
                    if let id = ids.first,
                       let item = env.fileBrowser.displayEntries.first(where: { $0.path == id }) {
                        if item.isDir {
                            env.fileBrowser.navigate(to: item.path)
                        } else {
                            env.fileBrowser.download(item: item)
                        }
                    }
                }
            }
        }
        .onDrop(of: [.fileURL], isTargeted: nil) { providers in
            handleDrop(providers)
        }
    }

    // MARK: - Media Content

    @ViewBuilder
    private var mediaContent: some View {
        VStack(spacing: 0) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    ForEach(mediaCategoryList, id: \.0) { cat, label in
                        Button(label) {
                            env.fileBrowser.mediaCategory = cat
                            env.fileBrowser.loadMedia()
                        }
                        .buttonStyle(.bordered)
                        .tint(env.fileBrowser.mediaCategory == cat ? .accentColor : .secondary)
                        .controlSize(.small)
                    }
                    Spacer()
                    if env.fileBrowser.mediaTotalCount > 0 {
                        Text("\(env.fileBrowser.mediaTotalCount) items")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
            }
            Divider()

            if env.tunnel.state != .active {
                emptyState(icon: "cable.connector.slash", title: "Phone Not Connected",
                           message: "Connect your phone to browse media.")
            } else if env.fileBrowser.isLoadingMedia {
                ProgressView("Loading media…")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if env.fileBrowser.mediaEntries.isEmpty {
                emptyState(icon: "photo.on.rectangle", title: "No Media Found",
                           message: "No items in this category.")
            } else {
                ScrollView {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 108), spacing: 10)], spacing: 10) {
                        ForEach(env.fileBrowser.mediaEntries, id: \.path) { item in
                            mediaThumbnailCell(item)
                                .contextMenu {
                                    Button("Download…") { env.fileBrowser.download(item: item) }
                                    Button("Reveal in Browse") {
                                        mode = .browse
                                        let parent = FormatHelpers.parentPath(of: item.path)
                                        env.fileBrowser.navigate(to: parent)
                                    }
                                }
                        }
                    }
                    .padding(12)
                }
            }
        }
        .onAppear {
            if env.tunnel.state == .active {
                env.fileBrowser.loadMedia()
            }
        }
    }

    @ViewBuilder
    private func mediaThumbnailCell(_ item: FileItem) -> some View {
        let _ = env.fileBrowser.thumbnailRevision
        VStack(spacing: 4) {
            Group {
                if let img = env.fileBrowser.thumbnail(for: item.path) {
                    Image(nsImage: img)
                        .resizable()
                        .aspectRatio(contentMode: .fill)
                } else {
                    Rectangle()
                        .fill(Color.secondary.opacity(0.1))
                        .overlay {
                            Image(systemName: fileIcon(for: item.mime))
                                .foregroundStyle(.secondary)
                        }
                        .onAppear { env.fileBrowser.loadThumbnail(for: item.path) }
                }
            }
            .frame(width: 96, height: 96)
            .clipShape(RoundedRectangle(cornerRadius: 6))
            .blur(radius: env.fileBrowser.privacyBlurEnabled ? 10 : 0)

            Text(item.name)
                .font(.caption2)
                .lineLimit(1)
                .blur(radius: env.fileBrowser.privacyBlurEnabled ? 6 : 0)
        }
    }

    // MARK: - Sheets

    @ViewBuilder
    private var newFolderSheet: some View {
        VStack(spacing: 16) {
            Text("New Folder").font(.headline)
            TextField("Folder name", text: $newFolderName)
                .textFieldStyle(.roundedBorder)
            HStack {
                Button("Cancel") {
                    newFolderName = ""
                    showNewFolderSheet = false
                }
                .keyboardShortcut(.cancelAction)
                Spacer()
                Button("Create") {
                    env.fileBrowser.createFolder(name: newFolderName)
                    newFolderName = ""
                    showNewFolderSheet = false
                }
                .keyboardShortcut(.defaultAction)
                .disabled(newFolderName.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        }
        .padding(20)
        .frame(width: 320)
    }

    @ViewBuilder
    private var transferHistorySheet: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Transfer History").font(.headline)
                Spacer()
                Button("Refresh") { env.fileBrowser.refreshTransfers() }
                    .controlSize(.small)
                Button("Done") { showTransferHistory = false }
                    .keyboardShortcut(.cancelAction)
            }
            .padding()
            Divider()
            if env.fileBrowser.transfers.isEmpty {
                Text("No transfers yet")
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                List(Array(env.fileBrowser.transfers.enumerated()), id: \.offset) { _, item in
                    HStack {
                        Image(systemName: item.direction == .toMac ? "arrow.down.circle" : "arrow.up.circle")
                            .foregroundStyle(item.direction == .toMac ? .blue : .green)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(URL(fileURLWithPath: item.remotePath).lastPathComponent)
                                .font(.subheadline)
                                .lineLimit(1)
                                .blur(radius: env.fileBrowser.privacyBlurEnabled ? 6 : 0)
                            HStack(spacing: 6) {
                                Text(item.direction == .toMac ? "To Mac" : "To Phone")
                                    .font(.caption2)
                                    .foregroundStyle(.secondary)
                                Text(FormatHelpers.formatBytes(item.bytes))
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                if item.succeeded {
                                    Image(systemName: "checkmark.circle.fill")
                                        .foregroundStyle(.green)
                                        .font(.caption)
                                } else {
                                    Image(systemName: "xmark.circle.fill")
                                        .foregroundStyle(.red)
                                        .font(.caption)
                                    if let err = item.error {
                                        Text(err).font(.caption2).foregroundStyle(.red)
                                    }
                                }
                            }
                        }
                        Spacer()
                        if item.succeeded, item.direction == .toMac {
                            Button("Reveal in Finder") {
                                NSWorkspace.shared.selectFile(item.localPath, inFileViewerRootedAtPath: "")
                            }
                            .controlSize(.small)
                        }
                    }
                }
            }
        }
        .frame(width: 520, height: 400)
        .onAppear { env.fileBrowser.refreshTransfers() }
    }

    // MARK: - Helpers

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

    private func fileIcon(for mime: String) -> String {
        if mime.hasPrefix("image/") { return "photo" }
        if mime.hasPrefix("video/") { return "film" }
        if mime.hasPrefix("audio/") { return "music.note" }
        if mime.hasPrefix("text/") { return "doc.text" }
        if mime.contains("pdf") { return "doc.richtext" }
        if mime.contains("zip") || mime.contains("compressed") { return "archivebox" }
        return "doc"
    }

    private var mediaCategoryList: [(MediaCategory, String)] {
        [
            (.recent, "Recent"), (.images, "Images"), (.videos, "Videos"),
            (.audio, "Audio"), (.documents, "Documents"), (.whatsApp, "WhatsApp"),
            (.downloads, "Downloads"),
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
