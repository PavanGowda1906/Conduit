import Testing
@testable import ConduitHelpers

/// Ported from the Linux app (`conduit-scrcpy/src/shell/apps.rs`, `shell.rs`).
@Suite struct PhoneAppDetailsTests {
    @Test func buildersValidateAndRender() throws {
        #expect(try PhoneShellCommand.packageDetails(package: "com.example.app") == ["dumpsys", "package", "com.example.app"])
        #expect(try PhoneShellCommand.forceStop(package: "com.example.app") == ["am", "force-stop", "com.example.app"])
        #expect(try PhoneShellCommand.clearCache(package: "com.example.app", sdk: 34) == ["pm", "clear", "--cache-only", "com.example.app"])
        #expect(PhoneShellCommand.diskStats == ["dumpsys", "diskstats"])
        #expect(PhoneShellCommand.displaySize == ["wm", "size"])
        for bad in ["", "com", "com.example;reboot", "com.ex ample", "-p", "com.a/.B", "$(x).y"] {
            let refused = PhoneShellCommand.Failure.invalidArgument("package")
            #expect(throws: refused) { try PhoneShellCommand.packageDetails(package: bad) }
            #expect(throws: refused) { try PhoneShellCommand.forceStop(package: bad) }
            #expect(throws: refused) { try PhoneShellCommand.clearCache(package: bad, sdk: 36) }
        }
    }

