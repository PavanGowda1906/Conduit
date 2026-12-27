//! Who holds vivo's double-tap setting, against a fake phone that can crash, vanish or be swapped
//! (DoubleTapTakeoverTests.swift).

use super::*;

const SERIAL_NO: &str = "ABC123";

struct Fake {
    me: Weak<Fake>,
    setting: Cell<&'static str>,
    serial_no: Cell<&'static str>,
    adb_serial: RefCell<Serial>,
    reachable: Cell<bool>,
    /// False: the phone-side watcher dies without giving the setting back (killed, rebooted).
    watcher_cleans_up: Cell<bool>,
    refuses: Cell<bool>,
    /// The watcher's `HELD` waits for [`Stream::answer`].
    answers_late: Cell<bool>,
    /// A closed watcher ends only when the test calls [`Stream::end`].
    ends_late: Cell<bool>,
    /// The phone answers, but does not take the setting back.
    refuses_give_back: Cell<bool>,
    /// adb cannot be launched this many times.
    failed_launches: Cell<u32>,
    opened: Cell<u32>,
    most_open: Cell<usize>,
    gave_back: Cell<u32>,
    streams: RefCell<Vec<Rc<Stream>>>,
    record: RefCell<Vec<String>>,
    record_at_open: RefCell<Option<Vec<String>>>,
    events: RefCell<Vec<GlassEvent>>,
    pauses: RefCell<Vec<u64>>,
    /// Later pauses never end, so a loop of retries stops there.
    most_pauses: Cell<usize>,
    clock: Cell<Instant>,
}

struct Stream {
    phone: Weak<Fake>,
    hear: Hear,
    ended: Cell<bool>,
    closed: Cell<bool>,
}

impl Stream {
    fn say(&self, line: &str) {
        (self.hear)(Some(line.to_owned()));
    }
    fn answer(&self) {
        if let Some(p) = self.phone.upgrade() {
            p.setting.set("0");
        }
        self.say("HELD");
    }
    fn end(&self) {
        if self.ended.replace(true) {
            return;
        }
        if let Some(p) = self.phone.upgrade() {
            if p.watcher_cleans_up.get() {
                p.setting.set("1");
            }
            p.streams.borrow_mut().retain(|s| !s.ended.get());
        }
        (self.hear)(None);
    }
}

impl Watcher for Rc<Stream> {
    fn close(&self) {
        self.closed.set(true);
        if self.phone.upgrade().is_some_and(|p| !p.ends_late.get()) {
            let s = Rc::clone(self);
            glib::spawn_future_local(async move { s.end() });
        }
    }
}

fn serial(s: &str) -> Serial {
    Serial::parse(s).unwrap()
}

impl Fake {
    fn new() -> Rc<Fake> {
        Rc::new_cyclic(|me| Fake {
            me: me.clone(),
            setting: Cell::new("1"),
            serial_no: Cell::new(SERIAL_NO),
            adb_serial: RefCell::new(usb()),
            reachable: Cell::new(true),
            watcher_cleans_up: Cell::new(true),
            refuses: Cell::new(false),
            answers_late: Cell::new(false),
            ends_late: Cell::new(false),
            refuses_give_back: Cell::new(false),
            failed_launches: Cell::new(0),
            opened: Cell::new(0),
            most_open: Cell::new(0),
            gave_back: Cell::new(0),
            streams: RefCell::default(),
            record: RefCell::default(),
            record_at_open: RefCell::default(),
            events: RefCell::default(),
            pauses: RefCell::default(),
            most_pauses: Cell::new(usize::MAX),
            clock: Cell::new(Instant::now()),
        })
    }
    fn takeover(self: &Rc<Self>) -> Rc<Takeover> {
        let t = Takeover::new(self.clone());
        let me = Rc::clone(self);
        *t.on_event.borrow_mut() = Some(Rc::new(move |e| me.events.borrow_mut().push(e)));
        t
    }
    fn first(&self) -> Rc<Stream> {
        Rc::clone(&self.streams.borrow()[0])
    }
    fn recorded(&self) -> bool {
        *self.record.borrow() == [SERIAL_NO]
    }
    /// The link drops: every watcher ends, and the phone puts the setting back by itself.
    fn drop_link(&self) {
        self.reachable.set(false);
        let all = self.streams.borrow().clone();
        all.iter().for_each(|s| s.end());
    }
    async fn given_back(&self) {
        until("given back", || self.record.borrow().is_empty()).await;
    }
}

