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
            return "macOS can't show the phone in Finder right now. Restart the Mac"
        }
        switch netfsStatus {
        case 13, 80: // EACCES, EAUTH
            return "Finder couldn't open the phone: macOS refused it. Try again"
        case 60: // ETIMEDOUT
            return "Finder couldn't open the phone in time. Try again"
        default:
            return "Finder couldn't open the phone (NetFS error \(netfsStatus))"
        }
    }
}
