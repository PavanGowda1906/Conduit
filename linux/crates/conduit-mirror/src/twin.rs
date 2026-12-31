//! "Continue here": makes the screen of an app's window offer what the phone's own screen does, a touch panel above all.
//! Android builds the page of an app anew when it moves to a screen that offers something else, and a half-typed text or a
//! playing video is gone. Conduit's helper on the phone does it (`helper/src/.../Twin.java`) and stays until that screen is
//! gone, so that the way back is the same. The Mac app's `ScreenTwin.swift`.

use std::time::Duration;

use conduit_adb::{Adb, AdbError, HelperProgram, Scid, Serial};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Child;
use tokio::sync::oneshot;

use crate::jar::LocalJar;
use crate::true_mouse::JAR;

const START: Duration = Duration::from_secs(10);
/// It waits for its screen to go, takes the panel away and leaves by itself.
const LEAVE: Duration = Duration::from_secs(8);

/// An app can move to the window's screen, and back once that is gone, and go on where it was. Until this is dropped.
pub struct Twin {
    _holds: oneshot::Sender<()>,
}

/// Why an app would start over there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum No {
    /// This phone lets nobody change that.
    Refused,
    /// It did not work this time.
    Failed,
}

/// For a tokio runtime.
pub async fn start(adb: &Adb, serial: &Serial, display: u32) -> Result<Twin, No> {
    let id = Scid::from_random(crate::session::random_bits());
    let child = match run(adb, serial, id, display).await {
        Ok(Ok(child)) => child,
        // It left by itself, and took its file along.
        Ok(Err(no)) => return Err(no),
        Err(e) => {
            log::warn!("continue here: the helper did not run: {e}");
            let _ = adb.clean_mouse_helper(serial, id, HelperProgram::Twin).await;
            return Err(No::Failed);
        }
    };
    let (holds, released) = oneshot::channel::<()>();
    tokio::spawn(leave(child, released, adb.clone(), serial.clone(), id));
    Ok(Twin { _holds: holds })
}

async fn run(adb: &Adb, serial: &Serial, id: Scid, display: u32) -> Result<Result<Child, No>, AdbError> {
    let (jar, sha256) = JAR.ok_or(AdbError::Refused("this build has no helper for it"))?;
    let local = LocalJar::write("conduit-mouse", id, jar)?;
    adb.push_mouse_helper(serial, local.path(), sha256.trim(), id).await?;
    drop(local);
    let mut child = adb.spawn_twin_helper(serial, id, display)?;
    let mut lines = BufReader::new(child.stdout.take().ok_or(AdbError::Refused("no output"))?).lines();
    let answer = async {
        while let Ok(Some(l)) = lines.next_line().await {
            match l.trim() {
                "ready" => return Some(None),
                "refused" => return Some(Some(No::Refused)),
                "unsure" => return Some(Some(No::Failed)),
                _ => {}
            }
        }
        None
    };
    match tokio::time::timeout(START, answer).await.ok().flatten() {
        Some(None) => Ok(Ok(child)),
        Some(Some(no)) => {
            let _ = tokio::time::timeout(LEAVE, child.wait()).await;
            Ok(Err(no))
        }
        None => Err(AdbError::Refused("it said nothing")),
    }
}

async fn leave(mut child: Child, released: oneshot::Receiver<()>, adb: Adb, serial: Serial, id: Scid) {
    // Its input stays open meanwhile, and `wait` would close it.
    let _ = released.await;
    drop(child.stdin.take());
    if tokio::time::timeout(LEAVE, child.wait()).await.is_err() {
        drop(child);
        let _ = adb.clean_mouse_helper(&serial, id, HelperProgram::Twin).await;
    }
}
