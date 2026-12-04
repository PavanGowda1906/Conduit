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
