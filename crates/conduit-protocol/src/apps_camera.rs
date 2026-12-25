//! App catalog, launcher icons and camera orientation payloads (Slice 5).
//!
//! Little-endian; `str` = `u16` length + UTF-8; `blob` = `u32` length + bytes; `bool` = `u8` 0/1.
//!
//! ```text
//! AppEntry          package str | label str | version_name str | is_system bool | last_update_ms i64
//! AppIcon           package str | png blob (<= 128 KiB, PNG magic)
//! CameraSensorInfo  back_orientation u16 | front_orientation u16 | has_back bool | has_front bool
//! OrientationEvent  physical_deg u16 (0/90/180/270) | display_rotation u8 (0..=3)
//! TorchState        available bool | on bool
//!
//! apps.list                 include_system bool        -> count u16 | AppEntry * count (<= 1024, sorted by label)
//! apps.icons                count u16 | package str *  -> count u16 | AppIcon * count (<= 64; missing packages skipped)
//! camera.sensors            (empty)                    -> CameraSensorInfo
//! camera.watch_orientation  enabled bool               -> OrientationEvent when enabling, empty when disabling
//! camera.torch              action u8 (0 off, 1 on, 2 query) -> TorchState
//!
//! PUSH camera.orientation   OrientationEvent (only when the snapped quadrant changes while watched)
//! ```
//!
//! `camera.torch` is the phone's flashlight without a camera session (`CameraManager.setTorchMode`
//! on the back lens with a flash unit). The phone answers `409` while an app (scrcpy, the wireless
//! camera) holds that camera, `503` when there is no flash unit, and turns a torch it switched on
//! off again when the Mac session that asked for it ends. Phone apps that predate it answer `404`.

use crate::error::ProtocolError;
use crate::rpc::Push;
use crate::wire::{put_bytes, put_string, Reader};

pub const METHOD_APPS_LIST: &str = "apps.list";
pub const METHOD_APPS_ICONS: &str = "apps.icons";
pub const METHOD_CAMERA_SENSORS: &str = "camera.sensors";
pub const METHOD_CAMERA_WATCH_ORIENTATION: &str = "camera.watch_orientation";
pub const METHOD_CAMERA_TORCH: &str = "camera.torch";

pub const TOPIC_CAMERA_ORIENTATION: &str = "camera.orientation";

pub const MAX_APPS: usize = 1024;
pub const MAX_ICON_PACKAGES: usize = 64;
pub const MAX_ICON_BYTES: usize = 128 * 1024;
pub const MAX_PACKAGE_LEN: usize = 255;
pub const MAX_APP_LABEL_LEN: usize = 256;
pub const MAX_VERSION_NAME_LEN: usize = 128;

const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

fn put_bool(out: &mut Vec<u8>, v: bool) {
    out.push(u8::from(v));
}

/// Android package-name grammar: at least two `.`-separated segments, each starting with an ASCII
/// letter and containing only ASCII letters, digits and `_`. Anything else is rejected, so a
/// validated name is always safe to pass as a single argument (e.g. `scrcpy --start-app=`).
pub fn is_valid_package(name: &str) -> bool {
    if name.is_empty() || name.len() > MAX_PACKAGE_LEN {
        return false;
    }
    let mut segments = 0;
    for seg in name.split('.') {
        segments += 1;
        let mut chars = seg.chars();
        match chars.next() {
            Some(c) if c.is_ascii_alphabetic() => {}
            _ => return false,
        }
        if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return false;
        }
    }
    segments >= 2
}

fn check_package(name: &str) -> Result<(), ProtocolError> {
    if is_valid_package(name) {
        Ok(())
    } else {
        Err(ProtocolError::Malformed("invalid package name"))
    }
}

