//! A build without GStreamer (`--no-default-features`): calls keep to the phone.

use super::rules::Device;
use std::path::{Path, PathBuf};

pub const IS_BUILT: bool = false;
pub const EXTENSION: &str = "ogg";
const WHY: &str = super::rules::NOT_BUILT;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Devices {
    pub microphone: Option<String>,
    pub speaker: Option<String>,
}

pub struct Voice;

#[derive(Clone)]
pub struct VoiceInput;

impl VoiceInput {
    pub fn play(&self, _samples: &[i16]) {}
}

impl Voice {
    pub fn open(_: &Devices, _: impl Fn(&[i16]) + Send + Sync + 'static, _: impl Fn() + Send + Sync + 'static) -> Result<Voice, String> {
        Err(WHY.into())
    }

    pub fn input(&self) -> VoiceInput {
        VoiceInput
    }
}

pub fn removes_echo() -> bool {
    false
}

pub struct Recorder;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Take {
    pub path: PathBuf,
    pub is_good: bool,
}

impl Recorder {
    pub fn open(_: &Path) -> Result<Recorder, String> {
        Err(WHY.into())
    }

    pub fn add(&self, _samples: &[i16]) {}

    pub fn is_silent(&self) -> bool {
        true
    }

    pub fn finish(&self) -> Take {
        Take { path: PathBuf::new(), is_good: false }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listed {
    pub all: Vec<Device>,
    pub usual: Option<Device>,
}

pub struct DeviceList;

impl DeviceList {
    pub fn open(_: impl Fn() + Send + Sync + 'static) -> Option<DeviceList> {
        None
    }

    pub fn read(&self) -> (Listed, Listed) {
        Default::default()
    }
}
