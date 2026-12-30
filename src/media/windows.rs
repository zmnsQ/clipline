//! Read-only Windows system media sessions. All WinRT work, including artwork
//! reads, stays on the optional media worker.
use super::Track;
use std::{
    marker::PhantomData,
    rc::Rc,
    thread,
    time::{Duration, Instant},
};
use windows::{
    ApplicationModel::AppInfo,
    Foundation::Size,
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    },
    Storage::Streams::{
        Buffer, DataReader, IRandomAccessStreamWithContentType, InputStreamOptions,
    },
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::{HSTRING, Result},
};

// A disappearing player must not block the worker forever. WinRT's async
// result types expose the same methods but no common trait in windows 0.61.
// Most calls are already complete. Back off on slow requests and cancel.
macro_rules! wait {
    ($op:expr $(,)?) => {{
        let op = $op;
        let started = Instant::now();
        let mut delay = 2;
        while op.Status().ok()?.0 == 0 {
            // AsyncStatus::Started
            if started.elapsed() >= Duration::from_millis(900) {
                let _ = op.Cancel();
                return None;
            }
            thread::sleep(Duration::from_millis(delay));
            delay = (delay * 2).min(64);
        }
        op.GetResults().ok()
    }};
}

#[derive(Default)]
pub(super) struct Monitor {
    // Field order ensures COM interfaces drop before the apartment.
    manager: Option<Manager>,
    apartment: Option<Apartment>,
}

struct Apartment(PhantomData<Rc<()>>);

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: The guard is !Send and created only on successful initialization.
        unsafe { RoUninitialize() };
    }
}

impl Monitor {
    pub(super) fn current(&mut self, previous: Option<&str>) -> Option<Track> {
        if self.apartment.is_none() {
            // SAFETY: This dedicated worker never hosts UI or enters an STA.
            unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.ok()?;
            self.apartment = Some(Apartment(PhantomData));
        }
        if self.manager.is_none() {
            self.manager = wait!(Manager::RequestAsync().ok()?);
        }
        let manager = self.manager.as_ref()?;
        // Windows can leave a paused browser tab in the foreground session
        // even when a different app is playing.
        if let Ok(session) = manager.GetCurrentSession()
            && playing(&session)
        {
            return read_track(&session, previous);
        }
        let Ok(sessions) = manager.GetSessions() else {
            self.manager = None;
            return None;
        };
        let session = (0..sessions.Size().ok()?)
            .filter_map(|i| sessions.GetAt(i).ok())
            .find(playing)?;
        read_track(&session, previous)
    }
}

fn playing(session: &Session) -> bool {
    session
        .GetPlaybackInfo()
        .and_then(|info| info.PlaybackStatus())
        .ok()
        == Some(Status::Playing)
}

fn text(raw: Result<HSTRING>) -> String {
    let s = raw.unwrap_or_default();
    String::from_utf16_lossy(&s[..s.len().min(512)])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn read_track(session: &Session, previous: Option<&str>) -> Option<Track> {
    let data = wait!(session.TryGetMediaPropertiesAsync().ok()?)?;
    let id = session.SourceAppUserModelId().unwrap_or_default();
    let title = text(data.Title());
    let artist = text(data.Artist());
    // Browsers can publish a title before they supply the artwork. Notice
    // that transition without opening the stream again for each poll.
    let cover = data.Thumbnail().ok();
    let key = format!(
        "{id}\0{title}\0{artist}\0{}\0{}",
        text(data.AlbumTitle()),
        cover.is_some()
    );
    let changed = previous != Some(&key);
    let app = changed
        .then(|| AppInfo::GetFromAppUserModelId(&id).ok()?.DisplayInfo().ok())
        .flatten();
    let source = app
        .as_ref()
        .map(|a| text(a.DisplayName()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            let id = id.to_string_lossy();
            let name = id.rsplit(['/', '\\']).next().unwrap_or_default();
            name.strip_suffix(".exe").unwrap_or(name).to_owned()
        });
    if title.is_empty() && source.is_empty() {
        return None;
    }
    let image = if changed {
        cover
            .and_then(|art| bytes(wait!(art.OpenReadAsync().ok()?)?))
            .or_else(|| {
                let logo = app?
                    .GetLogo(Size {
                        Width: 96.,
                        Height: 96.,
                    })
                    .ok()?;
                bytes(wait!(logo.OpenReadAsync().ok()?)?)
            })
    } else {
        None
    };
    Some(Track {
        key,
        title: if title.is_empty() {
            source.clone()
        } else {
            title
        },
        artist,
        source,
        image,
    })
}

fn bytes(stream: IRandomAccessStreamWithContentType) -> Option<Vec<u8>> {
    let count = u32::try_from(stream.Size().ok()?).ok()?;
    if !(1..=4 * 1024 * 1024).contains(&count) {
        return None;
    }
    let buffer = Buffer::Create(count).ok()?;
    let filled = wait!(
        stream
            .ReadAsync(&buffer, count, InputStreamOptions::None)
            .ok()?,
    )?;
    if filled.Length().ok()? != count {
        return None;
    }
    let reader = DataReader::FromBuffer(&filled).ok()?;
    let mut bytes = vec![0; count as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    (bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(b"\xff\xd8\xff")).then_some(bytes)
}