impl Phone for Fake {
    fn run(&self, phone: &Serial, c: ShellCommand) -> LocalFuture<'static, Option<String>> {
        let here = self.reachable.get() && *phone == *self.adb_serial.borrow();
        let answer = if !here {
            None
        } else if c == shell::read_double_tap() {
            Some(format!("{}\n{}\n", self.serial_no.get(), self.setting.get()))
        } else if c == shell::give_back_double_tap(self.serial_no.get()).unwrap() {
            self.gave_back.set(self.gave_back.get() + 1);
            (!self.refuses_give_back.get()).then(|| {
                self.setting.set("1");
                String::new()
            })
        } else {
            None
        };
        Box::pin(async move { answer })
    }
    fn open(&self, phone: &Serial, c: ShellCommand, hear: Hear) -> LocalFuture<'static, Option<Rc<dyn Watcher>>> {
        let me = self.me.upgrade().unwrap();
        let phone = phone.clone();
        Box::pin(async move {
            glib::timeout_future(Duration::ZERO).await;
            let right = c == shell::hold_double_tap(me.serial_no.get()).unwrap();
            if phone != *me.adb_serial.borrow() || !right {
                return None;
            }
            if me.failed_launches.get() > 0 {
                me.failed_launches.set(me.failed_launches.get() - 1);
                return None;
            }
            *me.record_at_open.borrow_mut() = Some(me.load());
            me.opened.set(me.opened.get() + 1);
            let s = Rc::new(Stream {
                phone: Rc::downgrade(&me),
                hear,
                ended: Cell::new(false),
                closed: Cell::new(false),
            });
            me.streams.borrow_mut().push(Rc::clone(&s));
            me.most_open.set(me.most_open.get().max(me.streams.borrow().len()));
            let stream = Rc::clone(&s);
            glib::spawn_future_local(async move {
                if !me.reachable.get() {
                    stream.end();
                } else if me.refuses.get() {
                    stream.say("Error: another phone");
                    stream.end();
                } else if !me.answers_late.get() {
                    stream.answer();
                }
            });
            Some(Rc::new(s) as Rc<dyn Watcher>)
        })
    }
    fn current(&self) -> Option<Serial> {
        self.reachable.get().then(|| self.adb_serial.borrow().clone())
    }
    fn load(&self) -> Vec<String> {
        self.record.borrow().clone()
    }
    fn save(&self, held: Vec<String>) {
        *self.record.borrow_mut() = held;
    }
    fn pause(&self, d: Duration) -> LocalFuture<'static, ()> {
        self.pauses.borrow_mut().push(d.as_secs());
        let real = if self.pauses.borrow().len() < self.most_pauses.get() { 5 } else { 600_000 };
        Box::pin(glib::timeout_future(Duration::from_millis(real)))
    }
    fn now(&self) -> Instant {
        self.clock.get()
    }
}

fn usb() -> Serial {
    serial("USB00001")
}

async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..2_000 {
        if done() {
            return;
        }
        glib::timeout_future(Duration::from_millis(5)).await;
    }
    panic!("never: {what}");
}

async fn idle(t: &Rc<Takeover>) {
    until("idle", || t.is_idle()).await;
}

fn run<F: Future<Output = ()>>(f: impl FnOnce(Rc<Fake>, Rc<Takeover>) -> F) {
    let context = glib::MainContext::new();
    let phone = Fake::new();
    let t = phone.takeover();
    context.with_thread_default(|| context.block_on(f(phone, t))).expect("main context");
}

#[test]
fn the_mirror_holds_it_and_gives_it_back() {
    run(|phone, t| async move {
        t.hold(Some(usb()));
        until("held", || t.is_held()).await;
        assert!(phone.setting.get() == "0" && phone.recorded());
        phone.first().say("TAP2");
        phone.first().say("something else");
        assert_eq!(*phone.events.borrow(), [GlassEvent::DoubleTap]);
        t.hold(None);
        assert!(!t.is_held());
        phone.given_back().await;
        assert!(phone.setting.get() == "1" && phone.streams.borrow().is_empty());
    });
}

// The user keeps vivo's gesture off: it is theirs, and nothing is recorded or changed.
#[test]
fn a_setting_that_is_off_is_left_alone() {
    run(|phone, t| async move {
        phone.setting.set("0");
        t.hold(Some(usb()));
        idle(&t).await;
        assert!(phone.opened.get() == 0 && phone.load().is_empty() && !t.is_held());
        t.hold(None);
        idle(&t).await;
        assert_eq!(phone.setting.get(), "0");
    });
}

// Conduit crashed and the phone could not clean up: 0 is Conduit's own, not the user's choice.
#[test]
fn a_leftover_is_not_taken_for_the_users_choice() {
    run(|phone, t| async move {
        phone.setting.set("0");
        phone.save(vec![SERIAL_NO.into()]);
        t.hold(Some(usb()));
        until("held", || t.is_held()).await;
        t.hold(None);
        phone.given_back().await;
        assert_eq!(phone.setting.get(), "1");
    });
}

