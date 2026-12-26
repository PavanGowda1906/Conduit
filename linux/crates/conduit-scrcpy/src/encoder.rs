//! Phones whose video chip Android cannot use (first seen on a Galaxy J6 with ArrowOS 11, 2026-12-25: its
//! encoders may not open the picture converter, so they fail on the first frame). Android's own encoder runs
//! on the processor instead: slower, but it works. It is chosen by the failure, never by the phone's model.
//!
//! The rules for the picture inside the app (`conduit-mirror`) and for scrcpy's own windows
//! ([`crate::session::SessionManager`]).

use std::time::Duration;

/// The server answers a first failure by asking for a size the encoder can do. A second one right after the
/// start means the encoder does not work at all, and each try restarts the phone's media service.
pub const FAILURES_NEEDED: u32 = 2;
pub const START_WINDOW: Duration = Duration::from_secs(15);

/// How the server reports an encoder that gave up.
pub const ENCODING_ERROR: &str = "Capture/encoding error";

/// What an encoder on the processor is asked for at most: longest side and frame rate. Measured on a Galaxy
/// J6 (2026-12-25) while the picture moves: 1280 px at 30 gives 16-20 fps, 1024 px at 60 gives 28-30. A
/// desktop or an app window has small text, so there the size counts more.
pub fn limits(own_display: bool) -> (u32, u32) {
    if own_display { (1280, 30) } else { (1024, 60) }
}

/// Whether the server's last error line says that the encoder it was asked for is no good. Any other failed start
/// keeps a remembered one: trying the broken chip again costs seconds and restarts the phone's media service.
pub fn blames_the_encoder(error: &str) -> bool {
    ["Video encoder '", "Video encoder type for ", "Could not create video encoder", ENCODING_ERROR]
        .iter()
        .any(|start| error.starts_with(start))
}

/// Whether `name` can be an Android encoder's name. Anything else never reaches the phone.
pub fn is_valid_encoder(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// Android's own H.264 encoder in what scrcpy lists.
pub fn pick(listing: &str) -> Option<String> {
    let names: Vec<&str> = listing
        .lines()
        .filter(|l| l.split_whitespace().any(|w| w == "--video-codec=h264"))
        .filter_map(|l| l.split_whitespace().find_map(|w| w.strip_prefix("--video-encoder=")))
        .filter(|n| is_valid_encoder(n))
        .collect();
    let own = |prefix: &str| names.iter().find(|n| n.starts_with(prefix));
    own("c2.android.").or_else(|| own("OMX.google.")).map(|n| (*n).to_owned())
}

/// Whether scrcpy's arguments name an encoder already.
pub fn is_chosen(argv: &[String]) -> bool {
    argv.iter().any(|a| a.starts_with("--video-encoder"))
}

/// scrcpy's arguments with this encoder: it brings its codec, and smaller wishes for the picture stay
/// (`useSoftwareEncoder` on the Mac). `None` for something that is no encoder's name.
pub fn apply(argv: &[String], name: &str, own_display: bool) -> Option<Vec<String>> {
    if !is_valid_encoder(name) {
        return None;
    }
    let (side, rate) = limits(own_display);
    let capped = |option: &str, limit: u32| {
        let asked = argv.iter().find_map(|a| a.strip_prefix(option)).and_then(|v| v.parse::<u32>().ok());
        format!("{option}{}", asked.map_or(limit, |v| v.min(limit)))
    };
    let own = [
        capped("--max-size=", side),
        capped("--max-fps=", rate),
        "--video-codec=h264".to_owned(),
        format!("--video-encoder={name}"),
    ];
    let replaced = ["--max-size=", "--max-fps=", "--video-codec=", "--video-encoder="];
    let kept = argv.iter().filter(|a| !replaced.iter().any(|r| a.starts_with(r))).cloned();
    Some(kept.chain(own).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smaller_wishes_stay() {
        let argv = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let asked = argv(&["--serial=A", "--max-size=1920", "--max-fps=24", "--video-codec=h265", "--no-audio"]);
        let name = "OMX.google.h264.encoder";
        assert_eq!(
            apply(&asked, name, true).unwrap(),
            ["--serial=A", "--no-audio", "--max-size=1280", "--max-fps=24", "--video-codec=h264", "--video-encoder=OMX.google.h264.encoder"]
        );
        let bare = apply(&argv(&["--new-display=900x1600"]), name, false).unwrap();
        assert_eq!(bare[1..3], ["--max-size=1024", "--max-fps=60"]);
        assert!(is_chosen(&bare) && !is_chosen(&asked));
        assert_eq!(apply(&bare, name, false).unwrap(), bare, "twice is the same as once");
        assert_eq!(apply(&asked, "x y=1", true), None);
    }
}
