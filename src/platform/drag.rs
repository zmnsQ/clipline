//! The native drag session owns a file URL (macOS), Shell data object
//! (Windows), or XdndSelection (X11). Never change the user's clipboard.
#[cfg_attr(windows, path = "drag/windows.rs")]
#[cfg_attr(target_os = "macos", path = "drag/macos.rs")]
#[cfg_attr(target_os = "linux", path = "drag/linux.rs")]
mod native;
pub use native::Source;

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