    /// An older `pm clear` may take away all of the app's data instead.
    @Test func clearCacheIsNeverBuiltForAnOlderAndroid() {
        for sdk in [0, 30, 31, 33] {
            #expect(throws: PhoneShellCommand.Failure.invalidArgument("Android version")) {
                try PhoneShellCommand.clearCache(package: "com.example.app", sdk: sdk)
            }
        }
        #expect(PhoneShellCommand.sdkLevel == ["getprop", "ro.build.version.sdk"])
    }

    @Test func theCompanionIsNeverForceStopped() {
        #expect(PhoneAppCommands.canForceStop(package: "com.example.app"))
        #expect(!PhoneAppCommands.canForceStop(package: PhoneAppCommands.companionPackage))
        #expect(!PhoneAppCommands.canForceStop(package: "bad pkg"))
    }

    @Test func wmSizePrefersTheOverride() {
        #expect(PhoneDisplaySize.parse(wmSize: "Physical size: 1260x2800\n") == PhoneDisplaySize(width: 1260, height: 2800))
        #expect(PhoneDisplaySize.parse(wmSize: "Physical size: 1260x2800\nOverride size: 1080x2400\n")
            == PhoneDisplaySize(width: 1080, height: 2400))
        #expect(PhoneDisplaySize.parse(wmSize: "Physical size: 0x0\n") == nil)
        #expect(PhoneDisplaySize.parse(wmSize: "Error: no display\n") == nil)
        #expect(PhoneDisplaySize.parse(wmSize: "") == nil)
    }

    @Test func landscapeIsWiderThanTallAndEven() {
        #expect(PhoneDisplaySize(width: 1080, height: 2408).landscape == PhoneDisplaySize(width: 2408, height: 1080))
        #expect(PhoneDisplaySize(width: 2800, height: 1260).landscape == PhoneDisplaySize(width: 2800, height: 1260))
        #expect(PhoneDisplaySize(width: 1081, height: 2401).landscape == PhoneDisplaySize(width: 2400, height: 1080))
        #expect(PhoneDisplaySize.fallback.landscape == PhoneDisplaySize(width: 2400, height: 1080))
    }

    @Test func diskStatsAlignByIndex() {
        let out = """
        Latency: 2ms [512B Data Write]
        Data-Free: 1K / 2K total = 50% free
        Package Names: ["com.a.b","com.c.d","../bad"]
        App Sizes: [100,200,300]
        App Data Sizes: [10,20,30]
        Cache Sizes: [1,2,3]
        """
        let sizes = AppStorageSize.parse(diskStats: out)
        #expect(sizes.count == 2)
        #expect(sizes["com.a.b"] == AppStorageSize(app: 100, data: 10, cache: 1))
        #expect(sizes["com.c.d"]?.total == 220)
        // Misaligned lists never produce wrong numbers.
        #expect(AppStorageSize.parse(diskStats: "Package Names: [\"com.a.b\"]\nApp Sizes: [1,2]\n").isEmpty)
        #expect(AppStorageSize.parse(diskStats: "nothing here").isEmpty)
        let noData = AppStorageSize.parse(diskStats: "Package Names: [\"com.a.b\"]\nApp Sizes: [5]\nCache Sizes: [1,2]\n")
        #expect(noData["com.a.b"] == AppStorageSize(app: 5, data: 0, cache: 0))
        let twice = AppStorageSize.parse(diskStats: "Package Names: [\"com.a.b\",\"com.a.b\"]\nApp Sizes: [5,9]\n")
        #expect(twice["com.a.b"]?.app == 9)
        #expect(AppStorageSize(app: .max, data: 1, cache: 0).total == .max)
    }

    private let sample = """
    Activity Resolver Table:
      Non-Data Actions:
          android.intent.action.MAIN:
            1a2b3c com.example.app/.Main filter 4d5e
    Packages:
      Package [com.example.app] (7f8e9d):
        userId=10234
        codePath=/data/app/~~abc==/com.example.app-xyz==
        primaryCpuAbi=arm64-v8a
        versionCode=4021 minSdk=26 targetSdk=35
        versionName=4.2.1
        flags=[ HAS_CODE ALLOW_CLEAR_USER_DATA ALLOW_BACKUP ]
        timeStamp=2026-11-30 09:12:44
        lastUpdateTime=2026-12-01 10:00:00
        installerPackageName=com.android.vending
        requested permissions:
          android.permission.INTERNET
          android.permission.CAMERA
          android.permission.ACCESS_FINE_LOCATION: restricted=true
          android.permission.POST_NOTIFICATIONS
        install permissions:
          android.permission.INTERNET: granted=true
        User 0: ceDataInode=123 installed=true hidden=false suspended=false distractionFlags=0 stopped=true notLaunched=false enabled=0 instant=false virtual=false
          firstInstallTime=2025-01-02 03:04:05
          runtime permissions:
            android.permission.CAMERA: granted=true, flags=[ USER_SET ]
            android.permission.ACCESS_FINE_LOCATION: granted=false, flags=[ USER_SET ]
            android.permission.POST_NOTIFICATIONS: granted=true, flags=[ USER_SET ]
        User 10: ceDataInode=0 installed=false hidden=false stopped=false enabled=0
          firstInstallTime=2026-02-02 03:04:05
          runtime permissions:
            android.permission.RECORD_AUDIO: granted=true
      Package [com.other.app] (1234):
        versionName=9.9
    Hidden system packages:
    """

    @Test func detailsReadTheRightBlock() throws {
        let d = try #require(PhoneAppDetails.parse(sample, package: "com.example.app"))
        #expect(d.versionName == "4.2.1")
        #expect(d.versionCode == 4021)
        #expect(d.minSdk == 26)
        #expect(d.targetSdk == 35)
        #expect(d.lastUpdate == "2026-12-01 10:00:00")
        #expect(d.firstInstall == "2025-01-02 03:04:05")
        #expect(d.installer == "com.android.vending")
        #expect(!d.isSystem)
        #expect(d.isStopped)
        #expect(!d.isDisabled)
        #expect(d.requested.count == 4)
        #expect(d.runtime.count == 3)
        #expect(d.grantedGroups == ["Camera", "Notifications"])
        #expect(d.deniedCount == 1)
        // The next package's block is not read.
        let other = try #require(PhoneAppDetails.parse(sample, package: "com.other.app"))
        #expect(other.versionName == "9.9")
        #expect(other.requested.isEmpty)
        #expect(PhoneAppDetails.parse(sample, package: "com.missing.app") == nil)
        #expect(PhoneAppDetails.parse("", package: "com.example.app") == nil)
    }

    @Test func systemFlagAndGroups() throws {
        let text = "Packages:\n  Package [com.a.b] (1):\n    flags=[ SYSTEM HAS_CODE ]\n    User 0: installed=true stopped=false enabled=3\n"
        let d = try #require(PhoneAppDetails.parse(text, package: "com.a.b"))
        #expect(d.isSystem)
        #expect(d.isDisabled)
        #expect(PhoneAppDetails.group(of: "android.permission.RECORD_AUDIO") == "Microphone")
        #expect(PhoneAppDetails.group(of: "com.vendor.permission.X") == nil)
        #expect(PhoneAppDetails.group(of: "android.permission.INTERNET") == nil)
    }

    @Test func packageManagerOutcomes() {
        #expect(PhoneAppCommands.packageManagerFailure("Success\n") == nil)
        #expect(PhoneAppCommands.packageManagerFailure("Performing Streamed Install\nSuccess\n") == nil)
        #expect(PhoneAppCommands.packageManagerFailure("adb: failed to install /x.apk: Failure [INSTALL_FAILED_OLDER_SDK: Requires newer sdk]")
            == "This APK needs a newer Android version")
        #expect(PhoneAppCommands.packageManagerFailure("Failure [DELETE_FAILED_INTERNAL_ERROR]") == "The phone refused to uninstall this app")
        #expect(PhoneAppCommands.packageManagerFailure("Failure [not installed for 0]") == "The app isn't installed for the phone's main user")
        #expect(PhoneAppCommands.packageManagerFailure("Failure []") == "The phone refused")
        #expect(PhoneAppCommands.packageManagerFailure("java.lang.SecurityException: denied\n\tat x") == "java.lang.SecurityException: denied")
        #expect(PhoneAppCommands.packageManagerFailure("") == "The phone gave no result")
        let reason = PhoneAppCommands.packageManagerFailure("Failure [\(String(repeating: "x", count: 400))]") ?? ""
        #expect(reason.count == 160)
        #expect(reason.hasSuffix("…"))
    }

    // MARK: Words (`ui/apps/catalog.rs`, `ui/apps.rs`)

    @Test func detailsWordsReadNaturally() {
        #expect(AppDetailsText.android(36) == "Android 16")
        #expect(AppDetailsText.android(32) == "Android 12L")
        #expect(AppDetailsText.android(99) == "API 99")
        #expect(AppDetailsText.source(installer: "com.android.vending", isSystem: false) == "Google Play Store")
        #expect(AppDetailsText.source(installer: nil, isSystem: true) == "Preinstalled")
        #expect(AppDetailsText.source(installer: "com.android.shell", isSystem: false) == "Installed over adb")
        #expect(AppDetailsText.datePart("2026-12-01 10:00:00") == "2026-12-01")
        #expect(AppDetailsText.datePart("2026-12-01") == "2026-12-01")
        #expect(AppDetailsText.size(512) == "512 bytes")
        #expect(AppDetailsText.size(48_200) == "48 KB")
        #expect(AppDetailsText.size(48_230_000) == "48.2 MB")
        #expect(AppDetailsText.size(1_300_000_000) == "1.3 GB")
    }

    private let now: Int64 = 1_800_000_000_000
    private let day: Int64 = 86_400_000

    @Test func agoReadsNaturally() {
        #expect(AppDetailsText.ago(now - 1000, now: now) == "Today")
        #expect(AppDetailsText.ago(now - day, now: now) == "Yesterday")
        #expect(AppDetailsText.ago(now - 3 * day, now: now) == "3 days ago")
        #expect(AppDetailsText.ago(now - 8 * day, now: now) == "1 week ago")
        #expect(AppDetailsText.ago(now - 61 * day, now: now) == "2 months ago")
        #expect(AppDetailsText.ago(now - 400 * day, now: now) == "Over a year ago")
        #expect(AppDetailsText.ago(0, now: now) == "Installed")
        // A clock behind the phone's never reads as the future.
        #expect(AppDetailsText.ago(now + day, now: now) == "Today")
    }

    @Test func aboutGrowsOnceThePhoneAnswers() throws {
        let early = AppDetailsText.about(version: "4.2.1", lastUpdateMs: now - 3 * day, isSystem: false, details: nil, now: now)
        #expect(early == [.init("Version", "4.2.1"), .init("Updated", "3 days ago")])
        let d = try #require(PhoneAppDetails.parse(sample, package: "com.example.app"))
        let full = AppDetailsText.about(version: "4.2.1", lastUpdateMs: now - 3 * day, isSystem: false, details: d, now: now)
        #expect(full == [
            .init("Version", "4.2.1 (4021)"), .init("Updated", "3 days ago · 2026-12-01"), .init("Installed", "2025-01-02"),
            .init("Source", "Google Play Store"), .init("Made for", "Android 15, runs on Android 8.0 and later"),
            .init("Status", "Stopped (starts when opened)"),
        ])
        #expect(AppDetailsText.permissions(d) == "4 permissions requested · 1 not allowed")
        #expect(AppDetailsText.permissions(PhoneAppDetails()) == "0 permissions requested")
    }

    @Test func theCardLineSaysWhatTheOrderGoesBy() {
        func line(_ sort: AppSort, version: String = "1.2", updated: Int64? = nil, total: UInt64? = nil) -> String {
            AppDetailsText.cardLine(package: "com.a.b", version: version, lastUpdateMs: updated ?? (now - 3 * day), sort: sort,
                                    total: total, now: now)
        }
        #expect(line(.name) == "v1.2 · com.a.b")
        #expect(line(.name, version: " ") == "com.a.b")
        #expect(line(.recent) == "Updated 3 days ago · com.a.b")
        #expect(line(.recent, updated: 0) == "v1.2 · com.a.b")
        #expect(line(.size, total: 48_230_000) == "48.2 MB · com.a.b")
        #expect(line(.size) == "v1.2 · com.a.b")
    }
}
