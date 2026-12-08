use crate::config::TransportRoute;
use crate::error::TransportError;
use conduit_protocol::HelloInfo;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnectionState {
    Disconnected,
    EnsuringForward,
    StartingService,
    Connecting,
    Handshaking,
    Active,
    Reconnecting,
}

impl ConnectionState {
    /// Whether the state machine permits moving from `self` to `next`.
    pub fn can_transition_to(self, next: ConnectionState) -> bool {
        use ConnectionState::*;
        if self == next {
            return true;
        }
        matches!(
            (self, next),
            (Disconnected, EnsuringForward | Connecting)
                | (EnsuringForward, StartingService | Connecting)
                | (StartingService, Connecting)
                | (Connecting, Handshaking)
                // Auto: the USB handshake failed (dead forward), Wi-Fi is tried in the same attempt.
                | (Handshaking, Connecting)
                | (Handshaking, Active)
                | (EnsuringForward | StartingService | Connecting | Handshaking | Active, Reconnecting)
                // Wi-Fi Only with no LAN address yet fails before reaching any dial stage.
                | (Disconnected, Reconnecting)
                | (Reconnecting, EnsuringForward | Connecting)
                | (_, Disconnected)
        )
    }
}

/// Everything a consumer needs to know about the tunnel, published as one value (R-02): the
/// manager replaces it atomically, so no subscriber ever sees `Active` with a stale epoch or
/// route, or has to re-assemble the pieces from several channels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSnapshot {
    pub state: ConnectionState,
    /// The route carrying the session; `None` unless `Active`.
    pub route: Option<TransportRoute>,
    /// Bumped each time a new authenticated session goes live, including an Auto-mode move
    /// from Wi-Fi to USB that never leaves `Active`.
    pub epoch: u64,
    /// The phone's `sys.hello` answer. It arrives after `Active` as a later update of the same
    /// session; cleared when the session ends. A USB upgrade keeps it until the new hello lands.
    pub peer: Option<HelloInfo>,
    /// Why the most recent attempt or session failed; cleared when a session goes `Active`.
    pub problem: Option<TransportError>,
}

impl Default for SessionSnapshot {
    fn default() -> Self {
        Self { state: ConnectionState::Disconnected, route: None, epoch: 0, peer: None, problem: None }
    }
}

impl SessionSnapshot {
    pub fn is_active(&self) -> bool {
        self.state == ConnectionState::Active
    }
}

/// Exponential backoff: `min`, `2*min`, ... capped at `max`.
#[derive(Debug, Clone)]
pub struct Backoff {
    min: Duration,
    max: Duration,
    current: Duration,
}

impl Backoff {
    pub fn new(min: Duration, max: Duration) -> Self {
        Self { min, max, current: min }
    }

    pub fn next_delay(&mut self) -> Duration {
        let out = self.current.min(self.max);
        self.current = self.current.saturating_mul(2).min(self.max);
        out
    }

    pub fn reset(&mut self) {
        self.current = self.min;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_to_cap_and_resets() {
        let mut b = Backoff::new(Duration::from_millis(250), Duration::from_secs(5));
        let got: Vec<u128> = (0..8).map(|_| b.next_delay().as_millis()).collect();
        assert_eq!(got, [250, 500, 1000, 2000, 4000, 5000, 5000, 5000]);
        b.reset();
        assert_eq!(b.next_delay().as_millis(), 250);
    }

    #[test]
    fn transitions() {
        use ConnectionState::*;
        assert!(Disconnected.can_transition_to(EnsuringForward));
        assert!(Handshaking.can_transition_to(Active));
        assert!(Active.can_transition_to(Reconnecting));
        assert!(Reconnecting.can_transition_to(EnsuringForward));
        assert!(Active.can_transition_to(Disconnected));
        assert!(!Disconnected.can_transition_to(Active));
        assert!(Disconnected.can_transition_to(Connecting));
        assert!(Reconnecting.can_transition_to(Connecting));
        assert!(EnsuringForward.can_transition_to(Connecting));
        assert!(!Connecting.can_transition_to(Active));
        assert!(Handshaking.can_transition_to(Connecting));
    }
}
