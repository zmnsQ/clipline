//! Native OS services. Clipboard I/O happens on one worker. Only a change in
//! the OS revision counter triggers a read, even if a large bitmap is present.
use crate::shortcuts::Shortcuts;
use arboard::{Clipboard, ImageData};
use egui::Context;
use image::RgbaImage;
use std::{
    borrow::Cow,
    path::PathBuf,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::Duration,
};

pub mod approach;
mod clipboard;
pub mod desktop;
pub mod drag;
mod keys;
#[cfg_attr(windows, path = "platform/windows.rs")]
#[cfg_attr(target_os = "macos", path = "platform/macos.rs")]
#[cfg_attr(target_os = "linux", path = "platform/linux.rs")]
mod native;
mod selection;
#[cfg(any(windows, target_os = "macos", test))]
mod status;
pub(crate) use selection::{Capture, Selection};
#[cfg(any(windows, target_os = "macos"))]
pub use status::Action;

/// Keep the origin with each clipboard write, including failures. The desktop
/// and library can issue concurrent copies of the very same entry.
#[derive(Clone, Copy)]
pub struct CopySource {
    pub item: Option<u64>,
    pub desktop: bool,
    pub button: Option<egui::Id>,
    /// Card bounds in viewport points, retained even when its detail view closes.
    pub origin: Option<egui::Rect>,
}

pub enum Event {
    Files(Vec<PathBuf>),
    Text(String),
    Image(RgbaImage),
    Show,
    Summon,
    Sticky,
    #[cfg(any(windows, target_os = "macos"))]
    Menu(Action),
    Capture,
    Copied(CopySource, Result<(), &'static str>),
    Error(String),
}

enum Command {
    Monitor(bool),
    Text(String, CopySource),
    Files(Vec<PathBuf>, CopySource),
    Image(RgbaImage, CopySource),
}

#[derive(Clone)]
struct Output {
    tx: Sender<Event>,
    ctx: Context,
}

impl Output {
    fn send(&self, event: Event) {
        if self.tx.send(event).is_ok() {
            self.ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }
}

pub struct Platform {
    #[cfg(any(windows, target_os = "macos"))]
    menu: status::Menu,
    keys: keys::Keys,
    commands: Sender<Command>,
    events: Receiver<Event>,
}

impl Platform {
    pub fn new(ctx: &Context, shortcuts: Shortcuts) -> Self {
        let (tx, events) = mpsc::channel();
        let output = Output {
            tx,
            ctx: ctx.clone(),
        };
        let keys = keys::Keys::new(&output, shortcuts);
        #[cfg(any(windows, target_os = "macos"))]
        let menu = status::Menu::new(&output);
        let (commands, worker) = mpsc::channel();
        thread::spawn(move || clipboard_worker(worker, output));
        Self {
            #[cfg(any(windows, target_os = "macos"))]
            menu,
            keys,
            commands,
            events,
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub fn sync_menu(&mut self, data: &crate::history::Library) {
        self.menu.sync(data, self.keys.active);
    }

    pub fn poll(&mut self) -> Vec<Event> {
        let mut events = self.events.try_iter().collect();
        self.keys.poll(&mut events);
        events
    }

    pub fn set_monitoring(&self, enabled: bool) {
        let _ = self.commands.send(Command::Monitor(enabled));
    }

    pub fn copy_text(&self, text: &str, source: CopySource) {
        let _ = self.commands.send(Command::Text(text.to_owned(), source));
    }

    pub fn copy_files(&self, paths: Vec<PathBuf>, source: CopySource) {
        let _ = self.commands.send(Command::Files(paths, source));
    }

    pub fn copy_image(&self, image: RgbaImage, source: CopySource) {
        let _ = self.commands.send(Command::Image(image, source));
    }
}

fn read_preview(clipboard: &mut Clipboard) -> Result<Option<Event>, arboard::Error> {
    match clipboard.get_image() {
        Ok(image) => {
            let image = RgbaImage::from_raw(
                image.width as u32,
                image.height as u32,
                image.bytes.into_owned(),
            );
            return Ok(image.map(Event::Image));
        }
        Err(arboard::Error::ClipboardOccupied) => return Err(arboard::Error::ClipboardOccupied),
        Err(_) => {}
    }
    match clipboard.get_text() {
        Ok(text) if !text.trim().is_empty() => Ok(Some(Event::Text(text))),
        Err(arboard::Error::ClipboardOccupied) => Err(arboard::Error::ClipboardOccupied),
        _ => Ok(None),
    }
}

fn clipboard_worker(commands: Receiver<Command>, output: Output) {
    let Ok(mut clipboard) = Clipboard::new() else {
        output.send(Event::Error("无法连接系统剪贴板，请重新打开应用".into()));
        return;
    };
    let mut watch = native::Watch::new();
    let mut monitoring = false;
    let mut last_revision = 0;
    loop {
        let incoming = if monitoring {
            commands.recv_timeout(Duration::from_millis(230))
        } else {
            commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        let (source, write) = match incoming {
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                let current = watch.revision();
                if current == last_revision {
                    continue;
                }
                if !native::private_entry() {
                    let Ok(entry) = clipboard::read(&mut clipboard, read_preview) else {
                        continue;
                    };
                    // Another program might have copied a password mid-read.
                    if current != watch.revision() || native::private_entry() {
                        continue;
                    }
                    if let Some(event) = entry {
                        output.send(event);
                    }
                }
                last_revision = current;
                continue;
            }
            Ok(Command::Monitor(enabled)) => {
                if monitoring != enabled {
                    monitoring = enabled;
                    // Do not import data copied before launch or while paused.
                    if enabled {
                        last_revision = watch.revision();
                    }
                }
                continue;
            }
            Ok(Command::Files(paths, source)) => {
                if paths.is_empty()
                    || paths
                        .iter()
                        .any(|path| path.to_str().and_then(crate::history::local_file).is_none())
                {
                    output.send(Event::Copied(
                        source,
                        Err("找不到原文件或文件夹，请重新拖入。"),
                    ));
                    continue;
                };
                (source, clipboard::write(&mut clipboard, &paths))
            }
            Ok(Command::Text(text, source)) => (source, clipboard.set_text(text)),
            Ok(Command::Image(image, source)) => (
                source,
                clipboard.set_image(ImageData {
                    width: image.width() as usize,
                    height: image.height() as usize,
                    bytes: Cow::Borrowed(image.as_raw()),
                }),
            ),
        };
        if write.is_ok() && monitoring {
            // Don't record a copy made from our own history as a new item.
            last_revision = watch.revision();
        }
        output.send(Event::Copied(
            source,
            write.map_err(|_| "写入剪贴板失败，请重试"),
        ));
    }
}

pub fn save_path(name: &str) -> Option<PathBuf> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        rfd::FileDialog::new()
            .set_title("保存图片")
            .add_filter("PNG 图片", &["png"])
            .set_file_name(name)
            .save_file()
    }
    #[cfg(target_os = "linux")]
    {
        let dirs = directories::UserDirs::new()?;
        let folder = dirs.download_dir().unwrap_or_else(|| dirs.home_dir());
        Some(folder.join(name))
    }
}
