//! Deterministic toast/dedup decisions for phone notifications. Pure logic, no I/O.
//!
//! Rules:
//! * Identity is the source-independent [`NotificationSignature`] `package|id|tag`, so a record
//!   seen in a `notif.list` snapshot and the same record in a push collapse to one entry.
//!   Timestamps are never part of it.
//! * Snapshots never toast. A snapshot only counts (primes the session) when the phone reports
//!   `listener_bound == true`; an unbound listener's list is not authoritative, so it neither
//!   primes nor clears what we know.
//! * Until the current session is primed every event is recorded silently. After a reconnect the
//!   session is unprimed again and the next snapshot re-syncs silently.
//! * Once primed, an `Added` or `Updated` event toasts when its signature is unknown (`Added` only)
//!   or its content fingerprint changed. Ongoing, media and silent rows never toast. An `Updated` for an unknown
//!   signature (e.g. evicted) is recorded silently, so eviction can never re-toast an active alert.
//! * Retention is a bounded LRU: every sighting refreshes recency and the least recently seen
//!   signature is evicted first.

use conduit_protocol::{NotificationPushEvent, NotificationRecord, NotificationSnapshot};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::hash::{Hash, Hasher};

/// Default retention; comfortably above `MAX_LIST_LEN` so a full snapshot never evicts itself.
pub const DEFAULT_CAPACITY: usize = 1024;

/// `package|id|tag` identity. Equality is structural (`tag: None` differs from `Some("")`), and the
/// tag is kept verbatim, so colons or pipes inside tags and negative / hex-derived ids stay distinct.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NotificationSignature {
    pub package: String,
    pub id: i32,
    pub tag: Option<String>,
}

impl NotificationSignature {
    pub fn new(package: impl Into<String>, id: i32, tag: Option<String>) -> Self {
        Self { package: package.into(), id, tag }
    }

    pub fn of(record: &NotificationRecord) -> Self {
        Self::new(record.package.clone(), record.id, record.tag.clone())
    }
}

impl fmt::Display for NotificationSignature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}|{}|{}", self.package, self.id, self.tag.as_deref().unwrap_or(""))
    }
}

impl fmt::Debug for NotificationSignature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Signature({self})")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Show a floating alert.
    Toast,
    /// State updated without alerting.
    Silent,
    /// The notification is gone from the phone.
    Removed,
    /// Not a content event (e.g. listener state change).
    Ignored,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotOutcome {
    /// Authoritative snapshot applied; the session is primed.
    Primed,
    /// Listener unbound: nothing changed and the session stays unprimed.
    NotAuthoritative,
}

/// Hash of the user-visible content (in memory only; used to detect real updates).
fn fingerprint(r: &NotificationRecord) -> u64 {
    let mut h = DefaultHasher::new();
    r.title.hash(&mut h);
    r.text.hash(&mut h);
    h.finish()
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    tick: u64,
    fingerprint: u64,
}

/// Bounded LRU keyed by signature. `order` maps recency tick -> signature; ticks are unique.
#[derive(Debug)]
struct Lru {
    capacity: usize,
    tick: u64,
    map: HashMap<NotificationSignature, Entry>,
    order: BTreeMap<u64, NotificationSignature>,
}

impl Lru {
    fn new(capacity: usize) -> Self {
        Self { capacity: capacity.max(1), tick: 0, map: HashMap::new(), order: BTreeMap::new() }
    }

    fn get(&self, sig: &NotificationSignature) -> Option<Entry> {
        self.map.get(sig).copied()
    }

    /// Insert or refresh; returns the previous entry.
    fn touch(&mut self, sig: NotificationSignature, fingerprint: u64) -> Option<Entry> {
        self.tick += 1;
        let entry = Entry { tick: self.tick, fingerprint };
        let prev = self.map.insert(sig.clone(), entry);
        if let Some(p) = prev {
            self.order.remove(&p.tick);
        }
        self.order.insert(entry.tick, sig);
        while self.map.len() > self.capacity {
            let Some((_, oldest)) = self.order.pop_first() else { break };
            self.map.remove(&oldest);
        }
        prev
    }

