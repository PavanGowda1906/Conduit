//! Out-of-band pairing exports (Slice 7.4). Tokens and session keys are never logged.

use crate::ConduitError;
use conduit_protocol::{PairingUri, ProtocolError};
use conduit_transport::{pair_with_uri, PairingListener, PairingOutcome, TransportError};
use std::fmt;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use tokio::sync::{oneshot, Mutex as AsyncMutex};
use tokio::task::AbortHandle;

use conduit_protocol::hex_lower;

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
///
/// `session_key` stays a plain `Vec<u8>`: UniFFI lowers a record by moving its fields out, so a
/// wiping `Drop` cannot be attached (E0509), and the lowered copy belongs to Swift. The Rust
/// source (`conduit_protocol::PairedCredentials`) is zeroized on drop.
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

/// Completed out-of-band pairing result including the peer's IP observed by the listener.
/// Debug formatting redacts `session_key`.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct LanPairingResult {
    pub session_key: Vec<u8>,
    pub peer_id: String,
    pub device_name: String,
    pub sas_code: String,
    pub remote_host: String,
}

impl fmt::Debug for LanPairingResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LanPairingResult")
            .field("session_key", &"<redacted>")
            .field("peer_id", &self.peer_id)
            .field("device_name", &self.device_name)
            .field("sas_code", &self.sas_code)
            .field("remote_host", &self.remote_host)
            .finish()
    }
}

/// Active Mac-hosted pairing listener exposing the `conduit://pair?...` URI and awaiting one
/// authenticated phone pairing attempt.
#[derive(uniffi::Object)]
pub struct PairingSessionHandle {
    uri: String,
    /// Carries the zeroizing protocol credentials; the plain-`Vec` record is built only when
    /// Swift collects it, so a cancelled session never leaves an unwiped key behind (F-21).
    result_rx: AsyncMutex<Option<oneshot::Receiver<Result<PairingOutcome, ConduitError>>>>,
    cancel_tx: Mutex<Option<oneshot::Sender<()>>>,
    abort: AbortHandle,
    /// Reverse dial (plan 1.3): connections this Mac opens to the phone join the same session.
    dialer: conduit_transport::ReverseDialer,
}

impl Drop for PairingSessionHandle {
    fn drop(&mut self) {
        if let Some(tx) = conduit_transport::lock(&self.cancel_tx).take() {
            let _ = tx.send(());
        }
        self.abort.abort();
    }
}

#[uniffi::export]
impl PairingSessionHandle {
    pub fn uri(&self) -> String {
        self.uri.clone()
    }

    /// The phone could not reach this Mac and published its pairing listener over Bluetooth:
    /// dial it (private addresses only), answer its knock, and run the pairing on that
    /// connection inside this session (same limits, same single success).
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn dial_phone(&self, host: String, port: u16) -> Result<(), ConduitError> {
        let ip = host.trim().parse::<IpAddr>().map_err(|_| ConduitError::InvalidArgument {
            reason: "host must be an IP address".into(),
        })?;
        self.dialer.dial(std::net::SocketAddr::new(ip, port)).await.map_err(map_pairing_err)
    }

