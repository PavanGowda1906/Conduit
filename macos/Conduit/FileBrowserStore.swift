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
    @Published var entries: [FileItem] = [] { didSet { recomputeDisplay() } }
    @Published var isLoading = false
    /// F-57: one count per running transfer, so overlapping ones do not clear each other.
    @Published private var transferCounter = TransferCounter()
    var isTransferring: Bool { transferCounter.isBusy }
    /// F-57: only the newest directory load publishes.
    private var directoryLoads = LoadGeneration()
    @Published var errorMessage: String?
    /// Bound to the search pill. Call `searchQueryChanged(inMedia:)` after it changes.
    @Published var searchFilter: String = ""

    enum SortKey: String, CaseIterable { case name = "Name", size = "Size", date = "Modified" }
    enum SortOrder: String { case ascending, descending }
    @Published var sortKey: SortKey = .name { didSet { recomputeDisplay() } }
    @Published var sortOrder: SortOrder = .ascending { didSet { recomputeDisplay() } }

    /// What the browse list shows, filtered and sorted once per change instead of on every
    /// SwiftUI body pass: the open folder, or whole-phone search results.
    @Published private(set) var displayEntries: [FileItem] = []

    // MARK: - Whole-phone search

    enum SearchScope: String, CaseIterable { case folder = "This Folder", phone = "Whole Phone" }

    enum SearchState: Equatable {
        case idle
        case searching
        case done(count: Int, truncated: Bool)
        /// The phone app predates `vfs.search`; the folder filter is used instead.
        case unsupported
        case failed(String)
    }

    @Published private(set) var searchScope: SearchScope = .phone
    @Published private(set) var searchState: SearchState = .idle
    /// Last phone answer, best match first. Kept while a newer query is in flight and narrowed
    /// locally, so typing more never flashes an empty list.
    private var searchResults: [FileItem] = []
    /// The typing-pause wait; cancelled by every new keystroke.
    private var searchTask: Task<Void, Never>?
    private var searchGeneration = 0
    /// The phone walks on its single RPC worker (listings, thumbnails and upload chunks wait
    /// behind it), so only one search runs at a time and only the newest query waits for it.
    private var searchInFlight = false
    private var searchQueued = false
    private var phoneSearchUnsupported = false

    /// The list shows whole-phone results (rows show where each one lives).
    var showsPhoneResults: Bool {
        searchScope == .phone && !phoneSearchUnsupported && FileSearch.isPhoneQuery(searchFilter)
    }

    // MARK: - Storage

    @Published var storage: StorageInfo?

    // MARK: - Transfer history

    @Published var transfers: [TransferItem] = []

    // MARK: - Media

    @Published var mediaCategory: MediaCategory = .recent
    @Published var mediaEntries: [FileItem] = []
    @Published var mediaTotalCount: UInt32 = 0
    @Published var isLoadingMedia = false
    private var mediaGeneration = 0
    private var mediaReloadTask: Task<Void, Never>?

    // MARK: - Privacy blur

    @Published var privacyBlurEnabled = false

    // MARK: - Thumbnail cache

    /// Bounded in-memory cache; never written to disk.
    private let thumbnailCache = NSCache<NSString, NSImage>()
    private var inFlightThumbnails: Set<String> = []
    @Published private(set) var thumbnailRevision: Int = 0
    private var thumbnailBumpPending = false

    // MARK: - Internal

    private var client: ConduitClient?
    private var connected = false
    private var connectionEdge = ConnectionEdge()

    init() {
        thumbnailCache.countLimit = 128
    }

    func attach(_ client: ConduitClient) {
        self.client = client
    }

    /// The client was shut down (R-01): cancel its subscriptions and let go of it.
    func detach() {
        client = nil
    }

    /// R-43: what the Files and Home tabs already loaded in this session, so a tab switch does not
    /// list the folder or ask for storage again.
    private var sessionGeneration: UInt64 = 0
    private var listingStamp = LoadStamp<SessionPathKey>()
    private var storageStamp = LoadStamp<UInt64>()

    /// The Files tab appeared: list the folder only when this session has not listed it yet (or
    /// the last attempt failed).
    func loadIfStale() {
        guard connected, !isLoading else { return }
        if listingStamp.isStale(for: SessionPathKey(generation: sessionGeneration, path: currentPath)) || errorMessage != nil {
            loadDirectory()
        }
    }

    /// Home or Files appeared: storage is asked once per session (Refresh asks again).
    func loadStorageSummaryIfStale() {
        guard connected, storageStamp.isStale(for: sessionGeneration) else { return }
        loadStorageSummary()
    }

    func connectionChanged(active: Bool) {
        // Only a session start re-reads storage: onChange also fires for latency updates (R-04).
        let started = connectionEdge.update(active: active) == .started
        if started { sessionGeneration &+= 1 }
        connected = active
        if active {
            // A newer phone app may have been installed meanwhile.
            if phoneSearchUnsupported {
                phoneSearchUnsupported = false
                runSearch(debounce: false)
            }
            if started { loadStorageSummary() }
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
        // Opening a result leaves the search for that folder.
        if showsPhoneResults { clearSearch() }
        guard normalized != currentPath || entries.isEmpty else { return }
        currentPath = normalized
        loadDirectory()
    }

    func navigateUp() {
        navigate(to: FormatHelpers.parentPath(of: currentPath))
    }

    func refresh() {
        // Refresh (and a replaced session) always reloads; it also starts a new generation.
        sessionGeneration &+= 1
        loadDirectory()
        loadStorageSummary()
        refreshSearchIfActive()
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
        let key = SessionPathKey(generation: sessionGeneration, path: path)
        let token = directoryLoads.next()
        Task { [weak self] in
            do {
                let allEntries = try await Task.detached(priority: .userInitiated) {
                    var items: [FileItem] = []
                    var paging = DirectoryPaging()
                    let batchSize: UInt32 = 500
                    var more = true
                    while more {
                        let page = try await client.vfsList(path: path, offset: paging.offset, limit: batchSize)
                        items.append(contentsOf: page.entries)
                        more = paging.accept(pageCount: page.entries.count, hasMore: page.hasMore)
                    }
                    return items
                }.value
                guard let self, self.directoryLoads.isCurrent(token), self.currentPath == path else { return }
                self.entries = allEntries
                self.isLoading = false
                self.errorMessage = nil
                self.listingStamp.markLoaded(key)
            } catch {
                guard let self, self.directoryLoads.isCurrent(token), self.currentPath == path else { return }
                self.isLoading = false
                self.setError(Self.message(for: error))
            }
        }
    }

    private func recomputeDisplay() {
        if showsPhoneResults {
            displayEntries = FileSearch.ranked(searchResults, query: searchFilter, name: \.name, path: \.path)
            return
        }
        var items = entries
        if let query = FileSearch.normalizedQuery(searchFilter)?.lowercased() {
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
        displayEntries = items
    }

    // MARK: - Search

    /// The search pill changed. Media reloads after a short pause; Browse filters the open
    /// folder at once and, in Whole Phone scope, asks the phone after `FileSearch.debounce`.
    func searchQueryChanged(inMedia: Bool) {
        if inMedia {
            scheduleMediaReload()
        } else {
            runSearch(debounce: true)
        }
    }

    func setSearchScope(_ scope: SearchScope) {
        guard scope != searchScope else { return }
        searchScope = scope
        runSearch(debounce: false)
    }

    func clearSearch() {
        searchFilter = ""
        runSearch(debounce: false)
    }

    /// Re-runs a whole-phone search after a rename or delete so the results stay true.
    private func refreshSearchIfActive() {
        if showsPhoneResults { runSearch(debounce: false) }
    }

    private func runSearch(debounce: Bool) {
        searchTask?.cancel()
        searchGeneration &+= 1
        guard showsPhoneResults else {
            searchQueued = false
            searchResults = []
            searchState = phoneSearchUnsupported && searchScope == .phone && FileSearch.isPhoneQuery(searchFilter)
                ? .unsupported : .idle
            recomputeDisplay()
            return
        }
        recomputeDisplay()
        guard client != nil, connected else {
            searchState = .failed("Phone not connected")
            return
        }
        searchState = .searching
        guard debounce else { return startPhoneSearch() }
        searchTask = Task { [weak self] in
            try? await Task.sleep(for: FileSearch.debounce)
            guard !Task.isCancelled else { return }
            self?.startPhoneSearch()
        }
    }

    private func startPhoneSearch() {
        guard showsPhoneResults, let query = FileSearch.normalizedQuery(searchFilter), let client, connected else { return }
        if searchInFlight {
            searchQueued = true
            return
        }
        searchInFlight = true
        let generation = searchGeneration
        Task { [weak self] in
            let result: Result<FileListPage, Error>
            do {
                let page = try await Task.detached(priority: .userInitiated) {
                    try await client.vfsSearch(root: "/", query: query, limit: FileSearch.resultLimit)
                }.value
                result = .success(page)
            } catch {
                result = .failure(error)
            }
            guard let self else { return }
            self.searchInFlight = false
            if self.searchQueued {
                // The query changed while the phone was busy: ask for the newest one only.
                self.searchQueued = false
                self.startPhoneSearch()
            }
            guard generation == self.searchGeneration else { return }
            switch result {
            case .success(let page):
                self.searchResults = page.entries
                self.searchState = .done(count: page.entries.count, truncated: page.hasMore)
            case .failure(ConduitError.NotFound), .failure(ConduitError.Remote(status: 404)):
                // Root "/" always exists: a 404 means the phone app has no `vfs.search`.
                self.phoneSearchUnsupported = true
                self.searchResults = []
                self.searchState = .unsupported
            case .failure(let error):
                self.searchResults = []
                self.searchState = .failed(Self.message(for: error))
            }
            self.recomputeDisplay()
        }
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
        let generation = sessionGeneration
        Task { [weak self] in
            do {
                let info = try await Task.detached(priority: .utility) {
                    try await client.vfsStorageSummary()
                }.value
                self?.storage = info
                self?.storageStamp.markLoaded(generation)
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
                self?.refreshSearchIfActive()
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
                self?.refreshSearchIfActive()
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
        transferCounter.begin()
        Task { [weak self] in
            defer { self?.transferCounter.end() }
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
        transferCounter.begin()
        Task { [weak self] in
            defer { self?.transferCounter.end() }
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
        mediaReloadTask?.cancel()
        mediaReloadTask = nil
        mediaGeneration &+= 1
        guard let client, connected else {
            mediaEntries = []
            mediaTotalCount = 0
            isLoadingMedia = false
            return
        }
        isLoadingMedia = true
        let category = mediaCategory
        let search = FileSearch.normalizedQuery(searchFilter) ?? ""
        let generation = mediaGeneration
        Task { [weak self] in
            do {
                let page = try await Task.detached(priority: .userInitiated) {
                    try await client.mediaQuery(category: category, search: search, offset: 0, limit: 200)
                }.value
                // Only the newest request may land (category or query changed meanwhile).
                guard let self, generation == self.mediaGeneration else { return }
                self.mediaEntries = page.entries
                self.mediaTotalCount = page.totalCount
                self.isLoadingMedia = false
            } catch {
                guard let self, generation == self.mediaGeneration else { return }
                self.isLoadingMedia = false
                self.setError(Self.message(for: error))
            }
        }
    }

    /// One media query per typing pause instead of one per keystroke.
    private func scheduleMediaReload() {
        mediaReloadTask?.cancel()
        mediaReloadTask = Task { [weak self] in
            try? await Task.sleep(for: FileSearch.debounce)
            guard !Task.isCancelled else { return }
            self?.loadMedia()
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
                    self?.noteThumbnailLoaded()
                }
            } catch {
                // Thumbnails are best-effort.
            }
        }
    }

    /// Every published change re-renders the whole window (AppEnvironment forwards this store),
    /// so a grid of thumbnails arriving one by one is folded into one refresh per 100 ms.
    private func noteThumbnailLoaded() {
        guard !thumbnailBumpPending else { return }
        thumbnailBumpPending = true
        Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(100))
            guard let self else { return }
            self.thumbnailBumpPending = false
            self.thumbnailRevision &+= 1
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
        case .StorageFull: return "Not enough free space"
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
