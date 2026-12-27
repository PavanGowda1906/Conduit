//! Encrypted ADB bridge control: arming, the opt-in switch and status (Slice 8.2).
//!
//! These calls travel on the `Control` session. The bridge bytes themselves travel on separate
//! `AdbBridge` sessions as [`crate::stream`] frames. All integers are little-endian.
//!
//! ```text
//! adb.bridge.set_enabled   enabled bool    -> AdbBridgeStatus
//! adb.bridge.arm           port u16        -> AdbBridgeStatus   400 bad port, 409 not enabled
//! adb.bridge.disarm        (empty)         -> AdbBridgeStatus
//! PUSH adb.bridge.state    AdbBridgeStatus
//!
//! AdbBridgeStatus   enabled bool | armed_port u16 (0 = none)
//! ```
//!
//! The phone forwards bridge streams only to `127.0.0.1:<armed_port>`, and only while the
//! switch is on. The port never travels on the bridge wire itself. Invariants the phone keeps
//! and this codec enforces: an armed port is either [`SHARED_ADB_PORT`] (5555, shared with
//! Shizuku) or in the dynamic range [`ARMED_PORT_MIN`]..=[`ARMED_PORT_MAX`], and a port is only
//! ever armed while enabled.

use crate::error::ProtocolError;
use crate::wire::Reader;

pub const METHOD_ADB_BRIDGE_SET_ENABLED: &str = "adb.bridge.set_enabled";
pub const METHOD_ADB_BRIDGE_ARM: &str = "adb.bridge.arm";
pub const METHOD_ADB_BRIDGE_DISARM: &str = "adb.bridge.disarm";
pub const TOPIC_ADB_BRIDGE_STATE: &str = "adb.bridge.state";

/// adbd's conventional TCP port, which Shizuku's start script also uses. adbd listens on one
/// TCP port only, so the Mac arms this one and shares it with Shizuku (approved 2026-12-12): one
/// cable plug-in after a phone reboot then serves both.
pub const SHARED_ADB_PORT: u16 = 5555;

/// The dynamic range older builds armed in, still accepted so an existing arm keeps working.
pub const ARMED_PORT_MIN: u16 = 49152;
pub const ARMED_PORT_MAX: u16 = 65535;

/// [`SHARED_ADB_PORT`] or the dynamic range: never adb's server port 5037, the emulator ports or
/// any other well-known or registered service port.
pub fn is_valid_armed_port(port: u16) -> bool {
    port == SHARED_ADB_PORT || (ARMED_PORT_MIN..=ARMED_PORT_MAX).contains(&port)
}

/// The phone's bridge switch and armed port.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct AdbBridgeStatus {
    /// `wireless_scrcpy_enabled` on the phone.
    pub enabled: bool,
    /// The `adb tcpip` port the phone forwards to, when one is stored.
    pub armed_port: Option<u16>,
}

impl AdbBridgeStatus {
    pub const WIRE_LEN: usize = 3;

    pub fn has_armed_port(&self) -> bool {
        self.armed_port.is_some()
    }

    fn validate(&self) -> Result<(), ProtocolError> {
        match self.armed_port {
            None => Ok(()),
            Some(p) if !is_valid_armed_port(p) => Err(ProtocolError::Malformed("armed port out of range")),
            Some(_) if !self.enabled => Err(ProtocolError::Malformed("armed port while disabled")),
            Some(_) => Ok(()),
        }
    }

    pub(crate) fn put(&self, out: &mut Vec<u8>) -> Result<(), ProtocolError> {
        self.validate()?;
        out.push(u8::from(self.enabled));
        out.extend_from_slice(&self.armed_port.unwrap_or(0).to_le_bytes());
        Ok(())
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Result<Self, ProtocolError> {
        let enabled = r.bool()?;
        let raw = r.u16()?;
        let status = Self { enabled, armed_port: (raw != 0).then_some(raw) };
        status.validate()?;
        Ok(status)
    }

    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::with_capacity(Self::WIRE_LEN);
        self.put(&mut out)?;
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let status = Self::read(&mut r)?;
        r.finish_lenient();
        Ok(status)
    }
}

pub fn encode_set_enabled(enabled: bool) -> Vec<u8> {
    vec![u8::from(enabled)]
}

pub fn decode_set_enabled(buf: &[u8]) -> Result<bool, ProtocolError> {
    let mut r = Reader::new(buf);
    let enabled = r.bool()?;
    r.finish_lenient();
    Ok(enabled)
}

