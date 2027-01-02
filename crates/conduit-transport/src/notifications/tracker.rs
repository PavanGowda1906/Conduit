//! Deterministic toast/dedup decisions for phone notifications. Pure logic, no I/O: the caller
//! passes the Mac's clock in when a session starts.
//!
//! Rules:
//! * Identity is the phone's `StatusBarNotification.key` (sent in every record and removal), so a
//!   record seen in a `notif.list` snapshot and the same record in a push collapse to one entry,
//!   and a clone-app or work-profile copy (same package, id and tag, different user) stays a
//!   separate notification. Timestamps are never part of it.
//! * Snapshots never toast what the session already knew. A snapshot only counts (primes the
//!   session) when the phone reports `listener_bound == true`; an unbound listener's list is not
//!   authoritative, so it neither primes nor clears what we know.
//! * The one exception: a snapshot row posted at or after the current session started (phone post
//!   time vs the Mac clock passed to [`NotificationTracker::begin_session_at`]) and not yet settled
//!   at that post time toasts once. Otherwise a post that races `notif.list` shows up in the list
//!   and its queued `Added` then matches silently, and it never alerts. Clock skew between the two
//!   devices moves that boundary by the skew.
//! * Until the current session is primed every event is recorded silently. After a reconnect the
//!   session is unprimed again and the next snapshot re-syncs silently (apart from the rule above).
//! * Once primed, an `Added` or `Updated` event toasts when its key is unknown (`Added` only), its
//!   content fingerprint changed, or the phone flagged it alerting and its post time is newer than
//!   the tracked one (an identical re-post). Ongoing, media, silent and running rows never toast. An
//!   `Updated` for an unknown key (e.g. evicted) is recorded silently, so eviction can never
//!   re-toast an active alert.
//! * Retention is a bounded LRU: every sighting refreshes recency and the least recently seen
//!   key is evicted first.

use conduit_protocol::{NotificationPushEvent, NotificationRecord, NotificationSnapshot};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};

/// Default retention; comfortably above `MAX_LIST_LEN` so a full snapshot never evicts itself.
pub const DEFAULT_CAPACITY: usize = 1024;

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

/// Rows that never raise a floating alert. MediaStyle transport rows are covered by `MediaState`
/// (Now Playing), and rows the phone files as silent never alert there either. One that tells how far it is
/// changes its words with every step; it may alert once it is done.
fn never_toasts(r: &NotificationRecord) -> bool {
    r.is_ongoing || r.is_media || r.is_silent || r.live.is_some()
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    tick: u64,
    fingerprint: u64,
    post_time_ms: i64,
    /// Recorded while primed (its toast decision was made), or by an authoritative snapshot.
    /// `false` for events absorbed silently before the session primed.
    settled: bool,
}

/// Bounded LRU keyed by notification key. `order` maps recency tick -> key; ticks are unique.
#[derive(Debug)]
struct Lru {
    capacity: usize,
    tick: u64,
    map: HashMap<String, Entry>,
    order: BTreeMap<u64, String>,
}

impl Lru {
    fn new(capacity: usize) -> Self {
        Self { capacity: capacity.max(1), tick: 0, map: HashMap::new(), order: BTreeMap::new() }
    }

    fn get(&self, key: &str) -> Option<Entry> {
        self.map.get(key).copied()
    }

    /// Insert or refresh; returns the previous entry.
    fn touch(&mut self, r: &NotificationRecord, settled: bool) -> Option<Entry> {
        self.tick += 1;
        let entry = Entry { tick: self.tick, fingerprint: fingerprint(r), post_time_ms: r.post_time_ms, settled };
        let prev = self.map.insert(r.key.clone(), entry);
        if let Some(p) = prev {
            self.order.remove(&p.tick);
        }
        self.order.insert(entry.tick, r.key.clone());
        while self.map.len() > self.capacity {
            let Some((_, oldest)) = self.order.pop_first() else { break };
            self.map.remove(&oldest);
        }
        prev
    }

    fn remove(&mut self, key: &str) -> bool {
        match self.map.remove(key) {
            Some(e) => {
                self.order.remove(&e.tick);
                true
            }
            None => false,
        }
    }

    fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        let drop: Vec<String> = self.map.keys().filter(|k| !keep(k)).cloned().collect();
        for k in drop {
            self.remove(&k);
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
    /// Mac wall-clock ms when the current session started; `None` disables snapshot toasts.
    session_start_ms: Option<i64>,
}

impl Default for NotificationTracker {
    fn default() -> Self {
        Self::new(DEFAULT_CAPACITY)
    }
}

impl NotificationTracker {
    pub fn new(capacity: usize) -> Self {
        Self { seen: Lru::new(capacity), primed: false, session_start_ms: None }
    }

