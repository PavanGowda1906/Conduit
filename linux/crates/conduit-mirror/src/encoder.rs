//! Phones whose video chip Android cannot use (first seen on a Galaxy J6 with ArrowOS 11, 2026-12-25: its
//! encoders may not open the picture converter, so they fail on the first frame). Android's own encoder runs
//! on the processor instead: slower, but it works. It is chosen by the failure, never by the phone's model.

use std::time::Duration;

use conduit_adb::{Adb, Scid, Serial};
use tokio::io::{AsyncRead, AsyncReadExt};

use crate::error::MirrorError;
use crate::install::ServerInstall;

pub(crate) use conduit_scrcpy::encoder::{limits, ENCODING_ERROR, FAILURES_NEEDED, START_WINDOW};
pub use conduit_scrcpy::encoder::{blames_the_encoder, is_valid_encoder};
use conduit_scrcpy::encoder::pick;

const LIST_TIMEOUT: Duration = Duration::from_secs(10);
const LIST_BYTES: u64 = 64 * 1024;

/// Asks the phone for its encoders and returns Android's own one for H.264. Takes a second or two.
pub async fn find_software_encoder(
    adb: &Adb,
    serial: &Serial,
    install: &ServerInstall,
) -> Result<Option<String>, MirrorError> {
    let scid = Scid::from_random(crate::session::random_bits());
    let listing = async {
        adb.push_mirror_server(serial, install.jar(), scid).await?;
        let mut child = adb.spawn_mirror_server(serial, scid, install.version(), &["list_encoders=true".to_owned()])?;
        let (out, err) = tokio::join!(read_all(child.stdout.take()), read_all(child.stderr.take()));
        let _ = child.wait().await;
        Ok::<String, MirrorError>(out + "\n" + &err)
    };
    let listing = tokio::time::timeout(LIST_TIMEOUT, listing).await.unwrap_or(Err(MirrorError::Timeout));
    let _ = adb.clean_mirror_server(serial, scid).await;
    Ok(pick(&listing?))
}

async fn read_all(pipe: Option<impl AsyncRead + Unpin>) -> String {
    let mut bytes = Vec::new();
    if let Some(p) = pipe {
        let _ = p.take(LIST_BYTES).read_to_end(&mut bytes).await;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Mac's `aMissingEncoderIsToldFromOtherFailures`.
    #[test]
    fn a_missing_encoder_is_told_from_other_failures() {
        for line in [
            "Video encoder 'OMX.google.h264.encoder' for h264 not found",
            "Video encoder type for \"c2.android.avc.encoder\" (video/avc) does not match codec type (video/hevc)",
            "Could not create video encoder 'OMX.google.h264.encoder' for h264",
            "Capture/encoding error: java.lang.IllegalStateException: null",
        ] {
            assert!(blames_the_encoder(line), "{line}");
        }
        for line in ["Aborted", "Audio encoder 'x' for opus not found", "Could not invoke method", ""] {
            assert!(!blames_the_encoder(line), "{line}");
        }
    }

    #[test]
    fn androids_own_h264_encoder() {
        // Android 11 on an Exynos 7870.
        let old = "[server] INFO: List of video encoders:\n\
            \x20   --video-codec=h264 --video-encoder=OMX.Exynos.AVC.Encoder         (hw) [vendor]\n\
            \x20   --video-codec=h264 --video-encoder=OMX.google.h264.encoder        (hybrid)\n\
            \x20   --video-codec=vp8 --video-encoder=OMX.google.vp8.encoder          (hybrid)";
        assert_eq!(pick(old).as_deref(), Some("OMX.google.h264.encoder"));
        let new = "--video-codec=h264 --video-encoder=OMX.google.h264.encoder (sw) (alias for c2.android.avc.encoder)\n\
            --video-codec=h264 --video-encoder=c2.android.avc.encoder (sw)";
        assert_eq!(pick(new).as_deref(), Some("c2.android.avc.encoder"));
        assert_eq!(pick("--video-codec=h264 --video-encoder=c2.qti.avc.encoder (hw)"), None);
        assert_eq!(pick("--video-codec=h265 --video-encoder=c2.android.hevc.encoder (sw)"), None);
        assert_eq!(pick("--video-codec=h264 --video-encoder=OMX.google.$(id) (sw)"), None);
        assert_eq!(pick(""), None);
    }
}
