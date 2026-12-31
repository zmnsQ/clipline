//! Read-only playback metadata, owned by the optional media worker. No
//! Apple Events, player launches, microphone input or artwork URL requests.
mod core_audio;
mod player;

use super::Track;
use block2::{DynBlock, RcBlock};
use objc2::{
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject,
};
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSRunningApplication};
use objc2_foundation::{
    NSData, NSDictionary, NSDistributedNotificationCenter, NSNotification, NSNumber,
    NSObjectProtocol, NSOperationQueue, NSString, ns_string,
};
use std::{
    ffi::{c_char, c_void},
    ptr::NonNull,
    sync::{Arc, Mutex, OnceLock, mpsc},
    time::Duration,
};

const LIMIT: usize = 8 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_millis(300);

fn field(info: &NSDictionary, key: &NSString) -> Option<String> {
    let value = info.objectForKey(key)?;
    let text = value.downcast_ref::<NSString>()?;
    (1..=4096)
        .contains(&text.length())
        .then(|| text.to_string())
}

fn artwork(data: &NSData) -> Option<Vec<u8>> {
    if !(1..=LIMIT).contains(&data.len()) {
        return None;
    }
    // SAFETY: immutable data lives through this synchronous copy.
    let bytes = unsafe { data.as_bytes_unchecked() };
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(b"\xff\xd8\xff") {
        return Some(bytes.to_vec());
    }
    // NSRunningApplication icons are supplied as multi-resolution TIFFs.
    let bitmap = NSBitmapImageRep::imageRepWithData(data)?;
    if !(1..=4096).contains(&bitmap.pixelsWide()) || !(1..=4096).contains(&bitmap.pixelsHigh()) {
        return None;
    }
    // SAFETY: the property dictionary is empty.
    let png = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }?;
    (png.len() <= LIMIT).then(|| png.to_vec())
}

fn with_app(mut track: Track, app: &NSRunningApplication, previous: Option<&str>) -> Option<Track> {
    if app.isTerminated() {
        return None;
    }
    if let Some(name) = app
        .localizedName()
        .or_else(|| app.bundleIdentifier())
        .map(|name| name.to_string())
        .filter(|name| !name.trim().is_empty())
    {
        track.source = name;
    }
    if previous != Some(&track.key) && track.image.is_none() {
        track.image = app
            .icon()
            .and_then(|icon| icon.TIFFRepresentation())
            .and_then(|d| artwork(&d));
    }
    Some(track)
}

type Token = Retained<ProtocolObject<dyn NSObjectProtocol>>;

#[derive(Clone)]
struct Broadcast {
    bundle: &'static str,
    app: Retained<NSRunningApplication>,
    title: String,
    artist: String,
}

pub(super) struct Monitor {
    observers: Vec<Token>,
    latest: Arc<Mutex<Option<Broadcast>>>,
}

impl Default for Monitor {
    fn default() -> Self {
        autoreleasepool(|_| {
            // Recent macOS releases can withhold system Now Playing data.
            // Listen for explicit player notifications independently of
            // output activity, so richer metadata always takes precedence.
            let center = NSDistributedNotificationCenter::defaultCenter();
            let latest = Arc::new(Mutex::new(None::<Broadcast>));
            let mut observers = Vec::new();
            for (name, bundle) in [
                ("com.apple.Music.playerInfo", "com.apple.Music"),
                ("com.apple.iTunes.playerInfo", "com.apple.Music"),
                (
                    "com.spotify.client.PlaybackStateChanged",
                    "com.spotify.client",
                ),
            ] {
                let state = latest.clone();
                let block = RcBlock::new(move |note: NonNull<NSNotification>| {
                    // SAFETY: the notification center owns the notification throughout this call.
                    let Some(info) = (unsafe { note.as_ref() }).userInfo() else {
                        return;
                    };
                    let Some(status) = field(&info, ns_string!("Player State")) else {
                        return;
                    };
                    if status != "Playing" {
                        if let Ok(mut last) = state.lock()
                            && last.as_ref().is_some_and(|v| v.bundle == bundle)
                        {
                            *last = None;
                        }
                        return;
                    }
                    let Some(title) = field(&info, ns_string!("Name")) else {
                        return;
                    };
                    let Some(app) = NSRunningApplication::runningApplicationsWithBundleIdentifier(
                        &NSString::from_str(bundle),
                    )
                    .firstObject() else {
                        return;
                    };
                    let artist = field(&info, ns_string!("Artist")).unwrap_or_default();
                    if let Ok(mut last) = state.lock() {
                        *last = Some(Broadcast {
                            bundle,
                            app,
                            title,
                            artist,
                        });
                    }
                });
                // SAFETY: no object filter, main queue, and a thread-safe
                // captured cache. Drop unregisters every token.
                observers.push(unsafe {
                    center.addObserverForName_object_queue_usingBlock(
                        Some(&NSString::from_str(name)),
                        None,
                        Some(&NSOperationQueue::mainQueue()),
                        &block,
                    )
                });
            }
            Self { observers, latest }
        })
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        autoreleasepool(|_| {
            let center = NSDistributedNotificationCenter::defaultCenter();
            for token in self.observers.drain(..) {
                // SAFETY: this is the exact token returned by this center.
                unsafe { center.removeObserver((*token).as_ref()) };
            }
        });
    }
}

