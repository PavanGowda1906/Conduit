import AppKit
import ConduitHelpers
import ConduitScrcpy

/// ⌘V with a picture or file, and drops, on the Mirror, PC Mode and app windows: brings them to the phone and has the
/// app that is open there take them (`HandOver`). Those windows belong to scrcpy, which only reports what happened.
/// A pasted picture is never written to a disk; other files go to `Download/Conduit`, where the user finds them if the
/// app wants none. Names and contents are never logged.
@MainActor
final class HandOverController {
    /// What only the app's other parts know.
    struct Surroundings {
        var appName: @MainActor (String) -> String
        /// PC Mode's windows and the size of its display.
        var pcMode: @MainActor () -> (windows: [PhoneTask], width: Int, height: Int)?
        var focus: @MainActor (_ serial: String, _ window: PhoneTask, _ display: Int) async throws -> Void
        var say: @MainActor (HandOver.Message) -> Void
        var askToInstall: @MainActor (_ names: [String], _ install: @escaping @MainActor () -> Void) -> Void
    }

    private let scrcpy: ScrcpySessionManager
    private let surroundings: Surroundings
    private let screenshots = MacScreenshots()
    private var client: ConduitClient?
    /// One after another: a second paste waits for the first.
    private let queue = SerialTaskQueue()
    private var dropped: [ScrcpySessionKey: [DroppedFile]] = [:]
    private var hint: DropHintPanel?
    /// The window it lies over, and that window's process: a restarted one is another.
    private var hinted: (key: ScrcpySessionKey, pid: pid_t)?

    init(scrcpy: ScrcpySessionManager, surroundings: Surroundings) {
        self.scrcpy = scrcpy
        self.surroundings = surroundings
        // Where every phone window looks when ⌘V is pressed.
        screenshots.onChange = { [mark = scrcpy.handOverMark] fresh in
            if fresh { try? Data("P".utf8).write(to: mark) } else { try? FileManager.default.removeItem(at: mark) }
        }
    }

    func windowsChanged() {
        screenshots.watch(scrcpy.hasOpenWindows)
        // One that ended in the middle of a drag says nothing more.
        if let hinted, scrcpy.pid(for: hinted.key) != hinted.pid {
            dropped[hinted.key] = nil
            hideHint()
        }
    }

    func attach(_ client: ConduitClient) { self.client = client }
    func detach() { client = nil }

    func reported(_ key: ScrcpySessionKey, _ notice: ScrcpyNotice) {
        switch notice {
        case .pasted:
            pasted(on: key)
        case .dragged(over: true):
            dropped[key] = nil
            showHint(on: key)
        case .dropped(let file):
            dropped[key, default: []].append(file)
        case .dragged(over: false):
            hideHint()
            if let files = dropped.removeValue(forKey: key), !files.isEmpty { drop(files, on: key) }
        default:
            break
        }
    }

    // MARK: Paste

    private func pasted(on key: ScrcpySessionKey) {
        guard let source = screenshots.take().map({ .files([$0]) }) ?? HandOverSource(.general) else {
            return say("error", "Nothing to paste", "The clipboard holds no picture or file Conduit can read.")
        }
        switch source {
        case .picture(let data): give(picture: data, name: nil, on: key)
        case .files(let urls): give(urls, on: key)
        }
    }

    /// The mirror without adb, where only the phone's own clipboard can take a picture. `paste` presses Paste there.
    func paste(_ source: HandOverSource, then paste: @escaping @MainActor () -> Void) {
        switch source {
        case .picture(let data):
            copy(data, orElse: nil, then: paste)
        case .files(let urls):
            guard urls.count == 1, HandOver.isPicture(urls[0].lastPathComponent) else { return save(urls) }
            read(urls[0]) { [weak self] in self?.copy($0, orElse: { self?.save(urls) }, then: paste) }
        }
    }

    // MARK: Drop