pub fn encode_arm(port: u16) -> Result<Vec<u8>, ProtocolError> {
    if !is_valid_armed_port(port) {
        return Err(ProtocolError::Malformed("armed port out of range"));
    }
    Ok(port.to_le_bytes().to_vec())
}

pub fn decode_arm(buf: &[u8]) -> Result<u16, ProtocolError> {
    let mut r = Reader::new(buf);
    let port = r.u16()?;
    r.finish_lenient();
    if !is_valid_armed_port(port) {
        return Err(ProtocolError::Malformed("armed port out of range"));
    }
    Ok(port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_round_trips() {
        for s in [
            AdbBridgeStatus { enabled: false, armed_port: None },
            AdbBridgeStatus { enabled: true, armed_port: None },
            AdbBridgeStatus { enabled: true, armed_port: Some(ARMED_PORT_MIN) },
            AdbBridgeStatus { enabled: true, armed_port: Some(SHARED_ADB_PORT) },
            AdbBridgeStatus { enabled: true, armed_port: Some(64946) },
            AdbBridgeStatus { enabled: true, armed_port: Some(ARMED_PORT_MAX) },
        ] {
            let bytes = s.encode().expect("encode");
            assert_eq!(bytes.len(), AdbBridgeStatus::WIRE_LEN);
            assert_eq!(AdbBridgeStatus::decode(&bytes).expect("decode"), s);
        }
    }

    #[test]
    fn status_wire_layout() {
        let s = AdbBridgeStatus { enabled: true, armed_port: Some(64946) };
        // 64946 = 0xFDB2, little-endian.
        assert_eq!(s.encode().expect("encode"), vec![1, 0xB2, 0xFD]);
        assert_eq!(AdbBridgeStatus::default().encode().expect("encode"), vec![0, 0, 0]);
    }

    #[test]
    fn port_outside_the_shared_port_and_dynamic_range_is_rejected() {
        assert!(is_valid_armed_port(SHARED_ADB_PORT));
        assert_eq!(decode_arm(&SHARED_ADB_PORT.to_le_bytes()), Ok(SHARED_ADB_PORT));
        for p in [1u16, 5037, 5554, 5556, 27777, ARMED_PORT_MIN - 1] {
            assert!(!is_valid_armed_port(p));
            assert_eq!(encode_arm(p), Err(ProtocolError::Malformed("armed port out of range")));
            assert_eq!(decode_arm(&p.to_le_bytes()), Err(ProtocolError::Malformed("armed port out of range")));
            let status = AdbBridgeStatus { enabled: true, armed_port: Some(p) };
            assert!(status.encode().is_err());
            let mut wire = vec![1];
            wire.extend_from_slice(&p.to_le_bytes());
            assert!(AdbBridgeStatus::decode(&wire).is_err());
        }
        assert_eq!(decode_arm(&0u16.to_le_bytes()), Err(ProtocolError::Malformed("armed port out of range")));
    }

    #[test]
    fn armed_port_while_disabled_is_rejected() {
        let s = AdbBridgeStatus { enabled: false, armed_port: Some(50000) };
        assert_eq!(s.encode(), Err(ProtocolError::Malformed("armed port while disabled")));
        assert_eq!(
            AdbBridgeStatus::decode(&[0, 0x50, 0xC3]),
            Err(ProtocolError::Malformed("armed port while disabled"))
        );
    }

    #[test]
    fn strict_bool_and_lenient_tail() {
        assert!(AdbBridgeStatus::decode(&[2, 0, 0]).is_err());
        // R-16: a newer phone's extra bytes are ignored.
        assert_eq!(AdbBridgeStatus::decode(&[1, 0, 0, 0xAA]), AdbBridgeStatus::decode(&[1, 0, 0]));
        assert!(AdbBridgeStatus::decode(&[1, 0]).is_err());
        assert_eq!(decode_set_enabled(&[1]), Ok(true));
        assert_eq!(decode_set_enabled(&[0]), Ok(false));
        assert!(decode_set_enabled(&[2]).is_err());
        assert_eq!(decode_set_enabled(&[1, 0xAA]), Ok(true));
        assert_eq!(decode_arm(&[0xB2, 0xFD, 0xAA]), Ok(0xFDB2));
    }

    #[test]
    fn arm_request_round_trips() {
        assert_eq!(decode_arm(&encode_arm(64946).expect("arm")), Ok(64946));
        assert_eq!(encode_set_enabled(true), vec![1]);
    }

}
