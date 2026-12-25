//! Every wake, relight and display power command, from any feature, one at a time (port of
//! PhoneScreenPower.swift): a display power command that overlaps a wake can hang the phone
//! (V2437, 2026-12-23).

use std::future::Future;
use std::time::Duration;

use conduit_adb::{Adb, Serial};
use tokio::sync::Mutex;

use crate::error::PhoneError;
use crate::phone::{self, RefusalCheck};
use crate::shell::{self, ShellCommand};

/// Fair: first come, first served. Nothing else is ever locked while it is held.
static LANE: Mutex<()> = Mutex::const_new(());

/// Runs `step` when everything before it is done. What was begun is finished, also when the caller
/// stops waiting: the phone goes on with a command whose adb was killed.
async fn in_lane<T: Send + 'static>(
    step: impl Future<Output = Result<T, PhoneError>> + Send + 'static,
) -> Result<T, PhoneError> {
    let task = tokio::spawn(async move {
        let _turn = LANE.lock().await;
        step.await
    });
    task.await.unwrap_or_else(|_| Err(PhoneError::Failed("the phone command was given up".into())))
}

async fn send(adb: &Adb, serial: &Serial, cmd: ShellCommand, timeout: Duration) -> Result<(), PhoneError> {
    let (adb, serial) = (adb.clone(), serial.clone());
    in_lane(async move { phone::run(&adb, &serial, &cmd, timeout, RefusalCheck::On).await.map(drop) }).await
}

/// Powers the phone's own display off. Journal it first ([`crate::guard`]).
pub(crate) async fn display_off(adb: &Adb, serial: &Serial) -> Result<(), PhoneError> {
    send(adb, serial, shell::display_power_off(), shell::DISPLAY_POWER_TIMEOUT).await
}

/// `cmd display power-reset 0`; phones before Android 16 only know `power-on 0`. Only a phone that
/// says so gets the older one: any other refusal (the screen is still changing) stands.
pub(crate) async fn display_on(adb: &Adb, serial: &Serial) -> Result<(), PhoneError> {
    match send(adb, serial, shell::display_power_reset(), shell::DISPLAY_POWER_TIMEOUT).await {
        Err(PhoneError::Refused(why)) if why.starts_with("Unknown command") => {
            send(adb, serial, shell::display_power_on_legacy(), shell::DISPLAY_POWER_TIMEOUT).await
        }
        r => r,
    }
}

/// Lights a panel the mirror darkened, or wakes the phone ([`shell::light_screen`]).
pub async fn light(adb: &Adb, serial: &Serial, wake_if_asleep: bool) -> Result<(), PhoneError> {
    send(adb, serial, shell::light_screen(wake_if_asleep), shell::LIGHT_SCREEN_TIMEOUT).await
}

/// Wakes a sleeping phone, best effort.
pub async fn wake(adb: &Adb, serial: &Serial) {
    if send(adb, serial, shell::wake_up(), phone::DEFAULT_TIMEOUT).await.is_err() {
        log::info!("the phone was not woken");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex as StdMutex};

    #[derive(Default)]
    struct Log {
        order: Vec<usize>,
        running: usize,
        most_at_once: usize,
    }

    // Wakes and display power commands come from the mirror, PC Mode and the shortcut: never at once.
    #[tokio::test]
    async fn the_lane_runs_one_operation_at_a_time_in_order() {
        let log = Arc::new(StdMutex::new(Log::default()));
        let mut tasks = Vec::new();
        for i in 0..5 {
            let l = Arc::clone(&log);
            tasks.push(tokio::spawn(in_lane(async move {
                {
                    let mut l = l.lock().unwrap();
                    l.order.push(i);
                    l.running += 1;
                    l.most_at_once = l.most_at_once.max(l.running);
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
                l.lock().unwrap().running -= 1;
                if i == 2 { Err(PhoneError::NotApplied) } else { Ok(()) }
            })));
            // Let it take its place.
            tokio::task::yield_now().await;
            tokio::task::yield_now().await;
        }
        for (i, t) in tasks.into_iter().enumerate() {
            assert_eq!(t.await.unwrap().is_err(), i == 2);
        }
        let l = log.lock().unwrap();
        assert_eq!((l.order.as_slice(), l.most_at_once), ([0, 1, 2, 3, 4].as_slice(), 1));
    }

    #[tokio::test]
    async fn a_command_that_was_begun_is_finished() {
        let done = Arc::new(StdMutex::new(false));
        let d = Arc::clone(&done);
        let step = in_lane(async move {
            tokio::time::sleep(Duration::from_millis(40)).await;
            *d.lock().unwrap() = true;
            Ok(())
        });
        assert!(tokio::time::timeout(Duration::from_millis(5), step).await.is_err());
        // The next one waits for it.
        in_lane(async { Ok(()) }).await.unwrap();
        assert!(*done.lock().unwrap());
    }
}