impl Monitor {
    pub(super) fn current(&mut self, previous: Option<&str>) -> Option<Track> {
        autoreleasepool(|_| {
            if let Some(track) = remote().and_then(|api| api.current(previous)) {
                return Some(track);
            }
            self.broadcast(previous)
                .or_else(|| player::current(previous))
        })
    }

    fn broadcast(&self, previous: Option<&str>) -> Option<Track> {
        let last = self.latest.lock().ok()?.clone()?;
        let key = format!("{}\0{}\0{}", last.bundle, last.title, last.artist);
        let track = Track {
            key,
            title: last.title,
            artist: last.artist,
            source: String::new(),
            image: None,
        };
        with_app(track, &last.app, previous)
    }
}

// MediaRemote is optional and has no stable SDK contract. Resolve only
// metadata readers at runtime. Missing symbols and refused/late replies
// leave player notifications and Core Audio output detection active.
type Queue = *mut c_void;
type Query<T> = unsafe extern "C" fn(Queue, &DynBlock<dyn Fn(T)>);
struct Remote {
    playing: Query<u8>,
    pid: Query<i32>,
    info: Query<*mut NSDictionary>,
}

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dispatch_get_global_queue(priority: isize, flags: usize) -> Queue;
}

fn remote() -> Option<&'static Remote> {
    static API: OnceLock<Option<Remote>> = OnceLock::new();
    API.get_or_init(|| {
        // SAFETY: absolute system path, RTLD_LAZY | RTLD_LOCAL. Keep the
        // framework loaded for the lifetime of any outstanding callbacks.
        unsafe {
            let path = c"/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote";
            let handle = NonNull::new(dlopen(path.as_ptr(), 1 | 4))?;
            let playing = NonNull::new(dlsym(
                handle.as_ptr(),
                c"MRMediaRemoteGetNowPlayingApplicationIsPlaying".as_ptr(),
            ))?;
            let pid = NonNull::new(dlsym(
                handle.as_ptr(),
                c"MRMediaRemoteGetNowPlayingApplicationPID".as_ptr(),
            ))?;
            let info = NonNull::new(dlsym(
                handle.as_ptr(),
                c"MRMediaRemoteGetNowPlayingInfo".as_ptr(),
            ))?;
            Some(Remote {
                playing: std::mem::transmute::<*mut c_void, Query<u8>>(playing.as_ptr()),
                pid: std::mem::transmute::<*mut c_void, Query<i32>>(pid.as_ptr()),
                info: std::mem::transmute::<*mut c_void, Query<*mut NSDictionary>>(info.as_ptr()),
            })
        }
    })
    .as_ref()
}

