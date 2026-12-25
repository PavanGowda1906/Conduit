import AppKit
import ConduitHelpers

/// What the Files page is doing with the phone's files: batches of copies with their progress and
/// Cancel, and what the last one did. Its own object, so a moving bar redraws only itself.
@MainActor
final class FileJobs: ObservableObject {
    struct Job: Identifiable {
        let id = UUID()
        let toPhone: Bool
        let title: String
        fileprivate let progress = BatchProgress()
        fileprivate(set) var isStopping = false
        fileprivate(set) var fraction = 0.0
        /// `Preparing…`, `60 MB of 96 MB`, `3 of 12 files`.
        fileprivate(set) var detail = "Preparing…"
        fileprivate var task: Task<Void, Never>?
    }

    /// A line at the bottom of the page.
    struct Note: Identifiable, Equatable {
        let id = UUID()
        let text: String
        var isError = false
        /// Stays until the next one: something is still going on.
        var isBusy = false
        fileprivate(set) var undo: [PhoneFiles.Move] = []
        var canUndo: Bool { !undo.isEmpty }
    }

    @Published private(set) var jobs: [Job] = []
    @Published private(set) var note: Note?

    /// Files on the phone changed: list them again.
    var onChanged: () -> Void = {}
    /// A job ended, whichever way: the history has a new line.
    var onEnded: () -> Void = {}
    /// Something was saved to Downloads/Conduit (the transfer pill shows it).
    var onSaved: ((TransferReceipt) -> Void)?
    /// One question for all names that are taken; nil calls the upload off.
    var askAboutConflict: @MainActor (_ names: [String], _ folder: String) async -> UploadConflict? = FileJobs.ask

    private var link: PhoneFilesLink?
    private let destinations = Destinations()
    private var noteTimeout: Task<Void, Never>?
    private var ticker: Task<Void, Never>?
    /// Files that were being copied when the user cancelled, for the few seconds the core lists them.
    private var cancelled: Set<Copy> = []

    private struct Copy: Hashable {
        let name: String
        let toPhone: Bool
    }

    // MARK: - The phone

    func attach(_ client: ConduitClient) {
        stopAll()
        link = PhoneFilesLink(client: client)
    }

    func detach() {
        stopAll()
        link = nil
        show(nil)
    }

    /// Whether `other` is the phone shown now.
    func isCurrent(_ other: PhoneFilesLink) -> Bool { link?.client === other.client }

    var currentLink: PhoneFilesLink? { link }

    private func stopAll() {
        for job in jobs { cancel(job.id) }
    }

    // MARK: - To the phone

    /// Copies files and whole folders into `dir`.
    func upload(_ urls: [URL], to dir: String) {
        guard let link, !urls.isEmpty else { return }
        let title = PhoneFiles.title(count: urls.count, first: urls.first?.lastPathComponent)
        start(toPhone: true, title: title) { [weak self] progress in
            let sources = await Self.sources(urls)
            guard !sources.isEmpty else {
                self?.show(Note(text: "Those can't be copied to the phone", isError: true))
                return
            }
            let taken: Set<String>
            do {
                taken = try await PhoneFileCopier.names(in: dir, of: link)
            } catch {
                if !Task.isCancelled { self?.show(Note(text: link.explain(error), isError: true)) }
                return
            }
            let clashes = sources.filter { taken.contains($0.name.lowercased()) }.map(\.name)
            var onConflict = UploadConflict.skip
            if !clashes.isEmpty {
                guard let answer = await self?.askAboutConflict(clashes, dir), !Task.isCancelled else { return }
                onConflict = answer
            }
            let outcome = await PhoneFileCopier.upload(sources, into: dir, of: link, taken: taken, onConflict: onConflict, progress: progress)
            guard let self, self.isCurrent(link) else { return }
            if let outcome { self.show(Note(text: outcome.text("uploaded"), isError: outcome.error != nil)) }
            // After a cancel too: some may be there.
            self.onChanged()
        }
    }

    private nonisolated static func sources(_ urls: [URL]) async -> [UploadSource] { PhoneFileCopier.sources(urls) }

    // MARK: - To this Mac

