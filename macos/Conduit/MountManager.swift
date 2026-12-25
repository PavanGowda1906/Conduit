import AppKit
import ConduitHelpers
import Darwin
import NetFS

/// Mounts the phone in Finder through the Rust loopback WebDAV server (`127.0.0.1` only).
/// The mount happens in-process with NetFS: the per-start Basic-auth token is handed over in
/// memory and never appears in any process's argv. NetFS picks the mount point itself
/// (`/Volumes/<device>`; mounting inside TCC-protected `~/Library` is denied), and the path it
/// returns is the one we eject. macOS creates and removes that folder; we never touch it.
/// NetFS, `umount` and `diskutil` run off the main thread, except in `unmountAll()`, which is
/// deliberately synchronous for app termination.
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
    /// Latest phone model, from the session snapshot's `sys.hello` (R-02), read when a mount
    /// starts. It is not known yet when the tunnel first turns active, so it must not be
    /// captured at that moment.
    var deviceName: () -> String? = { nil }
    private var graceTask: Task<Void, Never>?
    /// A drop ejected the volume, not the user: it comes back with the connection.
    private var resume = false
    /// Mounts waiting for the snapshot that carries `sys.hello` (no polling).
    private var helloWaiters: [CheckedContinuation<Void, Never>] = []

    private static let gracePeriod: Duration = .seconds(2)
    /// How long a mount request waits for `sys.hello` before falling back to "Phone".
    private static let helloWait: Duration = .seconds(2)

    var mountedURL: URL? {
        if case .mounted(let url) = state { return url }
        return nil
    }

    var isBusy: Bool { state == .mounting || state == .unmounting }

    func attach(_ client: ConduitClient) {
        self.client = client
    }

    /// The client was shut down (R-01), and its WebDAV server with it. A re-pair reconnects
    /// within the grace period, so eject a mount still showing now instead of leaving Finder on
    /// a dead server.
    func detach() {
        graceTask?.cancel()
        graceTask = nil
        peerIdentified()
        unmount()
        client = nil
    }

    /// Feed every tunnel state change. A mount outlives brief reconnects but is ejected after
    /// `gracePeriod` without an active tunnel (otherwise Finder would hang on a dead server), and then
    /// comes back with it.
    func tunnelStateChanged(_ s: ConnState) {
        tunnelActive = s == .active
        switch MountStep.next(isActive: tunnelActive, isMounted: mountedURL != nil, isEjectPending: graceTask != nil, resume: resume) {
        case .none:
            break
        case .keep:
            graceTask?.cancel()
            graceTask = nil
        case .mountAgain:
            mount()
        case .ejectSoon:
            graceTask = Task { [weak self] in
                try? await Task.sleep(for: Self.gracePeriod)
                guard !Task.isCancelled, let self else { return }
                self.graceTask = nil
                if !self.tunnelActive { self.eject(resume: true) }
            }
        }
    }

    func mount() {
        guard let client else { return fail("Phone not connected") }
        guard tunnelActive else { return fail("Connect to the phone first") }
        switch state {
        case .unmounted, .failed: break
        default: return
        }
        resume = false
        set(.mounting)
        Task { [weak self] in
            guard let self else { return }
            let name = await self.currentDeviceName()
            let result = await Self.performMount(client: client, deviceName: name)
            switch result {
            case .success(let mountPoint):
                self.set(.mounted(mountPoint))
                // Disconnected while the mount was in progress: undo right away. Another phone's volume
                // does not come back.
                if self.client !== client { self.unmount() } else if !self.tunnelActive { self.eject(resume: true) }
            case .failure(let message):
                self.set(.failed(message))
            }
        }
    }

    /// Ejects a finished mount for good. A mount still in progress re-checks the tunnel when it completes.
    func unmount() {
        resume = false
        eject(resume: false)
    }

    private func eject(resume: Bool) {
        guard let mountPoint = mountedURL else { return }
        self.resume = resume
        let client = self.client
        set(.unmounting)
        Task { [weak self] in
            let wasMounted = await Self.performUnmount(mountPoint: mountPoint, client: client)
            guard let self else { return }
            // Ejected in Finder before.
            if !wasMounted { self.resume = false }
            self.set(.unmounted)
            // The phone was back before the volume was gone.
            if self.resume, self.tunnelActive { self.mount() }
        }
    }

    /// The session snapshot now carries the phone's `sys.hello`: wake mounts waiting for it.
    func peerIdentified() {
        let waiters = helloWaiters
        helloWaiters = []
        waiters.forEach { $0.resume() }
    }

    /// The phone model; when `sys.hello` has not arrived yet, waits for the snapshot that brings
    /// it (`peerIdentified`), at most `helloWait`. The server sanitizes the name.
    private func currentDeviceName() async -> String {
        if let name = knownDeviceName() { return name }
        let timeout = Task { [weak self] in
            try? await Task.sleep(for: Self.helloWait)
            if !Task.isCancelled { self?.peerIdentified() }
        }
        await withCheckedContinuation { helloWaiters.append($0) }
        timeout.cancel()
        return knownDeviceName() ?? "Phone"
    }

    private func knownDeviceName() -> String? {
        deviceName().flatMap { $0.isEmpty ? nil : $0 }
    }

    func openInFinder() {
        guard let url = mountedURL else { return }
        NSWorkspace.shared.open(url)
    }

    /// Unpair: ejects the volume and stops the WebDAV server off the main actor, while the client
    /// still exists (F-23). Unlike `unmountAll()` it never blocks the main actor.
    func unmountForUnpair() async {
        graceTask?.cancel()
        graceTask = nil
        resume = false
        let client = self.client
        let mountPoint = mountedURL
        if mountPoint != nil { set(.unmounting) }
        await Task.detached(priority: .userInitiated) {
            if let mountPoint { MountManager.unmountSync(mountPoint) }
            client?.stopWebdavMountServer()
        }.value
        set(.unmounted)
    }

    /// Synchronous eject for `applicationWillTerminate` (bounded by the tool timeouts).
    /// `umount` / `diskutil` receive only the mount-point path.
    func unmountAll() {
        graceTask?.cancel()
        resume = false
        if let mp = mountedURL {
            Self.unmountSync(mp)
        }
        client?.stopWebdavMountServer()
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
        case success(URL)
        case failure(String)
    }

    nonisolated private static func performMount(client: ConduitClient, deviceName: String) async -> MountResult {
        await Task.detached(priority: .userInitiated) { () -> MountResult in
            let server: WebDavMount
            do {
                server = try client.startWebdavMountServer(volumeName: deviceName)
            } catch {
                return .failure("Could not start the file server")
            }
            // A mount left by a crash still holds /Volumes/<name>; a new one would become "<name> 1".
            ejectStaleMounts(mountPath: server.mountPath)
            // webdavfs names the volume after the last URL path component (the device name),
            // so Finder shows that instead of the server address.
            guard let url = URL(string: "http://127.0.0.1:\(server.port)\(server.mountPath)") else {
                client.stopWebdavMountServer()
                return .failure("Invalid mount URL")
            }
            let (status, mountedAt) = netfsMount(url: url, password: server.authToken)
            if status == 0, let mountedAt, isMountPoint(mountedAt) {
                return .success(URL(fileURLWithPath: mountedAt, isDirectory: true))
            }
            if status == 0, let mountedAt { unmountSync(URL(fileURLWithPath: mountedAt)) }
            client.stopWebdavMountServer()
            // Checked after the failure, not before: on a fresh boot the kext loads during the mount.
            return .failure(MountFailure.message(netfsStatus: status, webdavRegistered: webdavFilesystemRegistered()))
        }.value
    }

    /// Whether macOS's `webdav` file system type is registered in the kernel. When it is missing,
    /// every WebDAV mount fails in `webdavfs_agent` with EINVAL, whatever the server does.
    nonisolated private static func webdavFilesystemRegistered() -> Bool {
        var vfc = vfsconf()
        return getvfsbyname("webdav", &vfc) == 0
    }

    /// Blocking NetFS mount without UI at a mount point macOS chooses; returns the status and the
    /// mounted path. Credentials stay in this process.
    nonisolated private static func netfsMount(url: URL, password: String) -> (Int32, String?) {
        let open = NSMutableDictionary()
        open[kNAUIOptionKey] = kNAUIOptionNoUI
        open[kNetFSAllowLoopbackKey] = true
        var points: Unmanaged<CFArray>?
        let status = NetFSMountURLSync(url as CFURL, nil, webdavUsername() as CFString, password as CFString,
                                       open as CFMutableDictionary, nil, &points)
        let paths = points?.takeRetainedValue() as? [String]
        return (status, paths?.first)
    }

    /// Ejects earlier Conduit WebDAV mounts of the same volume (loopback source ending in the
    /// server's encoded `mountPath`), e.g. left behind when the app was killed.
    nonisolated private static func ejectStaleMounts(mountPath: String) {
        var list: UnsafeMutablePointer<statfs>?
        let n = getmntinfo(&list, MNT_NOWAIT)
        guard n > 0, let list else { return }
        var stale: [String] = []
        for i in 0..<Int(n) {
            var fs = list[i]
            let type = cString(&fs.f_fstypename, MFSTYPENAMELEN)
            let from = cString(&fs.f_mntfromname, MAXPATHLEN)
            let on = cString(&fs.f_mntonname, MAXPATHLEN)
            if type == "webdav", from.hasPrefix("http://127.0.0.1:"), from.hasSuffix(mountPath), on.hasPrefix("/Volumes/") {
                stale.append(on)
            }
        }
        stale.forEach { unmountSync(URL(fileURLWithPath: $0)) }
    }

    nonisolated private static func cString<T>(_ field: inout T, _ capacity: Int32) -> String {
        withUnsafePointer(to: &field) {
            $0.withMemoryRebound(to: CChar.self, capacity: Int(capacity)) { String(cString: $0) }
        }
    }

    /// Whether it was still mounted.
    nonisolated private static func performUnmount(mountPoint: URL, client: ConduitClient?) async -> Bool {
        await Task.detached(priority: .userInitiated) {
            let wasMounted = isMountPoint(mountPoint.path)
            if wasMounted { unmountSync(mountPoint) }
            client?.stopWebdavMountServer()
            return wasMounted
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
        guard let out = ProcessRunner.runBlocking(tool, args, options: .init(timeout: timeout)), !out.timedOut else {
            return -1
        }
        return out.status
    }

    nonisolated static func isMountPoint(_ path: String) -> Bool {
        var info = statfs()
        guard statfs(path, &info) == 0 else { return false }
        return cString(&info.f_mntonname, MAXPATHLEN) == (path as NSString).resolvingSymlinksInPath
    }
}
