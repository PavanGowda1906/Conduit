//! The service against the engine's fake phone: the real adb wrapper and real sockets, a speaker that counts.

use super::*;
use crate::embed::testing::{run, until};
use conduit_mirror::testing::{FakeConfig, FakePhone};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct Heard(Arc<AtomicUsize>);

impl crate::embed::host::Speaker for Heard {
    fn push(&self, _data: Vec<u8>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
    fn set_muted(&self, _muted: bool) {}
    fn set_volume(&self, _volume: f64) {}
    fn failed(&self) -> bool {
        false
    }
}

struct Desk {
    runtime: tokio::runtime::Handle,
    phone: FakePhone,
    plugged: Cell<bool>,
    windows: RefCell<Vec<SoundUse>>,
    heard: Arc<AtomicUsize>,
}

impl Phone for Rc<Desk> {
    fn runtime(&self) -> tokio::runtime::Handle {
        self.runtime.clone()
    }
    fn route(&self) -> Option<(Adb, Serial)> {
        self.plugged.get().then(|| (self.phone.adb(), self.phone.serial()))
    }
    fn scrcpy(&self) -> Option<PathBuf> {
        Some(self.phone.scrcpy())
    }
    fn windows(&self) -> Vec<SoundUse> {
        self.windows.borrow().clone()
    }
    fn speaker(&self) -> MakeSpeaker {
        let heard = Arc::clone(&self.heard);
        Arc::new(move |_| Ok(Box::new(Heard(Arc::clone(&heard)))))
    }
}

async fn desk(rt: &tokio::runtime::Handle, config: FakeConfig) -> (Rc<Desk>, Rc<PhoneSoundService>) {
    let phone = rt.spawn(FakePhone::start(config)).await.expect("task").expect("fake phone");
    let d = Rc::new(Desk {
        runtime: rt.clone(),
        phone,
        plugged: Cell::new(true),
        windows: RefCell::default(),
        heard: Arc::default(),
    });
    let s = PhoneSoundService::with(Box::new(Rc::clone(&d)));
    s.update();
    (d, s)
}

async fn plays(d: &Desk, sessions: usize) {
    let before = d.heard.load(Ordering::Relaxed);
    until("sound", || d.phone.sessions() == sessions && d.heard.load(Ordering::Relaxed) > before + 2).await;
}

async fn quiet(d: &Desk) {
    until("a clean phone", || d.phone.leftovers().is_empty()).await;
}

#[test]
fn choosing_the_computer_plays_here_until_the_phone_is_chosen() {
    run(|rt| async move {
        let (d, s) = desk(&rt, FakeConfig::default()).await;
        assert_eq!(s.view(), View { output: Output::Phone, carried: false, available: true });
        s.choose(Output::Computer);
        assert_eq!(s.view().output, Output::Computer);
        plays(&d, 1).await;
        s.choose(Output::Phone);
        assert_eq!(s.view().output, Output::Phone);
        quiet(&d).await;
        assert_eq!(d.phone.sessions(), 1);
        assert!(s.running.borrow().is_none() && s.problem().is_none());
    });
}

#[test]
fn a_window_with_its_own_sound_takes_over_until_it_closes() {
    run(|rt| async move {
        let (d, s) = desk(&rt, FakeConfig::default()).await;
        s.choose(Output::Computer);
        plays(&d, 1).await;
        d.windows.borrow_mut().push(SoundUse::Carries);
        s.update();
        assert!(s.view().carried && s.running.borrow().is_none());
        quiet(&d).await;
        d.windows.borrow_mut().clear();
        s.update();
        assert!(!s.view().carried);
        plays(&d, 2).await;
    });
}

#[test]
fn a_window_without_its_sound_gets_the_stream_while_it_is_open() {
    run(|rt| async move {
        let (d, s) = desk(&rt, FakeConfig { bridge: true, ..FakeConfig::default() }).await;
        d.windows.borrow_mut().push(SoundUse::LeavesToStream);
        s.update();
        assert_eq!(s.view(), View { output: Output::Computer, carried: false, available: true });
        assert!(s.running.borrow().as_ref().is_some_and(|r| r.bridged));
        plays(&d, 1).await;
        d.windows.borrow_mut().clear();
        s.update();
        assert_eq!(s.view().output, Output::Phone);
        quiet(&d).await;
    });
}

#[test]
fn a_lost_stream_comes_back_and_a_new_choice_calls_the_retry_off() {
    run(|rt| async move {
        let (d, s) = desk(&rt, FakeConfig::default()).await;
        s.choose(Output::Computer);
        plays(&d, 1).await;
        d.phone.crash(1);
        until("the end is seen", || s.running.borrow().is_none()).await;
        assert_eq!(s.view().output, Output::Computer);
        plays(&d, 2).await;
        d.phone.crash(1);
        until("the end is seen", || s.running.borrow().is_none()).await;
        s.choose(Output::Phone);
        glib::timeout_future(Duration::from_millis(3200)).await;
        assert_eq!(d.phone.sessions(), 2);
    });
}

#[test]
fn without_a_way_to_the_phone_the_computer_is_not_offered() {
    run(|rt| async move {
        let (d, s) = desk(&rt, FakeConfig::default()).await;
        d.plugged.set(false);
        s.update();
        assert_eq!(s.view(), View { output: Output::Phone, carried: false, available: false });
        // Chosen while it is away for a moment: it starts as soon as the phone is back.
        s.choose(Output::Computer);
        assert!(s.running.borrow().is_none());
        d.plugged.set(true);
        s.update();
        plays(&d, 1).await;
    });
}

#[test]
fn a_stream_that_keeps_failing_says_so_and_goes_back_to_the_phone() {
    run(|rt| async move {
        let (d, s) = desk(&rt, FakeConfig::default()).await;
        d.plugged.set(false);
        let told = Rc::new(Cell::new(0));
        let t = Rc::clone(&told);
        s.changed.add(move || t.set(t.get() + 1));
        s.choose(Output::Computer);
        for _ in 0..3 {
            s.ended(Duration::ZERO, Some("no output".into()));
            assert_eq!(s.problem(), None);
        }
        let before = told.get();
        s.ended(Duration::ZERO, Some("no output".into()));
        assert_eq!(s.problem().as_deref(), Some("The phone's sound could not play on this computer: no output"));
        assert_eq!(s.view().output, Output::Phone);
        assert!(told.get() > before);
        s.choose(Output::Computer);
        assert_eq!(s.problem(), None);
        assert_eq!(problem_text(Some(" ")), "The phone's sound could not play on this computer");
        let locked = "On Android 11, audio capture must be started in the foreground, make sure that the device is unlocked when starting scrcpy.";
        assert!(problem_text(Some(locked)).starts_with("Android 11 gives out its sound only while the phone is unlocked."));
    });
}

#[test]
fn a_phone_that_gives_no_sound_away_ends_the_stream() {
    run(|rt| async move {
        let (d, s) = desk(&rt, FakeConfig { audio: false, ..FakeConfig::default() }).await;
        s.choose(Output::Computer);
        until("a session", || d.phone.sessions() == 1).await;
        until("the end is seen", || s.running.borrow().is_none()).await;
        assert_eq!(d.heard.load(Ordering::Relaxed), 0);
        s.choose(Output::Phone);
        quiet(&d).await;
    });
}

#[test]
fn another_phone_starts_with_its_sound_on_itself() {
    run(|rt| async move {
        let (d, s) = desk(&rt, FakeConfig::default()).await;
        SERVICE.with(|slot| *slot.borrow_mut() = Rc::downgrade(&s));
        assert!(leave_phone().is_none());
        s.choose(Output::Computer);
        plays(&d, 1).await;
        assert!(has_its_own_stream());
        assert_eq!(activity(), (true, false));
        let left = leave_phone().expect("it runs");
        assert_eq!(activity(), (false, false));
        left.await;
        assert_eq!(d.phone.leftovers(), Vec::<&str>::new());
        s.update();
        assert_eq!(s.view().output, Output::Phone);

        s.choose(Output::Computer);
        plays(&d, 2).await;
        let quit = stop_for_quit();
        rt.spawn(quit).await.expect("task");
        assert_eq!(d.phone.leftovers(), Vec::<&str>::new());
    });
}
