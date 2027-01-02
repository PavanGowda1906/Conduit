import ConduitHelpers
import Foundation

/// What the Apps page keeps beside the phone's own list: the order, pinned and recently opened apps, those
/// among the Mac's apps (each for each paired phone), and how much space the apps take. Package names are stored,
/// nothing else; sizes stay in memory.
@MainActor
final class AppLibrary {
    enum SizesState {
        case notLoaded, loading, loaded, failed
    }

    private(set) var sort: AppSort
    private(set) var pinned: [String] = []
    /// Opened from Conduit, newest first.
    private(set) var recents: [String] = []
    private(set) var sizes: [String: AppStorageSize] = [:]
    private(set) var sizesState = SizesState.notLoaded
    /// Bumped on every change here; keys the Apps page's sorted list.
    private(set) var version: UInt64 = 0
    var onChange: (() -> Void)?
    /// No paired phone has these among the Mac's apps any more.
    var onMacAppsGone: ((Set<String>) -> Void)?

    private let defaults: UserDefaults
    private var peer: String?
    private var pinnedByPhone: PackagesByPhone
    private var recentByPhone: PackagesByPhone
    private var macAppsByPhone: PackagesByPhone
    /// The app list (`AppCatalogStore.appsVersion`) the sizes were asked for.
    private var measuredList: UInt64?
    private var measurement: Task<Void, Never>?

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        sort = AppSort(stored: defaults.string(forKey: DefaultsKey.appsSort.rawValue))
        pinnedByPhone = PackagesByPhone(stored: defaults.dictionary(forKey: DefaultsKey.appsPinned.rawValue), max: PackageList.maxPinned)
        recentByPhone = PackagesByPhone(stored: defaults.dictionary(forKey: DefaultsKey.appsRecent.rawValue), max: PackageList.maxRecent)
        macAppsByPhone = PackagesByPhone(stored: defaults.dictionary(forKey: DefaultsKey.appsOnMac.rawValue), max: PackageList.maxOnMac)
    }

    /// The phone in use, and every paired one: a phone that was unpaired takes its lists with it.
    func phoneInUse(_ peerId: String?, paired: [String]) {
        // An empty list at start may just mean that the pairing isn't read yet.
        if !paired.isEmpty || peer != nil {
            let known = paired + [peerId].compactMap { $0 }
            let (pins, recent) = (pinnedByPhone.keeping(known), recentByPhone.keeping(known))
            if pins != pinnedByPhone { save(pins, as: .appsPinned, to: \.pinnedByPhone) }
            if recent != recentByPhone { save(recent, as: .appsRecent, to: \.recentByPhone) }
            let (before, onMac) = (allMacApps, macAppsByPhone.keeping(known))
            if onMac != macAppsByPhone {
                save(onMac, as: .appsOnMac, to: \.macAppsByPhone)
                let gone = before.subtracting(allMacApps)
                if !gone.isEmpty { onMacAppsGone?(gone) }
            }
        }
        guard peerId != peer else { return }
        peer = peerId
        pinned = pinnedByPhone.packages(for: peerId)
        recents = recentByPhone.packages(for: peerId)
        measurement?.cancel()
        measurement = nil
        measuredList = nil
        sizes = [:]
        sizesState = .notLoaded
        changed()
    }

    /// `old` was paired again and is `new` now: it keeps its lists.
    func phoneMoved(_ old: String, to new: String) {
        save(pinnedByPhone.moving(old, to: new), as: .appsPinned, to: \.pinnedByPhone)
        save(recentByPhone.moving(old, to: new), as: .appsRecent, to: \.recentByPhone)
        // Both lists count here: what is in the Dock has to go on working.
        let onMac = PackageList.clean(macAppsByPhone.packages(for: new) + macAppsByPhone.packages(for: old), max: PackageList.maxOnMac)
        save(macAppsByPhone.setting([], for: old).setting(onMac, for: new), as: .appsOnMac, to: \.macAppsByPhone)
        guard peer == old || peer == new else { return }
        peer = new
        pinned = pinnedByPhone.packages(for: new)
        recents = recentByPhone.packages(for: new)
        changed()
    }

    func setSort(_ next: AppSort) {
        guard next != sort else { return }
        sort = next
        defaults.set(next.rawValue, forKey: DefaultsKey.appsSort.rawValue)
        changed()
    }

    // MARK: Pins and recents

    func isPinned(_ package: String) -> Bool { pinned.contains(package) }

    /// False when the list is full.
    @discardableResult
    func togglePin(_ package: String) -> Bool {
        guard let peer else { return true }
        let next = PackageList.toggled(package, in: pinned, max: PackageList.maxPinned)
        guard next != pinned else { return false }
        pinned = next
        save(pinnedByPhone.setting(next, for: peer), as: .appsPinned, to: \.pinnedByPhone)
        changed()
        return true
    }

    /// Counts a moment later: in the Recent order the card moves up, and the second half of a
    /// double-click must not land on the app that takes its place.
    func noteOpened(_ package: String) {
        guard let peer else { return }
        Task { [weak self] in
            try? await Task.sleep(nanoseconds: 1_000_000_000)
            self?.remember(package, for: peer)
        }
    }

    private func remember(_ package: String, for asked: String) {
        guard let peer, peer == asked else { return }
        let next = PackageList.pushed(package, onto: recents, max: PackageList.maxRecent)
        guard next != recents else { return }
        recents = next
        save(recentByPhone.setting(next, for: peer), as: .appsRecent, to: \.recentByPhone)
        changed()
    }

    // MARK: Among the Mac's apps

    /// Of all paired phones.
    var allMacApps: Set<String> { macAppsByPhone.all }

    func isOnMac(_ package: String) -> Bool { macAppsByPhone.packages(for: peer).contains(package) }

    func setOnMac(_ package: String, _ on: Bool) {
        guard let peer, on != isOnMac(package) else { return }
        let next = PackageList.toggled(package, in: macAppsByPhone.packages(for: peer), max: PackageList.maxOnMac)
        save(macAppsByPhone.setting(next, for: peer), as: .appsOnMac, to: \.macAppsByPhone)
        changed()
    }

    /// Of the `asked` ones only these are still there: the user removed the others in Finder.
    func keepMacApps(_ found: Set<String>, of asked: Set<String>) {
        let next = macAppsByPhone.without(asked.subtracting(found))
        guard next != macAppsByPhone else { return }
        save(next, as: .appsOnMac, to: \.macAppsByPhone)
        changed()
    }

    private func save(_ lists: PackagesByPhone, as key: DefaultsKey, to path: ReferenceWritableKeyPath<AppLibrary, PackagesByPhone>) {
        self[keyPath: path] = lists
        if lists.phones.isEmpty {
            defaults.removeObject(forKey: key.rawValue)
        } else {
            defaults.set(lists.phones, forKey: key.rawValue)
        }
    }

    // MARK: Sizes

    /// Asks the phone what it last measured, once per app list. The figures at hand stay until the
    /// new ones are in; a failed request is repeated when asked again.
    func measure(list: UInt64) {
        if measuredList == list, sizesState == .loading || sizesState == .loaded { return }
        measurement?.cancel()
        measuredList = list
        sizesState = .loading
        changed()
        measurement = Task { [weak self] in
            let found = try? await PhoneAppInspector.sizes()
            guard let self, !Task.isCancelled else { return }
            if let found, !found.isEmpty {
                self.sizes = found
                self.sizesState = .loaded
            } else {
                self.sizesState = .failed
            }
            self.changed()
        }
    }

    private func changed() {
        version &+= 1
        onChange?()
    }
}