    /// Copies files and whole folders into Downloads/Conduit.
    func download(_ items: [FileItem]) {
        guard let link, !items.isEmpty else { return }
        start(toPhone: false, title: PhoneFiles.title(count: items.count, first: items.first?.name)) { [weak self] progress in
            guard let destinations = self?.destinations else { return }
            guard let root = await Self.downloads() else {
                self?.show(Note(text: "The Downloads folder can't be used", isError: true))
                return
            }
            let outcome = await PhoneFileCopier.download(items, into: root, from: link, destinations: destinations,
                                                         progress: progress, onSaved: HandoffController.markDownloaded)
            guard let outcome else { return }
            self?.report(outcome, count: items.count)
        }
    }

    /// Copies one file to the place the user chose.
    func save(_ item: FileItem, to url: URL) {
        guard let link else { return }
        start(toPhone: false, title: item.name) { [weak self] progress in
            let outcome = await PhoneFileCopier.copy(item, to: url, replacing: true, from: link, progress: progress,
                                                     onSaved: HandoffController.markDownloaded)
            if let outcome, outcome.failed > 0 { self?.show(Note(text: outcome.text("downloaded"), isError: true)) }
        }
    }

    /// Copies one file to Downloads/Conduit and opens it with its app; one that could run
    /// something is only shown in Finder.
    func open(_ item: FileItem) {
        guard let link else { return }
        start(toPhone: false, title: item.name) { [weak self] progress in
            guard let destinations = self?.destinations else { return }
            guard let root = await Self.downloads() else {
                self?.show(Note(text: "The Downloads folder can't be used", isError: true))
                return
            }
            let outcome = await PhoneFileCopier.download([item], into: root, from: link, destinations: destinations,
                                                         progress: progress, onSaved: HandoffController.markDownloaded)
            guard let outcome else { return }
            guard let url = outcome.saved.first else {
                self?.show(Note(text: outcome.text("downloaded"), isError: true))
                return
            }
            Self.present(url)
        }
    }

    /// Opens a file, or shows it in Finder when opening could run something. Not on the main
    /// thread: a file on the mounted phone is asked about over the link.
    static func present(_ url: URL) {
        Task.detached(priority: .userInitiated) {
            if HandoffFileNames.isRiskyToOpen(url.lastPathComponent) {
                NSWorkspace.shared.activateFileViewerSelecting([url])
            } else {
                NSWorkspace.shared.open(url)
            }
        }
    }

    private nonisolated static func downloads() async -> URL? { HandoffController.downloadsRoot() }

    private func report(_ outcome: BatchOutcome, count: Int) {
        let why = outcome.error.map { ": \($0)" } ?? ""
        let failure: String?
        if outcome.failed > 0 {
            let missing = outcome.failed == 1 ? "1 file is missing" : "\(PhoneFiles.filesText(outcome.failed)) are missing"
            failure = outcome.saved.isEmpty ? (outcome.error ?? missing) : missing + why
        } else {
            failure = outcome.error
        }
        let single = outcome.saved.count == 1 && !outcome.saved[0].hasDirectoryPath
        onSaved?(TransferReceipt(files: outcome.saved, total: count, failure: failure,
                                 canOpen: single && !HandoffFileNames.isRiskyToOpen(outcome.saved[0].lastPathComponent)))
    }

    // MARK: - Dragged out

    /// A drag that ended in Finder or another app: every item is copied to where it was dropped,
    /// one after another, as one job.
    func copyOut(_ item: FileItem, to url: URL, for drag: FileDragOut, done: @escaping @Sendable (Error?) -> Void) {
        drag.waiting.append((item, url, done))
        guard !drag.isRunning else { return }
        drag.isRunning = true
        let link = drag.link
        let title = PhoneFiles.title(count: drag.count, first: item.name)
        start(toPhone: false, title: title) { [weak self] progress in
            defer { drag.isRunning = false }
            var failed: BatchOutcome?
            while !drag.waiting.isEmpty {
                let (item, url, done) = drag.waiting.removeFirst()
                let outcome = Task.isCancelled ? nil
                    : await PhoneFileCopier.copy(item, to: url, replacing: false, from: link, progress: progress,
                                                 onSaved: HandoffController.markDownloaded)
                if let outcome, outcome.failed == 0 {
                    done(nil)
                } else {
                    if let outcome { failed = outcome }
                    done(CocoaError(outcome == nil ? .userCancelled : .fileWriteUnknown))
                }
                // The next promise is a moment behind.
                if drag.waiting.isEmpty { try? await Task.sleep(for: .milliseconds(150)) }
            }
            if let failed { self?.show(Note(text: failed.text("downloaded"), isError: true)) }
        }
    }

