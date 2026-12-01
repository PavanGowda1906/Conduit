import ConduitHelpers
import SwiftUI
import UniformTypeIdentifiers

/// Phone file & media browser matching `Conduit — Files`: Browse/Media mode switch,
/// clickable breadcrumbs, search, Privacy Hide Blur toggle, drag-and-drop upload,
/// Transfer History sheet, and 7-category Media thumbnail grid.
struct FilesView: View {
    @EnvironmentObject private var env: AppEnvironment
    @Environment(\.conduitPalette) private var palette

    enum Mode: String, CaseIterable { case browse = "Browse", media = "Media" }
    @State private var mode: Mode = .browse
    @State private var selectedFileIDs: Set<String> = []
    @State private var showNewFolderSheet = false
    @State private var newFolderName = ""
    @State private var showTransferHistory = false
    @State private var renameItem: FileItem?
    @State private var renameText = ""
    @State private var deleteItem: FileItem?
    @State private var isDropTargeted = false

    var body: some View {
        VStack(spacing: ConduitTheme.spaceMd) {
            controlHeaderCard

            if let s = env.fileBrowser.storage {
                storageStrip(s)
            }

            if let s = env.fileBrowser.storage, !s.allFilesAccess, env.tunnel.state == .active {
                ConduitBanner(
                    message: "All Files Access is disabled on the phone. Enable it in Conduit on Android to browse files.",
                    tone: .warning,
                    icon: "lock.shield",
                    actionTitle: "Refresh"
                ) {
                    env.fileBrowser.refresh()
                }
            }

            Group {
                if mode == .browse {
                    browseContent
                } else {
                    mediaContent
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .padding(ConduitTheme.spaceXl)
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

    // MARK: - Control Header

    @ViewBuilder
    private var controlHeaderCard: some View {
        ConduitCard(padding: 12) {
            VStack(spacing: 10) {
                HStack(spacing: 10) {
                    Picker("Mode", selection: $mode) {
                        ForEach(Mode.allCases, id: \.self) { Text($0.rawValue) }
                    }
                    .labelsHidden()
                    .pickerStyle(.segmented)
                    .frame(width: 152)

                    if mode == .browse {
                        breadcrumbs
                    } else {
                        Spacer()
                    }

                    if env.fileBrowser.isTransferring {
                        ProgressView()
                            .controlSize(.small)
                            .help("Transfer in progress")
                    }

                    ConduitSearchField(
                        placeholder: "Filter files…",
                        text: Binding(
                            get: { env.fileBrowser.searchFilter },
                            set: { env.fileBrowser.searchFilter = $0 }
                        ),
                        minWidth: 150,
                        maxWidth: 200
                    )
                }

                Divider().overlay(palette.borderHairline)

                HStack(spacing: 8) {
                    if mode == .browse {
                        sortMenuButton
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
                    .buttonStyle(ConduitButtonStyle(variant: .subtle, compact: true, iconOnly: true))
                    .help("Refresh")
                    .disabled(env.tunnel.state != .active)

                    privacyToggleButton

                    if mode == .browse {
                        Button { showNewFolderSheet = true } label: {
                            Label("New Folder", systemImage: "folder.badge.plus")
                        }
                        .buttonStyle(ConduitButtonStyle(variant: .subtle, compact: true))
                        .disabled(env.tunnel.state != .active)

                        Button { env.fileBrowser.upload(to: env.fileBrowser.currentPath) } label: {
                            Label("Upload", systemImage: "square.and.arrow.up")
                        }
                        .buttonStyle(ConduitButtonStyle(variant: .secondary, compact: true))
                        .disabled(env.tunnel.state != .active)
                    }

                    Spacer()

                    Button { showTransferHistory = true } label: {
                        Image(systemName: "clock.arrow.circlepath")
                    }
                    .buttonStyle(ConduitButtonStyle(variant: .subtle, compact: true, iconOnly: true))
                    .help("Transfer History")

                    mountToolbar
                }
                .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    @ViewBuilder
    private var sortMenuButton: some View {
        let shape = RoundedRectangle(cornerRadius: ConduitTheme.buttonRadius, style: .continuous)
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
            Label("Sort: \(env.fileBrowser.sortKey.rawValue)", systemImage: "arrow.up.arrow.down")
                .font(.system(size: 11.5, weight: .medium))
                .foregroundStyle(palette.textPrimary)
                .padding(.horizontal, 11)
                .frame(height: ConduitTheme.compactControlHeight)
                .background(Color.white.opacity(0.05), in: shape)
                .overlay(shape.strokeBorder(Color.white.opacity(0.08), lineWidth: 0.75))
        }
        .menuStyle(.borderlessButton)
        .fixedSize()
        .help("Sort files")
    }

    @ViewBuilder
    private var privacyToggleButton: some View {
        let on = env.fileBrowser.privacyBlurEnabled
        Button {
            env.fileBrowser.privacyBlurEnabled.toggle()
        } label: {
            Label("Privacy", systemImage: on ? "eye.slash.fill" : "eye.slash")
        }
        .buttonStyle(ConduitButtonStyle(variant: on ? .primary : .subtle, compact: true))
        .help("Privacy Hide — blur thumbnails, filenames, and paths")
    }

    @ViewBuilder
    private var breadcrumbs: some View {
        let crumbs = FormatHelpers.breadcrumbs(for: env.fileBrowser.currentPath)
        HStack(spacing: 5) {
            Button { env.fileBrowser.navigateUp() } label: {
                Image(systemName: "chevron.left")
            }
            .buttonStyle(ConduitButtonStyle(variant: .subtle, compact: true, iconOnly: true))
            .disabled(env.fileBrowser.currentPath == "/")
            .help("Up")

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 4) {
                    ForEach(Array(crumbs.enumerated()), id: \.offset) { index, crumb in
                        if index > 0 {
                            Image(systemName: "chevron.right")
                                .font(.system(size: 9, weight: .semibold))
                                .foregroundStyle(palette.textQuaternary)
                        }
                        Button {
                            env.fileBrowser.navigate(to: crumb.path)
                        } label: {
                            HStack(spacing: 4) {
                                if index == 0 {
                                    Image(systemName: "iphone")
                                        .font(.system(size: 10))
                                }
                                Text(crumb.label)
                                    .font(ConduitTheme.bodySubtext.weight(index == crumbs.count - 1 ? .semibold : .regular))
                            }
                            .foregroundStyle(index == crumbs.count - 1 ? palette.textPrimary : palette.textSecondary)
                            .padding(.horizontal, 8)
                            .frame(height: 24)
                            .background(
                                index == crumbs.count - 1 ? Color.white.opacity(0.08) : Color.clear,
                                in: RoundedRectangle(cornerRadius: 6, style: .continuous)
                            )
                        }
                        .buttonStyle(.plain)
                        .blur(radius: (index > 0 && env.fileBrowser.privacyBlurEnabled) ? 6 : 0)
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder
    private var mountToolbar: some View {
        let mounted = env.mounts.mountedURL != nil
        HStack(spacing: 6) {
            Button {
                if mounted { env.mounts.unmount() } else { env.mounts.mount() }
            } label: {
                Label(mounted ? "Eject" : "Mount", systemImage: mounted ? "eject" : "externaldrive")
            }
            .buttonStyle(ConduitButtonStyle(variant: .secondary, compact: true))
            .disabled(env.mounts.isBusy || (!mounted && env.tunnel.state != .active))

            if mounted {
                Button { env.mounts.openInFinder() } label: {
                    Label("Finder", systemImage: "folder")
                }
                .buttonStyle(ConduitButtonStyle(variant: .primary, compact: true))
                .help("Open in Finder")
            }
        }
    }

    // MARK: - Storage Strip

    @ViewBuilder
    private func storageStrip(_ s: StorageInfo) -> some View {
        let progress = FormatHelpers.storageProgress(used: s.usedBytes, total: s.totalBytes)
        ConduitCard(padding: 12) {
            HStack(spacing: 16) {
                HStack(spacing: 6) {
                    Text(FormatHelpers.formatBytes(s.freeBytes))
                        .font(ConduitTheme.metricMono)
                        .foregroundStyle(palette.textPrimary)
                        .monospacedDigit()
                    Text("available of \(FormatHelpers.formatBytes(s.totalBytes))")
                        .font(ConduitTheme.bodySubtext)
                        .foregroundStyle(palette.textSecondary)
                }

                MetricBar(
                    progress: progress,
                    tint: progress > 0.9 ? ConduitTheme.systemRed : palette.accent,
                    secondaryTint: progress > 0.9 ? ConduitTheme.systemOrange : palette.accentSecondary,
                    height: 6
                )

                Text("\(FormatHelpers.formatBytes(s.usedBytes)) used")
                    .font(ConduitTheme.metricMono)
                    .foregroundStyle(palette.textTertiary)
                    .monospacedDigit()
            }
        }
    }

    // MARK: - Browse Content

    @ViewBuilder
    private var browseContent: some View {
        ConduitCard(
            borderColor: isDropTargeted ? palette.accentSecondary.opacity(0.75) : nil,
            padding: 0
        ) {
            Group {
                if env.tunnel.state != .active {
                    ConduitEmptyState(
                        icon: "cable.connector.slash",
                        title: "Phone Not Connected",
                        message: "Connect your phone to browse storage folders, upload files, or mount in Finder.",
                        actionTitle: env.tunnel.state == .disconnected ? "Connect Phone" : nil
                    ) {
                        env.tunnel.connect()
                    }
                } else if env.fileBrowser.isLoading && env.fileBrowser.entries.isEmpty {
                    ProgressView("Loading files…")
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if let error = env.fileBrowser.errorMessage {
                    ConduitEmptyState(
                        icon: "exclamationmark.triangle",
                        title: "Could Not Load Folder",
                        message: error,
                        actionTitle: "Retry"
                    ) {
                        env.fileBrowser.refresh()
                    }
                } else if env.fileBrowser.displayEntries.isEmpty {
                    ConduitEmptyState(
                        icon: "folder",
                        title: env.fileBrowser.searchFilter.isEmpty ? "Empty Folder" : "No Matching Files",
                        message: env.fileBrowser.searchFilter.isEmpty
                            ? "Drop files here or click Upload to copy files to your phone."
                            : "Try a different search filter."
                    )
                } else {
                    Table(env.fileBrowser.displayEntries, selection: $selectedFileIDs) {
                        TableColumn("Name") { item in
                            HStack(spacing: 8) {
                                Image(systemName: item.isDir ? "folder.fill" : fileIcon(for: item.mime))
                                    .foregroundStyle(item.isDir ? palette.accent : palette.textSecondary)
                                Text(item.name)
                                    .font(ConduitTheme.bodyDefault)
                                    .foregroundStyle(palette.textPrimary)
                                    .blur(radius: env.fileBrowser.privacyBlurEnabled ? 6 : 0)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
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
                        .width(min: 240, ideal: 380)

                        TableColumn("Size") { item in
                            Text(item.isDir ? "—" : FormatHelpers.formatBytes(item.size))
                                .font(ConduitTheme.metricMono)
                                .foregroundStyle(palette.textSecondary)
                                .monospacedDigit()
                        }
                        .width(100)

                        TableColumn("Modified") { item in
                            Text(Self.dateFormatter.string(from: Date(timeIntervalSince1970: Double(item.mtimeMs) / 1000)))
                                .font(ConduitTheme.bodySubtext)
                                .foregroundStyle(palette.textSecondary)
                        }
                        .width(160)
                    }
                    .scrollContentBackground(.hidden)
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
        }
        .clipShape(RoundedRectangle(cornerRadius: ConduitTheme.cardRadius, style: .continuous))
        .onDrop(of: [.fileURL], isTargeted: $isDropTargeted) { providers in
            handleDrop(providers)
        }
    }

    // MARK: - Media Content

    @ViewBuilder
    private var mediaContent: some View {
        VStack(spacing: ConduitTheme.spaceMd) {
            ConduitCard(padding: 10) {
                HStack(spacing: 8) {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 6) {
                            ForEach(mediaCategoryList, id: \.0) { cat, label, icon in
                                let selected = env.fileBrowser.mediaCategory == cat
                                Button {
                                    env.fileBrowser.mediaCategory = cat
                                    env.fileBrowser.loadMedia()
                                } label: {
                                    Label(label, systemImage: icon)
                                        .font(ConduitTheme.labelCaption.weight(selected ? .semibold : .medium))
                                        .foregroundStyle(selected ? palette.accentForeground : palette.textSecondary)
                                        .padding(.horizontal, 11)
                                        .frame(height: ConduitTheme.compactControlHeight)
                                        .background(
                                            selected ? palette.accent : Color.white.opacity(0.06),
                                            in: Capsule()
                                        )
                                        .overlay(
                                            Capsule()
                                                .strokeBorder(selected ? Color.white.opacity(0.20) : palette.borderHairline, lineWidth: 0.75)
                                        )
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }

                    if env.fileBrowser.mediaTotalCount > 0 {
                        StatusPill(
                            text: "\(env.fileBrowser.mediaTotalCount) items",
                            tint: palette.accentSecondary
                        )
                    }
                }
            }

            ConduitCard(padding: 0) {
                if env.tunnel.state != .active {
                    ConduitEmptyState(
                        icon: "cable.connector.slash",
                        title: "Phone Not Connected",
                        message: "Connect your phone to browse categorized photos, videos, audio, and documents.",
                        actionTitle: env.tunnel.state == .disconnected ? "Connect Phone" : nil
                    ) {
                        env.tunnel.connect()
                    }
                } else if env.fileBrowser.isLoadingMedia {
                    ProgressView("Loading media…")
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if env.fileBrowser.mediaEntries.isEmpty {
                    ConduitEmptyState(
                        icon: "photo.on.rectangle",
                        title: "No Media Found",
                        message: "No items matched this category."
                    )
                } else {
                    ScrollView {
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 132, maximum: 164), spacing: 12)], spacing: 12) {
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
                        .padding(14)
                    }
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: ConduitTheme.cardRadius, style: .continuous))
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
        VStack(alignment: .leading, spacing: 6) {
            ZStack {
                palette.surfaceDim
                if let img = env.fileBrowser.thumbnail(for: item.path) {
                    Image(nsImage: img)
                        .resizable()
                        .aspectRatio(contentMode: .fill)
                } else {
                    Image(systemName: fileIcon(for: item.mime))
                        .font(.system(size: 24))
                        .foregroundStyle(palette.textTertiary)
                        .onAppear { env.fileBrowser.loadThumbnail(for: item.path) }
                }
            }
            .frame(height: 112)
            .frame(maxWidth: .infinity)
            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .strokeBorder(palette.borderHairline, lineWidth: 0.75)
            )
            .blur(radius: env.fileBrowser.privacyBlurEnabled ? 10 : 0)

            VStack(alignment: .leading, spacing: 2) {
                Text(item.name)
                    .font(ConduitTheme.labelCaption)
                    .foregroundStyle(palette.textPrimary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .blur(radius: env.fileBrowser.privacyBlurEnabled ? 6 : 0)
                Text(FormatHelpers.formatBytes(item.size))
                    .font(.system(size: 10, weight: .medium, design: .monospaced))
                    .foregroundStyle(palette.textTertiary)
                    .monospacedDigit()
            }
        }
        .padding(8)
        .background(palette.surfaceContainer.opacity(0.7), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .strokeBorder(palette.borderHairline, lineWidth: 0.75)
        )
    }

    // MARK: - Sheets

    @ViewBuilder
    private var newFolderSheet: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("New Folder")
                .font(ConduitTheme.headlineSm)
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
        .frame(width: 340)
        .preferredColorScheme(.dark)
    }

    @ViewBuilder
    private var transferHistorySheet: some View {
        VStack(spacing: 0) {
            HStack {
                Label("Transfer History", systemImage: "clock.arrow.circlepath")
                    .font(ConduitTheme.headlineSm)
                Spacer()
                Button("Refresh") { env.fileBrowser.refreshTransfers() }
                    .buttonStyle(ConduitButtonStyle(variant: .secondary, compact: true))
                Button("Done") { showTransferHistory = false }
                    .buttonStyle(ConduitButtonStyle(variant: .primary, compact: true))
                    .keyboardShortcut(.cancelAction)
            }
            .padding(16)
            Divider()
            if env.fileBrowser.transfers.isEmpty {
                ConduitEmptyState(
                    icon: "arrow.up.arrow.down.circle",
                    title: "No Transfers Yet",
                    message: "Uploads and downloads in this session appear here."
                )
            } else {
                List(Array(env.fileBrowser.transfers.enumerated()), id: \.offset) { _, item in
                    HStack(spacing: 10) {
                        Image(systemName: item.direction == .toMac ? "arrow.down.circle.fill" : "arrow.up.circle.fill")
                            .foregroundStyle(item.direction == .toMac ? palette.accent : palette.accentSecondary)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(URL(fileURLWithPath: item.remotePath).lastPathComponent)
                                .font(ConduitTheme.bodyMedium)
                                .lineLimit(1)
                                .truncationMode(.middle)
                                .blur(radius: env.fileBrowser.privacyBlurEnabled ? 6 : 0)
                            HStack(spacing: 6) {
                                Text(item.direction == .toMac ? "To Mac" : "To Phone")
                                    .font(ConduitTheme.labelCaption)
                                    .foregroundStyle(palette.textSecondary)
                                Text(FormatHelpers.formatBytes(item.bytes))
                                    .font(ConduitTheme.metricMono)
                                    .foregroundStyle(palette.textSecondary)
                                if item.succeeded {
                                    Image(systemName: "checkmark.circle.fill")
                                        .foregroundStyle(palette.accent)
                                        .font(.caption)
                                } else {
                                    Image(systemName: "xmark.circle.fill")
                                        .foregroundStyle(ConduitTheme.systemRed)
                                        .font(.caption)
                                    if let err = item.error {
                                        Text(err).font(.caption2).foregroundStyle(ConduitTheme.systemRed)
                                    }
                                }
                            }
                        }
                        Spacer()
                        if item.succeeded, item.direction == .toMac {
                            Button("Reveal in Finder") {
                                NSWorkspace.shared.selectFile(item.localPath, inFileViewerRootedAtPath: "")
                            }
                            .buttonStyle(ConduitButtonStyle(variant: .secondary, compact: true))
                        }
                    }
                    .padding(.vertical, 2)
                }
            }
        }
        .frame(width: 540, height: 420)
        .preferredColorScheme(.dark)
        .onAppear { env.fileBrowser.refreshTransfers() }
    }

    // MARK: - Helpers

    private func fileIcon(for mime: String) -> String {
        if mime.hasPrefix("image/") { return "photo" }
        if mime.hasPrefix("video/") { return "film" }
        if mime.hasPrefix("audio/") { return "music.note" }
        if mime.hasPrefix("text/") { return "doc.text" }
        if mime.contains("pdf") { return "doc.richtext" }
        if mime.contains("zip") || mime.contains("compressed") { return "archivebox" }
        return "doc"
    }

    private var mediaCategoryList: [(MediaCategory, String, String)] {
        [
            (.recent, "Recent", "clock"),
            (.images, "Images", "photo"),
            (.videos, "Videos", "film"),
            (.audio, "Audio", "music.note"),
            (.documents, "Documents", "doc.text"),
            (.whatsApp, "WhatsApp", "message"),
            (.downloads, "Downloads", "arrow.down.circle"),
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