fn check_quadrant(deg: u16) -> Result<u16, ProtocolError> {
    if deg % 90 == 0 && deg < 360 {
        Ok(deg)
    } else {
        Err(ProtocolError::Malformed("orientation must be 0, 90, 180 or 270"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    pub package: String,
    pub label: String,
    pub version_name: String,
    pub is_system: bool,
    pub last_update_ms: i64,
    /// Android's `ApplicationInfo.category` (0 is a game). `None` when the app names none, or the
    /// companion is older than this field.
    pub category: Option<u8>,
}

/// Tag of the categories behind the list: a `u16` count, then a byte per app, its category plus one.
const EXT_CATEGORIES: u8 = 1;

impl AppEntry {
    fn encode_into(&self, out: &mut Vec<u8>) -> Result<(), ProtocolError> {
        check_package(&self.package)?;
        put_string(out, &self.package, MAX_PACKAGE_LEN)?;
        put_string(out, &self.label, MAX_APP_LABEL_LEN)?;
        put_string(out, &self.version_name, MAX_VERSION_NAME_LEN)?;
        put_bool(out, self.is_system);
        out.extend_from_slice(&self.last_update_ms.to_le_bytes());
        Ok(())
    }

    fn decode_from(r: &mut Reader<'_>) -> Result<Self, ProtocolError> {
        let package = r.string(MAX_PACKAGE_LEN)?;
        check_package(&package)?;
        Ok(Self {
            package,
            label: r.string(MAX_APP_LABEL_LEN)?,
            version_name: r.string(MAX_VERSION_NAME_LEN)?,
            is_system: r.bool()?,
            last_update_ms: r.i64()?,
            category: None,
        })
    }
}

/// `apps.list` response body.
pub fn encode_app_list(apps: &[AppEntry]) -> Result<Vec<u8>, ProtocolError> {
    if apps.len() > MAX_APPS {
        return Err(ProtocolError::Malformed("too many apps"));
    }
    let mut out = Vec::with_capacity(2 + apps.len() * 64);
    out.extend_from_slice(&(apps.len() as u16).to_le_bytes());
    for a in apps {
        a.encode_into(&mut out)?;
    }
    Ok(out)
}

pub fn decode_app_list(buf: &[u8]) -> Result<Vec<AppEntry>, ProtocolError> {
    let mut r = Reader::new(buf);
    let n = usize::from(r.u16()?);
    if n > MAX_APPS {
        return Err(ProtocolError::Malformed("too many apps"));
    }
    let mut apps = Vec::with_capacity(n);
    for _ in 0..n {
        apps.push(AppEntry::decode_from(&mut r)?);
    }
    // Older companions end here; a newer one may append something unknown.
    if matches!(r.u8(), Ok(EXT_CATEGORIES)) && r.u16().is_ok_and(|c| usize::from(c) == n) {
        for a in &mut apps {
            a.category = r.u8().ok().and_then(|c| c.checked_sub(1));
        }
    }
    r.finish_lenient();
    Ok(apps)
}

#[derive(Clone, PartialEq, Eq)]
pub struct AppIcon {
    pub package: String,
    pub png_bytes: Vec<u8>,
}

impl std::fmt::Debug for AppIcon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppIcon").field("package", &self.package).field("len", &self.png_bytes.len()).finish()
    }
}

/// Size cap plus PNG signature check.
pub fn validate_icon_png(bytes: &[u8]) -> Result<(), ProtocolError> {
    if bytes.len() > MAX_ICON_BYTES {
        return Err(ProtocolError::Malformed("icon too large"));
    }
    if !bytes.starts_with(&PNG_MAGIC) {
        return Err(ProtocolError::Malformed("icon is not a PNG"));
    }
    Ok(())
}

impl AppIcon {
    fn encode_into(&self, out: &mut Vec<u8>) -> Result<(), ProtocolError> {
        check_package(&self.package)?;
        validate_icon_png(&self.png_bytes)?;
        put_string(out, &self.package, MAX_PACKAGE_LEN)?;
        put_bytes(out, &self.png_bytes, MAX_ICON_BYTES)
    }

    fn decode_from(r: &mut Reader<'_>) -> Result<Self, ProtocolError> {
        let package = r.string(MAX_PACKAGE_LEN)?;
        check_package(&package)?;
        let png_bytes = r.bytes(MAX_ICON_BYTES)?.to_vec();
        validate_icon_png(&png_bytes)?;
        Ok(Self { package, png_bytes })
    }
}

/// `apps.icons` request body. Every name is validated; at most 64.
pub fn encode_icons_request(packages: &[String]) -> Result<Vec<u8>, ProtocolError> {
    if packages.len() > MAX_ICON_PACKAGES {
        return Err(ProtocolError::Malformed("too many icon packages"));
    }
    let mut out = Vec::with_capacity(2 + packages.len() * 24);
    out.extend_from_slice(&(packages.len() as u16).to_le_bytes());
    for p in packages {
        check_package(p)?;
        put_string(&mut out, p, MAX_PACKAGE_LEN)?;
    }
    Ok(out)
}

pub fn decode_icons_request(buf: &[u8]) -> Result<Vec<String>, ProtocolError> {
    let mut r = Reader::new(buf);
    let n = usize::from(r.u16()?);
    if n > MAX_ICON_PACKAGES {
        return Err(ProtocolError::Malformed("too many icon packages"));
    }
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let p = r.string(MAX_PACKAGE_LEN)?;
        check_package(&p)?;
        out.push(p);
    }
    r.finish_lenient();
    Ok(out)
}

