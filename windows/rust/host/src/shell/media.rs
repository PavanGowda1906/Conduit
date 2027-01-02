//! The parts of Windows that are only there as WinRT: media controls, "Do not disturb", toasts. All best effort.

use super::{GenericToast, MediaKey, NowPlaying, Signal, APP_ID};
use crate::proc::wide;
use std::sync::Arc;
use windows::core::{factory, Result, HSTRING};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls, SystemMediaTransportControlsButton as Button,
    SystemMediaTransportControlsTimelineProperties,
};
use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager, ToastNotificationMode};
use windows_sys::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};

pub type Notify = Arc<dyn Fn(Signal) + Send + Sync>;

fn span(ms: i64) -> TimeSpan {
    TimeSpan { duration: ms.saturating_mul(10_000) }
}

pub struct Controls {
    smtc: SystemMediaTransportControls,
    artwork: Option<Vec<u8>>,
}

impl Controls {
    pub fn new(hwnd: isize, notify: &Notify) -> Result<Self> {
        let interop = factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
        // SAFETY: a live top-level window of this thread.
        let smtc: SystemMediaTransportControls = unsafe { interop.GetForWindow(HWND(hwnd as *mut _))? };
        let n = Arc::clone(notify);
        smtc.ButtonPressed(&TypedEventHandler::new(move |_, args: windows::core::Ref<windows::Media::SystemMediaTransportControlsButtonPressedEventArgs>| {
            let key = match args.ok()?.Button()? {
                Button::Play => MediaKey::Play,
                Button::Pause => MediaKey::Pause,
                Button::Next => MediaKey::Next,
                Button::Previous => MediaKey::Previous,
                _ => return Ok(()),
            };
            n(Signal::Media(key));
            Ok(())
        }))?;
        let n = Arc::clone(notify);
        smtc.PlaybackPositionChangeRequested(&TypedEventHandler::new(move |_, args: windows::core::Ref<windows::Media::PlaybackPositionChangeRequestedEventArgs>| {
            n(Signal::Media(MediaKey::Seek(args.ok()?.RequestedPlaybackPosition()?.duration / 10_000)));
            Ok(())
        }))?;
        Ok(Self { smtc, artwork: None })
    }

    pub fn show(&mut self, p: &NowPlaying) -> Result<()> {
        let s = &self.smtc;
        s.SetIsEnabled(true)?;
        s.SetIsPlayEnabled(true)?;
        s.SetIsPauseEnabled(true)?;
        s.SetIsNextEnabled(p.can_next)?;
        s.SetIsPreviousEnabled(p.can_previous)?;
        let d = s.DisplayUpdater()?;
        d.SetType(MediaPlaybackType::Music)?;
        let m = d.MusicProperties()?;
        m.SetTitle(&HSTRING::from(&p.title))?;
        m.SetArtist(&HSTRING::from(&p.artist))?;
        m.SetAlbumTitle(&HSTRING::from(&p.album))?;
        if p.artwork != self.artwork {
            match &p.artwork {
                Some(bytes) => {
                    let stream = InMemoryRandomAccessStream::new()?;
                    let w = DataWriter::CreateDataWriter(&stream)?;
                    w.WriteBytes(bytes)?;
                    w.StoreAsync()?.join()?;
                    w.DetachStream()?;
                    stream.Seek(0)?;
                    d.SetThumbnail(&RandomAccessStreamReference::CreateFromStream(&stream)?)?;
                }
                None => d.SetThumbnail(None)?,
            }
            self.artwork.clone_from(&p.artwork);
        }
        d.Update()?;
        let t = SystemMediaTransportControlsTimelineProperties::new()?;
        if let (Some(at), Some(end)) = (p.position_ms, p.duration_ms) {
            t.SetEndTime(span(end))?;
            t.SetPosition(span(at.clamp(0, end)))?;
            if p.can_seek {
                t.SetMaxSeekTime(span(end))?;
            }
        }
        s.UpdateTimelineProperties(&t)?;
        s.SetPlaybackStatus(if p.playing { MediaPlaybackStatus::Playing } else { MediaPlaybackStatus::Paused })
    }

    /// Title and picture go too, not only the buttons.
    pub fn clear(&mut self) -> Result<()> {
        self.artwork = None;
        self.smtc.SetPlaybackStatus(MediaPlaybackStatus::Closed)?;
        let d = self.smtc.DisplayUpdater()?;
        d.ClearAll()?;
        d.Update()?;
        self.smtc.SetIsEnabled(false)
    }
}

impl Drop for Controls {
    fn drop(&mut self) {
        let _ = self.clear();
    }
}

/// Windows 11's "Do not disturb". `false` where Windows cannot tell.
pub fn do_not_disturb() -> bool {
    ToastNotificationManager::GetDefault().and_then(|m| m.NotificationMode()).is_ok_and(|m| m != ToastNotificationMode::Unrestricted)
}

/// Shows one of the fixed toasts; clicking it opens the alerts.
pub fn toast(kind: GenericToast, notify: &Notify) -> Result<()> {
    // Windows shows toasts of a program without an installer only when its id has a name.
    let (key, name, value) = (wide(&format!(r"Software\Classes\AppUserModelId\{APP_ID}")), wide("DisplayName"), wide("Conduit"));
    // SAFETY: all three end in 0; the size is in bytes.
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, value.as_ptr().cast(), (value.len() * 2) as u32) };
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(kind.xml()))?;
    let t = ToastNotification::CreateToastNotification(&doc)?;
    // A newer one replaces the older one of its kind.
    t.SetTag(&HSTRING::from(kind.tag()))?;
    let n = Arc::clone(notify);
    t.Activated(&TypedEventHandler::new(move |_, _| {
        n(Signal::Link(if kind == GenericToast::TransferDone { "conduit://open/files" } else { "conduit://open/alerts" }.into()));
        Ok(())
    }))?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?.Show(&t)
}

/// Nothing of ours stays in the Action Center.
pub fn clear_toasts() {
    let _ = ToastNotificationManager::History().and_then(|h| h.ClearWithId(&HSTRING::from(APP_ID)));
}
