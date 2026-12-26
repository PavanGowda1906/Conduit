import ConduitHelpers
import Foundation
import os

/// Finds the phone's Wireless debugging port (`_adb-tls-connect._tcp`, 10.7e). Only the service
/// named after `serial` (`adb-<serial>-<suffix>`) counts, and the address used is the phone's
/// LAN address the Conduit tunnel already verified, checked again to be on a connected subnet.
///
/// Uses `/usr/bin/dns-sd` rather than `NWBrowser`: on this Mac, mDNSResponder kept refusing the
/// app's browse for this type ("NSBonjourServices does not allow", NoAuth) even with the type
/// declared, a fresh build number and a restarted mDNSResponder. Fixed argv only; the instance
/// name passed to `-L` is validated by `parseTlsBrowse`. Nothing is logged but outcomes.
enum AdbTlsLocator {
    private static let log = Logger(subsystem: "com.conduit.mac", category: "wirelessScrcpy")
    private static let dnsSd = "/usr/bin/dns-sd"
    private static let serviceType = "_adb-tls-connect._tcp"

    static func find(serial: String, host: String) async -> (host: String, port: UInt16)? {
        // The tunnel may run over another subnet (phone behind the Mac's router, tethering it),
        // while Wireless debugging listens on the phone's Wi-Fi on this Mac's subnet. Then the
        // advertised host is resolved below instead (still private and on a connected subnet).
        let tunnelHostLocal = LanEndpointHelpers.isAllowedPeerHost(host) && LanHostInspector.interface(reaching: host) != nil
        // dns-sd browses until stopped: the timeout ends it, and its output so far is kept.
        let browse = await ProcessRunner.run(dnsSd, ["-B", serviceType, "local."],
                                             options: .init(timeout: 4, outputLimit: 64 * 1024))
        guard let instance = WirelessScrcpy.parseTlsBrowse(browse?.outputString ?? "")
            .last(where: { WirelessScrcpy.serialFromTlsInstance($0) == serial }) else {
            log.info("Wireless debugging lookup: not advertised")
            return nil
        }
        let lookup = await ProcessRunner.run(dnsSd, ["-L", instance, serviceType, "local."],
                                             options: .init(timeout: 4, outputLimit: 16 * 1024))
        guard let port = WirelessScrcpy.parseTlsLookupPort(lookup?.outputString ?? "") else {
            log.info("Wireless debugging lookup: no port")
            return nil
        }
        if tunnelHostLocal { return (host, port) }
        guard let target = WirelessScrcpy.parseTlsLookupHost(lookup?.outputString ?? "") else {
            log.notice("Wireless debugging lookup: the phone's address is not on this Mac's network")
            return nil
        }
        let addr = await ProcessRunner.run(dnsSd, ["-G", "v4", target], options: .init(timeout: 3, outputLimit: 16 * 1024))
        let local = WirelessScrcpy.parseAddrInfoIPv4(addr?.outputString ?? "").first {
            LanEndpointHelpers.isPrivateRfc1918IPv4($0) && LanHostInspector.interface(reaching: $0) != nil
        }
        guard let local else {
            log.notice("Wireless debugging lookup: the phone's address is not on this Mac's network")
            return nil
        }
        log.info("Wireless debugging lookup: using the phone's Wi-Fi address on this network")
        return (local, port)
    }
}