    /// Whether the current session has applied an authoritative snapshot.
    pub fn is_primed(&self) -> bool {
        self.primed
    }

    /// Number of retained keys.
    pub fn len(&self) -> usize {
        self.seen.len()
    }

    pub fn is_empty(&self) -> bool {
        self.seen.len() == 0
    }

    /// Whether the notification with this `StatusBarNotification.key` is tracked.
    pub fn contains(&self, key: &str) -> bool {
        self.seen.get(key).is_some()
    }

    /// A new connection without a usable clock: events stay silent until the next snapshot, and
    /// that snapshot never toasts. Retained keys are kept so the re-sync is silent.
    pub fn begin_session(&mut self) {
        self.primed = false;
        self.session_start_ms = None;
    }

    /// A new connection that started at `started_ms` (Mac wall clock, Unix ms). Like
    /// [`Self::begin_session`], but snapshot rows posted at or after `started_ms` toast once.
    pub fn begin_session_at(&mut self, started_ms: i64) {
        self.primed = false;
        self.session_start_ms = Some(started_ms);
    }

    /// Lost events inside the same session (the push stream lagged or the listener rebound):
    /// unprimed until the next snapshot, keeping the session start.
    pub fn unprime(&mut self) {
        self.primed = false;
    }

    pub fn apply_snapshot(&mut self, snap: &NotificationSnapshot) -> SnapshotOutcome {
        self.apply_snapshot_with_toasts(snap).0
    }

    /// Applies a snapshot and returns the indices (into `snap.records`, oldest post first) of
    /// rows that were posted during this session and never decided, so they should toast now.
    pub fn apply_snapshot_with_toasts(&mut self, snap: &NotificationSnapshot) -> (SnapshotOutcome, Vec<usize>) {
        if !snap.listener_bound {
            return (SnapshotOutcome::NotAuthoritative, Vec::new());
        }
        let present: HashSet<&str> = snap.records.iter().map(|r| r.key.as_str()).collect();
        self.seen.retain(|k| present.contains(k));
        // Oldest first so LRU recency mirrors post order.
        let mut ordered: Vec<usize> = (0..snap.records.len()).collect();
        ordered.sort_by_key(|&i| snap.records[i].post_time_ms);
        let mut toasts = Vec::new();
        for i in ordered {
            let r = &snap.records[i];
            let fresh = self.session_start_ms.is_some_and(|s| r.post_time_ms >= s);
            let prev = self.seen.touch(r, true);
            let undecided = match prev {
                None => true,
                Some(p) => !p.settled || r.post_time_ms > p.post_time_ms,
            };
            if fresh && undecided && !never_toasts(r) {
                toasts.push(i);
            }
        }
        self.primed = true;
        (SnapshotOutcome::Primed, toasts)
    }

