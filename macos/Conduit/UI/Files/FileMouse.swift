import AppKit
import ConduitHelpers
import SwiftUI
import UniformTypeIdentifiers

// The mouse on a file: click, ⌘-click, ⇧-click and double-click, drag it out to Finder, drop
// things on a folder. AppKit, because SwiftUI's `onDrag` carries one item only and knows no
// modifier keys. It lies behind a row's or tile's texts, so its buttons stay on top.

struct FileMouse: NSViewRepresentable {
    let item: FileItem
    let isSelected: Bool
    /// `(⌘, ⇧)`
    let click: (Bool, Bool) -> Void
    let open: () -> Void
    /// What a drag that starts here carries.
    let drag: () -> FileDragOut?
    let jobs: FileJobs
    let isTarget: Binding<Bool>

    func makeNSView(context: Context) -> FileMouseView { FileMouseView() }

    func updateNSView(_ view: FileMouseView, context: Context) {
        view.isSelected = isSelected
        view.click = click
        view.open = open
        view.drag = drag
        view.jobs = jobs
        view.accept(into: item.isDir ? item.path : nil, isTarget: isTarget)
    }
}

/// A folder that takes drops but no clicks: a step of the path bar.
struct FolderDrop: NSViewRepresentable {
    let folder: String
    let jobs: FileJobs
    let isTarget: Binding<Bool>

    func makeNSView(context: Context) -> FolderDropView { FolderDropView() }

    func updateNSView(_ view: FolderDropView, context: Context) {
        view.jobs = jobs
        view.accept(into: folder, isTarget: isTarget)
    }
}

/// Files from this Mac are copied into the folder, phone files from this page are moved into it.
class FolderDropView: NSView {
    fileprivate(set) var jobs: FileJobs?
    private(set) var folder: String?
    private var isTarget: Binding<Bool>?
    /// What the drag above would do, asked once as it comes in.
    private var offered: NSDragOperation = []

    func accept(into folder: String?, isTarget: Binding<Bool>) {
        self.isTarget = isTarget
        guard folder != self.folder else { return }
        self.folder = folder
        if folder == nil {
            unregisterDraggedTypes()
        } else {
            registerForDraggedTypes([.fileURL] + NSFilePromiseReceiver.readableDraggedTypes.map { NSPasteboard.PasteboardType($0) })
        }
    }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    /// What a drop here would do.
    func operation(for info: NSDraggingInfo) -> NSDragOperation {
        guard let folder, let jobs else { return [] }
        if let own = info.draggingSource as? FileDragSource {
            return jobs.isCurrent(own.drag.link) && !PhoneFiles.moves(own.drag.items, into: folder).isEmpty ? .move : []
        }
        return Self.files(info).isEmpty ? [] : .copy
    }

    private static func files(_ info: NSDraggingInfo) -> [URL] {
        info.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL] ?? []
    }

    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        offer(operation(for: sender))
        return offered
    }

    override func draggingUpdated(_ sender: NSDraggingInfo) -> NSDragOperation { offered }

    override func draggingExited(_ sender: NSDraggingInfo?) { offer([]) }

    override func draggingEnded(_ sender: NSDraggingInfo) { offer([]) }

    private func offer(_ operation: NSDragOperation) {
        offered = operation
        if isTarget?.wrappedValue != (operation != []) { isTarget?.wrappedValue = operation != [] }
    }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        offer([])
        guard let folder, let jobs, operation(for: sender) != [] else { return false }
        if let own = sender.draggingSource as? FileDragSource {
            jobs.move(own.drag.items, into: folder)
        } else {
            jobs.upload(Self.files(sender), to: folder)
        }
        return true
    }
}

final class FileMouseView: FolderDropView {
    fileprivate(set) var isSelected = false
    fileprivate(set) var click: (Bool, Bool) -> Void = { _, _ in }
    fileprivate(set) var open: () -> Void = {}
    fileprivate(set) var drag: () -> FileDragOut? = { nil }

    private var press: FilePress?
    private var pressedAt = NSPoint.zero

    /// Only the left button: right-click opens the menu, everything else is not for a file.
    override func hitTest(_ point: NSPoint) -> NSView? {
        guard let event = NSApp.currentEvent, !event.modifierFlags.contains(.control) else { return nil }
        switch event.type {
        case .leftMouseDown, .leftMouseDragged, .leftMouseUp:
            return bounds.contains(convert(point, from: superview)) ? self : nil
        default:
            return nil
        }
    }