#[test]
fn a_leftover_is_put_back_on_the_next_connection() {
    run(|phone, t| async move {
        phone.setting.set("0");
        phone.reachable.set(false);
        phone.save(vec![SERIAL_NO.into()]);
        t.recover();
        idle(&t).await;
        assert!(phone.recorded() && phone.gave_back.get() == 0);
        phone.reachable.set(true);
        t.recover();
        phone.given_back().await;
        assert_eq!(phone.setting.get(), "1");
    });
}

// The mirror dies with the link. The phone cleans up; the record is checked on reconnect, over whatever
// route the phone comes back on.
#[test]
fn a_lost_link_is_settled_on_reconnect() {
    run(|phone, t| async move {
        t.hold(Some(usb()));
        until("held", || t.is_held()).await;
        phone.watcher_cleans_up.set(false);
        phone.drop_link();
        t.hold(None);
        idle(&t).await;
        assert!(phone.recorded() && phone.setting.get() == "0");
        phone.reachable.set(true);
        *phone.adb_serial.borrow_mut() = Serial::parse_bridge("127.0.0.1:41000").unwrap();
        t.recover();
        phone.given_back().await;
        assert_eq!(phone.setting.get(), "1");
    });
}

#[test]
fn another_phone_does_not_clear_the_record() {
    run(|phone, t| async move {
        phone.serial_no.set("OTHER1");
        phone.setting.set("0");
        phone.save(vec![SERIAL_NO.into()]);
        t.recover();
        idle(&t).await;
        assert!(phone.recorded() && phone.setting.get() == "0" && phone.gave_back.get() == 0);
    });
}

#[test]
fn a_watcher_that_dies_is_started_again_while_the_mirror_runs() {
    run(|phone, t| async move {
        t.hold(Some(usb()));
        until("held", || t.is_held()).await;
        phone.first().end();
        assert!(!t.is_held());
        until("held again", || t.is_held()).await;
        assert!(phone.opened.get() == 2 && phone.setting.get() == "0");
        t.hold(None);
        phone.given_back().await;
        assert!(phone.setting.get() == "1" && phone.opened.get() == 2);
    });
}

// The first read times out, then adb does not start: a busy link when the mirror opens.
#[test]
fn a_watcher_that_cannot_start_is_tried_again() {
    run(|phone, t| async move {
        phone.reachable.set(false);
        phone.failed_launches.set(1);
        t.hold(Some(usb()));
        until("tried once", || phone.pauses.borrow().len() == 1).await;
        phone.reachable.set(true);
        until("held", || t.is_held()).await;
        assert_eq!(phone.pauses.borrow()[..2], [1, 2]);
        assert_eq!(phone.opened.get(), 1);
        t.hold(None);
        phone.given_back().await;
    });
}

#[test]
fn tries_get_further_apart() {
    run(|phone, t| async move {
        phone.reachable.set(false);
        phone.most_pauses.set(6);
        t.hold(Some(usb()));
        until("six tries", || phone.pauses.borrow().len() == 6).await;
        assert_eq!(*phone.pauses.borrow(), [1, 2, 5, 15, 30, 30]);
    });
}

// Hours into a mirror one lost watcher is a fresh start, but one that ends at once every time must not
// flip the user's setting every second.
#[test]
fn only_a_healthy_watcher_starts_the_delays_over() {
    run(|phone, t| async move {
        t.hold(Some(usb()));
        for n in 1..=3 {
            until("held", || t.is_held()).await;
            phone.first().end();
            until("tried again", || phone.pauses.borrow().len() == n).await;
        }
        assert_eq!(*phone.pauses.borrow(), [1, 2, 5]);
        until("held", || t.is_held()).await;
        phone.clock.set(phone.clock.get() + Duration::from_secs(31));
        phone.first().end();
        until("tried again", || phone.pauses.borrow().len() == 4).await;
        assert_eq!(phone.pauses.borrow().last(), Some(&1));
        until("held", || t.is_held()).await;
        t.hold(None);
        phone.given_back().await;
    });
}

// The phone did not take it back: the record is all that is left of the user's setting.
#[test]
fn a_failed_give_back_keeps_the_record() {
    run(|phone, t| async move {
        phone.setting.set("0");
        phone.refuses_give_back.set(true);
        phone.save(vec![SERIAL_NO.into()]);
        phone.most_pauses.set(1);
        t.recover();
        until("asked", || phone.pauses.borrow().len() == 1).await;
        assert!(phone.gave_back.get() == 1 && phone.recorded() && phone.setting.get() == "0");
        // The next mirror takes it over instead of believing the user wants it off.
        phone.refuses_give_back.set(false);
        t.hold(Some(usb()));
        until("held", || t.is_held()).await;
        t.hold(None);
        phone.given_back().await;
        assert_eq!(phone.setting.get(), "1");
    });
}

