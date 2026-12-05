import Foundation

/// User-facing text for a failed Finder mount. Pure, so it is unit-tested.
public enum MountFailure {
    /// `netfsStatus` is the `NetFSMountURLSync` result; `webdavRegistered` says whether macOS's
    /// `webdav` file system type is registered (`getvfsbyname("webdav")`), checked after the failure.
    ///
    /// On the V2437 Mac (macOS 27.2.1, 2026-12-06) the `com.apple.filesystems.webdav` kext stayed
    /// loaded but the `webdav` type had dropped out of the kernel (`lsvfs` lacked it), so every WebDAV
    /// mount, Finder's included, failed in `webdavfs_agent` with EINVAL (22) before any request.
    public static func message(netfsStatus: Int32, webdavRegistered: Bool) -> String {
        if !webdavRegistered {
            return "macOS WebDAV not loaded: restart the Mac"
        }
        switch netfsStatus {
        case 13, 80: // EACCES, EAUTH
            return "Mount refused: authentication failed"
        case 60: // ETIMEDOUT
            return "Mount timed out: try again"
        default:
            return "Mount failed (NetFS error \(netfsStatus))"
        }
    }
}
