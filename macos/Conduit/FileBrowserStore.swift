import AppKit
import ConduitHelpers

extension FileItem: Identifiable {
    public var id: String { path }
}

/// Main-actor store for the phone file browser and media gallery. Backed by `ConduitClient`
/// VFS/Media FFI calls. File contents and thumbnails are held in memory only: never logged,
/// never persisted to disk.
@MainActor
final class FileBrowserStore: ObservableObject {
    // MARK: - Browse state

    @Published var currentPath: String = "/"
    @Published var entries: [FileItem] = []
    @Published var isLoading = false
    @Published var isTransferring = false
    @Published var errorMessage: String?
    @Published var searchFilter: String = ""

    enum SortKey: String, CaseIterable { case name = "Name", size = "Size", date = "Modified" }
    enum SortOrder: String { case ascending, descending }
    @Published var sortKey: SortKey = .name
    @Published var sortOrder: SortOrder = .ascending

    // MARK: - Storage

    @Published var storage: StorageInfo?

    // MARK: - Transfer history

    @Published var transfers: [TransferItem] = []

    // MARK: - Media

    @Published var mediaCategory: MediaCategory = .recent
    @Published var mediaEntries: [FileItem] = []
    @Published var mediaTotalCount: UInt32 = 0
    @Published var isLoadingMedia = false

    // MARK: - Privacy blur

    @Published var privacyBlurEnabled = false

    // MARK: - Thumbnail cache

    /// Bounded in-memory cache; never written to disk.
    private let thumbnailCache = NSCache<NSString, NSImage>()
    private var inFlightThumbnails: Set<String> = []
    @Published private(set) var thumbnailRevision: Int = 0

    // MARK: - Internal

    private var client: ConduitClient?
    private var connected = false

    init() {
        thumbnailCache.countLimit = 128
    }

    func attach(_ client: ConduitClient) {
        self.client = client
    }

    func connectionChanged(active: Bool) {
        connected = active
        if active {
            loadStorageSummary()
            if entries.isEmpty || errorMessage != nil {
                loadDirectory()
            }
        } else {
            storage = nil
        }
    }

    // MARK: - Navigation

    func navigate(to path: String) {
        let normalized = path.isEmpty ? "/" : path
        guard normalized != currentPath || entries.isEmpty else { return }
        currentPath = normalized
        loadDirectory()
    }

    func navigateUp() {
        navigate(to: FormatHelpers.parentPath(of: currentPath))
    }

    func refresh() {
        loadDirectory()
        loadStorageSummary()
    }

    // MARK: - Directory listing

    func loadDirectory() {
        guard let client else {
            entries = []
            errorMessage = nil
            return
        }
        guard connected else {
            errorMessage = nil
            return
        }
        isLoading = true
        errorMessage = nil
        let path = currentPath
        Task { [weak self] in
            do {
                let allEntries = try await Task.detached(priority: .userInitiated) {
                    var items: [FileItem] = []
                    var offset: UInt32 = 0
                    let batchSize: UInt32 = 500
                    var hasMore = true
                    while hasMore {
                        let page = try await client.vfsList(path: path, offset: offset, limit: batchSize)
                        items.append(contentsOf: page.entries)
                        if page.entries.isEmpty { break }
                        hasMore = page.hasMore
                        offset += UInt32(page.entries.count)
                    }
                    return items
                }.value
                guard let self, self.currentPath == path else { return }
                self.entries = allEntries
                self.isLoading = false
                self.errorMessage = nil
            } catch {
                guard let self, self.currentPath == path else { return }
                self.isLoading = false
                self.setError(Self.message(for: error))
            }
        }
    }

