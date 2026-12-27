import AppKit
import Combine
import ConduitHelpers
import Foundation
import IOKit
import IOKit.usb
import os

/// The guide on Home until a phone is paired (`FirstSteps`): what is plugged in, putting the phone app on it
/// with one click, and what comes right after a pairing.
@MainActor
final class FirstStepsController: ObservableObject {
    @Published private(set) var install: FirstSteps.Work = .none
    @Published private(set) var maker: PhoneMaker?
    /// What comes right after a pairing.
    let ready: PhoneReadyController

    static let downloadPage = "https://github.com/PavanGowda1906/Conduit/releases/latest"
    private static let log = Logger(subsystem: "com.conduit.mac", category: "firstSteps")

    private let autoConnect: AutoConnectController
    private let pairing: PairingController
    private var makers: UsbMakerWatch?
    private var subscriptions: Set<AnyCancellable> = []

    init(autoConnect: AutoConnectController, pairing: PairingController) {
        self.autoConnect = autoConnect
        self.pairing = pairing
        ready = PhoneReadyController(pairing: pairing)
        autoConnect.onSettingUp = { [ready] in ready.settingUp(over: $0) }
        autoConnect.onSetUp = { [ready] in ready.setUp($0) }
        autoConnect.$newPhone.removeDuplicates().sink { [weak self] phone in self?.phoneChanged(phone) }.store(in: &subscriptions)
        // The app can also get onto the phone some other way: look again when the user comes back here.
        NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)
            .sink { [weak self] _ in
                guard let self, case .needsApp = self.autoConnect.newPhone, self.install != .installing else { return }
                self.autoConnect.lookAgain()
            }.store(in: &subscriptions)
    }

    var steps: FirstSteps {
        let cable: FirstSteps.Cable
        switch autoConnect.newPhone {
        case _ where !autoConnect.hasAdb: cable = .noAdb
        case .unknown, .nothing, .noAccess: cable = .nothing(maker) // The last one is Linux only.
        case .asksForPermission: cable = .asksForPermission
        case .checking: cable = .checking
        case .needsApp(_, let model): cable = .needsApp(model: model)
        case .several: cable = .several
        case .ready: cable = .ready
        }
        var work = install
        if cable == .ready { work = autoConnect.pairingWaits.map(FirstSteps.Work.pairingWaits) ?? .pairing }
        return FirstSteps(cable: cable, work: work, hasApp: Self.phoneApp != nil)
    }

    /// The guide is on screen: only then does anybody need to know who made what is plugged in.
    func appeared() {
        guard makers == nil else { return }
        makers = UsbMakerWatch { [weak self] in self?.maker = $0 }
    }

    func disappeared() {
        makers = nil
        maker = nil
    }

    func run(_ action: FirstSteps.Action) {
        switch action {
        case .checkAgain: autoConnect.lookAgain()
        case .pair: autoConnect.pairNow()
        case .install: Task { await installApp() }
        case .download: break // The page shows the code itself.
        }
    }

    // MARK: The phone app

    /// The phone app this copy of Conduit brings (`release.yml`; a build of one's own when there was one).
    nonisolated static var phoneApp: String? { Bundle.main.path(forResource: "Conduit-Companion", ofType: "apk") }

    /// Rule 2's exception: only on this click, only on the one Android phone on USB, and only while that phone
    /// says it has no Conduit. adb is asked once more right before.
    private func installApp() async {
        guard install != .installing, case .needsApp(let serial, _) = autoConnect.newPhone, let apk = Self.phoneApp,
              let args = try? PhoneAppCommands.install(apkPath: apk) else { return }
        install = .installing
        let maker = maker
        let listed = await AdbRunner.run(["devices", "-l"], timeout: 10)
        guard let listed, listed.succeeded, AdbDeviceList.androidUsbSerials(fromAdbDevicesLongOutput: listed.output) == [serial] else {
            install = .installFailed("What is plugged in has changed. Leave only the one phone plugged in, then try again.")
            return
        }
        let result = await AdbRunner.run(["-s", serial] + args, timeout: 300, outputLimit: 64 * 1024)
        if let result, result.succeeded, FirstSteps.installProblem(result.output, maker: maker) == nil {
            Self.log.info("phone app installed")
            install = .installed
            autoConnect.lookAgain()
        } else {
            let why = result.flatMap { FirstSteps.installProblem($0.output, maker: maker) }
                ?? (result?.timedOut == true ? "The phone did not answer in time. Look at its screen, then try again."
                    : "The phone went away. Check the cable, then try again.")
            Self.log.notice("phone app not installed, adb status \(result?.status ?? -1, privacy: .public)")
            install = .installFailed(why)
        }
    }

    private func phoneChanged(_ phone: NewUsbPhone) {
        switch phone {
        case .ready, .nothing: if install != .installing { install = .none }
        default: break
        }
    }
}

/// Tells who made the devices on USB, as macOS lists them, and again at every plug and unplug.
@MainActor
private final class UsbMakerWatch {
    // Only touched on the main actor, and once more when nobody has this any longer.
    nonisolated(unsafe) private let port: IONotificationPortRef
    nonisolated(unsafe) private var iterators: [io_iterator_t] = []
    private let changed: (PhoneMaker?) -> Void

    init?(_ changed: @escaping (PhoneMaker?) -> Void) {
        guard let port = IONotificationPortCreate(kIOMainPortDefault) else { return nil }
        self.port = port
        self.changed = changed
        IONotificationPortSetDispatchQueue(port, .main)
        let me = Unmanaged.passUnretained(self).toOpaque()
        for kind in [kIOMatchedNotification, kIOTerminatedNotification] {
            var iterator: io_iterator_t = 0
            let status = IOServiceAddMatchingNotification(port, kind, IOServiceMatching("IOUSBHostDevice"), { me, iterator in
                UsbMakerWatch.drain(iterator)
                guard let me else { return }
                let watch = Unmanaged<UsbMakerWatch>.fromOpaque(me).takeUnretainedValue()
                // The port delivers on the main queue.
                MainActor.assumeIsolated { watch.look() }
            }, me, &iterator)
            guard status == KERN_SUCCESS else { continue }
            Self.drain(iterator) // Arms the notification.
            iterators.append(iterator)
        }
        look()
    }

    deinit {
        for iterator in iterators { IOObjectRelease(iterator) }
        IONotificationPortDestroy(port)
    }

    private func look() {
        var found: io_iterator_t = 0
        guard IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching("IOUSBHostDevice"), &found) == KERN_SUCCESS else { return }
        defer { IOObjectRelease(found) }
        var maker: PhoneMaker?
        while case let device = IOIteratorNext(found), device != 0 {
            defer { IOObjectRelease(device) }
            let vendor = IORegistryEntryCreateCFProperty(device, "idVendor" as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue()
            if maker == nil, let number = (vendor as? NSNumber)?.intValue { maker = PhoneMaker(usbVendor: number) }
        }
        changed(maker)
    }

    nonisolated private static func drain(_ iterator: io_iterator_t) {
        while case let device = IOIteratorNext(iterator), device != 0 { IOObjectRelease(device) }
    }
}
