import ConduitHelpers
import Testing

@Suite struct PhoneSystemToggleLinkTests {
    /// Router Wi-Fi: only Wi-Fi off and airplane mode on can cut the link.
    @Test func routerLinkCutsOnlyOnWifiOffAndAirplaneOn() {
        #expect(PhoneSystemToggle.wifi.cutsWirelessLink(turningOn: false, phoneHotspot: false))
        #expect(!PhoneSystemToggle.wifi.cutsWirelessLink(turningOn: true, phoneHotspot: false))
        #expect(PhoneSystemToggle.airplane.cutsWirelessLink(turningOn: true, phoneHotspot: false))
        #expect(!PhoneSystemToggle.airplane.cutsWirelessLink(turningOn: false, phoneHotspot: false))
    }

    /// The phone's own Mobile Hotspot: its Wi-Fi client is already off, and turning it on can stop
    /// the hotspot, so Wi-Fi counts in both directions.
    @Test func hotspotLinkCutsOnWifiEitherWay() {
        #expect(PhoneSystemToggle.wifi.cutsWirelessLink(turningOn: true, phoneHotspot: true))
        #expect(PhoneSystemToggle.wifi.cutsWirelessLink(turningOn: false, phoneHotspot: true))
        #expect(PhoneSystemToggle.airplane.cutsWirelessLink(turningOn: true, phoneHotspot: true))
    }

    /// Port of the Linux app's `link_decision`: on the phone's hotspot nothing that cuts it is even asked.
    @Test func onTheHotspotAChangeIsRefusedNotAsked() {
        func decide(_ toggle: PhoneSystemToggle, on: Bool, hotspot: Bool, wireless: Bool) -> PhoneSystemToggle.LinkDecision {
            toggle.linkDecision(turningOn: on, phoneHotspot: hotspot, wirelessSession: wireless)
        }
        #expect(decide(.wifi, on: true, hotspot: true, wireless: false) == .refuse)
        #expect(decide(.wifi, on: false, hotspot: true, wireless: true) == .refuse)
        #expect(decide(.airplane, on: true, hotspot: true, wireless: false) == .refuse, "over USB too")
        #expect(decide(.airplane, on: false, hotspot: true, wireless: true) == .apply)
        #expect(decide(.wifi, on: false, hotspot: false, wireless: true) == .confirm)
        #expect(decide(.airplane, on: true, hotspot: false, wireless: true) == .confirm)
        #expect(decide(.wifi, on: false, hotspot: false, wireless: false) == .apply)
        #expect(decide(.bluetooth, on: false, hotspot: true, wireless: true) == .apply)
        #expect(PhoneSystemToggle.wifi.hotspotRefusal(turningOn: true).hasPrefix("Wi-Fi stays off: this Mac is on the phone's Mobile Hotspot"))
        #expect(PhoneSystemToggle.airplane.hotspotRefusal(turningOn: true).hasPrefix("Airplane mode stays off"))
        #expect(PhoneSystemToggle.wifi.hotspotRefusal(turningOn: false).hasPrefix("Wi-Fi stays on"))
    }

    @Test func otherTogglesNeverCutTheLink() {
        for toggle in [PhoneSystemToggle.mobileData, .bluetooth, .doNotDisturb, .location] {
            for on in [true, false] {
                for hotspot in [true, false] {
                    #expect(!toggle.cutsWirelessLink(turningOn: on, phoneHotspot: hotspot), "\(toggle)")
                }
            }
        }
    }
}
