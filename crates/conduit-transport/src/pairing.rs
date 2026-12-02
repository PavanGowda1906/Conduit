//! Async out-of-band pairing client (`pair_with_uri`) and bounded-TTL loopback listener.

use crate::error::TransportError;
use crate::io::{read_frame, write_frame};
use conduit_protocol::{
    new_nonce, new_pairing_token, pair_err_frame, PairErrorCode, PairedCredentials,
    PairingInitiator, PairingResponder, PairingUri, ProtocolError, PAIRING_MAX_FAILED_ATTEMPTS,
    PAIRING_MAX_PAYLOAD, PAIRING_READ_TIMEOUT_SECS, PAIRING_TTL_SECS,
};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::time::Instant;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// Connects to the responder described by `uri`, runs the authenticated P-256 pairing exchange
/// (pinning `SHA-256(responder_pub) == fp`), and returns the derived `(session_key, peer_id,
/// device_name, sas_code)`.
pub async fn pair_with_uri(uri: &str, host_name: &str) -> Result<PairedCredentials, TransportError> {
    let parsed = PairingUri::parse(uri)?;
    let addr = SocketAddr::new(parsed.host, parsed.port);
    let mut stream = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| TransportError::Timeout)??;
    stream.set_nodelay(true)?;

    let io_timeout = Duration::from_secs(PAIRING_READ_TIMEOUT_SECS);
    let (mut init, hello) = PairingInitiator::start(&parsed, host_name, new_nonce()?)?;

    tokio::time::timeout(io_timeout, write_frame(&mut stream, &hello))
        .await
        .map_err(|_| TransportError::Timeout)??;

    let challenge = tokio::time::timeout(io_timeout, read_frame(&mut stream, PAIRING_MAX_PAYLOAD))
        .await
        .map_err(|_| TransportError::Timeout)??;
    let confirm = init.on_challenge(&challenge)?;

    tokio::time::timeout(io_timeout, write_frame(&mut stream, &confirm))
        .await
        .map_err(|_| TransportError::Timeout)??;

    let ok = tokio::time::timeout(io_timeout, read_frame(&mut stream, PAIRING_MAX_PAYLOAD))
        .await
        .map_err(|_| TransportError::Timeout)??;
    let creds = init.on_ok(&ok)?;
    let _ = stream.shutdown().await;
    Ok(creds)
}

/// Ephemeral loopback pairing listener enforcing strict TTL, max 1 success, max 3 failures, and
/// a per-read timeout.
pub struct PairingListener {
    listener: TcpListener,
    responder: PairingResponder,
}

impl PairingListener {
    /// Binds strictly to `127.0.0.1:0` and generates an ephemeral P-256 keypair + 32-byte token.
    pub async fn bind_loopback(device_name: &str) -> Result<Self, TransportError> {
        let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).await?;
        let port = listener.local_addr()?.port();
        let token = new_pairing_token()?;
        let responder = PairingResponder::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port, device_name, token)?;
        Ok(Self { listener, responder })
    }

    pub fn port(&self) -> u16 {
        self.responder.uri().port
    }

    pub fn uri(&self) -> &PairingUri {
        self.responder.uri()
    }

    pub fn uri_string(&self) -> String {
        self.responder.uri_string()
    }

    /// Runs the listener with production limits (120s TTL, 3s read timeout, max 3 failures).
    pub async fn serve_until_paired<F>(self, on_paired: F) -> Result<PairedCredentials, TransportError>
    where
        F: FnMut(&PairedCredentials) -> Result<(), TransportError>,
    {
        self.serve_with_limits(
            Duration::from_secs(PAIRING_TTL_SECS),
            Duration::from_secs(PAIRING_READ_TIMEOUT_SECS),
            PAIRING_MAX_FAILED_ATTEMPTS,
            on_paired,
        )
        .await
    }

    /// Same as [`serve_until_paired`](Self::serve_until_paired) with explicit timeouts for tests.
    pub async fn serve_with_limits<F>(
        self,
        ttl: Duration,
        read_timeout: Duration,
        max_failed: usize,
        mut on_paired: F,
    ) -> Result<PairedCredentials, TransportError>
    where
        F: FnMut(&PairedCredentials) -> Result<(), TransportError>,
    {
        let deadline = Instant::now() + ttl;
        let mut failed_attempts = 0usize;

        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(TransportError::Timeout);
            }
            let remaining = deadline - now;
            let accept_res = tokio::time::timeout(remaining, self.listener.accept()).await;
            let (mut stream, _) = match accept_res {
                Err(_) => return Err(TransportError::Timeout),
                Ok(res) => res?,
            };
            let _ = stream.set_nodelay(true);

            match handle_attempt(&self.responder, &mut stream, read_timeout, &mut on_paired).await {
                Ok(creds) => {
                    let _ = stream.shutdown().await;
                    drop(self.listener);
                    return Ok(creds);
                }
                Err(err) => {
                    failed_attempts += 1;
                    let reject = match &err {
                        TransportError::Protocol(pe) => PairingResponder::reject_frame(pe),
                        _ => pair_err_frame(PairErrorCode::Malformed),
                    };
                    let send_frame = if failed_attempts >= max_failed {
                        pair_err_frame(PairErrorCode::Locked)
                    } else {
                        reject
                    };
                    let _ = tokio::time::timeout(Duration::from_millis(500), write_frame(&mut stream, &send_frame)).await;
                    let _ = stream.shutdown().await;
                    if failed_attempts >= max_failed {
                        return Err(TransportError::Protocol(ProtocolError::PeerRejected(
                            PairErrorCode::Locked as u8,
                        )));
                    }
                }
            }
        }
    }
}

async fn handle_attempt<F>(
    responder: &PairingResponder,
    stream: &mut TcpStream,
    read_timeout: Duration,
    on_paired: &mut F,
) -> Result<PairedCredentials, TransportError>
where
    F: FnMut(&PairedCredentials) -> Result<(), TransportError>,
{
    let mut attempt = responder.accept_random()?;
    let hello = tokio::time::timeout(read_timeout, read_frame(stream, PAIRING_MAX_PAYLOAD))
        .await
        .map_err(|_| TransportError::Timeout)??;
    let challenge = attempt.on_hello(&hello)?;
    tokio::time::timeout(read_timeout, write_frame(stream, &challenge))
        .await
        .map_err(|_| TransportError::Timeout)??;

    let confirm = tokio::time::timeout(read_timeout, read_frame(stream, PAIRING_MAX_PAYLOAD))
        .await
        .map_err(|_| TransportError::Timeout)??;
    let (ok, creds) = attempt.on_confirm(&confirm)?;
    on_paired(&creds)?;
    tokio::time::timeout(read_timeout, write_frame(stream, &ok))
        .await
        .map_err(|_| TransportError::Timeout)??;
    Ok(creds)
}
