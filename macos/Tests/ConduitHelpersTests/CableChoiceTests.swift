import Testing
@testable import ConduitHelpers

struct CableChoiceTests {
    private let home = "IPv4.Router=192.168.0.1;IPv4.RouterHardwareAddress=aa"
    private func service(_ name: String, _ address: String, router: String = "192.168.0.1", _ signature: String?) -> CableChoice.Service {
        .init(interface: name, address: address, router: router, signature: signature)
    }

    @Test func aCableOnTheWifiNetworkIsUsedWhileWifiStaysFirst() {
        let cable = service("en11", "192.168.0.7", home)
        #expect(CableChoice.pick(services: [service("en0", "192.168.0.5", home), cable], primary: "en0", wifi: ["en0"]) == cable)
    }

    /// Wi-Fi became an access point (or is off): the cable is the Mac's only network.
    @Test func theCableStaysWhenWifiGoes() {
        let cable = service("en11", "192.168.0.7", home)
        #expect(CableChoice.pick(services: [cable], primary: "en11", wifi: ["en0"]) == cable)
        // The moment between the two, and a VPN on top.
        #expect(CableChoice.pick(services: [cable], primary: nil, wifi: ["en0"]) == cable)
        #expect(CableChoice.pick(services: [cable], primary: "utun4", wifi: ["en0"]) == cable)
    }

    /// F-19: the phone's address on Wi-Fi is somebody else's on another network.
    @Test func aCableOnAnotherNetworkIsLeftAlone() {
        let wifi = service("en0", "192.168.0.5", home)
        let sameRouterAddress = service("en11", "192.168.0.7", "IPv4.Router=192.168.0.1;IPv4.RouterHardwareAddress=bb")
        let other = service("en12", "10.0.0.7", router: "10.0.0.1", "IPv4.Router=10.0.0.1;IPv4.RouterHardwareAddress=cc")
        #expect(CableChoice.pick(services: [wifi, sameRouterAddress, other], primary: "en0", wifi: ["en0"]) == nil)
        #expect(CableChoice.pick(services: [wifi, service("en11", "192.168.0.7", nil)], primary: "en0", wifi: ["en0"]) == nil)
    }

    @Test func severalCablesGiveTheOneThatFits() {
        let wifi = service("en0", "192.168.0.5", home)
        let board = service("en13", "10.0.0.7", router: "10.0.0.1", "board")
        let nine = service("en9", "192.168.0.9", home), eleven = service("en11", "192.168.0.7", home)
        #expect(CableChoice.pick(services: [board, eleven, wifi, nine], primary: "en0", wifi: ["en0"]) == nine)
        #expect(CableChoice.pick(services: [board, eleven, nine], primary: "en11", wifi: ["en0"]) == eleven)
        #expect(CableChoice.pick(services: [service("utun3", "10.8.0.2", "vpn"), service("bridge100", "192.168.2.1", home)],
                                 primary: "utun3", wifi: ["en0"]) == nil)
    }

    @Test func theRowSaysWhatHappens() {
        func says(_ on: Bool, _ cable: String?, _ route: String?, _ lan: Bool = true) -> String {
            CableChoice.subtitle(on: on, cable: cable, routeInterface: route, connectedOverLan: lan)
        }
        #expect(says(false, "en11", "en0").contains("takes the cable"))
        #expect(says(true, nil, "en0").contains("uses Wi-Fi"))
        #expect(says(true, "en11", "en11").contains("runs over the cable (en11)"))
        #expect(says(true, "en11", "en0").contains("moves to it once"))
        #expect(says(true, "en11", nil, false).contains("when it connects"))
    }

    @Test func settingKeepsItsStoredName() {
        #expect(DefaultsKey.useNetworkCable.rawValue == "conduit.lan.useNetworkCable")
    }
}