    pub fn apply_event(&mut self, ev: &NotificationPushEvent) -> Decision {
        match ev {
            NotificationPushEvent::Added(r) => self.on_posted(r, true),
            NotificationPushEvent::Updated(r) => self.on_posted(r, false),
            NotificationPushEvent::Removed(r) => {
                self.seen.remove(&r.key);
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
        // A row already decided stays decided when an unprimed event repeats it unchanged, so a
        // listener rebind or lag inside one session cannot make the next snapshot re-toast it.
        let already_decided = self
            .seen
            .get(&r.key)
            .is_some_and(|p| p.settled && p.fingerprint == fp && p.post_time_ms == r.post_time_ms);
        let prev = self.seen.touch(r, self.primed || already_decided);
        if !self.primed || never_toasts(r) {
            return Decision::Silent;
        }
        match prev {
            Some(p) if p.fingerprint != fp => Decision::Toast,
            // Same content re-posted as a new alert (e.g. the same short chat message twice).
            Some(p) if r.is_alerting && r.post_time_ms > p.post_time_ms => Decision::Toast,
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
            is_alerting: false,
            is_call: false,
            live: None,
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
    fn a_download_alerts_when_it_is_done_and_not_at_every_step() {
        let mut t = primed(vec![]);
        let mut dl = rec("com.example.browser", 3, None, "0 %");
        let bar = |permille| Some(conduit_protocol::Live {
            kind: conduit_protocol::LiveKind::Progress,
            permille: Some(permille),
            clock_ms: None,
            counts_down: false,
            short: String::new(),
        });
        dl.live = bar(0);
        assert_eq!(t.apply_event(&added(&dl)), Decision::Silent);
        for step in 1..5 {
            (dl.live, dl.text, dl.is_alerting) = (bar(step * 200), format!("{} %", step * 20), true);
            dl.post_time_ms += 1;
            assert_eq!(t.apply_event(&updated(&dl)), Decision::Silent);
        }
        (dl.live, dl.text) = (None, "Download complete".into());
        assert_eq!(t.apply_event(&updated(&dl)), Decision::Toast);
    }

    #[test]
    fn silent_rows_are_recorded_but_never_toast() {
        let mut t = primed(vec![]);
        let mut quiet = rec("com.android.systemui", 7, None, "USB debugging on");
        quiet.is_silent = true;
        assert_eq!(t.apply_event(&added(&quiet)), Decision::Silent);
        assert!(t.contains(&quiet.key));
        quiet.text = "changed".into();
        assert_eq!(t.apply_event(&updated(&quiet)), Decision::Silent);
        // The same row turning audible later alerts on its next real change.
        quiet.is_silent = false;
        quiet.text = "changed again".into();
        assert_eq!(t.apply_event(&updated(&quiet)), Decision::Toast);
    }

    #[test]
    fn identity_is_the_phone_key_so_clone_apps_stay_separate() {
        // The vivo App Clone user (or a work profile) posts the same package, id and tag.
        let main = rec("com.chat", 1, Some("room:42"), "hi");
        let mut clone = main.clone();
        clone.key = "999|com.chat|1|room:42|10001".into();
        let mut t = primed(vec![]);
        assert_eq!(t.apply_event(&added(&main)), Decision::Toast);
        assert_eq!(t.apply_event(&added(&clone)), Decision::Toast, "the clone's post is its own alert");
        assert_eq!(t.len(), 2);
        // Removing one leaves the other tracked, so its next real update still alerts once.
        assert_eq!(t.apply_event(&removed(&main)), Decision::Removed);
        assert!(!t.contains(&main.key) && t.contains(&clone.key));
        assert_eq!(t.apply_event(&updated(&clone)), Decision::Silent);
        clone.text = "second".into();
        assert_eq!(t.apply_event(&updated(&clone)), Decision::Toast);
        // Colon and pipe tags, negative and hex ids stay distinct because the key does.
        let hex = rec("p.q", 0xDEAD_BEEFu32 as i32, Some("a|b"), "x");
        let neg = rec("p.q", -1, Some("a"), "x");
        assert_ne!(hex.key, neg.key);
        assert_eq!(t.apply_event(&added(&hex)), Decision::Toast);
        assert_eq!(t.apply_event(&added(&neg)), Decision::Toast);
        assert_eq!(t.apply_event(&added(&hex)), Decision::Silent);
    }

    #[test]
    fn identity_ignores_time_for_the_same_key() {
        let mut t = primed(vec![rec("p.q", 5, Some("x"), "same")]);
        let mut again = rec("p.q", 5, Some("x"), "same");
        again.post_time_ms = 999_999;
        // Not flagged alerting: a newer time alone is an alert-once refresh, never a toast.
        assert_eq!(t.apply_event(&added(&again)), Decision::Silent);
        assert_eq!(t.len(), 1);
    }

    #[test]
    fn identical_alerting_repost_toasts_but_alert_once_does_not() {
        let mut first = rec("com.chat", 3, None, "ok");
        first.is_alerting = true;
        let mut t = primed(vec![]);
        assert_eq!(t.apply_event(&added(&first)), Decision::Toast);
        // Same sender, same short text, a second message: same key, newer post time.
        let mut second = first.clone();
        second.post_time_ms += 5_000;
        assert_eq!(t.apply_event(&updated(&second)), Decision::Toast);
        // The same post delivered twice (same post time) stays silent.
        assert_eq!(t.apply_event(&updated(&second)), Decision::Silent);
        // An alert-once refresh (bit clear) with a newer time stays silent.
        let mut refresh = second.clone();
        refresh.is_alerting = false;
        refresh.post_time_ms += 5_000;
        assert_eq!(t.apply_event(&updated(&refresh)), Decision::Silent);
        // Silent rows never toast even when flagged alerting.
        let mut quiet = refresh.clone();
        quiet.is_alerting = true;
        quiet.is_silent = true;
        quiet.post_time_ms += 5_000;
        assert_eq!(t.apply_event(&updated(&quiet)), Decision::Silent);
    }

    #[test]
    fn snapshot_row_posted_after_session_start_toasts_exactly_once() {
        let old = rec("p.q", 1, None, "before the session");
        let mut raced = rec("p.q", 2, None, "posted while notif.list ran");
        raced.post_time_ms = 50_000;
        let mut quiet = rec("p.q", 3, None, "ongoing download");
        quiet.post_time_ms = 50_001;
        quiet.is_ongoing = true;
        let mut t = primed(vec![old.clone()]);
        t.begin_session_at(40_000);
        let (outcome, toasts) =
            t.apply_snapshot_with_toasts(&snap(true, vec![raced.clone(), old.clone(), quiet.clone()]));
        assert_eq!(outcome, SnapshotOutcome::Primed);
        assert_eq!(toasts, vec![0], "only the fresh, alertable row");
        // The queued Added that raced the list now matches: silent, no second toast.
        assert_eq!(t.apply_event(&added(&raced)), Decision::Silent);
        // Same flagged alerting: equal post time is the same post, still silent.
        let mut flagged = raced.clone();
        flagged.is_alerting = true;
        assert_eq!(t.apply_event(&added(&flagged)), Decision::Silent);
        // A listener rebind re-syncs the same session silently.
        t.unprime();
        let (_, again) = t.apply_snapshot_with_toasts(&snap(true, vec![raced.clone(), old.clone()]));
        assert!(again.is_empty(), "already decided in this session");
    }

    #[test]
    fn added_absorbed_before_priming_toasts_from_the_snapshot() {
        let mut raced = rec("p.q", 2, None, "arrived before the list");
        raced.post_time_ms = 50_000;
        let mut t = NotificationTracker::default();
        t.begin_session_at(40_000);
        // The push beat notif.list: recorded silently while unprimed...
        assert_eq!(t.apply_event(&added(&raced)), Decision::Silent);
        // ...so the snapshot that contains it must alert for it.
        let (_, toasts) = t.apply_snapshot_with_toasts(&snap(true, vec![raced.clone()]));
        assert_eq!(toasts, vec![0]);
        assert_eq!(t.apply_event(&updated(&raced)), Decision::Silent);
        // Without a session clock (or for rows older than the start) snapshots stay silent.
        let mut t = NotificationTracker::default();
        t.begin_session();
        assert!(t.apply_snapshot_with_toasts(&snap(true, vec![raced.clone()])).1.is_empty());
        let mut t = NotificationTracker::default();
        t.begin_session_at(60_000);
        assert!(t.apply_snapshot_with_toasts(&snap(true, vec![raced])).1.is_empty());
        // An unbound listener's list never toasts.
        let mut t = NotificationTracker::default();
        t.begin_session_at(0);
        let r = rec("p.q", 9, None, "x");
        assert_eq!(t.apply_snapshot_with_toasts(&snap(false, vec![r])), (SnapshotOutcome::NotAuthoritative, vec![]));
    }

    #[test]
    fn restamped_session_keeps_a_listener_backlog_silent() {
        // Posted while the phone's listener was unbound, an hour into the session.
        let mut backlog = rec("p.q", 4, None, "missed while unbound");
        backlog.post_time_ms = 100_000;
        let mut t = primed(vec![]);
        t.begin_session_at(40_000);
        t.apply_snapshot(&snap(true, vec![]));
        // The feed restamps the session when the listener rebinds (or the stream lags).
        t.begin_session_at(200_000);
        let (_, toasts) = t.apply_snapshot_with_toasts(&snap(true, vec![backlog.clone()]));
        assert!(toasts.is_empty(), "a backlog re-syncs silently");
        assert_eq!(t.apply_event(&updated(&backlog)), Decision::Silent);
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
        assert!(t.contains(&a.key));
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
        assert!(!t.contains(&b.key));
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
        assert!(t.contains(&r[0].key), "recently refreshed must survive");
        assert!(!t.contains(&r[1].key), "LRU entry evicted");
        // The evicted alert is still active on the phone; its re-post must not re-toast.
        assert_eq!(t.apply_event(&updated(&r[1])), Decision::Silent);
        // Eviction order is deterministic across many inserts.
        for i in 10..200 {
            t.apply_event(&added(&rec("p.q", i, None, "x")));
        }
        assert_eq!(t.len(), 3);
        for i in 197..200 {
            assert!(t.contains(&rec("p.q", i, None, "x").key));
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
