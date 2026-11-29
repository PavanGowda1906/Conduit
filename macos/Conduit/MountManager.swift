import AppKit
import Darwin

/// Mounts the phone in Finder through the Rust loopback WebDAV server (`127.0.0.1` only).
/// Every `mount_webdav` / `umount` / `diskutil` call runs off the main thread with an argument
/// array, except `unmountAll()`, which is deliberately synchronous for app termination.
@MainActor
final class MountManager {
    enum State: Equatable {
        case unmounted
        case mounting
        case mounted(URL)
        case unmounting
        case failed(String)
    }

    private(set) var state: State = .unmounted
    var onChange: (() -> Void)?

    private var client: ConduitClient?
    private var tunnelActive = false
    private var deviceName = "Phone"
    private var graceTask: Task<Void, Never>?
    /// Where we last mounted (or tried to), so termination can clean up whatever state we are in.
    private var activeMountPoint: URL?

    private static let gracePeriod: Duration = .seconds(2)
    nonisolated private static let toolTimeout: TimeInterval = 15

    var mountedURL: URL? {
        if case .mounted(let url) = state { return url }
        return nil
    }

    var isBusy: Bool { state == .mounting || state == .unmounting }

    func attach(_ client: ConduitClient) {
        self.client = client
    }

    /// Feed every tunnel state change. A mount outlives brief reconnects but is ejected after
    /// `gracePeriod` without an active tunnel (otherwise Finder would hang on a dead server).
    func tunnelStateChanged(_ s: ConnState, deviceModel: String?) {
        tunnelActive = s == .active
        if let deviceModel, !deviceModel.isEmpty { deviceName = deviceModel }
        if tunnelActive {
            graceTask?.cancel()
            graceTask = nil
            return
        }
        guard mountedURL != nil, graceTask == nil else { return }
        graceTask = Task { [weak self] in
            try? await Task.sleep(for: Self.gracePeriod)
            guard !Task.isCancelled, let self else { return }
            self.graceTask = nil
            if !self.tunnelActive { self.unmount() }
        }
    }

    func mount() {
        guard let client else { return fail("Phone not connected") }
        guard tunnelActive else { return fail("Connect to the phone first") }
        switch state {
        case .unmounted, .failed: break
        default: return
        }
        let name = Self.sanitize(deviceName)
        let mountPoint = Self.mountRoot.appendingPathComponent(name, isDirectory: true)
        activeMountPoint = mountPoint
        set(.mounting)
        Task { [weak self] in
            let result = await Self.performMount(client: client, mountPoint: mountPoint, volumeName: name)
            guard let self else { return }
            switch result {
            case .success:
                self.set(.mounted(mountPoint))
                // Disconnected while mount_webdav was running: undo right away.
                if !self.tunnelActive { self.unmount() }
            case .failure(let message):
                self.activeMountPoint = nil
                self.set(.failed(message))
            }
        }
    }

    /// Ejects a finished mount. A mount still in progress re-checks the tunnel when it completes.
    func unmount() {
        guard let mountPoint = mountedURL else { return }
        let client = self.client
        set(.unmounting)
        Task { [weak self] in
            await Self.performUnmount(mountPoint: mountPoint, client: client)
            guard let self else { return }
            self.activeMountPoint = nil
            self.set(.unmounted)
        }
    }

    func openInFinder() {
        guard let url = mountedURL else { return }
        NSWorkspace.shared.open(url)
    }

    /// Synchronous eject for `applicationWillTerminate` (bounded by the tool timeouts).
    func unmountAll() {
        graceTask?.cancel()
        if let mp = mountedURL ?? activeMountPoint {
            Self.unmountSync(mp)
            try? FileManager.default.removeItem(at: mp) // only removes the (now empty) directory
        }
        client?.stopWebdavMountServer()
        activeMountPoint = nil
        state = .unmounted
    }

    private func set(_ s: State) {
        state = s
        onChange?()
    }

    private func fail(_ message: String) {
        set(.failed(message))
    }

