import Foundation

/// Opens an Android app's launcher activity with `adb shell monkey`.
/// `adb shell` joins its arguments into a device-side shell string, so the package name is strictly
/// validated (Java-package grammar only) before it is ever passed; the host side uses an argument array.
enum PhoneAppLauncher {
    enum LaunchError: Error, LocalizedError {
        case invalidPackage
        case adbNotFound
        case failed(Int32)

        var errorDescription: String? {
            switch self {
            case .invalidPackage: return "Invalid app identifier"
            case .adbNotFound: return "adb not found"
            case .failed(let code): return "Couldn't open the app on the phone. It needs USB or Wireless scrcpy (adb status \(code))"
            }
        }
    }

    static func isValidPackage(_ name: String) -> Bool {
        guard !name.isEmpty, name.utf8.count <= 255 else { return false }
        let segments = name.split(separator: ".", omittingEmptySubsequences: false)
        guard segments.count >= 2 else { return false }
        return segments.allSatisfy { seg in
            guard let first = seg.unicodeScalars.first, first.isASCII, first.properties.isAlphabetic else { return false }
            return seg.unicodeScalars.allSatisfy { $0.isASCII && ($0.properties.isAlphabetic || ("0"..."9").contains($0) || $0 == "_") }
        }
    }

    /// Runs off the main thread; never blocks the caller's actor.
    static func launch(package: String, adbPath: String?) async throws {
        guard isValidPackage(package) else { throw LaunchError.invalidPackage }
        guard let adbPath else { throw LaunchError.adbNotFound }
        let status: Int32 = try await withCheckedThrowingContinuation { cont in
            DispatchQueue.global(qos: .userInitiated).async {
                let p = Process()
                p.executableURL = URL(fileURLWithPath: adbPath)
                p.arguments = AdbTarget.shared.streamingSelector + ["shell", "monkey", "-p", package, "-c", "android.intent.category.LAUNCHER", "1"]
                p.standardInput = FileHandle.nullDevice
                p.standardOutput = FileHandle.nullDevice
                p.standardError = FileHandle.nullDevice
                p.terminationHandler = { cont.resume(returning: $0.terminationStatus) }
                do {
                    try p.run()
                } catch {
                    p.terminationHandler = nil
                    cont.resume(throwing: error)
                }
            }
        }
        guard status == 0 else { throw LaunchError.failed(status) }
    }
}
