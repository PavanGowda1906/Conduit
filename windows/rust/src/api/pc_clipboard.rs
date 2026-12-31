//! This computer's clipboard (see `conduit_host::clipboard`). Contents never logged.

use super::types::BridgeError;
use conduit_host::clipboard as cb;

fn err(e: cb::ClipError) -> BridgeError {
    BridgeError::platform(e.to_string())
}

pub fn pc_clip_get_text() -> Result<Option<String>, BridgeError> {
    cb::get_text().map_err(err)
}

/// `concealed`: one-time codes; they are removed again after 45 s.
pub fn pc_clip_set_text(text: String, concealed: bool) -> Result<(), BridgeError> {
    if concealed { cb::set_one_time_code(&text) } else { cb::set_text(&text, false) }.map_err(err)
}

#[flutter_rust_bridge::frb(sync)]
pub fn pc_clip_change_token() -> u64 {
    cb::change_token()
}

#[flutter_rust_bridge::frb(sync)]
pub fn pc_clip_is_concealed() -> bool {
    cb::is_concealed()
}

/// RGBA pixels of a clipboard image (Dart encodes/decodes PNG/JPEG).
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub fn pc_clip_set_image(width: u32, height: u32, rgba: Vec<u8>) -> Result<(), BridgeError> {
    cb::set_image(width as usize, height as usize, rgba).map_err(err)
}

pub fn pc_clip_get_image() -> Result<Option<RgbaImage>, BridgeError> {
    cb::get_image()
        .map_err(err)
        .map(|o| o.map(|(w, h, rgba)| RgbaImage { width: w as u32, height: h as u32, rgba }))
}
