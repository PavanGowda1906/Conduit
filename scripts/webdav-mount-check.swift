// Live mount check for the loopback WebDAV server (run via scripts/webdav-mount-check.sh).
//
// Starts the `mock_server` example, reads its port and Basic-auth token from a pipe, mounts it
// with NetFS exactly like the app does (credentials in memory, never argv), then verifies:
//   * the mount completes in under 2 s (see `is_macos_webdavfs` in conduit-webdav: reporting a
//     volume size to webdavfs makes every mount stall ~90 s, so the size is not reported);
//   * the mount works through authentication (a file reads back);
//   * the token appears in no process's argv;
//   * the volume name is the requested display name and it lives under /Volumes;
//   * unmounting leaves nothing behind in /Volumes.
// Unmounts with /sbin/umount (fallback diskutil) and exits non-zero on any failure.

import Foundation
import NetFS

func fail(_ msg: String) -> Never {
    FileHandle.standardError.write(Data("FAIL: \(msg)\n".utf8))
    exit(1)
}

func run(_ tool: String, _ args: [String]) -> (Int32, String) {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: tool)
    p.arguments = args
    let out = Pipe()
    p.standardOutput = out
    p.standardError = FileHandle.nullDevice
    do { try p.run() } catch { return (-1, "") }
    let data = out.fileHandleForReading.readDataToEndOfFile()
    p.waitUntilExit()
    return (p.terminationStatus, String(decoding: data, as: UTF8.self))
}

let args = CommandLine.arguments
guard args.count >= 3 else { fail("usage: webdav-mount-check <mock_server path> <host: localhost|127.0.0.1> [volume name]") }
let serverPath = args[1]
let host = args[2]
let volumeName = args.count > 3 ? args[3] : "Pixel 8 Pro"

// 1. Start the mock phone server; credentials come back over its stdout pipe.
let server = Process()
server.executableURL = URL(fileURLWithPath: serverPath)
server.arguments = [volumeName]
let serverOut = Pipe(), serverIn = Pipe()
server.standardOutput = serverOut
server.standardInput = serverIn
do { try server.run() } catch { fail("cannot start mock server") }
var buffer = Data()
while buffer.split(separator: UInt8(ascii: "\n")).count < 3 {
    let chunk = serverOut.fileHandleForReading.availableData
    if chunk.isEmpty { fail("mock server exited early") }
    buffer.append(chunk)
}
let lines = String(decoding: buffer, as: UTF8.self).split(separator: "\n").map(String.init)
guard let port = UInt16(lines[0]) else { fail("bad port line") }
let token = lines[1]
guard token.count == 64 else { fail("unexpected token length") }
let mountPath = lines[2]

// 2. Mount exactly like MountManager: NetFS with a nil mount path, so macOS creates and owns
//    /Volumes/<name> (the last URL path component) and reports it back.
guard let url = URL(string: "http://\(host):\(port)\(mountPath)") else { fail("bad url") }
func netfsMount(_ password: String) -> (Int32, String?) {
    let open = NSMutableDictionary()
    open[kNAUIOptionKey] = kNAUIOptionNoUI
    open[kNetFSAllowLoopbackKey] = true
    var points: Unmanaged<CFArray>?
    let rc = NetFSMountURLSync(url as CFURL, nil, "conduit" as CFString, password as CFString,
                               open as CFMutableDictionary, nil, &points)
    return (rc, (points?.takeRetainedValue() as? [String])?.first)
}
let mountStarted = Date()
let (rc, reported) = netfsMount(token)
let mountSeconds = Date().timeIntervalSince(mountStarted)
let mountedAt = reported ?? ""
print("mount rc=\(rc) at \(mountedAt) in \(String(format: "%.2f", mountSeconds))s")
var failures: [String] = []

func cleanup() {
    // Same teardown as MountManager; macOS removes its own /Volumes folder, we delete nothing.
    if !mountedAt.isEmpty, run("/sbin/umount", [mountedAt]).0 != 0 {
        _ = run("/usr/sbin/diskutil", ["unmount", "force", mountedAt])
    }
    serverIn.fileHandleForWriting.closeFile()
    server.waitUntilExit()
}

if rc != 0 || mountedAt.isEmpty {
    cleanup()
    fail("NetFSMountURLSync returned \(rc) without a mount point")
}
if !mountedAt.hasPrefix("/Volumes/") { failures.append("mounted outside /Volumes: \(mountedAt)") }

// 3. Wrong / missing credentials must not mount (proves auth is enforced end to end).
let (badRc, badAt) = netfsMount("wrong")
if badRc == 0 {
    if let badAt { _ = run("/sbin/umount", [badAt]) }
    failures.append("mount with a wrong password succeeded")
} else {
    print("wrong password rejected (rc=\(badRc))")
}

// 4. Content through auth.
let hello = try? String(contentsOfFile: mountedAt + "/DCIM/Camera/hello.txt", encoding: .utf8)
if hello != "hello from phone\n" { failures.append("could not read a file through the mount") }
let written = mountedAt + "/Download/from-mac.txt"
if (try? "written by the check\n".write(toFile: written, atomically: false, encoding: .utf8)) == nil
    || (try? String(contentsOfFile: written, encoding: .utf8)) != "written by the check\n" {
    failures.append("could not write a file through the mount")
}

// 5. Mount time, and the volume reports no size (webdavfs marks it VOL_CAP_FMT_NO_VOLUME_SIZES).
if mountSeconds >= 2 { failures.append(String(format: "mount took %.2fs (limit 2s)", mountSeconds)) }
var sfs = statfs()
if statfs(mountedAt, &sfs) != 0 { failures.append("statfs failed on the mount") }
let size = UInt64(sfs.f_blocks) * UInt64(sfs.f_bsize)
print(run("/bin/df", ["-h", mountedAt]).1.trimmingCharacters(in: .newlines))
print("statfs: size=\(size) (not reported to webdavfs by design)")

// 6. The token must not be visible in any argv.
let ps = run("/bin/ps", ["-axww", "-o", "args="]).1
if ps.contains(token) { failures.append("auth token visible in process arguments") }

// 7. Volume name shown by Finder.
let volName = (try? URL(fileURLWithPath: mountedAt).resourceValues(forKeys: [.volumeNameKey]))?.volumeName ?? "?"
let localized = (try? URL(fileURLWithPath: mountedAt).resourceValues(forKeys: [.volumeLocalizedNameKey]))?.volumeLocalizedName ?? "?"
withUnsafePointer(to: &sfs.f_mntfromname) {
    $0.withMemoryRebound(to: CChar.self, capacity: Int(MAXPATHLEN)) { print("mntfrom=\(String(cString: $0))") }
}
print("volume name=\(volName) localized=\(localized)")
if volName != volumeName { failures.append("volume name is '\(volName)', expected '\(volumeName)'") }

cleanup()
if FileManager.default.fileExists(atPath: mountedAt + "/DCIM") { failures.append("still mounted after umount") }
if FileManager.default.fileExists(atPath: mountedAt) { failures.append("macOS left \(mountedAt) behind") }
if failures.isEmpty {
    print("OK")
} else {
    failures.forEach { FileHandle.standardError.write(Data("FAIL: \($0)\n".utf8)) }
    exit(1)
}