/// `apps.icons` response body.
pub fn encode_icons(icons: &[AppIcon]) -> Result<Vec<u8>, ProtocolError> {
    if icons.len() > MAX_ICON_PACKAGES {
        return Err(ProtocolError::Malformed("too many icons"));
    }
    let mut out = Vec::new();
    out.extend_from_slice(&(icons.len() as u16).to_le_bytes());
    for i in icons {
        i.encode_into(&mut out)?;
    }
    Ok(out)
}

pub fn decode_icons(buf: &[u8]) -> Result<Vec<AppIcon>, ProtocolError> {
    let mut r = Reader::new(buf);
    let n = usize::from(r.u16()?);
    if n > MAX_ICON_PACKAGES {
        return Err(ProtocolError::Malformed("too many icons"));
    }
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(AppIcon::decode_from(&mut r)?);
    }
    r.finish_lenient();
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CameraSensorInfo {
    pub back_orientation: u16,
    pub front_orientation: u16,
    pub has_back: bool,
    pub has_front: bool,
}

impl CameraSensorInfo {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::with_capacity(6);
        out.extend_from_slice(&check_quadrant(self.back_orientation)?.to_le_bytes());
        out.extend_from_slice(&check_quadrant(self.front_orientation)?.to_le_bytes());
        put_bool(&mut out, self.has_back);
        put_bool(&mut out, self.has_front);
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self {
            back_orientation: check_quadrant(r.u16()?)?,
            front_orientation: check_quadrant(r.u16()?)?,
            has_back: r.bool()?,
            has_front: r.bool()?,
        };
        r.finish_lenient();
        Ok(v)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrientationEvent {
    /// Physical device rotation, clockwise from natural (`OrientationEventListener`, snapped).
    pub physical_deg: u16,
    /// `Display.getRotation()` (`0..=3`); differs from `physical_deg` when Auto-Rotate is off.
    pub display_rotation: u8,
}

impl OrientationEvent {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        if self.display_rotation > 3 {
            return Err(ProtocolError::Malformed("display rotation out of range"));
        }
        let mut out = Vec::with_capacity(3);
        out.extend_from_slice(&check_quadrant(self.physical_deg)?.to_le_bytes());
        out.push(self.display_rotation);
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let physical_deg = check_quadrant(r.u16()?)?;
        let display_rotation = r.u8()?;
        if display_rotation > 3 {
            return Err(ProtocolError::Malformed("display rotation out of range"));
        }
        r.finish_lenient();
        Ok(Self { physical_deg, display_rotation })
    }

    pub fn to_push(&self) -> Result<Push, ProtocolError> {
        Ok(Push { topic: TOPIC_CAMERA_ORIENTATION.to_owned(), body: self.encode()? })
    }

