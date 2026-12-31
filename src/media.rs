//! Opt-in, local "now playing" data. No audio capture or playback history.
//! Native player queries and cover decoding stay off the UI thread.
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(test, target_os = "macos"))]
mod output;
mod view;
#[cfg(windows)]
mod windows;

use egui::{ColorImage, Context, TextureHandle, TextureOptions, ViewportId};
use serde::{Deserialize, Serialize};
use std::{io::Cursor, sync::mpsc, time::Duration};

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Style {
    #[default]
    Bars,
    Wave,
    Dots,
}

#[derive(Debug)]
struct Track {
    key: String,
    title: String,
    artist: String,
    source: String,
    image: Option<Vec<u8>>,
}

struct Card<T> {
    title: String,
    detail: String,
    cover: Option<T>,
}

fn thumbnail(bytes: &[u8]) -> Option<ColorImage> {
    if bytes.len() > 8 * 1024 * 1024 {
        return None;
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(48 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let side = img.width().min(img.height());
    if side == 0 {
        return None;
    }
    let square = img.crop_imm(
        (img.width() - side) / 2,
        (img.height() - side) / 2,
        side,
        side,
    );
    let rgba = square.thumbnail(96, 96).into_rgba8();
    Some(ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        &rgba,
    ))
}

fn clean(text: &str) -> String {
    text.split_whitespace()
        .take(80)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(240)
        .collect()
}

impl Track {
    fn prepare(self) -> Card<ColorImage> {
        let title = clean(&self.title);
        let artist = clean(&self.artist);
        let source = clean(&self.source);
        let (title, detail) = if title.is_empty() {
            (source, "正在播放".into())
        } else if artist.is_empty() || artist == title {
            (title, source)
        } else {
            (title, artist)
        };
        Card {
            title,
            detail,
            cover: self.image.as_deref().and_then(thumbnail),
        }
    }
}

struct Worker {
    events: mpsc::Receiver<Option<Card<ColorImage>>>,
    // Dropping the sender wakes a sleeping worker without blocking the UI.
    _stop: mpsc::Sender<()>,
}
impl Worker {
    fn start(ctx: Context) -> Option<Self> {
        let (out, events) = mpsc::sync_channel(1);
        let (stop, recv) = mpsc::channel();
        std::thread::Builder::new()
            .name("clipline-media".into())
            .spawn(move || {
                let mut key: Option<String> = None;
                #[cfg(windows)]
                let mut monitor = windows::Monitor::default();
                #[cfg(target_os = "macos")]
                let mut monitor = macos::Monitor::default();
                loop {
                    #[cfg(any(windows, target_os = "macos"))]
                    let next = monitor.current(key.as_deref());
                    #[cfg(target_os = "linux")]
                    let next = linux::current(key.as_deref());
                    let next = next.filter(|item| {
                        !item.title.trim().is_empty() || !item.source.trim().is_empty()
                    });
                    if next.as_ref().map(|item| &item.key) != key.as_ref() {
                        key = next.as_ref().map(|item| item.key.clone());
                        if out.send(next.map(Track::prepare)).is_err() {
                            break;
                        }
                        ctx.request_repaint_of(ViewportId::ROOT);
                    }
                    let interval = if key.is_some() { 1250 } else { 2400 };
                    if !matches!(
                        recv.recv_timeout(Duration::from_millis(interval)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            events,
            _stop: stop,
        })
    }
}

#[derive(Default)]
pub(crate) struct Playback {
    enabled: bool,
    worker: Option<Worker>,
    playing: bool,
    shown: Option<Card<TextureHandle>>,
    reveal: f32,
}

impl Playback {
    pub(crate) fn sync(&mut self, ctx: &Context, enabled: bool) {
        if self.enabled != enabled {
            *self = Self::default();
            self.enabled = enabled;
            if enabled {
                self.worker = Worker::start(ctx.clone());
            }
        }
        if !enabled {
            return;
        }
        if let Some(worker) = &self.worker {
            match worker.events.try_recv() {
                Ok(Some(card)) => {
                    self.playing = true;
                    self.shown = Some(Card {
                        title: card.title,
                        detail: card.detail,
                        cover: card.cover.map(|img| {
                            ctx.load_texture("media-cover", img, TextureOptions::LINEAR)
                        }),
                    });
                }
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => self.playing = false,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        self.reveal =
            crate::motion::fade(ctx, egui::Id::new("playback-visible"), self.playing, 0.235);
        if !self.playing && self.reveal == 0. {
            self.shown = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cover_is_square_and_bad_images_still_allow_metadata() {
        let cover = thumbnail(include_bytes!("../assets/samples/coast.jpg")).unwrap();
        assert_eq!(cover.size, [96, 96]);
        let card = Track {
            key: "clip".into(),
            title: "  标题 \n 第二行".into(),
            artist: "".into(),
            source: "本地播放器".into(),
            image: Some(vec![0; 100]),
        }
        .prepare();
        assert_eq!(card.title, "标题 第二行");
        assert_eq!(card.detail, "本地播放器");
        assert!(card.cover.is_none());
    }
    #[test]
    fn disabled_playback_does_not_hold_a_worker_or_a_cover() {
        let mut state = Playback {
            enabled: true,
            playing: true,
            reveal: 1.,
            shown: Some(Card {
                title: "test".into(),
                detail: "".into(),
                cover: None,
            }),
            ..Default::default()
        };
        state.sync(&Context::default(), false);
        assert!(!state.playing && state.worker.is_none() && state.shown.is_none());
    }
}
