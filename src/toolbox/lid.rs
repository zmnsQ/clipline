//! Never wait on a system authorization sheet from the egui event loop.
use super::*;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
pub(crate) mod windows;
#[cfg(target_os = "macos")]
use macos::Guard;
#[cfg(windows)]
use windows::Guard;
#[cfg(not(any(windows, target_os = "macos")))]
struct Guard;
#[cfg(not(any(windows, target_os = "macos")))]
impl Guard {
    fn start() -> Result<Self, String> {
        Err("合盖不休眠目前支持 macOS 和 Windows".into())
    }
    fn finished(&self) -> bool {
        true
    }
}
type Reply = std::sync::mpsc::Receiver<Result<Guard, String>>;

#[derive(Default)]
pub(super) struct Session {
    pending: Option<Reply>,
    running: Option<(Guard, Instant)>,
}

impl Session {
    pub(super) fn active(&self) -> bool {
        self.running.is_some() || self.pending.is_some()
    }
    pub(super) fn pending(&self) -> bool {
        self.pending.is_some()
    }
    pub(super) fn minutes(&self) -> Option<u64> {
        self.running
            .as_ref()
            .map(|(_, t)| 60_u64.saturating_sub(t.elapsed().as_secs() / 60))
    }
    pub(super) fn start(&mut self, ctx: &Context) -> Result<(), String> {
        if self.active() {
            return Ok(());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let root = ctx.clone();
        std::thread::Builder::new()
            .name("clipline-power".into())
            .spawn(move || {
                let _ = tx.send(Guard::start());
                root.request_repaint_of(ViewportId::ROOT);
            })
            .map_err(|_| "无法打开系统电源设置")?;
        self.pending = Some(rx);
        Ok(())
    }
    pub(super) fn poll(&mut self, ctx: &Context) -> Result<(), String> {
        if let Some(wait) = &self.pending {
            match wait.try_recv() {
                Ok(result) => {
                    self.pending = None;
                    self.running = Some((result?, Instant::now()));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.pending = None;
                    return Err("无法读取系统电源状态".into());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some((guard, since)) = &self.running {
            if since.elapsed() >= Duration::from_secs(3600) || guard.finished() {
                self.running = None;
            } else {
                ctx.request_repaint_after(Duration::from_secs(2));
            }
        }
        Ok(())
    }
}