    private func drop(_ files: [DroppedFile], on key: ScrcpySessionKey) {
        let urls = files.map { URL(fileURLWithPath: $0.path) }
        let apps = urls.filter { HandOver.isApp($0.lastPathComponent) }
        if !apps.isEmpty {
            surroundings.askToInstall(apps.map(\.lastPathComponent)) { [weak self] in self?.install(apps) }
        }
        let rest = urls.filter { !HandOver.isApp($0.lastPathComponent) }
        guard !rest.isEmpty else { return }
        var window: PhoneTask?
        if key == .desktop, let desktop = surroundings.pcMode(), let first = files.first {
            window = HandOver.target(of: first, windows: desktop.windows, width: desktop.width, height: desktop.height)
            // On the desktop itself: no app was meant.
            if window == nil, first.x != nil { return save(rest) }
        }
        give(rest, on: key, window: window)
    }

    /// One after another; what went wrong is said at the end, or the next message would cover it.
    private func install(_ apps: [URL]) {
        Task { [weak self] in
            var failed: [String] = []
            for app in apps {
                self?.say("download", "Installing \(app.lastPathComponent)", "")
                do {
                    try await PhoneAppActions.install(apkPath: app.path)
                } catch {
                    failed.append(apps.count == 1 ? error.localizedDescription : "\(app.lastPathComponent): \(error.localizedDescription)")
                }
            }
            if failed.isEmpty {
                self?.say("check_circle", "Installed on the phone", apps.map(\.lastPathComponent).joined(separator: "\n"))
            } else {
                self?.say("error", failed.count == apps.count ? "Not installed" : "Not everything was installed", failed.joined(separator: "\n"))
            }
        }
    }

    // MARK: To the phone

    private func give(_ urls: [URL], on key: ScrcpySessionKey, window: PhoneTask? = nil) {
        if urls.count == 1, HandOver.isPicture(urls[0].lastPathComponent) {
            return read(urls[0]) { [weak self] in self?.give(picture: $0, name: urls[0], on: key, window: window) }
        }
        send(urls, on: key, window: window)
    }

    /// `name`: its file, which goes instead when it is no picture after all.
    private func give(picture: Data, name: URL?, on key: ScrcpySessionKey, window: PhoneTask? = nil) {
        var asFile: (@MainActor () -> Void)?
        if let name {
            asFile = { [weak self] in self?.send([name], on: key, window: window) }
        }
        copy(picture, orElse: asFile) { [weak self] in
            guard let self, let place = await self.place(of: key, window: window) else { return }
            await self.run(.picture, at: place, app: window?.package)
        }
    }

    private func read(_ file: URL, then: @escaping @MainActor (Data) -> Void) {
        Task { [weak self] in
            let data = await Task.detached(priority: .userInitiated) { try? Data(contentsOf: file, options: .mappedIfSafe) }.value
            if let data { then(data) } else { self?.unreadable(file) }
        }
    }

    /// Puts a picture on the phone's clipboard. `orElse`: it can't be read as one.
    private func copy(_ picture: Data, orElse: (@MainActor () -> Void)?, then: @escaping @MainActor () async -> Void) {
        guard let client else { return notConnected() }
        queue.enqueue { [weak self] in
            guard let ready = await Task.detached(priority: .userInitiated, operation: { PhonePicture.make(from: picture) }).value else {
                if let orElse { return orElse() }
                self?.say("error", "This picture can't be read", "Save it as a file and drop that on the window.")
                return
            }
            do {
                try await client.clipSetImage(mime: ready.mime, bytes: ready.bytes)
            } catch {
                self?.say("error", "It didn't reach the phone", "Check that Conduit is connected, then try again.")
                return
            }
            await then()
        }
    }

    private func send(_ urls: [URL], on key: ScrcpySessionKey, window: PhoneTask?) {
        upload(urls) { [weak self] paths in
            guard let self, let place = await self.place(of: key, window: window) else { return }
            await self.run(.files(paths), at: place, app: window?.package)
        }
    }

    private func save(_ urls: [URL]) {
        upload(urls) { [weak self] paths in
            guard let message = HandOver.message(.noApp, .files(paths), app: { $0 }) else { return }
            self?.surroundings.say(message)
        }
    }

