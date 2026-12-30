//! Native OS services. Clipboard I/O happens on one worker. Only a change in
//! the OS revision counter triggers a read, even if a large bitmap is present.
use arboard::{Clipboard, ImageData};
use egui::Context;
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{CMD_OR_CTRL, Code, HotKey, Modifiers},
};
use image::RgbaImage;
use std::{
    borrow::Cow,
    path::PathBuf,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::Duration,
};

pub mod approach;
pub mod desktop;
pub mod drag;
#[cfg_attr(windows, path = "platform/windows.rs")]
#[cfg_attr(target_os = "macos", path = "platform/macos.rs")]
#[cfg_attr(target_os = "linux", path = "platform/linux.rs")]
mod native;
mod selection;
#[cfg(any(windows, target_os = "macos", test))]
mod status;
pub use selection::Selection;
#[cfg(any(windows, target_os = "macos"))]
pub use status::Action;

pub enum Event {
    Text(String),
    Image(RgbaImage),
    Show,
    #[cfg(any(windows, target_os = "macos"))]
    Menu(Action),
    Capture,
    Copied(Option<u64>),
    Error(String),
}

enum Command {
    Monitor(bool),
    Text(String, u64),
    File(String, u64),
    Image(RgbaImage, Option<u64>),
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
    _hotkeys: Option<GlobalHotKeyManager>,
    commands: Sender<Command>,
    events: Receiver<Event>,
}

impl Platform {
    pub fn new(ctx: &Context) -> Self {
        let (tx, events) = mpsc::channel();
        let output = Output {
            tx,
            ctx: ctx.clone(),
        };
        let hotkeys = register_hotkeys(&output);
        #[cfg(any(windows, target_os = "macos"))]
        let menu = status::Menu::new(&output);
        let (commands, worker) = mpsc::channel();
        thread::spawn(move || clipboard_worker(worker, output));
        Self {
            #[cfg(any(windows, target_os = "macos"))]
            menu,
            _hotkeys: hotkeys,
            commands,
            events,
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub fn sync_menu(&mut self, data: &crate::history::Library) {
        self.menu.sync(data);
    }

    pub fn poll(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    pub fn set_monitoring(&self, enabled: bool) {
        let _ = self.commands.send(Command::Monitor(enabled));
    }

    pub fn copy_text(&self, text: &str, id: u64) {
        let _ = self.commands.send(Command::Text(text.to_owned(), id));
    }

    pub fn copy_file(&self, path: &str, id: u64) {
        let _ = self.commands.send(Command::File(path.to_owned(), id));
    }

    pub fn copy_image(&self, image: RgbaImage, source: Option<u64>) {
        let _ = self.commands.send(Command::Image(image, source));
    }
}

fn register_hotkeys(output: &Output) -> Option<GlobalHotKeyManager> {
    let Ok(hotkeys) = GlobalHotKeyManager::new() else {
        output.send(Event::Error("全局快捷键不可用，请使用窗口内的按钮".into()));
        return None;
    };
    let mods = Some(CMD_OR_CTRL | Modifiers::SHIFT);
    let show = HotKey::new(mods, Code::KeyV);
    let capture = HotKey::new(mods, Code::KeyA);
    let sink = output.clone();
    GlobalHotKeyEvent::set_event_handler(Some(move |key: GlobalHotKeyEvent| {
        if key.state == HotKeyState::Pressed {
            if key.id == show.id() {
                sink.send(Event::Show);
            } else if key.id == capture.id() {
                sink.send(Event::Capture);
            }
        }
    }));
    for (key, name) in [(show, "唤起"), (capture, "截图")] {
        if hotkeys.register(key).is_err() {
            output.send(Event::Error(format!(
                "{name}快捷键已被占用，请使用窗口内的按钮"
            )));
        }
    }
    Some(hotkeys)
}

fn read_entry(clipboard: &mut Clipboard) -> Result<Option<Event>, arboard::Error> {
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
        let write = match incoming {
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                let current = watch.revision();
                if current == last_revision {
                    continue;
                }
                if !native::private_entry() {
                    let Ok(entry) = read_entry(&mut clipboard) else {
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
            Ok(Command::File(path, id)) => {
                let Some(file) = crate::history::local_file(&path) else {
                    output.send(Event::Error("找不到原文件，请重新拖入。".into()));
                    continue;
                };
                clipboard.set().file_list(&[file]).map(|()| Some(id))
            }
            Ok(Command::Text(text, id)) => clipboard.set_text(text).map(|()| Some(id)),
            Ok(Command::Image(image, source)) => clipboard
                .set_image(ImageData {
                    width: image.width() as usize,
                    height: image.height() as usize,
                    bytes: Cow::Borrowed(image.as_raw()),
                })
                .map(|()| source),
        };
        if let Ok(source) = write {
            if monitoring {
                // Don't record a copy made from our own history as a new item.
                last_revision = watch.revision();
            }
            output.send(Event::Copied(source));
        } else {
            output.send(Event::Error("写入剪贴板失败，请重试".into()));
        }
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