    // MARK: - On the phone

    /// Moves `items` into `dir`; the note offers Undo.
    func move(_ items: [FileItem], into dir: String) {
        let moves = PhoneFiles.moves(items, into: dir)
        guard let link, !moves.isEmpty else { return }
        run(moves, link: link) { done in "\(PhoneFiles.itemsText(done)) moved into \(PhoneFiles.folderName(dir))" }
    }

    func undo(_ note: Note) {
        guard let link, note.canUndo, self.note?.id == note.id else { return }
        show(nil)
        run(note.undo, link: link, canUndo: false) { "\(PhoneFiles.itemsText($0)) moved back" }
    }

    private func run(_ moves: [PhoneFiles.Move], link: PhoneFilesLink, canUndo: Bool = true, text: @escaping (Int) -> String) {
        Task {
            let (done, problem) = await PhoneFileCopier.move(moves, on: link)
            guard isCurrent(link) else { return }
            var note = Note(text: [done.isEmpty ? nil : text(done.count), problem].compactMap { $0 }.joined(separator: ". "),
                            isError: problem != nil)
            if canUndo { note.undo = done.reversed().map(\.undone) }
            show(note)
            onChanged()
        }
    }

    /// Deletes for good. The page asked before.
    func delete(_ items: [FileItem]) {
        guard let link, !items.isEmpty else { return }
        let what = items.count == 1 ? "\"\(items[0].name)\"" : PhoneFiles.itemsText(items.count)
        show(Note(text: "Deleting \(what)…", isBusy: true))
        Task {
            let problem = await PhoneFileCopier.delete(items, on: link)
            guard isCurrent(link) else { return }
            show(problem.map { Note(text: $0, isError: true) } ?? Note(text: "\(what) deleted"))
            onChanged()
        }
    }

    // MARK: - Jobs

    /// Runs `work` as a row with Cancel.
    @discardableResult
    func start(toPhone: Bool, title: String, work: @escaping @MainActor (BatchProgress) async -> Void) -> UUID {
        var job = Job(toPhone: toPhone, title: title)
        let id = job.id
        let progress = job.progress
        job.task = Task { [weak self] in
            await work(progress)
            self?.finished(id)
        }
        jobs.append(job)
        tick()
        return id
    }

    func cancel(_ id: UUID) {
        guard let i = jobs.firstIndex(where: { $0.id == id }), !jobs[i].isStopping else { return }
        jobs[i].isStopping = true
        jobs[i].detail = "Stopping…"
        jobs[i].task?.cancel()
        let copy = Copy(name: jobs[i].progress.state.current, toPhone: jobs[i].toPhone)
        cancelled.insert(copy)
        Task { [weak self] in
            try? await Task.sleep(for: .seconds(8))
            self?.cancelled.remove(copy)
        }
    }

    /// The running job that is copying this file now; nil when two are at files of the same name.
    func job(copying name: String, toPhone: Bool) -> UUID? {
        let found = jobs.filter { $0.toPhone == toPhone && !$0.isStopping && $0.progress.state.current == name }
        return found.count == 1 ? found[0].id : nil
    }

    func wasCancelled(_ name: String, toPhone: Bool) -> Bool { cancelled.contains(Copy(name: name, toPhone: toPhone)) }

    private func finished(_ id: UUID) {
        jobs.removeAll { $0.id == id }
        if jobs.isEmpty {
            ticker?.cancel()
            ticker = nil
        }
        onEnded()
    }