    pub fn cancel(&self) {
        if let Some(tx) = conduit_transport::lock(&self.cancel_tx).take() {
            let _ = tx.send(());
        }
        self.abort.abort();
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn await_result(&self) -> Result<LanPairingResult, ConduitError> {
        let rx = {
            let mut guard = self.result_rx.lock().await;
            guard.take()
        }
        .ok_or_else(|| ConduitError::InvalidArgument {
            reason: "pairing session already awaited".into(),
        })?;
        match rx.await {
            Ok(res) => res.map(|out| LanPairingResult {
                session_key: out.credentials.session_key.to_vec(),
                peer_id: out.credentials.peer_id.clone(),
                device_name: out.credentials.device_name.clone(),
                sas_code: out.credentials.sas_code.clone(),
                remote_host: out.remote_host.to_string(),
            }),
            Err(_) => Err(ConduitError::Transport {
                message: "pairing session cancelled".into(),
            }),
        }
    }
}

/// Starts an ephemeral P-256 pairing listener on `bind_host` (private/link-local/loopback IPv4/IPv6)
/// to display as a QR code or copyable pairing URI on Mac.
#[uniffi::export(async_runtime = "tokio")]
pub async fn start_pairing_session(
    bind_host: String,
    device_name: String,
) -> Result<Arc<PairingSessionHandle>, ConduitError> {
    start_pairing_session_on_port(bind_host, device_name, 0).await
}

/// Fixed pairing port the Linux app prefers, so one firewall rule (`ufw allow 27778/tcp`) can
/// admit the phone. The control tunnel stays on 27777.
pub const PREFERRED_PAIRING_PORT: u16 = 27778;

/// Like [`start_pairing_session`], but listens on `preferred_port` when it is free (falls back to
/// an ephemeral port otherwise; `0` means ephemeral).
#[uniffi::export(async_runtime = "tokio")]
pub async fn start_pairing_session_on_port(
    bind_host: String,
    device_name: String,
    preferred_port: u16,
) -> Result<Arc<PairingSessionHandle>, ConduitError> {
    let bind_ip = bind_host
        .trim()
        .parse::<IpAddr>()
        .map_err(|_| ConduitError::InvalidArgument {
            reason: "bind_host must be a private, link-local, or loopback IP address".into(),
        })?;
    let mut listener = PairingListener::bind_ip_preferring(bind_ip, &device_name, Some(preferred_port))
        .await
        .map_err(map_pairing_err)?;
    let dialer = listener.reverse_dialer().map_err(map_pairing_err)?;
    let uri = listener.uri_string();

    let (cancel_tx, cancel_rx) = oneshot::channel();
    let (res_tx, res_rx) = oneshot::channel();
    let task = tokio::spawn(async move {
        let outcome = listener
            .serve_until_paired_with_remote(Some(cancel_rx), |_creds, _ip| Ok(()))
            .await
            .map_err(map_pairing_err);
        let _ = res_tx.send(outcome);
    });

    Ok(Arc::new(PairingSessionHandle {
        uri,
        result_rx: AsyncMutex::new(Some(res_rx)),
        cancel_tx: Mutex::new(Some(cancel_tx)),
        abort: task.abort_handle(),
        dialer,
    }))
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

    #[test]
    fn pairing_session_prefers_fixed_port_and_falls_back() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
        rt.block_on(async {
            // Hold a free port, then ask for it: the session must fall back to another port.
            let held = std::net::TcpListener::bind("127.0.0.1:0").expect("hold");
            let taken = held.local_addr().expect("addr").port();
            let s = start_pairing_session_on_port("127.0.0.1".into(), "Linux".into(), taken)
                .await
                .expect("fallback session");
            let port = parse_pairing_uri(s.uri()).expect("parse").port;
            assert_ne!(port, taken);
            s.cancel();
            // Release it: now the preferred port is used.
            drop(held);
            let s = start_pairing_session_on_port("127.0.0.1".into(), "Linux".into(), taken)
                .await
                .expect("preferred session");
            assert_eq!(parse_pairing_uri(s.uri()).expect("parse").port, taken);
            s.cancel();
        });
    }

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn exported_types_are_thread_safe() {
        assert_send_sync::<PairingUriInfo>();
        assert_send_sync::<PairedCredentials>();
        assert_send_sync::<PairingSessionHandle>();
        assert_send_sync::<LanPairingResult>();
    }

    #[test]
    fn start_pairing_session_rejects_public_bind_and_completes_loopback_flow() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
        rt.block_on(async {
            assert!(matches!(
                start_pairing_session("8.8.8.8".into(), "Mac".into()).await,
                Err(ConduitError::InvalidArgument { .. })
            ));

            let handle = start_pairing_session("127.0.0.1".into(), "Mac Studio".into())
                .await
                .expect("start_pairing_session");
            let uri = handle.uri();
            let parsed = parse_pairing_uri(uri.clone()).expect("parse");
            assert_eq!(parsed.host, "127.0.0.1");
            assert_eq!(parsed.device_name, "Mac Studio");

            let h_wait = Arc::clone(&handle);
            let await_task = tokio::spawn(async move { h_wait.await_result().await });
            let client_creds = pair_from_uri(uri, "Pixel 9".into()).await.expect("pair");
            let server_res = await_task.await.expect("join").expect("server_res");

            assert_eq!(server_res.remote_host, "127.0.0.1");
            assert_eq!(server_res.session_key, client_creds.session_key);
            assert_eq!(server_res.peer_id, client_creds.peer_id);
            assert_eq!(server_res.sas_code, client_creds.sas_code);
            assert_eq!(server_res.device_name, "Pixel 9");
            let dbg = format!("{:?}", server_res);
            assert!(dbg.contains("<redacted>"));
        });
    }

    #[test]
    fn pairing_session_cancel_stops_listener() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
        rt.block_on(async {
            let handle = start_pairing_session("127.0.0.1".into(), "Mac".into())
                .await
                .expect("start");
            let uri = parse_pairing_uri(handle.uri()).expect("parse");
            handle.cancel();
            let err = handle.await_result().await.unwrap_err();
            assert!(!matches!(err, ConduitError::NotConnected));
            assert!(tokio::net::TcpStream::connect((uri.host, uri.port)).await.is_err());
        });
    }

    #[test]
    fn parse_rejects_bad_uri() {
        assert!(matches!(
            parse_pairing_uri("http://nope".into()),
            Err(ConduitError::InvalidArgument { .. })
        ));
    }
}
