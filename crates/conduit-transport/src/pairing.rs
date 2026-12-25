//! Async out-of-band pairing client (`pair_with_uri`) and bounded-TTL LAN/loopback listener.

use crate::error::TransportError;
use crate::io::{read_frame, write_frame};
use conduit_protocol::{
    is_allowed_lan_ip, new_nonce, new_pairing_token, pair_err_frame, PairErrorCode,
    PairedCredentials, PairingInitiator, PairingResponder, PairingUri, ProtocolError,
    PAIRING_MAX_FAILED_ATTEMPTS, PAIRING_MAX_PAYLOAD, PAIRING_READ_TIMEOUT_SECS, PAIRING_TTL_SECS,
};
use conduit_protocol::ble::{PairKnockKey, PAIR_KNOCK_NONCE_LEN};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

/// What the phone sends first on a reverse-dial pairing connection (plan 1.3): `CPK1 || nonce[16]`.
/// The dialer answers HMAC(knock key, nonce) before the phone says anything else.
pub const PAIR_KNOCK_MAGIC: &[u8; 4] = b"CPK1";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// Completed pairing result along with the peer's IP learned from the accepted pairing socket.
#[derive(Debug, Clone)]
pub struct PairingOutcome {
    pub credentials: PairedCredentials,
    pub remote_host: IpAddr,
}

fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    }
}

/// Connects to the responder described by `uri`, runs the authenticated P-256 pairing exchange
/// (pinning `SHA-256(responder_pub) == fp`), and returns the derived `(session_key, peer_id,
/// device_name, sas_code)`.
pub async fn pair_with_uri(uri: &str, host_name: &str) -> Result<PairedCredentials, TransportError> {
    let parsed = PairingUri::parse(uri)?;
    if !is_allowed_lan_ip(parsed.host) {
        return Err(TransportError::Protocol(ProtocolError::InvalidPairingUri(
            "host IP must be loopback, private, or link-local",
        )));
    }
    pair_at(&parsed, SocketAddr::new(parsed.host, parsed.port), host_name).await
}

/// Runs the pairing exchange of `parsed` against `addr`. The responder's host and port are not
/// part of the transcript (the fingerprint pins the responder), so USB pairing can dial the
/// Mac-side end of an `adb forward` whose local port differs from the phone's (`usb_pair`).
pub(crate) async fn pair_at(
    parsed: &PairingUri,
    addr: SocketAddr,
    host_name: &str,
) -> Result<PairedCredentials, TransportError> {
    let stream = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| TransportError::Timeout)??;
    stream.set_nodelay(true)?;
    run_initiator(stream, parsed, host_name).await
}

/// The initiator's side of the exchange over an open stream (the phone's role; the reverse-dial
/// tests run it over a socket the Mac dialed).
pub(crate) async fn run_initiator(
    mut stream: TcpStream,
    parsed: &PairingUri,
    host_name: &str,
) -> Result<PairedCredentials, TransportError> {
    let io_timeout = Duration::from_secs(PAIRING_READ_TIMEOUT_SECS);
    let (mut init, hello) = PairingInitiator::start(parsed, host_name, new_nonce()?)?;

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

/// The next pairing connection: one the phone opened to this Mac, or one this Mac dialed to the
/// phone's reverse listener (already past the knock).
async fn next_stream(
    listener: &TcpListener,
    dialed: &mut Option<mpsc::Receiver<(TcpStream, IpAddr)>>,
) -> Result<(TcpStream, IpAddr), TransportError> {
    let accepted = async {
        let (s, a) = listener.accept().await?;
        Ok::<_, TransportError>((s, canonical_ip(a.ip())))
    };
    match dialed {
        Some(rx) => tokio::select! {
            res = accepted => res,
            Some(d) = rx.recv() => Ok(d),
        },
        None => accepted.await,
    }
}

/// Ephemeral LAN/loopback pairing listener enforcing strict TTL, max 1 success, max 3 failures,
/// private/link-local source IP allowlist, and a per-read timeout.
pub struct PairingListener {
    listener: TcpListener,
    responder: PairingResponder,
    /// Streams this Mac dialed to the phone (reverse dial), served by the same loop as accepted
    /// ones: one responder, one success, one wrong-proof counter.
    dialed: Option<mpsc::Receiver<(TcpStream, IpAddr)>>,
}

/// Dials the phone's reverse pairing listener (its address from the BLE pairing advert),
/// answers its knock, and hands the stream to the [`PairingListener`] that made it.
#[derive(Clone)]
pub struct ReverseDialer {
    tx: mpsc::Sender<(TcpStream, IpAddr)>,
    knock: Arc<PairKnockKey>,
}

impl ReverseDialer {
    /// Private, non-loopback addresses only; 3 s to connect and 3 s for the knock.
    pub async fn dial(&self, addr: SocketAddr) -> Result<(), TransportError> {
        let ip = canonical_ip(addr.ip());
        if !is_allowed_lan_ip(ip) || ip.is_loopback() {
            return Err(TransportError::Protocol(ProtocolError::InvalidPairingUri(
                "reverse dial: address must be private or link-local",
            )));
        }
        self.dial_unchecked(SocketAddr::new(ip, addr.port())).await
    }

    pub(crate) async fn dial_unchecked(&self, addr: SocketAddr) -> Result<(), TransportError> {
        let ip = canonical_ip(addr.ip());
        let mut stream = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(SocketAddr::new(ip, addr.port())))
            .await
            .map_err(|_| TransportError::Timeout)??;
        let _ = stream.set_nodelay(true);
        let mut hello = [0u8; 4 + PAIR_KNOCK_NONCE_LEN];
        tokio::time::timeout(CONNECT_TIMEOUT, stream.read_exact(&mut hello))
            .await
            .map_err(|_| TransportError::Timeout)??;
        if &hello[..4] != PAIR_KNOCK_MAGIC {
            return Err(TransportError::Protocol(ProtocolError::Malformed("reverse dial: no knock")));
        }
        let mut nonce = [0u8; PAIR_KNOCK_NONCE_LEN];
        nonce.copy_from_slice(&hello[4..]);
        stream.write_all(&self.knock.answer(&nonce)).await?;
        self.tx.send((stream, ip)).await.map_err(|_| TransportError::Aborted)
    }
}