    /// Reads the progress twice a second while something runs.
    private func tick() {
        guard ticker == nil else { return }
        ticker = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(500))
                guard let client = self?.link?.client else { continue }
                let running = await Task.detached(priority: .utility) { client.vfsActiveTransfers() }.value
                if Task.isCancelled { return }
                self?.update(running.filter { $0.state == .running })
            }
        }
    }

    private func update(_ running: [ActiveTransferItem]) {
        for i in jobs.indices where !jobs[i].isStopping {
            let state = jobs[i].progress.state
            let file = running.first { $0.name == state.current && ($0.direction == .toPhone) == jobs[i].toPhone }
            let part = file.map { $0.totalBytes == 0 ? 0 : Double($0.doneBytes) / Double($0.totalBytes) } ?? 0
            let fraction = state.fraction(part: part)
            let detail = state.detail(doneBytes: file?.doneBytes, totalBytes: file?.totalBytes)
            if jobs[i].fraction != fraction { jobs[i].fraction = fraction }
            if jobs[i].detail != detail { jobs[i].detail = detail }
        }
    }

    // MARK: - Notes

    func show(_ note: Note?) {
        noteTimeout?.cancel()
        self.note = note
        guard let note, !note.isBusy else { return }
        NSAccessibility.post(element: NSApp.mainWindow ?? NSApp as Any, notification: .announcementRequested, userInfo: [
            .announcement: note.text, .priority: NSAccessibilityPriorityLevel.medium.rawValue,
        ])
        noteTimeout = Task { [weak self] in
            try? await Task.sleep(for: .seconds(note.canUndo || note.isError ? 12 : 6))
            if !Task.isCancelled { self?.note = nil }
        }
    }

    // MARK: - The question

    private static func ask(_ names: [String], in folder: String) async -> UploadConflict? {
        let question = PhoneFiles.conflictQuestion(names: names, folder: folder)
        let alert = NSAlert()
        alert.messageText = question.title
        alert.informativeText = question.message
        alert.addButton(withTitle: "Keep Both")
        alert.addButton(withTitle: "Replace").hasDestructiveAction = true
        alert.addButton(withTitle: "Skip")
        alert.addButton(withTitle: "Cancel").keyEquivalent = "\u{1b}"
        let answer: NSApplication.ModalResponse
        // A drop from Finder leaves Finder in front, and Conduit without a main window.
        let window = NSApp.mainWindow ?? NSApp.keyWindow ?? NSApp.orderedWindows.first { $0.isVisible && $0.canBecomeMain && !$0.isSheet }
        if let window {
            if !NSApp.isActive {
                if #available(macOS 14.0, *) { NSApp.activate() } else { NSApp.activate(ignoringOtherApps: true) }
                window.makeKeyAndOrderFront(nil)
            }
            answer = await withTaskCancellationHandler {
                await alert.beginSheetModal(for: window)
            } onCancel: {
                // The phone went away: the question is over.
                Task { @MainActor in window.endSheet(alert.window, returnCode: .cancel) }
            }
        } else {
            answer = await alert.runBesideTheRest()
        }
        switch answer {
        case .alertFirstButtonReturn: return .keepBoth
        case .alertSecondButtonReturn: return .replace
        case .alertThirdButtonReturn: return .skip
        default: return nil
        }
    }
}

extension NSAlert {
    /// `runModal` inside a Task or a main-queue block holds up everything else on the main actor until it is
    /// answered. From the run loop it does not.
    @MainActor
    func runBesideTheRest() async -> NSApplication.ModalResponse {
        await withCheckedContinuation { answered in
            RunLoop.main.perform { MainActor.assumeIsolated { answered.resume(returning: self.runModal()) } }
        }
    }
}

/// One drag of phone files: what was picked up, from which phone, and the copies it still owes.
@MainActor
final class FileDragOut {
    let items: [FileItem]
    let link: PhoneFilesLink
    var count: Int { items.count }
    fileprivate var waiting: [(item: FileItem, url: URL, done: @Sendable (Error?) -> Void)] = []
    fileprivate var isRunning = false

    init(items: [FileItem], link: PhoneFilesLink) {
        self.items = items
        self.link = link
    }
}
