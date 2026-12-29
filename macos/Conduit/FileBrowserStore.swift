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
    /// F-57: only the newest directory load publishes.
    private var directoryLoads = LoadGeneration()
    @Published var errorMessage: String?
    /// Bound to the search pill. Call `searchQueryChanged(inMedia:)` after it changes.
    @Published var searchFilter: String = ""

    @Published private(set) var sortKey: FileSort.Key = .name { didSet { recomputeDisplay() } }
    @Published private(set) var sortOrder: FileSort.Order = .ascending { didSet { recomputeDisplay() } }

    /// What the browse list shows, filtered and sorted once per change instead of on every
    /// SwiftUI body pass: the open folder, or whole-phone search results.
    @Published private(set) var displayEntries: [FileItem] = []

    // MARK: - Whole-phone search

    enum SearchScope: CaseIterable {
        case folder, phone

        var title: String { self == .folder ? "This folder" : "Whole phone" }
    }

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
    /// The next pages, read while the list is scrolled.
    @Published private(set) var mediaPaging = MediaPaging()
    /// What the listed media was searched for: its next page is of the same search.
    private var mediaSearch = ""
    private var mediaGeneration = 0
    private var mediaReloadTask: Task<Void, Never>?

    // MARK: - Privacy blur

    @Published var privacyBlurEnabled = false

    // MARK: - Parts with their own changes

    // Views watch these directly: a change of this store redraws the whole window (AppEnvironment
    // forwards it), and progress, pictures and clicks come many times a second.
    let selection = FilePicker()
    let jobs = FileJobs()
    let thumbs: FileThumbs
    let overview = FileOverview()
    let look: FileLook
    /// Another phone, or none: questions about the old one's files are void.
    @Published private(set) var phoneGeneration = 0

    // MARK: - Internal

    private var client: ConduitClient?
    private var connected = false
    private var connectionEdge = ConnectionEdge()

    init(thumbs: FileThumbs = FileThumbs()) {
        self.thumbs = thumbs
        look = FileLook(jobs: jobs)
        jobs.onChanged = { [weak self] in self?.filesChanged() }
        jobs.onEnded = { [weak self] in self?.refreshTransfers() }
    }

    func attach(_ client: ConduitClient) {
        forgetPhone()
        self.client = client
        jobs.attach(client)
        thumbs.attach(client)
        overview.attach(client)
    }

    /// The client was shut down (R-01): cancel its subscriptions and let go of it.
    func detach() {
        forgetPhone()
        client = nil
        jobs.detach()
        thumbs.detach()
        overview.detach()
    }

    /// Another phone may come next: nothing of this one's files stays on the page.
    private func forgetPhone() {
        look.close()
        selection.clear()
        phoneGeneration &+= 1
        _ = directoryLoads.next()
        mediaGeneration &+= 1
        isLoading = false
        isLoadingMedia = false
        errorMessage = nil
        currentPath = "/"
        entries = []
        mediaEntries = []
        mediaTotalCount = 0
        mediaPaging = MediaPaging()
        transfers = []
        clearSearch()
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
        jobs.isConnected = active
        if active {
            // A newer phone app may have been installed meanwhile.
            if phoneSearchUnsupported {
                phoneSearchUnsupported = false
                runSearch(debounce: false)
            }
            if started {
                thumbs.sessionStarted()
                loadStorageSummary()
            }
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
        selection.clear()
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
        displayEntries = FileSort.sorted(items, by: sortKey, sortOrder, isDir: \.isDir, name: \.name, size: \.size, date: \.mtimeMs)
    }

    // MARK: - Search

    /// The search pill changed. Media reloads after a short pause; Browse filters the open
    /// folder at once and, with the whole phone chosen, asks the phone after `FileSearch.debounce`.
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

    func toggleSort(_ key: FileSort.Key) {
        if sortKey == key {
            sortOrder = sortOrder.reversed
        } else {
            sortKey = key
            sortOrder = key.firstOrder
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
        guard let client, connected else { return fail("Phone not connected") }
        let cleanName = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanName.isEmpty, !cleanName.contains("/") else {
            return fail("Invalid folder name")
        }
        let path = currentPath == "/" ? "/\(cleanName)" : "\(currentPath)/\(cleanName)"
        Task { [weak self] in
            do {
                try await Task.detached(priority: .userInitiated) {
                    try await client.vfsMkdir(path: path)
                }.value
                self?.loadDirectory()
            } catch {
                self?.fail(Self.message(for: error))
            }
        }
    }

    // MARK: - Rename

    func rename(item: FileItem, to newName: String) {
        guard let client, connected else { return fail("Phone not connected") }
        guard !FormatHelpers.isProtectedRoot(item.path) else { return fail("Cannot rename this folder") }
        let cleanName = newName.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanName.isEmpty, !cleanName.contains("/") else {
            return fail("Invalid file name")
        }
        let parentPath = FormatHelpers.parentPath(of: item.path)
        let newPath = parentPath == "/" ? "/\(cleanName)" : "\(parentPath)/\(cleanName)"
        Task { [weak self] in
            do {
                try await Task.detached(priority: .userInitiated) {
                    try await client.vfsRename(from: item.path, to: newPath, overwrite: false)
                }.value
                self?.filesChanged()
            } catch {
                self?.fail(Self.message(for: error))
            }
        }
    }

    /// Files on the phone moved, came or went: list and count again.
    private func filesChanged() {
        loadDirectory()
        refreshSearchIfActive()
        loadStorageSummary()
        if !mediaEntries.isEmpty { loadMedia(keeping: mediaEntries.count) }
    }

    // MARK: - Delete

    /// Deletes for good, all or (with a storage root among them) nothing. The page asked before.
    func delete(_ items: [FileItem]) {
        guard client != nil, connected else { return fail("Phone not connected") }
        guard PhoneFiles.mayDelete(items) else { return fail("Cannot delete this folder") }
        selection.clear()
        jobs.delete(items)
    }

    /// Conduit can switch to another phone by itself while a panel is open; the path was one on the old phone.
    static let otherPhone = "Another phone is in use now. Try again."

    // MARK: - Download

    /// One file goes where the save panel says, several and whole folders to Downloads/Conduit.
    func download(_ items: [FileItem]) {
        guard client != nil, connected else { return fail("Phone not connected") }
        guard items.count == 1, let item = items.first, !item.isDir else { return jobs.download(items) }
        let panel = NSSavePanel()
        panel.nameFieldStringValue = item.name
        panel.canCreateDirectories = true
        let phone = phoneGeneration
        Task {
            guard await Dialogs.choose(panel, on: .workspace), let url = panel.url else { return }
            guard phone == phoneGeneration else { return fail(Self.otherPhone) }
            jobs.save(item, to: url)
        }
    }

    /// Opens a file with its app: the file itself while the phone is mounted, else a copy.
    func open(_ item: FileItem, mountedAt mount: URL?) {
        guard client != nil, connected else { return fail("Phone not connected") }
        if let mount, let file = PhoneFiles.url(of: item.path, below: mount) {
            FileJobs.present(file)
        } else {
            jobs.open(item)
        }
    }

    // MARK: - Upload

    func upload(to directory: String) {
        guard connected else { return fail("Phone not connected") }
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseFiles = true
        panel.canChooseDirectories = true
        panel.message = "Choose files or whole folders to copy to the phone"
        panel.prompt = "Upload"
        let phone = phoneGeneration
        Task {
            guard await Dialogs.choose(panel, on: .workspace) else { return }
            guard phone == phoneGeneration else { return fail(Self.otherPhone) }
            upload(panel.urls, to: directory)
        }
    }

    /// Files and whole folders, from the panel or dropped.
    func upload(_ urls: [URL], to directory: String) {
        guard client != nil, connected else { return fail("Phone not connected") }
        jobs.upload(urls, to: directory)
    }

    // MARK: - Transfer history

    func refreshTransfers() {
        guard let client else { return }
        Task { [weak self] in
            let history = await Task.detached(priority: .utility) {
                client.vfsTransferHistory().filter { !FileLook.owns($0.localPath) }
            }.value
            self?.transfers = history
        }
    }

    // MARK: - Media

    /// `keeping`: how many files the same list shows now. It stays on the page and is replaced by as many.
    func loadMedia(keeping: Int = 0) {
        mediaReloadTask?.cancel()
        mediaReloadTask = nil
        mediaGeneration &+= 1
        mediaPaging = MediaPaging()
        guard let client, connected else {
            mediaEntries = []
            mediaTotalCount = 0
            isLoadingMedia = false
            return
        }
        let search = FileSearch.normalizedQuery(searchFilter) ?? ""
        let keeping = search == mediaSearch ? keeping : 0
        isLoadingMedia = keeping == 0
        mediaSearch = search
        let category = mediaCategory
        let generation = mediaGeneration
        Task { [weak self] in
            do {
                var paging = MediaPaging()
                var page = try await Self.mediaPage(client, category, search, offset: 0)
                var entries = paging.accept(page.entries, shown: [], path: \.path)
                while entries.count < keeping, self?.mediaGeneration == generation,
                      let offset = paging.begin(shown: entries.count, total: page.totalCount) {
                    page = try await Self.mediaPage(client, category, search, offset: offset)
                    entries += paging.accept(page.entries, shown: entries, path: \.path)
                }
                // Only the newest request may land (category or query changed meanwhile).
                guard let self, generation == self.mediaGeneration else { return }
                self.mediaEntries = entries
                self.mediaTotalCount = page.totalCount
                self.mediaPaging = paging
                self.isLoadingMedia = false
            } catch {
                guard let self, generation == self.mediaGeneration else { return }
                self.isLoadingMedia = false
                self.setError(Self.message(for: error))
            }
        }
    }

    /// The end of the listed media comes into view: its next page.
    func loadMoreMedia() {
        guard !isLoadingMedia, let client, connected,
              let offset = mediaPaging.begin(shown: mediaEntries.count, total: mediaTotalCount) else { return }
        let category = mediaCategory
        let search = mediaSearch
        let generation = mediaGeneration
        Task { [weak self] in
            do {
                let page = try await Self.mediaPage(client, category, search, offset: offset)
                guard let self, generation == self.mediaGeneration else { return }
                self.mediaEntries += self.mediaPaging.accept(page.entries, shown: self.mediaEntries, path: \.path)
                self.mediaTotalCount = page.totalCount
            } catch {
                guard let self, generation == self.mediaGeneration else { return }
                self.mediaPaging.failed()
                self.fail(Self.message(for: error))
            }
        }
    }

    private static func mediaPage(_ client: ConduitClient, _ category: MediaCategory, _ search: String,
                                  offset: UInt32) async throws -> MediaPage {
        try await Task.detached(priority: .userInitiated) {
            try await client.mediaQuery(category: category, search: search, offset: offset, limit: MediaPaging.pageSize)
        }.value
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

    // MARK: - Helpers

    /// The list could not be read: shown in its place.
    private func setError(_ msg: String) {
        errorMessage = msg
    }

    /// Something else did not work: a line at the bottom, the list stays.
    private func fail(_ msg: String) {
        jobs.show(.init(text: msg, isError: true))
    }

    nonisolated static func message(for error: Error) -> String {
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