    /// Returns entries filtered and sorted for display.
    var displayEntries: [FileItem] {
        var items = entries
        if !searchFilter.isEmpty {
            let query = searchFilter.lowercased()
            items = items.filter { $0.name.lowercased().contains(query) }
        }
        items.sort { a, b in
            if a.isDir != b.isDir { return a.isDir }
            let cmp: Bool
            switch sortKey {
            case .name: cmp = a.name.localizedStandardCompare(b.name) == .orderedAscending
            case .size: cmp = a.size < b.size
            case .date: cmp = a.mtimeMs < b.mtimeMs
            }
            return sortOrder == .ascending ? cmp : !cmp
        }
        return items
    }

    func toggleSort(_ key: SortKey) {
        if sortKey == key {
            sortOrder = sortOrder == .ascending ? .descending : .ascending
        } else {
            sortKey = key
            sortOrder = .ascending
        }
    }

    // MARK: - Storage summary

    func loadStorageSummary() {
        guard let client, connected else { return }
        Task { [weak self] in
            do {
                let info = try await Task.detached(priority: .utility) {
                    try await client.vfsStorageSummary()
                }.value
                self?.storage = info
            } catch {
                // Non-critical; keep existing value.
            }
        }
    }

    // MARK: - New Folder

    func createFolder(name: String) {
        guard let client, connected else { return setError("Phone not connected") }
        let cleanName = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanName.isEmpty, !cleanName.contains("/") else {
            return setError("Invalid folder name")
        }
        let path = currentPath == "/" ? "/\(cleanName)" : "\(currentPath)/\(cleanName)"
        Task { [weak self] in
            do {
                try await Task.detached(priority: .userInitiated) {
                    try await client.vfsMkdir(path: path)
                }.value
                self?.loadDirectory()
            } catch {
                self?.setError(Self.message(for: error))
            }
        }
    }

    // MARK: - Rename

    func rename(item: FileItem, to newName: String) {
        guard let client, connected else { return setError("Phone not connected") }
        guard !FormatHelpers.isProtectedRoot(item.path) else { return setError("Cannot rename this folder") }
        let cleanName = newName.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanName.isEmpty, !cleanName.contains("/") else {
            return setError("Invalid file name")
        }
        let parentPath = FormatHelpers.parentPath(of: item.path)
        let newPath = parentPath == "/" ? "/\(cleanName)" : "\(parentPath)/\(cleanName)"
        Task { [weak self] in
            do {
                try await Task.detached(priority: .userInitiated) {
                    try await client.vfsRename(from: item.path, to: newPath, overwrite: false)
                }.value
                self?.loadDirectory()
            } catch {
                self?.setError(Self.message(for: error))
            }
        }
    }

    // MARK: - Delete

    func delete(item: FileItem) {
        guard let client, connected else { return setError("Phone not connected") }
        guard !FormatHelpers.isProtectedRoot(item.path) else { return setError("Cannot delete this folder") }
        Task { [weak self] in
            do {
                try await Task.detached(priority: .userInitiated) {
                    try await client.vfsDelete(path: item.path, recursive: item.isDir)
                }.value
                self?.loadDirectory()
                self?.loadStorageSummary()
            } catch {
                self?.setError(Self.message(for: error))
            }
        }
    }

    // MARK: - Download

    func download(item: FileItem) {
        guard let client, connected else { return setError("Phone not connected") }
        let panel = NSSavePanel()
        panel.nameFieldStringValue = item.name
        panel.canCreateDirectories = true
        guard panel.runModal() == .OK, let url = panel.url else { return }
        isTransferring = true
        Task { [weak self] in
            defer { self?.isTransferring = false }
            do {
                _ = try await Task.detached(priority: .userInitiated) {
                    try await client.vfsDownloadFile(remotePath: item.path, localPath: url.path)
                }.value
                self?.refreshTransfers()
            } catch {
                self?.setError(Self.message(for: error))
                self?.refreshTransfers()
            }
        }
    }

    // MARK: - Upload

    func upload(to directory: String) {
        guard connected else { return setError("Phone not connected") }
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        guard panel.runModal() == .OK else { return }
        uploadFiles(panel.urls, to: directory)
    }

