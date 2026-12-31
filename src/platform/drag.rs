//! Keep files and plain text distinct all the way to the native drop
//! target. The drag session never takes ownership of the clipboard.
use raw_window_handle::RawWindowHandle;
use std::path::Path;

#[cfg_attr(windows, path = "drag/windows.rs")]
#[cfg_attr(target_os = "macos", path = "drag/macos.rs")]
#[cfg_attr(target_os = "linux", path = "drag/linux.rs")]
mod native;
pub use native::Source;

enum Payload<'a> {
    File(&'a Path),
    Text(&'a str),
}

impl Source {
    pub fn start(
        &mut self,
        handle: RawWindowHandle,
        secondary: bool,
        path: &Path,
        done: Finish,
    ) -> Result<(), String> {
        self.start_payload(handle, secondary, Payload::File(path), done)
    }

    pub fn start_text(
        &mut self,
        handle: RawWindowHandle,
        secondary: bool,
        text: &str,
        done: Finish,
    ) -> Result<(), String> {
        if text.is_empty() || text.contains('\0') {
            return Err("文本为空或包含空字符，无法拖出".into());
        }
        self.start_payload(handle, secondary, Payload::Text(text), done)
    }
}

#[derive(Clone)]
pub struct Finish {
    pub tx: std::sync::mpsc::Sender<bool>,
    pub ctx: egui::Context,
}

impl Finish {
    pub fn finish(&self, accepted: bool) {
        if self.tx.send(accepted).is_ok() {
            self.ctx.request_repaint();
        }
    }
}