    // MARK: - Off-main work

    private enum MountResult: Sendable {
        case success
        case failure(String)
    }

    private static var mountRoot: URL {
        FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Conduit/Mounts", isDirectory: true)
    }

    nonisolated private static func performMount(client: ConduitClient, mountPoint: URL, volumeName: String) async -> MountResult {
        await Task.detached(priority: .userInitiated) { () -> MountResult in
            let port: UInt16
            do {
                port = try client.startWebdavMountServer()
            } catch {
                return .failure("Could not start the file server")
            }
            let path = mountPoint.path
            do {
                try FileManager.default.createDirectory(at: mountPoint, withIntermediateDirectories: true)
            } catch {
                client.stopWebdavMountServer()
                return .failure("Could not create the mount point")
            }
            // A stale mount left by a crash would make mount_webdav fail with EBUSY.
            if isMountPoint(path) { unmountSync(mountPoint) }
            let status = run("/sbin/mount_webdav", ["-S", "-v", volumeName, "http://127.0.0.1:\(port)/", path], timeout: toolTimeout)
            if status == 0 && isMountPoint(path) { return .success }
            client.stopWebdavMountServer()
            try? FileManager.default.removeItem(at: mountPoint)
            return .failure("Mount failed (mount_webdav exited \(status))")
        }.value
    }

    nonisolated private static func performUnmount(mountPoint: URL, client: ConduitClient?) async {
        await Task.detached(priority: .userInitiated) {
            unmountSync(mountPoint)
            client?.stopWebdavMountServer()
            try? FileManager.default.removeItem(at: mountPoint)
        }.value
    }

    /// `umount`, falling back to `diskutil unmount force`. Blocking; never call on the main thread
    /// except from `unmountAll()` at termination.
    nonisolated private static func unmountSync(_ mountPoint: URL) {
        let path = mountPoint.path
        guard isMountPoint(path) else { return }
        if run("/sbin/umount", [path], timeout: 5) == 0, !isMountPoint(path) { return }
        _ = run("/usr/sbin/diskutil", ["unmount", "force", path], timeout: 10)
    }

    /// Runs a tool with an argument array (no shell), discarding output; returns its exit status
    /// or -1 on launch failure / timeout.
    nonisolated private static func run(_ tool: String, _ args: [String], timeout: TimeInterval) -> Int32 {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: tool)
        p.arguments = args
        p.standardInput = FileHandle.nullDevice
        p.standardOutput = FileHandle.nullDevice
        p.standardError = FileHandle.nullDevice
        let done = DispatchSemaphore(value: 0)
        p.terminationHandler = { _ in done.signal() }
        do {
            try p.run()
        } catch {
            return -1
        }
        if done.wait(timeout: .now() + timeout) == .timedOut {
            p.terminate()
            return -1
        }
        return p.terminationStatus
    }

    nonisolated static func isMountPoint(_ path: String) -> Bool {
        var info = statfs()
        guard statfs(path, &info) == 0 else { return false }
        let mountedOn = withUnsafePointer(to: &info.f_mntonname) {
            $0.withMemoryRebound(to: CChar.self, capacity: Int(MAXPATHLEN)) { String(cString: $0) }
        }
        return mountedOn == (path as NSString).resolvingSymlinksInPath
    }

    /// Volume / folder name: ASCII letters, digits, space, `-`, `_`; at most 40 characters.
    nonisolated static func sanitize(_ raw: String) -> String {
        var out = ""
        for scalar in raw.unicodeScalars {
            let ok = scalar.isASCII && (CharacterSet.alphanumerics.contains(scalar) || scalar == " " || scalar == "-" || scalar == "_")
            out.unicodeScalars.append(ok ? scalar : "_")
        }
        let trimmed = out.trimmingCharacters(in: CharacterSet(charactersIn: " _-."))
        let capped = String(trimmed.prefix(40)).trimmingCharacters(in: .whitespaces)
        return capped.isEmpty ? "Phone" : capped
    }
}