    fn remove(&mut self, sig: &NotificationSignature) -> bool {
        match self.map.remove(sig) {
            Some(e) => {
                self.order.remove(&e.tick);
                true
            }
            None => false,
        }
    }

    fn retain(&mut self, keep: impl Fn(&NotificationSignature) -> bool) {
        let drop: Vec<NotificationSignature> = self.map.keys().filter(|s| !keep(s)).cloned().collect();
        for s in drop {
            self.remove(&s);
        }
    }

    fn len(&self) -> usize {
        self.map.len()
    }
}

#[derive(Debug)]
pub struct NotificationTracker {
    seen: Lru,
    primed: bool,
}

impl Default for NotificationTracker {
    fn default() -> Self {
        Self::new(DEFAULT_CAPACITY)
    }
}

impl NotificationTracker {
    pub fn new(capacity: usize) -> Self {
        Self { seen: Lru::new(capacity), primed: false }
    }

    /// Whether the current session has applied an authoritative snapshot.
    pub fn is_primed(&self) -> bool {
        self.primed
    }

    /// Number of retained signatures.
    pub fn len(&self) -> usize {
        self.seen.len()
    }

    pub fn is_empty(&self) -> bool {
        self.seen.len() == 0
    }

    pub fn contains(&self, sig: &NotificationSignature) -> bool {
        self.seen.get(sig).is_some()
    }

    /// A new connection (or a lost event stream): events stay silent until the next snapshot.
    /// Retained signatures are kept so the re-sync is silent.
    pub fn begin_session(&mut self) {
        self.primed = false;
    }

    pub fn apply_snapshot(&mut self, snap: &NotificationSnapshot) -> SnapshotOutcome {
        if !snap.listener_bound {
            return SnapshotOutcome::NotAuthoritative;
        }
        let present: std::collections::HashSet<NotificationSignature> =
            snap.records.iter().map(NotificationSignature::of).collect();
        self.seen.retain(|s| present.contains(s));
        // Oldest first so LRU recency mirrors post order.
        let mut ordered: Vec<&NotificationRecord> = snap.records.iter().collect();
        ordered.sort_by_key(|r| r.post_time_ms);
        for r in ordered {
            self.seen.touch(NotificationSignature::of(r), fingerprint(r));
        }
        self.primed = true;
        SnapshotOutcome::Primed
    }

    pub fn apply_event(&mut self, ev: &NotificationPushEvent) -> Decision {
        match ev {
            NotificationPushEvent::Added(r) => self.on_posted(r, true),
            NotificationPushEvent::Updated(r) => self.on_posted(r, false),
            NotificationPushEvent::Removed(r) => {
                self.seen.remove(&NotificationSignature::new(r.package.clone(), r.id, r.tag.clone()));
                Decision::Removed
            }
            NotificationPushEvent::ListenerState { .. } => {
                // Bound or unbound, only the next authoritative snapshot may re-prime.
                self.primed = false;
                Decision::Ignored
            }
        }
    }