impl PairingListener {
    /// Binds strictly to `127.0.0.1:0` and generates an ephemeral P-256 keypair + 32-byte token.
    pub async fn bind_loopback(device_name: &str) -> Result<Self, TransportError> {
        Self::bind_ip(IpAddr::V4(Ipv4Addr::LOCALHOST), device_name).await
    }

    /// Binds to `bind_ip:0` (must be loopback, RFC 1918 private, IPv4 link-local, or IPv6 ULA/link-local)
    /// and generates an ephemeral P-256 keypair + 32-byte token advertised in the pairing URI.
    pub async fn bind_ip(bind_ip: IpAddr, device_name: &str) -> Result<Self, TransportError> {
        Self::bind_ip_preferring(bind_ip, device_name, None).await
    }

    /// Like [`bind_ip`](Self::bind_ip), but first tries `preferred_port` so a host firewall can
    /// allow one fixed port (Linux desktops often ship ufw/firewalld with inbound DROP, which
    /// silently swallows the phone's connection to a random port). Falls back to an ephemeral
    /// port when the preferred one is taken or `None`/`Some(0)` is given.
    pub async fn bind_ip_preferring(
        bind_ip: IpAddr,
        device_name: &str,
        preferred_port: Option<u16>,
    ) -> Result<Self, TransportError> {
        let bind_ip = canonical_ip(bind_ip);
        if !is_allowed_lan_ip(bind_ip) {
            return Err(TransportError::Protocol(ProtocolError::InvalidPairingUri(
                "bind IP must be loopback, private, or link-local",
            )));
        }
        let preferred = match preferred_port.filter(|p| *p != 0) {
            Some(p) => TcpListener::bind(SocketAddr::new(bind_ip, p)).await.ok(),
            None => None,
        };
        let listener = match preferred {
            Some(l) => l,
            None => TcpListener::bind(SocketAddr::new(bind_ip, 0)).await?,
        };
        let port = listener.local_addr()?.port();
        let token = new_pairing_token()?;
        let responder = PairingResponder::new(bind_ip, port, device_name, token)?;
        Ok(Self { listener, responder, dialed: None })
    }