    func uploadDroppedFiles(_ urls: [URL], to directory: String) {
        let files = urls.filter { url in
            guard url.isFileURL else { return false }
            var isDir: ObjCBool = false
            return FileManager.default.fileExists(atPath: url.path, isDirectory: &isDir) && !isDir.boolValue
        }
        guard !files.isEmpty else {
            setError("Drop files (not folders) to upload")
            return
        }
        uploadFiles(files, to: directory)
    }

    private func uploadFiles(_ urls: [URL], to directory: String) {
        guard let client, connected else { return setError("Phone not connected") }
        isTransferring = true
        Task { [weak self] in
            defer { self?.isTransferring = false }
            for url in urls {
                let remotePath = directory == "/" ? "/\(url.lastPathComponent)" : "\(directory)/\(url.lastPathComponent)"
                do {
                    _ = try await Task.detached(priority: .userInitiated) {
                        try await client.vfsUploadFile(localPath: url.path, remotePath: remotePath, overwrite: false)
                    }.value
                } catch {
                    self?.setError(Self.message(for: error))
                    self?.refreshTransfers()
                    return
                }
            }
            self?.loadDirectory()
            self?.loadStorageSummary()
            self?.refreshTransfers()
        }
    }

    // MARK: - Transfer history

    func refreshTransfers() {
        guard let client else { return }
        Task { [weak self] in
            let history = await Task.detached(priority: .utility) {
                client.vfsTransferHistory()
            }.value
            self?.transfers = history
        }
    }

    // MARK: - Media

    func loadMedia() {
        guard let client, connected else {
            mediaEntries = []
            mediaTotalCount = 0
            return
        }
        isLoadingMedia = true
        let category = mediaCategory
        let search = searchFilter
        Task { [weak self] in
            do {
                let page = try await Task.detached(priority: .userInitiated) {
                    try await client.mediaQuery(category: category, search: search, offset: 0, limit: 200)
                }.value
                guard let self, self.mediaCategory == category else { return }
                self.mediaEntries = page.entries
                self.mediaTotalCount = page.totalCount
                self.isLoadingMedia = false
            } catch {
                guard let self, self.mediaCategory == category else { return }
                self.isLoadingMedia = false
                self.setError(Self.message(for: error))
            }
        }
    }

    // MARK: - Thumbnails

    func thumbnail(for path: String) -> NSImage? {
        thumbnailCache.object(forKey: path as NSString)
    }

    func loadThumbnail(for path: String) {
        guard thumbnailCache.object(forKey: path as NSString) == nil else { return }
        guard !inFlightThumbnails.contains(path) else { return }
        guard let client, connected else { return }
        inFlightThumbnails.insert(path)
        Task { [weak self] in
            defer { self?.inFlightThumbnails.remove(path) }
            do {
                let thumb = try await Task.detached(priority: .utility) {
                    try await client.mediaThumbnail(path: path, maxPx: 128)
                }.value
                if let img = NSImage(data: thumb.bytes) {
                    self?.thumbnailCache.setObject(img, forKey: path as NSString)
                    self?.thumbnailRevision += 1
                }
            } catch {
                // Thumbnails are best-effort.
            }
        }
    }

    // MARK: - Helpers

    private func setError(_ msg: String) {
        errorMessage = msg
    }

    private static func message(for error: Error) -> String {
        guard let e = error as? ConduitError else { return error.localizedDescription }
        switch e {
        case .NotConnected: return "Phone not connected"
        case .Timeout: return "Phone did not answer"
        case .PermissionDenied: return "Storage permission not granted on the phone"
        case .NotFound: return "File or folder not found"
        case .Conflict: return "A file or folder with that name already exists"
        case .FileSystem(let msg): return "File error: \(msg)"
        case .Remote(let status):
            switch status {
            case 403: return "Storage permission not granted on the phone"
            case 404: return "File or folder not found"
            default: return "Phone error \(status)"
            }
        default: return "File operation failed"
        }
    }
}