    /// The transfer pill shows how far it is.
    private func upload(_ urls: [URL], then: @escaping @MainActor ([String]) async -> Void) {
        guard let client else { return notConnected() }
        guard urls.count <= HandOver.maxFiles else {
            return say("error", "Too many files at once", "At most \(HandOver.maxFiles) go to an app at a time. Files in Conduit takes any number.")
        }
        queue.enqueue { [weak self] in
            var paths: [String] = []
            for url in urls {
                switch await Task.detached(priority: .userInitiated, operation: { Self.look(at: url) }).value {
                case .file: break
                case .folder:
                    self?.say("folder", "Folders can't go to an app", "Drop them on Files in Conduit instead.")
                    continue
                case .tooLarge:
                    self?.say("error", "\(url.lastPathComponent) is too large", "At most \(FormatHelpers.formatBytes(HandoffPlanner.maxFileBytes)) can be sent.")
                    continue
                case .unreadable:
                    self?.unreadable(url)
                    continue
                }
                do {
                    paths.append(try await HandoffController.upload(url, with: client))
                } catch {
                    self?.say("error", "\(url.lastPathComponent) didn't reach the phone", "Check that Conduit is connected, then try again.")
                }
            }
            if !paths.isEmpty { await then(paths) }
        }
    }

    private enum Look { case file, folder, tooLarge, unreadable }

    /// Not on the main thread: a network volume may take long, and macOS may ask the user first.
    private nonisolated static func look(at url: URL) -> Look {
        guard let values = try? url.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey]) else { return .unreadable }
        if values.isRegularFile != true { return .folder }
        if UInt64(values.fileSize ?? 0) > HandoffPlanner.maxFileBytes { return .tooLarge }
        return FileManager.default.isReadableFile(atPath: url.path) ? .file : .unreadable
    }

    private struct Place {
        let serial: String
        let display: Int
    }

    /// Where the window's apps are. A window of PC Mode that is not in front comes there first.
    private func place(of key: ScrcpySessionKey, window: PhoneTask?) async -> Place? {
        let own = scrcpy.virtualDisplay(for: key)?.displayId
        // Only the Mirror may show the phone's own screen: anywhere else it would land in an app nobody meant.
        guard let serial = scrcpy.serial(for: key), ScrcpyCommandBuilder.isValidSerial(serial), let display = own ?? (key == .screen ? 0 : nil) else {
            say("error", "The phone's window went away", "Open it, then try again.")
            return nil
        }
        if let window { try? await surroundings.focus(serial, window, display) }
        return Place(serial: serial, display: display)
    }

    private func run(_ item: HandOver.Item, at place: Place, app: String?) async {
        var outcome: HandOver.Outcome?
        if let command = try? PhoneShellCommand.handOver(item, to: app, display: place.display, id: UUID().uuidString) {
            let answer = try? await PhoneShell.run(serial: place.serial, command, timeout: PhoneShellCommand.handOverTimeout, checkRefusal: false)
            outcome = answer.flatMap(HandOver.Outcome.parse)
        }
        if let message = HandOver.message(outcome, item, app: surroundings.appName) { surroundings.say(message) }
    }

    // MARK: Words

    private func say(_ icon: String, _ title: String, _ detail: String) {
        surroundings.say(HandOver.Message(icon: icon, title: title, detail: detail))
    }

    private func notConnected() {
        say("link_off", "Conduit on the phone isn't connected", "Pictures and files go through it. Connect it, then try again.")
    }

    private func unreadable(_ url: URL) {
        say("error", "\(url.lastPathComponent) can't be read",
            "If macOS asked about its folder, allow it in System Settings > Privacy & Security > Files and Folders.")
    }

    // MARK: While something is dragged

    private func showHint(on key: ScrcpySessionKey) {
        guard let pid = scrcpy.pid(for: key),
              // A dragged text or link is reported as well, and nothing takes it.
              NSPasteboard(name: .drag).canReadObject(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) else { return }
        hinted = (key, pid)
        Task { [weak self] in
            guard let window = await ScrcpyWindowLocator.locate(pid: pid), let frame = ScrcpyWindowLocator.appKitFrame(of: window),
                  let self, self.hinted?.pid == pid else { return }
            let panel = self.hint ?? DropHintPanel()
            self.hint = panel
            panel.show(over: frame, text: self.client == nil ? "Connect Conduit on the phone first"
                : key == .desktop ? "Drop it on the app that should get it" : "Drop it for the open app")
        }
    }

    private func hideHint() {
        hinted = nil
        hint?.hide()
    }
}