impl Remote {
    fn current(&self, previous: Option<&str>) -> Option<Track> {
        let (tx, rx) = mpsc::channel();
        let playing = RcBlock::new(move |flag: u8| {
            let _ = tx.send(flag != 0);
        });
        // SAFETY: a system-owned global queue. Every asynchronous block
        // owns its sender and captures no borrowed data or UI objects.
        let queue = unsafe { dispatch_get_global_queue(0, 0) };
        unsafe { (self.playing)(queue, &playing) };
        if !rx.recv_timeout(TIMEOUT).ok()? {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        let pid = RcBlock::new(move |id: i32| {
            let _ = tx.send(id);
        });
        unsafe { (self.pid)(queue, &pid) };
        // Browser content processes may publish a valid cover and title
        // without having a corresponding NSRunningApplication.
        let pid = rx.recv_timeout(TIMEOUT).unwrap_or(0);
        let (tx, rx) = mpsc::channel();
        let key = previous.map(str::to_owned);
        let info = RcBlock::new(move |dict: *mut NSDictionary| {
            // SAFETY: the callback supplies a nullable, toll-free bridged
            // CFDictionary, valid only for the duration of this callback.
            let track = autoreleasepool(|_| {
                unsafe { dict.as_ref() }.map(|d| metadata(d, pid, key.as_deref()))
            });
            let _ = tx.send(track);
        });
        unsafe { (self.info)(queue, &info) };
        let track = match rx.recv_timeout(TIMEOUT) {
            // The player has explicitly reported a zero playback rate.
            Ok(Some(None)) => return None,
            Ok(Some(Some(track))) if !track.title.is_empty() => track,
            _ if pid > 0 => return player::reported(pid, previous),
            _ => return None,
        };
        if pid > 0
            && let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        {
            return with_app(track, &app, previous);
        }
        Some(track)
    }
}

fn metadata(d: &NSDictionary, pid: i32, previous: Option<&str>) -> Option<Track> {
    if let Some(rate) = d.objectForKey(ns_string!("kMRMediaRemoteNowPlayingInfoPlaybackRate"))
        && rate.downcast_ref::<NSNumber>()?.doubleValue() <= 0.
    {
        return None;
    }
    let title = field(d, ns_string!("kMRMediaRemoteNowPlayingInfoTitle"))
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_default();
    let artist = field(d, ns_string!("kMRMediaRemoteNowPlayingInfoArtist")).unwrap_or_default();
    let album = field(d, ns_string!("kMRMediaRemoteNowPlayingInfoAlbum")).unwrap_or_default();
    let value = d.objectForKey(ns_string!("kMRMediaRemoteNowPlayingInfoArtworkData"));
    let cover = value.as_ref().and_then(|v| v.downcast_ref::<NSData>());
    // Cover art may arrive a few seconds after the title.
    let key = format!(
        "{pid}\0{title}\0{artist}\0{album}\0{}",
        cover.map_or(0, NSData::len)
    );
    let image = if previous == Some(&key) {
        None
    } else {
        cover.and_then(artwork)
    };
    Some(Track {
        key,
        title,
        artist,
        source: String::new(),
        image,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::runtime::AnyObject;

    #[test]
    fn paused_tracks_stay_hidden_and_unchanged_covers_are_not_copied() {
        autoreleasepool(|_| {
            let title = ns_string!("Track");
            let art = NSData::with_bytes(b"\x89PNG\r\n\x1a\n");
            for rate in [0., 1.] {
                let speed = NSNumber::numberWithDouble(rate);
                let dict = NSDictionary::<NSString, AnyObject>::from_slices(
                    &[
                        ns_string!("kMRMediaRemoteNowPlayingInfoTitle"),
                        ns_string!("kMRMediaRemoteNowPlayingInfoPlaybackRate"),
                        ns_string!("kMRMediaRemoteNowPlayingInfoArtworkData"),
                    ],
                    &[title, &speed, &art],
                );
                // SAFETY: erase only the immutable NSString key type.
                let info = unsafe { dict.cast_unchecked() };
                let track = metadata(info, 42, None);
                if rate == 0. {
                    assert!(track.is_none());
                } else {
                    let track = track.unwrap();
                    assert_eq!(track.title, "Track");
                    assert_eq!(track.image, Some(art.to_vec()));
                    let same = metadata(info, 42, Some(&track.key)).unwrap();
                    assert_eq!(same.key, track.key);
                    assert!(same.image.is_none());
                }
            }
        });
    }
}
