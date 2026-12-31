import ConduitHelpers
import ConduitScrcpy
import Foundation

/// The click on "Continue here": finds out what is open on the phone, and opens its window. What is open there is only
/// read at the click, and never logged.
@MainActor
final class ContinueHereController {
    private let windows: AppWindowController
    private var isReading = false { didSet { windows.onChange?() } }
    /// From the click until the app is here, or can't be.
    var isBusy: Bool { isReading || windows.isBringing }
    var phoneSdk: () -> Int? = { nil }
    /// The app's name as the phone shows it.
    var label: (String) -> String = { $0 }
    /// Shows the phone's whole screen, or brings its window to the front.
    var showWholeScreen: () -> Void = {}
    /// Phones that said that an app would start over in its window.
    private var startsOver: Set<String> = []
    var say: (_ icon: String, _ title: String, _ detail: String) -> Void = { _, _, _ in }

    init(windows: AppWindowController) {
        self.windows = windows
        windows.onContinued = { [weak self] label, arrival in
            self?.say(arrival == .stayed ? "smartphone" : "laptop_mac", arrival.title(label), arrival.detail)
        }
        windows.onWouldStartOver = { [weak self] serial, always in
            if always { self?.startsOver.insert(serial) }
            self?.stayWhole(always ? ContinueHere.wholeScreenDetail : ContinueHere.wholeScreenOnce)
        }
    }

    /// False: this phone's whole screen is shown instead. Also true while its Android version is not known.
    var movesApps: Bool {
        ScrcpyNeeds.canMoveRunningApps(sdk: phoneSdk()) && !(AdbTarget.shared.streamingSerial.map(startsOver.contains) ?? false)
    }

    private func stayWhole(_ why: String) {
        showWholeScreen()
        say("laptop_mac", ContinueHere.wholeScreenTitle, why)
    }

    func start() {
        guard !isBusy else { return }
        guard let serial = AdbTarget.shared.streamingSerial else {
            return say("smartphone", ContinueHere.title, "Plug in the cable, or turn on Screen over Wi-Fi in Settings")
        }
        guard movesApps else { return stayWhole(ContinueHere.wholeScreenDetail) }
        isReading = true
        Task {
            defer { isReading = false }
            let output = try? await PhoneShell.run(serial: serial, PhoneShellCommand.appInFront, timeout: 8, checkRefusal: false, rejectTruncated: true)
            switch output.map(ContinueHere.appInFront) ?? .failure(.unreadable) {
            case .failure(let why):
                say("smartphone", why.title, why.detail)
            case .success(let app):
                guard !windows.fetchAgain(app) else { return }
                let name = label(app.package)
                guard !windows.isOpen(app.package) else { return say("laptop_mac", ContinueHere.isHereAlready(name), "") }
                windows.clearError()
                windows.open(package: app.package, label: name, continuing: app)
                if let why = windows.lastError { say("error", ContinueHere.title, why) }
            }
        }
    }
}
