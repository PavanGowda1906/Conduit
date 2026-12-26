//! Nearby link over Bluetooth LE, Mac side (anywhere-link plan, Phase 1): recognise the paired
//! phone's rotating advert token and open its sealed address answer. CoreBluetooth does the
//! radio work in Swift; every byte of crypto stays here. Keys live only inside `BleLink` and are
//! zeroized when it is dropped. Nothing is logged.

use crate::{ConduitError, LanEndpoint};
use conduit_protocol::ble::{
    decode_ble_challenge, encode_ble_challenge, new_ble_mac_nonce, BleKeys, BLE_CANDIDATES_CHAR_UUID, BLE_MAC_NONCE_LEN,
    BLE_SERVICE_UUID,
};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// One GATT challenge: write `bytes` to the candidates characteristic, then pass `bytes` back to
/// `open_answer` with what the phone returns.
#[derive(Debug, Clone, uniffi::Record)]
pub struct BleChallenge {
    pub bytes: Vec<u8>,
}

#[derive(uniffi::Object)]
pub struct BleLink {
    keys: BleKeys,
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[uniffi::export]
impl BleLink {
    /// From the paired 32-byte session secret (the same one `ConduitClient` takes).
    #[uniffi::constructor]
    pub fn new(secret: Vec<u8>) -> Result<Arc<Self>, ConduitError> {
        let secret = zeroize::Zeroizing::new(secret);
        let keys = BleKeys::derive(&secret).map_err(|e| ConduitError::InvalidArgument { reason: e.to_string() })?;
        Ok(Arc::new(Self { keys }))
    }

    /// True when an advert's service data (`version | token`) is this pairing's phone, in the
    /// current 15-minute slot or a neighbour.
    /// For a QR pairing in progress: keys from the QR URI's one-time token (its own salt), to
    /// find the phone's pairing advert when the phone could not reach this Mac.
    #[uniffi::constructor]
    pub fn for_pairing_uri(uri: String) -> Result<Arc<Self>, ConduitError> {
        let parsed = conduit_protocol::PairingUri::parse(&uri)
            .map_err(|e| ConduitError::InvalidArgument { reason: e.to_string() })?;
        let keys = BleKeys::derive_for_pairing(&parsed.token)
            .map_err(|e| ConduitError::InvalidArgument { reason: e.to_string() })?;
        Ok(Arc::new(Self { keys }))
    }

    pub fn matches_advert(&self, service_data: Vec<u8>) -> bool {
        match service_data.split_first() {
            Some((&v, token)) if v == conduit_protocol::ble::BLE_VERSION => self.keys.matches(token, unix_now()),
            _ => false,
        }
    }

    /// True when a Bonjour TXT `t=` tag is this pairing's phone (current 15-minute slot or a
    /// neighbour): the rotating replacement for the stable `id=` peer id.
    pub fn matches_mdns_tag(&self, tag: String) -> bool {
        self.keys.matches_mdns_tag(&tag, unix_now())
    }

    pub fn new_challenge(&self) -> Result<BleChallenge, ConduitError> {
        let nonce = new_ble_mac_nonce().map_err(|e| ConduitError::Transport { message: e.to_string() })?;
        Ok(BleChallenge { bytes: encode_ble_challenge(&nonce) })
    }

    /// The phone's dialable addresses from its sealed answer to `challenge`. Fails for another
    /// pairing, another challenge, or a tampered or replayed answer.
    pub fn open_answer(&self, challenge: BleChallenge, answer: Vec<u8>) -> Result<Vec<LanEndpoint>, ConduitError> {
        let nonce: [u8; BLE_MAC_NONCE_LEN] = decode_ble_challenge(&challenge.bytes)
            .map_err(|e| ConduitError::InvalidArgument { reason: e.to_string() })?;
        let candidates = self
            .keys
            .open_candidates(&nonce, &answer)
            .map_err(|e| ConduitError::InvalidArgument { reason: e.to_string() })?;
        Ok(candidates.into_iter().map(|c| LanEndpoint { host: c.ip.to_string(), port: c.port }).collect())
    }
}

/// Conduit's GATT service and characteristic UUIDs (shared with the phone).
#[uniffi::export]
pub fn ble_service_uuid() -> String {
    BLE_SERVICE_UUID.to_string()
}

#[uniffi::export]
pub fn ble_candidates_char_uuid() -> String {
    BLE_CANDIDATES_CHAR_UUID.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_protocol::ble::{BleCandidate, BLE_PHONE_NONCE_LEN};

    #[test]
    fn round_trip_through_the_ffi_shape() {
        let secret = vec![7u8; 32];
        let link = BleLink::new(secret.clone()).expect("link");
        let phone = BleKeys::derive(&secret).expect("keys");
        let now = unix_now();
        let mut advert = vec![conduit_protocol::ble::BLE_VERSION];
        advert.extend_from_slice(&phone.token(conduit_protocol::ble::ble_slot(now)));
        assert!(link.matches_advert(advert.clone()));
        let other = BleLink::new(vec![8u8; 32]).expect("other");
        assert!(!other.matches_advert(advert));

        let challenge = link.new_challenge().expect("challenge");
        let nonce = decode_ble_challenge(&challenge.bytes).expect("decode");
        let cands = [BleCandidate { ip: "192.0.2.10".parse().expect("ip"), port: 27777 }];
        let answer = phone.seal_candidates(&nonce, &[3u8; BLE_PHONE_NONCE_LEN], &cands).expect("seal");
        let got = link.open_answer(challenge, answer.clone()).expect("open");
        assert_eq!(got, vec![LanEndpoint { host: "192.0.2.10".into(), port: 27777 }]);
        // Another challenge cannot reuse the answer.
        let fresh = link.new_challenge().expect("fresh");
        assert!(link.open_answer(fresh, answer).is_err());
    }

    #[test]
    fn rejects_a_short_secret() {
        assert!(BleLink::new(vec![1u8; 16]).is_err());
    }
}
