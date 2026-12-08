//! `sys.lan`: the phone's Wireless Mode and the private IPv4 addresses its encrypted listener can
//! be reached on.
//!
//! The Mac asks over the authenticated session (normally USB), so it can dial the phone directly
//! when mDNS finds nothing (an Android Mobile Hotspot, a router that drops multicast), and can
//! tell the user that Wireless Mode is off instead of silently dialing a closed port. Every
//! reported address is still only a candidate: a connection to it must pass the paired handshake.
//!
//! Little-endian:
//!
//! ```text
//! sys.lan  (empty) -> flags u8 (bit0 wireless_enabled, bit1 listening) | port u16 | n u8 | IPv4 [u8; 4] * n
//! ```
//!
//! Unknown flag bits are ignored. At most [`MAX_LAN_HOSTS`] addresses; each must be RFC 1918
//! private or IPv4 link-local. Addresses are only meaningful while `listening`.

use crate::error::ProtocolError;
use crate::wire::Reader;
use std::net::Ipv4Addr;

pub const METHOD_SYS_LAN: &str = "sys.lan";
pub const MAX_LAN_HOSTS: usize = 4;

const FLAG_WIRELESS_ENABLED: u8 = 1 << 0;
const FLAG_LISTENING: u8 = 1 << 1;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LanStatus {
    /// The phone's Wireless Mode switch.
    pub wireless_enabled: bool,
    /// The listener is bound on every interface (not just loopback) right now.
    pub listening: bool,
    pub port: u16,
    /// Best first: hotspot / Wi-Fi interfaces, then other private ones. USB tethering, cellular,
    /// CLAT and tunnels are never reported.
    pub hosts: Vec<Ipv4Addr>,
}

impl LanStatus {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        Self::check(self.listening, self.port, &self.hosts)?;
        let mut flags = 0u8;
        if self.wireless_enabled {
            flags |= FLAG_WIRELESS_ENABLED;
        }
        if self.listening {
            flags |= FLAG_LISTENING;
        }
        let mut p = Vec::with_capacity(4 + 4 * self.hosts.len());
        p.push(flags);
        p.extend_from_slice(&self.port.to_le_bytes());
        p.push(self.hosts.len() as u8);
        for h in &self.hosts {
            p.extend_from_slice(&h.octets());
        }
        Ok(p)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let flags = r.u8()?;
        let port = r.u16()?;
        let n = r.u8()? as usize;
        if n > MAX_LAN_HOSTS {
            return Err(ProtocolError::Malformed("too many LAN hosts"));
        }
        let mut hosts = Vec::with_capacity(n);
        for _ in 0..n {
            hosts.push(Ipv4Addr::from(r.array::<4>()?));
        }
        r.finish_lenient();
        let listening = flags & FLAG_LISTENING != 0;
        Self::check(listening, port, &hosts)?;
        Ok(Self { wireless_enabled: flags & FLAG_WIRELESS_ENABLED != 0, listening, port, hosts })
    }

    fn check(listening: bool, port: u16, hosts: &[Ipv4Addr]) -> Result<(), ProtocolError> {
        if hosts.len() > MAX_LAN_HOSTS {
            return Err(ProtocolError::Malformed("too many LAN hosts"));
        }
        if listening && port == 0 {
            return Err(ProtocolError::Malformed("LAN listener without a port"));
        }
        if !listening && !hosts.is_empty() {
            return Err(ProtocolError::Malformed("LAN hosts without a listener"));
        }
        if !hosts.iter().all(|h| is_reportable_host(*h)) {
            return Err(ProtocolError::Malformed("LAN host is not a private address"));
        }
        Ok(())
    }
}

/// RFC 1918 (`10/8`, `172.16/12`, `192.168/16`) or IPv4 link-local (`169.254/16`), never
/// loopback, unspecified or broadcast.
pub fn is_reportable_host(h: Ipv4Addr) -> bool {
    (h.is_private() || h.is_link_local()) && !h.is_broadcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hotspot() -> LanStatus {
        LanStatus {
            wireless_enabled: true,
            listening: true,
            port: 27777,
            hosts: vec![Ipv4Addr::new(10, 20, 30, 175), Ipv4Addr::new(192, 168, 1, 23)],
        }
    }

    #[test]
    fn round_trip_and_layout() {
        let s = hotspot();
        let bytes = s.encode().unwrap();
        assert_eq!(bytes, vec![0b11, 0x81, 0x6C, 2, 10, 20, 30, 175, 192, 168, 1, 23]);
        assert_eq!(LanStatus::decode(&bytes).unwrap(), s);
    }

    #[test]
    fn wireless_mode_off_is_loopback_only_with_no_hosts() {
        let off = LanStatus { wireless_enabled: false, listening: false, port: 27777, hosts: vec![] };
        let bytes = off.encode().unwrap();
        assert_eq!(bytes, vec![0, 0x81, 0x6C, 0]);
        assert_eq!(LanStatus::decode(&bytes).unwrap(), off);
    }

    #[test]
    fn unknown_flag_bits_are_ignored() {
        let s = LanStatus::decode(&[0b1111_0011, 0x81, 0x6C, 0]).unwrap();
        assert!(s.wireless_enabled && s.listening);
    }

    #[test]
    fn rejects_public_loopback_and_odd_hosts() {
        for bad in [[8, 8, 8, 8], [127, 0, 0, 1], [0, 0, 0, 0], [255, 255, 255, 255], [100, 64, 0, 1], [192, 0, 0, 4]] {
            let mut buf = vec![0b11, 0x81, 0x6C, 1];
            buf.extend_from_slice(&bad);
            assert!(LanStatus::decode(&buf).is_err(), "{bad:?}");
            let s = LanStatus { hosts: vec![Ipv4Addr::from(bad)], ..hotspot() };
            assert!(s.encode().is_err(), "{bad:?}");
        }
        for good in [[10, 0, 0, 1], [172, 16, 5, 4], [172, 31, 255, 254], [192, 168, 43, 1], [169, 254, 3, 9]] {
            assert!(is_reportable_host(Ipv4Addr::from(good)), "{good:?}");
        }
    }

    #[test]
    fn rejects_inconsistent_or_oversized_bodies() {
        // Listening without a port.
        assert!(LanStatus::decode(&[0b10, 0, 0, 0]).is_err());
        // Hosts while not listening.
        assert!(LanStatus::decode(&[0b01, 0x81, 0x6C, 1, 10, 0, 0, 1]).is_err());
        // More than MAX_LAN_HOSTS.
        let mut many = vec![0b11, 0x81, 0x6C, 5];
        for i in 0..5 {
            many.extend_from_slice(&[10, 0, 0, i + 1]);
        }
        assert!(LanStatus::decode(&many).is_err());
        // Truncated and trailing bytes.
        assert!(LanStatus::decode(&[0b11, 0x81, 0x6C, 1, 10, 0]).is_err());
        // R-16: bytes after a complete body are a newer phone's additions.
        assert_eq!(LanStatus::decode(&[0, 0x81, 0x6C, 0, 9]), LanStatus::decode(&[0, 0x81, 0x6C, 0]));
        assert!(LanStatus::decode(&[]).is_err());
    }
}