#[test]
fn a_refusal_is_not_retried() {
    run(|phone, t| async move {
        phone.refuses.set(true);
        t.hold(Some(usb()));
        let gone = || phone.opened.get() == 1 && phone.streams.borrow().is_empty() && phone.load().is_empty();
        until("given up", gone).await;
        glib::timeout_future(Duration::from_millis(60)).await;
        assert!(phone.opened.get() == 1 && !t.is_held() && phone.setting.get() == "1");
    });
}

// Quick stop and start: the last word wins and two watchers never overlap.
#[test]
fn quick_changes_end_where_the_last_one_said() {
    run(|phone, t| async move {
        let soon = || glib::timeout_future(Duration::ZERO);
        for _ in 0..5 {
            t.hold(Some(usb()));
            soon().await;
            t.hold(None);
            soon().await;
        }
        t.hold(Some(usb()));
        until("held", || t.is_held()).await;
        idle(&t).await;
        assert!(phone.setting.get() == "0" && phone.most_open.get() == 1);
        for _ in 0..5 {
            t.hold(None);
            soon().await;
            t.hold(Some(usb()));
            soon().await;
        }
        t.hold(None);
        until("given back", || phone.load().is_empty() && phone.streams.borrow().is_empty()).await;
        idle(&t).await;
        assert!(phone.setting.get() == "1" && phone.most_open.get() == 1 && !t.is_held());
    });
}

// The old watcher may be between "am I still the owner?" and its write.
#[test]
fn a_new_watcher_waits_for_the_old_one_to_end() {
    run(|phone, t| async move {
        phone.ends_late.set(true);
        t.hold(Some(usb()));
        until("held", || t.is_held()).await;
        let old = phone.first();
        t.hold(None);
        until("closed", || old.closed.get()).await;
        t.hold(Some(usb()));
        glib::timeout_future(Duration::from_millis(60)).await;
        assert!(phone.opened.get() == 1 && phone.gave_back.get() == 0 && !t.is_held());
        old.end();
        until("held again", || t.is_held()).await;
        assert!(phone.opened.get() == 2 && phone.setting.get() == "0");
        phone.ends_late.set(false);
        t.hold(None);
        phone.given_back().await;
    });
}

#[test]
fn quitting_closes_it_and_starts_nothing() {
    run(|phone, t| async move {
        t.hold(Some(usb()));
        until("held", || t.is_held()).await;
        let stream = phone.first();
        t.close_now();
        assert!(stream.closed.get() && !t.is_held());
        until("ended", || phone.streams.borrow().is_empty()).await;
        idle(&t).await;
        assert!(phone.opened.get() == 1 && phone.setting.get() == "1" && phone.pauses.borrow().is_empty());
    });
}

// Off and on again before the queue got to it: the running watcher simply carries on, and what it said in
// between still counts.
#[test]
fn a_blink_keeps_the_running_watcher() {
    run(|phone, t| async move {
        phone.answers_late.set(true);
        t.hold(Some(usb()));
        until("opened", || phone.opened.get() == 1 && t.is_idle()).await;
        t.hold(None);
        phone.first().answer();
        assert!(!t.is_held());
        t.hold(Some(usb()));
        idle(&t).await;
        assert!(t.is_held() && phone.opened.get() == 1 && phone.setting.get() == "0");
        // The same once it already holds the setting.
        t.hold(None);
        t.hold(Some(usb()));
        idle(&t).await;
        assert!(t.is_held() && phone.opened.get() == 1);
        t.hold(None);
        phone.given_back().await;
    });
}

#[test]
fn the_record_is_written_before_the_phone_is_touched() {
    run(|phone, t| async move {
        t.hold(Some(usb()));
        until("held", || t.is_held()).await;
        assert_eq!(phone.record_at_open.borrow().as_deref(), Some([SERIAL_NO.to_owned()].as_slice()));
        t.hold(None);
        phone.given_back().await;
    });
}

#[test]
fn the_record_lives_in_the_settings() {
    let mut extra = Extra::new();
    assert!(held(&extra).is_empty());
    write_held(&mut extra, &[SERIAL_NO.to_owned()]);
    assert_eq!(held(&extra), [SERIAL_NO]);
    let left = without(held(&extra), SERIAL_NO);
    write_held(&mut extra, &left);
    assert!(extra.is_empty());
}
