//! Out-of-band pairing exports (Slice 7.4). Tokens and session keys are never logged.

use crate::ConduitError;
use conduit_protocol::{PairingUri, ProtocolError};
use conduit_transport::{pair_with_uri, TransportError};
use std::fmt;

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn map_pairing_err(e: TransportError) -> ConduitError {
    match e {
        TransportError::Protocol(
            p @ (ProtocolError::InvalidPairingUri(_)
            | ProtocolError::UnsupportedVersion(_)
            | ProtocolError::Malformed(_)),
        ) => ConduitError::InvalidArgument { reason: p.to_string() },
        TransportError::Protocol(
            p @ (ProtocolError::AuthFailed | ProtocolError::FingerprintMismatch),
        ) => ConduitError::PermissionDenied { reason: p.to_string() },
        other => other.into(),
    }
}

/// Non-secret metadata parsed from a `conduit://pair?...` URI.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PairingUriInfo {
    pub version: u8,
    pub host: String,
    pub port: u16,
    pub fingerprint_hex: String,
    pub device_name: String,
}

/// Result of completing out-of-band pairing. Debug formatting redacts `session_key`.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct PairedCredentials {
    pub session_key: Vec<u8>,
    pub peer_id: String,
    pub device_name: String,
    pub sas_code: String,
}

impl fmt::Debug for PairedCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairedCredentials")
            .field("session_key", &"<redacted>")
            .field("peer_id", &self.peer_id)
            .field("device_name", &self.device_name)
            .field("sas_code", &self.sas_code)
            .finish()
    }
}

/// Validates and parses a `conduit://pair?...` URI without revealing the secret pairing token.
#[uniffi::export]
pub fn parse_pairing_uri(uri: String) -> Result<PairingUriInfo, ConduitError> {
    let parsed = PairingUri::parse(&uri)
        .map_err(|e| ConduitError::InvalidArgument { reason: e.to_string() })?;
    Ok(PairingUriInfo {
        version: parsed.version,
        host: parsed.host.to_string(),
        port: parsed.port,
        fingerprint_hex: hex_lower(&parsed.fingerprint),
        device_name: parsed.name.clone(),
    })
}

/// Executes the out-of-band P-256 pairing protocol against the responder in `uri`.
#[uniffi::export(async_runtime = "tokio")]
pub async fn pair_from_uri(uri: String, host_name: String) -> Result<PairedCredentials, ConduitError> {
    let creds = pair_with_uri(&uri, &host_name).await.map_err(map_pairing_err)?;
    Ok(PairedCredentials {
        session_key: creds.session_key.to_vec(),
        peer_id: creds.peer_id.clone(),
        device_name: creds.device_name.clone(),
        sas_code: creds.sas_code.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_transport::PairingListener;

    #[test]
    fn parse_and_pair_from_uri_roundtrip() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
        rt.block_on(async {
            let listener = PairingListener::bind_loopback("Pixel 9").await.expect("bind");
            let uri = listener.uri_string();

            let parsed = parse_pairing_uri(uri.clone()).expect("parse");
            assert_eq!(parsed.version, 1);
            assert_eq!(parsed.host, "127.0.0.1");
            assert_eq!(parsed.device_name, "Pixel 9");
            assert_eq!(parsed.fingerprint_hex.len(), 64);

            let server = tokio::spawn(async move { listener.serve_until_paired(|_| Ok(())).await });
            let creds = pair_from_uri(uri, "Mac".into()).await.expect("pair_from_uri");
            let server_creds = server.await.expect("join").expect("server");
            assert_eq!(creds.session_key, server_creds.session_key.to_vec());
            assert_eq!(creds.peer_id, server_creds.peer_id);
            assert_eq!(creds.sas_code, server_creds.sas_code);
            let dbg = format!("{:?}", creds);
            assert!(dbg.contains("<redacted>"));
        });
    }

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn exported_types_are_thread_safe() {
        assert_send_sync::<PairingUriInfo>();
        assert_send_sync::<PairedCredentials>();
    }

    #[test]
    fn parse_rejects_bad_uri() {
        assert!(matches!(
            parse_pairing_uri("http://nope".into()),
            Err(ConduitError::InvalidArgument { .. })
        ));
    }
}