    /// `Ok(None)` for other topics.
    pub fn from_push(p: &Push) -> Result<Option<Self>, ProtocolError> {
        if p.topic != TOPIC_CAMERA_ORIENTATION {
            return Ok(None);
        }
        Self::decode(&p.body).map(Some)
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TorchAction {
    Off = 0,
    On = 1,
    Query = 2,
}

impl TorchAction {
    pub fn encode(self) -> Vec<u8> {
        vec![self as u8]
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = match r.u8()? {
            0 => Self::Off,
            1 => Self::On,
            2 => Self::Query,
            _ => return Err(ProtocolError::Malformed("unknown torch action")),
        };
        r.finish_lenient();
        Ok(v)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TorchState {
    /// The back lens has a flash unit the phone can drive as a torch.
    pub available: bool,
    pub on: bool,
}

impl TorchState {
    pub fn encode(&self) -> Vec<u8> {
        vec![u8::from(self.available), u8::from(self.on)]
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self { available: r.bool()?, on: r.bool()? };
        r.finish_lenient();
        if v.on && !v.available {
            return Err(ProtocolError::Malformed("torch on without a flash unit"));
        }
        Ok(v)
    }
}

/// `camera.watch_orientation` response: an event when enabling, empty when disabling.
pub fn decode_watch_response(enabled: bool, buf: &[u8]) -> Result<Option<OrientationEvent>, ProtocolError> {
    if enabled {
        OrientationEvent::decode(buf).map(Some)
    } else if buf.is_empty() {
        Ok(None)
    } else {
        Err(ProtocolError::Malformed("trailing bytes"))
    }
}

/// Value for `scrcpy --capture-orientation=` that shows the camera picture upright.
///
/// Same rule Android documents for `JPEG_ORIENTATION`: the physical rotation (clockwise from
/// natural, snapped to a quadrant) is added to the sensor orientation for back lenses and
/// subtracted for front lenses, which mirror the device rotation. Inputs that are not multiples
/// of 90 are snapped to the nearest quadrant first.
pub fn compute_capture_orientation(is_front: bool, sensor_deg: u16, physical_deg: u16) -> String {
    let snap = |d: u16| ((u32::from(d) % 360 + 45) / 90 % 4) * 90;
    let sensor = snap(sensor_deg);
    let physical = snap(physical_deg);
    let deg = if is_front { (sensor + 360 - physical) % 360 } else { (sensor + physical) % 360 };
    deg.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    pub(crate) fn sample_apps() -> Vec<AppEntry> {
        vec![
            AppEntry {
                package: "com.android.calculator2".into(),
                label: "Calculator".into(),
                version_name: "14.0".into(),
                is_system: true,
                last_update_ms: 1_230_768_000_000,
                category: None,
            },
            AppEntry {
                package: "com.meteo.app".into(),
                label: "Météo".into(),
                version_name: "2.3.1-beta".into(),
                is_system: false,
                last_update_ms: 1_700_000_000_123,
                category: None,
            },
        ]
    }

    /// Shared with Android `AppsCameraCodecTest`.
    #[test]
    fn app_catalog_golden_bytes() {
        let bytes = encode_app_list(&sample_apps()).unwrap();
        let golden = include_str!("../testdata/app_catalog.hex").trim();
        assert_eq!(hex(&bytes), golden);
        assert_eq!(decode_app_list(&bytes).unwrap(), sample_apps());
    }

    #[test]
    fn app_list_limits_and_strictness() {
        let bytes = encode_app_list(&sample_apps()).unwrap();
        assert!(decode_app_list(&bytes[..bytes.len() - 1]).is_err());
        let mut long = bytes.clone();
        long.push(0xAA);
        assert_eq!(decode_app_list(&long).unwrap(), sample_apps(), "R-16: tail ignored");
        assert!(decode_app_list(&((MAX_APPS + 1) as u16).to_le_bytes()).is_err());
        let many = vec![sample_apps()[0].clone(); MAX_APPS + 1];
        assert!(encode_app_list(&many).is_err());
        assert_eq!(decode_app_list(&encode_app_list(&many[..MAX_APPS]).unwrap()).unwrap().len(), MAX_APPS);
        let mut bad = sample_apps();
        bad[0].package = "com.evil;rm -rf".into();
        assert!(encode_app_list(&bad).is_err());
        assert_eq!(decode_app_list(&[0, 0]).unwrap(), vec![]);
    }

    /// The bytes Android's `AppsCameraCodec.encodeAppList` appends.
    #[test]
    fn app_categories_behind_the_list() {
        let list = encode_app_list(&sample_apps()).unwrap();
        let with = |tail: &[u8]| {
            let apps = decode_app_list(&[&list[..], tail].concat()).unwrap();
            apps.iter().map(|a| a.category).collect::<Vec<_>>()
        };
        assert_eq!(with(&[1, 2, 0, 1, 0]), [Some(0), None], "a game and one without");
        assert_eq!(with(&[1, 2, 0, 8, 255]), [Some(7), Some(254)]);
        assert_eq!(with(&[1, 3, 0, 1, 1, 1]), [None, None], "not this list's");
        assert_eq!(with(&[2, 2, 0, 1, 1]), [None, None], "unknown extension");
        assert_eq!(with(&[1, 2, 0, 1]), [Some(0), None], "cut off");
    }

    #[test]
    fn package_grammar() {
        for ok in ["com.a", "com.spotify.music", "a.b_c.D9", "org.mozilla.firefox_beta"] {
            assert!(is_valid_package(ok), "{ok}");
        }
        for bad in ["", "com", "com.", ".com", "com..a", "com.9a", "com.a-b", "com.a b", "com.a;b", "com.é", "_a.b"] {
            assert!(!is_valid_package(bad), "{bad}");
        }
        assert!(!is_valid_package(&format!("a.{}", "b".repeat(254))));
    }

    #[test]
    fn icons_roundtrip_and_validation() {
        let mut png = PNG_MAGIC.to_vec();
        png.extend_from_slice(&[0, 0, 0, 13]);
        let icons = vec![AppIcon { package: "com.a.b".into(), png_bytes: png.clone() }];
        assert_eq!(decode_icons(&encode_icons(&icons).unwrap()).unwrap(), icons);
        assert!(validate_icon_png(b"GIF89a").is_err());
        let mut big = png.clone();
        big.resize(MAX_ICON_BYTES, 0);
        assert!(validate_icon_png(&big).is_ok());
        big.push(0);
        assert!(validate_icon_png(&big).is_err());
        let jpeg = vec![AppIcon { package: "com.a.b".into(), png_bytes: vec![0xFF, 0xD8, 0xFF] }];
        assert!(encode_icons(&jpeg).is_err());
        // Corrupt the magic on the wire.
        let mut wire = encode_icons(&icons).unwrap();
        let at = 2 + 2 + "com.a.b".len() + 4;
        wire[at] = 0;
        assert!(decode_icons(&wire).is_err());
        assert!(!format!("{:?}", icons[0]).contains("137"));
    }

    #[test]
    fn icons_request_cap_and_validation() {
        let pkgs: Vec<String> = (0..MAX_ICON_PACKAGES).map(|i| format!("com.app.n{i}")).collect();
        assert_eq!(decode_icons_request(&encode_icons_request(&pkgs).unwrap()).unwrap(), pkgs);
        let mut over = pkgs.clone();
        over.push("com.app.extra".into());
        assert!(encode_icons_request(&over).is_err());
        assert!(encode_icons_request(&["bad name".to_string()]).is_err());
        let mut raw = vec![1, 0];
        put_string(&mut raw, "$(reboot).x", MAX_PACKAGE_LEN).unwrap();
        assert!(decode_icons_request(&raw).is_err());
        assert_eq!(encode_icons_request(&["com.a.b".into()]).unwrap(), [1, 0, 7, 0, b'c', b'o', b'm', b'.', b'a', b'.', b'b']);
    }

    #[test]
    fn sensors_and_orientation_codecs() {
        let s = CameraSensorInfo { back_orientation: 90, front_orientation: 270, has_back: true, has_front: true };
        assert_eq!(s.encode().unwrap(), [90, 0, 0x0E, 0x01, 1, 1]);
        assert_eq!(CameraSensorInfo::decode(&s.encode().unwrap()).unwrap(), s);
        assert!(CameraSensorInfo::decode(&[45, 0, 0, 0, 1, 1]).is_err());
        assert!(CameraSensorInfo::decode(&[90, 0, 0x0E, 0x01, 2, 1]).is_err());
        let o = OrientationEvent { physical_deg: 180, display_rotation: 2 };
        assert_eq!(o.encode().unwrap(), [180, 0, 2]);
        // Shared with the Android `AppsCameraCodecTest`.
        assert_eq!(TorchAction::On.encode(), [1]);
        assert_eq!(TorchAction::decode(&[2]).unwrap(), TorchAction::Query);
        assert!(TorchAction::decode(&[3]).is_err());
        assert_eq!(TorchAction::decode(&[0, 0xAA]).unwrap(), TorchAction::decode(&[0]).unwrap());
        let t = TorchState { available: true, on: true };
        assert_eq!(t.encode(), [1, 1]);
        assert_eq!(TorchState::decode(&[1, 0]).unwrap(), TorchState { available: true, on: false });
        assert!(TorchState::decode(&[0, 1]).is_err(), "on without a flash unit");
        assert!(TorchState::decode(&[1]).is_err());
        assert_eq!(OrientationEvent::decode(&[180, 0, 2]).unwrap(), o);
        assert!(OrientationEvent::decode(&[0x68, 0x01, 0]).is_err(), "360 rejected");
        assert!(OrientationEvent::decode(&[0, 0, 4]).is_err());
        assert!(OrientationEvent { physical_deg: 10, display_rotation: 0 }.encode().is_err());
        let p = o.to_push().unwrap();
        assert_eq!(p.topic, TOPIC_CAMERA_ORIENTATION);
        assert_eq!(OrientationEvent::from_push(&p).unwrap(), Some(o));
        assert_eq!(OrientationEvent::from_push(&Push { topic: "telemetry.ring".into(), body: vec![1] }).unwrap(), None);
        assert_eq!(decode_watch_response(true, &[90, 0, 3]).unwrap(), Some(OrientationEvent { physical_deg: 90, display_rotation: 3 }));
        assert_eq!(decode_watch_response(false, &[]).unwrap(), None);
        assert!(decode_watch_response(false, &[0]).is_err());
        assert!(decode_watch_response(true, &[]).is_err());
    }

    #[test]
    fn capture_orientation_back_sensor_90_all_quadrants() {
        let expect = [(0, "90"), (90, "180"), (180, "270"), (270, "0")];
        for (phys, want) in expect {
            assert_eq!(compute_capture_orientation(false, 90, phys), want, "back phys={phys}");
        }
    }

    #[test]
    fn capture_orientation_front_sensor_270_all_quadrants() {
        let expect = [(0, "270"), (90, "180"), (180, "90"), (270, "0")];
        for (phys, want) in expect {
            assert_eq!(compute_capture_orientation(true, 270, phys), want, "front phys={phys}");
        }
    }

    #[test]
    fn capture_orientation_other_sensors_and_snapping() {
        // Some tablets / foldables mount the back sensor at 270 and the front at 90.
        assert_eq!(compute_capture_orientation(false, 270, 0), "270");
        assert_eq!(compute_capture_orientation(false, 270, 90), "0");
        assert_eq!(compute_capture_orientation(true, 90, 90), "0");
        assert_eq!(compute_capture_orientation(false, 0, 180), "180");
        // Off-quadrant inputs snap to the nearest quadrant.
        assert_eq!(compute_capture_orientation(false, 90, 80), "180");
        assert_eq!(compute_capture_orientation(false, 90, 359), "90");
        assert_eq!(compute_capture_orientation(true, 270, 400), "270");
        for front in [false, true] {
            for sensor in [0, 90, 180, 270] {
                for phys in [0, 90, 180, 270] {
                    let v = compute_capture_orientation(front, sensor, phys);
                    assert!(["0", "90", "180", "270"].contains(&v.as_str()));
                }
            }
        }
    }
}