    /// A dialer for the reverse path; its streams join this listener's serve loop. One per
    /// listener (a second call replaces the first channel).
    pub fn reverse_dialer(&mut self) -> Result<ReverseDialer, TransportError> {
        let knock = PairKnockKey::derive(&self.responder.uri().token)?;
        let (tx, rx) = mpsc::channel(4);
        self.dialed = Some(rx);
        Ok(ReverseDialer { tx, knock: Arc::new(knock) })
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

    /// Runs the listener with production limits and returns both credentials and peer IP.
    pub async fn serve_until_paired_with_remote<F>(
        self,
        cancel_rx: Option<oneshot::Receiver<()>>,
        on_paired: F,
    ) -> Result<PairingOutcome, TransportError>
    where
        F: FnMut(&PairedCredentials, IpAddr) -> Result<(), TransportError>,
    {
        self.serve_with_limits_cancellable(
            Duration::from_secs(PAIRING_TTL_SECS),
            Duration::from_secs(PAIRING_READ_TIMEOUT_SECS),
            PAIRING_MAX_FAILED_ATTEMPTS,
            cancel_rx,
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
        let outcome = self
            .serve_with_limits_cancellable(ttl, read_timeout, max_failed, None, |creds, _ip| {
                on_paired(creds)
            })
            .await?;
        Ok(outcome.credentials)
    }

    /// Runs the listener enforcing private/link-local source IP filtering, TTL, failure lockout, and cancellation.
    pub async fn serve_with_limits_cancellable<F>(
        mut self,
        ttl: Duration,
        read_timeout: Duration,
        max_failed: usize,
        mut cancel_rx: Option<oneshot::Receiver<()>>,
        mut on_paired: F,
    ) -> Result<PairingOutcome, TransportError>
    where
        F: FnMut(&PairedCredentials, IpAddr) -> Result<(), TransportError>,
    {
        let deadline = Instant::now() + ttl;
        // R-25: the monotonic clock may stand still while the Mac sleeps; the QR must not outlive
        // a lid-close, so the wall clock can end the window too. Waits still use tokio's timer.
        let wall_deadline = std::time::SystemTime::now() + ttl;
        let mut failed_attempts = 0usize;

        loop {
            let now = Instant::now();
            if now >= deadline || window_closed(wall_deadline, std::time::SystemTime::now()) {
                return Err(TransportError::Timeout);
            }
            let remaining = deadline - now;
            let next = next_stream(&self.listener, &mut self.dialed);
            let (mut stream, remote_host) = match &mut cancel_rx {
                Some(rx) => tokio::select! {
                    _ = &mut *rx => return Err(TransportError::Aborted),
                    res = tokio::time::timeout(remaining, next) => match res {
                        Err(_) => return Err(TransportError::Timeout),
                        Ok(inner) => inner?,
                    }
                },
                None => match tokio::time::timeout(remaining, next).await {
                    Err(_) => return Err(TransportError::Timeout),
                    Ok(inner) => inner?,
                },
            };

            if !is_allowed_lan_ip(remote_host) {
                drop(stream);
                continue;
            }
            let _ = stream.set_nodelay(true);

            // F-44: an attempt never runs past the pairing window.
            let attempt = tokio::time::timeout_at(
                deadline,
                handle_attempt(&self.responder, &mut stream, remote_host, read_timeout, &mut on_paired),
            )
            .await
            .unwrap_or(Err(AttemptError { err: TransportError::Timeout, guessed: false }));
            match attempt {
                Ok(credentials) => {
                    let _ = stream.shutdown().await;
                    drop(self.listener);
                    return Ok(PairingOutcome { credentials, remote_host });
                }
                Err(AttemptError { err, guessed }) => {
                    // F-44: only a wrong proof is a guess at the token. A probe, a stalled or
                    // malformed connection, or a local save failure does not use up a try.
                    if guessed {
                        failed_attempts += 1;
                    }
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

/// `true` once the wall clock passed the pairing window's end (R-25).
fn window_closed(wall_deadline: std::time::SystemTime, now: std::time::SystemTime) -> bool {
    now >= wall_deadline
}

/// A failed pairing attempt; `guessed` when the peer sent a confirm whose proof was checked.
struct AttemptError {
    err: TransportError,
    guessed: bool,
}

impl From<TransportError> for AttemptError {
    fn from(err: TransportError) -> Self {
        Self { err, guessed: false }
    }
}

impl From<ProtocolError> for AttemptError {
    fn from(e: ProtocolError) -> Self {
        Self { err: e.into(), guessed: false }
    }
}

async fn handle_attempt<F>(
    responder: &PairingResponder,
    stream: &mut TcpStream,
    remote_host: IpAddr,
    read_timeout: Duration,
    on_paired: &mut F,
) -> Result<PairedCredentials, AttemptError>
where
    F: FnMut(&PairedCredentials, IpAddr) -> Result<(), TransportError>,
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
    let (ok, creds) = attempt
        .on_confirm(&confirm)
        .map_err(|e| AttemptError { err: e.into(), guessed: true })?;
    on_paired(&creds, remote_host)?;
    tokio::time::timeout(read_timeout, write_frame(stream, &ok))
        .await
        .map_err(|_| TransportError::Timeout)??;
    Ok(creds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    /// R-25: the wall clock alone closes the window (a sleep that froze the monotonic clock).
    #[test]
    fn wall_clock_closes_the_window() {
        let start = SystemTime::now();
        let end = start + Duration::from_secs(120);
        assert!(!window_closed(end, start));
        assert!(window_closed(end, start + Duration::from_secs(120)));
        assert!(window_closed(end, start + Duration::from_secs(3600)));
    }

    /// A stand-in for the phone's reverse pairing listener: knock first, then the initiator.
    /// Returns the knock check's verdict and, if it passed, the phone-side credentials.
    async fn phone_reverse_listener(
        uri: String,
    ) -> (SocketAddr, tokio::task::JoinHandle<(bool, Option<PairedCredentials>)>) {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.expect("bind");
        let addr = l.local_addr().expect("addr");
        let task = tokio::spawn(async move {
            let parsed = PairingUri::parse(&uri).expect("parse");
            let knock = PairKnockKey::derive(&parsed.token).expect("knock");
            let (mut s, _) = l.accept().await.expect("accept");
            let nonce = [9u8; PAIR_KNOCK_NONCE_LEN];
            let mut hello = PAIR_KNOCK_MAGIC.to_vec();
            hello.extend_from_slice(&nonce);
            s.write_all(&hello).await.expect("knock");
            let mut ans = [0u8; 32];
            if s.read_exact(&mut ans).await.is_err() || !knock.verify(&nonce, &ans) {
                return (false, None);
            }
            (true, run_initiator(s, &parsed, "V2437").await.ok())
        });
        (addr, task)
    }

    #[tokio::test]
    async fn reverse_dial_pairs_through_the_same_serve_loop() {
        let mut listener = PairingListener::bind_loopback("MacBook Air").await.expect("bind");
        let dialer = listener.reverse_dialer().expect("dialer");
        let (phone_addr, phone) = phone_reverse_listener(listener.uri_string()).await;
        let server = tokio::spawn(async move { listener.serve_until_paired(|_| Ok(())).await });
        dialer.dial_unchecked(phone_addr).await.expect("dial");
        let (knocked, phone_creds) = phone.await.expect("join");
        assert!(knocked);
        let phone_creds = phone_creds.expect("phone paired");
        let mac = server.await.expect("join").expect("mac paired");
        assert_eq!(mac.session_key, phone_creds.session_key);
        assert_eq!(mac.peer_id, phone_creds.peer_id);
    }

    #[tokio::test]
    async fn a_dialer_without_the_qr_token_fails_the_knock() {
        let listener = PairingListener::bind_loopback("MacBook Air").await.expect("bind");
        let mut stranger = PairingListener::bind_loopback("Stranger").await.expect("bind");
        let wrong = stranger.reverse_dialer().expect("dialer");
        let (phone_addr, phone) = phone_reverse_listener(listener.uri_string()).await;
        // The stranger's dialer answers with its own QR's key: the phone refuses before saying
        // anything that identifies it.
        let _ = wrong.dial_unchecked(phone_addr).await;
        let (knocked, creds) = phone.await.expect("join");
        assert!(!knocked);
        assert!(creds.is_none());
    }

    #[tokio::test]
    async fn reverse_dial_refuses_loopback_and_public_addresses() {
        let mut listener = PairingListener::bind_loopback("MacBook Air").await.expect("bind");
        let dialer = listener.reverse_dialer().expect("dialer");
        for a in ["127.0.0.1:9", "8.8.8.8:27777", "100.64.0.1:1"] {
            assert!(dialer.dial(a.parse().expect("addr")).await.is_err(), "{a}");
        }
    }

    /// USB pairing dials the Mac-side end of an `adb forward` whose port differs from the one in
    /// the URI: the exchange must not depend on it.
    #[tokio::test]
    async fn pair_at_works_through_a_forward_on_another_port() {
        let listener = PairingListener::bind_loopback("V2437").await.expect("bind");
        let parsed = PairingUri::parse(&listener.uri_string()).expect("parse");
        let target = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), listener.port());
        let server = tokio::spawn(async move { listener.serve_until_paired(|_| Ok(())).await });

        // A one-connection TCP relay standing in for `adb forward tcp:0 tcp:<port>`.
        let relay = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.expect("relay");
        let relay_addr = relay.local_addr().expect("addr");
        assert_ne!(relay_addr.port(), parsed.port);
        tokio::spawn(async move {
            if let Ok((mut inbound, _)) = relay.accept().await {
                if let Ok(mut outbound) = TcpStream::connect(target).await {
                    let _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
                }
            }
        });

        let client = pair_at(&parsed, relay_addr, "MacBook Air").await.expect("pair");
        let phone = server.await.expect("join").expect("server");
        assert_eq!(client.session_key, phone.session_key);
        assert_eq!(client.peer_id, phone.peer_id);
    }
}