    fn on_posted(&mut self, r: &NotificationRecord, added: bool) -> Decision {
        let fp = fingerprint(r);
        let prev = self.seen.touch(NotificationSignature::of(r), fp);
        // MediaStyle transport rows are covered by `MediaState` (Now Playing), and rows the phone
        // files as silent never alert there either: both stay recorded but never raise a floating alert.
        if !self.primed || r.is_ongoing || r.is_media || r.is_silent {
            return Decision::Silent;
        }
        match prev {
            Some(p) if p.fingerprint != fp => Decision::Toast,
            Some(_) => Decision::Silent,
            None if added => Decision::Toast,
            None => Decision::Silent,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_protocol::NotificationRef;

    fn rec(pkg: &str, id: i32, tag: Option<&str>, text: &str) -> NotificationRecord {
        NotificationRecord {
            key: format!("0|{pkg}|{id}|{}|10001", tag.unwrap_or("null")),
            package: pkg.into(),
            app_label: pkg.into(),
            id,
            tag: tag.map(str::to_owned),
            post_time_ms: 1_000 + i64::from(id.rem_euclid(1000)),
            is_ongoing: false,
            is_sensitive: false,
            is_media: false,
            is_silent: false,
            title: "t".into(),
            text: text.into(),
            actions: vec![],
        }
    }

    fn snap(bound: bool, records: Vec<NotificationRecord>) -> NotificationSnapshot {
        NotificationSnapshot { listener_bound: bound, records }
    }

    fn added(r: &NotificationRecord) -> NotificationPushEvent {
        NotificationPushEvent::Added(r.clone())
    }

    fn updated(r: &NotificationRecord) -> NotificationPushEvent {
        NotificationPushEvent::Updated(r.clone())
    }

    fn removed(r: &NotificationRecord) -> NotificationPushEvent {
        NotificationPushEvent::Removed(NotificationRef {
            key: r.key.clone(),
            package: r.package.clone(),
            id: r.id,
            tag: r.tag.clone(),
        })
    }

    fn primed(records: Vec<NotificationRecord>) -> NotificationTracker {
        let mut t = NotificationTracker::default();
        assert_eq!(t.apply_snapshot(&snap(true, records)), SnapshotOutcome::Primed);
        t
    }

    #[test]
    fn silent_rows_are_recorded_but_never_toast() {
        let mut t = primed(vec![]);
        let mut quiet = rec("com.android.systemui", 7, None, "USB debugging on");
        quiet.is_silent = true;
        assert_eq!(t.apply_event(&added(&quiet)), Decision::Silent);
        assert!(t.contains(&NotificationSignature::of(&quiet)));
        quiet.text = "changed".into();
        assert_eq!(t.apply_event(&updated(&quiet)), Decision::Silent);
        // The same row turning audible later alerts on its next real change.
        quiet.is_silent = false;
        quiet.text = "changed again".into();
        assert_eq!(t.apply_event(&updated(&quiet)), Decision::Toast);
    }

    #[test]
    fn signature_preserves_colon_and_pipe_tags() {
        let a = NotificationSignature::new("com.chat", 1, Some("room:42:thread:7".into()));
        let b = NotificationSignature::new("com.chat", 1, Some("room:42".into()));
        let c = NotificationSignature::new("com.chat", 1, Some("a|b".into()));
        assert_eq!(a.to_string(), "com.chat|1|room:42:thread:7");
        assert_eq!(c.to_string(), "com.chat|1|a|b");
        assert_ne!(a, b);
        // A null tag and an empty tag are different notifications on Android.
        assert_ne!(
            NotificationSignature::new("p.q", 1, None),
            NotificationSignature::new("p.q", 1, Some(String::new()))
        );
        // Colon-tagged records toast independently and dedupe exactly.
        let mut t = primed(vec![]);
        let r1 = rec("com.chat", 1, Some("room:42:thread:7"), "hi");
        let r2 = rec("com.chat", 1, Some("room:42"), "hi");
        assert_eq!(t.apply_event(&added(&r1)), Decision::Toast);
        assert_eq!(t.apply_event(&added(&r2)), Decision::Toast);
        assert_eq!(t.apply_event(&updated(&r1)), Decision::Silent);
    }

    #[test]
    fn signature_preserves_negative_and_hex_ids() {
        let hex = 0xDEAD_BEEFu32 as i32; // -559038737
        let sigs = [
            NotificationSignature::new("p.q", -1, None),
            NotificationSignature::new("p.q", 1, None),
            NotificationSignature::new("p.q", hex, None),
            NotificationSignature::new("p.q", 0x7FFF_FFFF, None),
            NotificationSignature::new("p.q", i32::MIN, None),
        ];
        assert_eq!(sigs[0].to_string(), "p.q|-1|");
        assert_eq!(sigs[2].to_string(), "p.q|-559038737|");
        assert_eq!(sigs[4].to_string(), "p.q|-2147483648|");
        let unique: std::collections::HashSet<_> = sigs.iter().collect();
        assert_eq!(unique.len(), sigs.len());

        let mut t = primed(vec![]);
        let neg = rec("p.q", -1, None, "x");
        let pos = rec("p.q", 1, None, "x");
        let hx = rec("p.q", hex, None, "x");
        assert_eq!(t.apply_event(&added(&neg)), Decision::Toast);
        assert_eq!(t.apply_event(&added(&pos)), Decision::Toast);
        assert_eq!(t.apply_event(&added(&hx)), Decision::Toast);
        assert_eq!(t.apply_event(&added(&hx)), Decision::Silent);
    }

    #[test]
    fn signature_ignores_key_and_time() {
        let mut t = primed(vec![rec("p.q", 5, Some("x"), "same")]);
        let mut again = rec("p.q", 5, Some("x"), "same");
        again.key = "different|key|from|another|source".into();
        again.post_time_ms = 999_999;
        assert_eq!(t.apply_event(&added(&again)), Decision::Silent);
        assert_eq!(t.len(), 1);
    }

    #[test]
    fn snapshot_never_toasts_and_primes() {
        let mut t = NotificationTracker::default();
        let old = rec("p.q", 1, None, "old");
        // Before priming, even an Added is silent.
        assert_eq!(t.apply_event(&added(&old)), Decision::Silent);
        assert_eq!(t.apply_snapshot(&snap(true, vec![old.clone()])), SnapshotOutcome::Primed);
        assert!(t.is_primed());
        assert_eq!(t.apply_event(&updated(&old)), Decision::Silent);
        assert_eq!(t.apply_event(&added(&rec("p.q", 2, None, "new"))), Decision::Toast);
    }

    #[test]
    fn unbound_listener_never_primes() {
        let mut t = NotificationTracker::default();
        assert_eq!(t.apply_snapshot(&snap(false, vec![])), SnapshotOutcome::NotAuthoritative);
        assert!(!t.is_primed());
        assert_eq!(t.apply_event(&added(&rec("p.q", 1, None, "x"))), Decision::Silent);

        // An unbound (empty) list must not wipe what a previous session knew either.
        let a = rec("p.q", 7, None, "a");
        let mut t = primed(vec![a.clone()]);
        t.begin_session();
        assert_eq!(t.apply_snapshot(&snap(false, vec![])), SnapshotOutcome::NotAuthoritative);
        assert!(!t.is_primed());
        assert!(t.contains(&NotificationSignature::of(&a)));
        // Once the listener binds, the real snapshot primes silently.
        assert_eq!(t.apply_snapshot(&snap(true, vec![a.clone()])), SnapshotOutcome::Primed);
        assert_eq!(t.apply_event(&updated(&a)), Decision::Silent);
    }

    #[test]
    fn reconnect_resyncs_silently() {
        let a = rec("p.q", 1, None, "a");
        let b = rec("p.q", 2, None, "b");
        let mut t = primed(vec![a.clone(), b.clone()]);

        t.begin_session();
        // Events racing ahead of the new snapshot stay silent.
        let gap = rec("p.q", 3, None, "posted while disconnected");
        assert_eq!(t.apply_event(&added(&gap)), Decision::Silent);
        let a2 = rec("p.q", 1, None, "a changed while disconnected");
        assert_eq!(t.apply_snapshot(&snap(true, vec![a2.clone(), gap.clone()])), SnapshotOutcome::Primed);

        // Nothing from the snapshot re-toasts afterwards; `b` was dropped as gone.
        assert_eq!(t.apply_event(&updated(&a2)), Decision::Silent);
        assert_eq!(t.apply_event(&updated(&gap)), Decision::Silent);
        assert!(!t.contains(&NotificationSignature::of(&b)));
        assert_eq!(t.len(), 2);
        // Real changes after re-sync still alert.
        assert_eq!(t.apply_event(&updated(&rec("p.q", 1, None, "brand new message"))), Decision::Toast);
    }

    #[test]
    fn lru_eviction_never_retoasts_active_alerts() {
        let mut t = NotificationTracker::new(3);
        t.apply_snapshot(&snap(true, vec![]));
        let r: Vec<NotificationRecord> = (1..=4).map(|i| rec("p.q", i, None, "x")).collect();
        for x in &r[..3] {
            assert_eq!(t.apply_event(&added(x)), Decision::Toast);
        }
        // Refresh #1 so #2 is the least recently seen.
        assert_eq!(t.apply_event(&updated(&r[0])), Decision::Silent);
        assert_eq!(t.apply_event(&added(&r[3])), Decision::Toast);
        assert_eq!(t.len(), 3);
        assert!(t.contains(&NotificationSignature::of(&r[0])), "recently refreshed must survive");
        assert!(!t.contains(&NotificationSignature::of(&r[1])), "LRU entry evicted");
        // The evicted alert is still active on the phone; its re-post must not re-toast.
        assert_eq!(t.apply_event(&updated(&r[1])), Decision::Silent);
        // Eviction order is deterministic across many inserts.
        for i in 10..200 {
            t.apply_event(&added(&rec("p.q", i, None, "x")));
        }
        assert_eq!(t.len(), 3);
        for i in 197..200 {
            assert!(t.contains(&NotificationSignature::new("p.q", i, None)));
        }
    }

    #[test]
    fn media_style_rows_never_toast_but_regular_alerts_do() {
        let mut t = NotificationTracker::default();
        t.apply_snapshot(&snap(true, vec![]));
        let mut media = rec("music.app", 1, None, "Song A");
        media.is_media = true;
        assert_eq!(t.apply_event(&added(&media)), Decision::Silent);
        media.text = "Song B".into();
        assert_eq!(t.apply_event(&updated(&media)), Decision::Silent);
        let chat = rec("chat.app", 2, None, "hello");
        assert_eq!(t.apply_event(&added(&chat)), Decision::Toast);
    }

    #[test]
    fn updates_toast_only_on_content_change_and_never_for_ongoing() {
        let mut t = primed(vec![]);
        let a = rec("p.q", 1, None, "hello");
        assert_eq!(t.apply_event(&added(&a)), Decision::Toast);
        assert_eq!(t.apply_event(&updated(&a)), Decision::Silent);
        assert_eq!(t.apply_event(&updated(&rec("p.q", 1, None, "second message"))), Decision::Toast);

        let mut ongoing = rec("p.q", 9, None, "downloading 10%");
        ongoing.is_ongoing = true;
        assert_eq!(t.apply_event(&added(&ongoing)), Decision::Silent);
        ongoing.text = "downloading 20%".into();
        assert_eq!(t.apply_event(&updated(&ongoing)), Decision::Silent);
    }

    #[test]
    fn removal_forgets_so_a_repost_alerts_again() {
        let a = rec("p.q", 1, None, "x");
        let mut t = primed(vec![a.clone()]);
        assert_eq!(t.apply_event(&removed(&a)), Decision::Removed);
        assert!(t.is_empty());
        assert_eq!(t.apply_event(&added(&a)), Decision::Toast);
    }

    #[test]
    fn listener_state_change_unprimes() {
        let mut t = primed(vec![]);
        assert_eq!(t.apply_event(&NotificationPushEvent::ListenerState { bound: true }), Decision::Ignored);
        assert!(!t.is_primed());
        assert_eq!(t.apply_event(&added(&rec("p.q", 1, None, "x"))), Decision::Silent);
    }
}