    override func mouseDown(with event: NSEvent) {
        // The cursor leaves the search field: ⌘A and Space are for the files now.
        window?.makeFirstResponder(nil)
        let flags = event.modifierFlags
        let press = FilePress(isSelected: isSelected, command: flags.contains(.command), shift: flags.contains(.shift), clicks: event.clickCount)
        self.press = press
        pressedAt = event.locationInWindow
        if press.selectsOnDown { click(press.command, press.shift) }
    }

    override func mouseDragged(with event: NSEvent) {
        guard press != nil else { return }
        let to = event.locationInWindow
        guard hypot(to.x - pressedAt.x, to.y - pressedAt.y) >= FilePress.dragDistance else { return }
        press = nil
        guard let drag = drag() else { return }
        FileDragSource.begin(drag, from: self, event: event)
    }

    override func mouseUp(with event: NSEvent) {
        guard let press else { return }
        self.press = nil
        if press.opensOnUp {
            open()
        } else if !press.selectsOnDown {
            click(press.command, press.shift)
        }
    }
}

/// Carries phone files to Finder and other apps: promises, copied only once they are dropped.
@MainActor
final class FileDragSource: NSObject, NSDraggingSource {
    let drag: FileDragOut
    private let jobs: FileJobs

    init(_ drag: FileDragOut, jobs: FileJobs) {
        self.drag = drag
        self.jobs = jobs
    }

    static func begin(_ drag: FileDragOut, from view: FileMouseView, event: NSEvent) {
        guard let jobs = view.jobs else { return }
        let source = FileDragSource(drag, jobs: jobs)
        let at = view.convert(event.locationInWindow, from: nil)
        let items = drag.items.map { item in
            let type = item.isDir ? UTType.folder : UTType(filenameExtension: (item.name as NSString).pathExtension) ?? .data
            let promise = FilePromise(item: item, source: source)
            let provider = NSFilePromiseProvider(fileType: type.identifier, delegate: promise)
            // The provider holds its delegate weakly, and asks it long after the drag ended.
            provider.userInfo = promise
            let dragged = NSDraggingItem(pasteboardWriter: provider)
            dragged.setDraggingFrame(NSRect(x: at.x - 20, y: at.y - 20, width: 40, height: 40), contents: NSWorkspace.shared.icon(for: type))
            return dragged
        }
        let session = view.beginDraggingSession(with: items, event: event, source: source)
        session.draggingFormation = .pile
        session.animatesToStartingPositionsOnCancelOrFail = !PixelMotion.reduceMotion
    }

    func draggingSession(_ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation {
        context == .withinApplication ? .move : .copy
    }

    fileprivate func copy(_ item: FileItem, to url: URL, done: @escaping @Sendable (Error?) -> Void) {
        jobs.copyOut(item, to: url, for: drag, done: done)
    }
}

/// One file of a drag. AppKit calls it on `queue`.
final class FilePromise: NSObject, NSFilePromiseProviderDelegate, Sendable {
    private let item: FileItem
    private let source: FileDragSource

    /// AppKit writes promises on a queue of ours, never on the main thread.
    private static let queue: OperationQueue = {
        let queue = OperationQueue()
        queue.qualityOfService = .userInitiated
        return queue
    }()

    init(item: FileItem, source: FileDragSource) {
        self.item = item
        self.source = source
    }

    func filePromiseProvider(_ provider: NSFilePromiseProvider, fileNameForType fileType: String) -> String {
        HandoffFileNames.sanitize(item.name)
    }

    func operationQueue(for provider: NSFilePromiseProvider) -> OperationQueue { Self.queue }

    func filePromiseProvider(_ provider: NSFilePromiseProvider, writePromiseTo url: URL, completionHandler: @escaping (Error?) -> Void) {
        let done = Completion(completionHandler)
        Task { @MainActor [item, source] in
            source.copy(item, to: url) { done.run($0) }
        }
    }

    private final class Completion: @unchecked Sendable {
        private let handler: (Error?) -> Void
        init(_ handler: @escaping (Error?) -> Void) { self.handler = handler }
        func run(_ error: Error?) { handler(error) }
    }
}
