//! Background checks never download code. Only the explicit install action
//! prepares an update, and only a normal GUI exit authorizes the swap.
mod feed;
mod install;
mod package;
use egui::Context;
use feed::Offer;
pub(crate) use install::{helper, started};
use package::Package;
use package::Staged;
use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

const PREFIX: &str = ".clipline-update-";
const HELPER: &str = "clipline-swap.exe";
const INTERVAL: Duration = Duration::from_secs(12 * 3600);
type Result<T> = std::result::Result<T, &'static str>;

enum Event {
    Checked(Option<Offer>),
    Prepared(Staged),
}

#[derive(Default)]
pub(crate) struct Updates {
    next: Option<Instant>,
    task: Option<Receiver<Result<Event>>>,
    offer: Option<Offer>,
    ready: Option<Staged>,
    restart: Option<install::Restart>,
    status: &'static str,
    install: bool,
}

impl Updates {
    pub fn label(&self) -> String {
        if self.ready.is_some() {
            return "重启并安装".into();
        }
        if self.task.is_none()
            && let Some(offer) = &self.offer
        {
            return format!("更新至 {} 并重启", offer.version);
        }
        if self.status.is_empty() {
            "检查更新".into()
        } else {
            self.status.into()
        }
    }

    pub fn click(&mut self, ctx: &Context) {
        if self.task.is_some() || self.restart.is_some() {
            return;
        }
        if self.ready.is_some() {
            self.install = true;
            return;
        }
        let Some((pkg, platform)) = Package::current() else {
            self.status = "仅支持正式桌面版";
            return;
        };
        self.next = Some(Instant::now() + INTERVAL);
        let offer = self.offer.take();
        self.status = if offer.is_some() {
            "正在下载并校验…"
        } else {
            "正在检查…"
        };
        let (tx, rx) = mpsc::channel();
        self.task = Some(rx);
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result = match offer {
                None => feed::check(platform).map(Event::Checked),
                Some(o) => pkg.stage(|| o.download(), &o.version).map(Event::Prepared),
            };
            let _ = tx.send(result);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        });
    }

    pub fn tick(&mut self, ctx: &Context, auto: bool, busy: bool) -> (bool, Option<String>) {
        if self.restart.is_some() {
            return (false, None);
        }
        if auto && Package::current().is_some() && self.task.is_none() && self.ready.is_none() {
            let check = *self
                .next
                .get_or_insert_with(|| Instant::now() + Duration::from_secs(12));
            let wait = check.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                self.offer = None;
                self.click(ctx);
            } else {
                ctx.request_repaint_after(wait);
            }
        }
        if let Some(task) = &self.task {
            let event = match task.try_recv() {
                Ok(r) => r,
                Err(TryRecvError::Disconnected) => Err("更新中断，请重试"),
                Err(TryRecvError::Empty) => return (false, None),
            };
            self.task = None;
            match event {
                Ok(Event::Checked(offer)) => {
                    self.offer = offer;
                    self.status = "已是最新版本";
                    return (
                        false,
                        self.offer
                            .as_ref()
                            .map(|o| format!("发现 Clipline {} · 在设置 → 通用更新", o.version)),
                    );
                }
                Ok(Event::Prepared(work)) => {
                    self.ready = Some(work);
                    self.install = true;
                }
                Err(e) => {
                    self.status = e;
                    return (false, None);
                }
            }
        }
        if std::mem::take(&mut self.install)
            && let Some(work) = self.ready.take()
        {
            if busy {
                self.ready = Some(work);
                self.status = "";
                return (false, Some("请先完成编辑，再到通用设置重启安装".into()));
            }
            match install::Restart::new(work) {
                Ok(restart) => {
                    self.restart = Some(restart);
                    return (true, None);
                }
                Err(e) => self.status = e,
            }
        }
        (false, None)
    }

    pub fn exit(&mut self) {
        if let Some(restart) = self.restart.take() {
            restart.commit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_checks_and_deferred_install_do_not_replace_anything() {
        let ctx = Context::default();
        let mut u = Updates::default();
        assert_eq!(u.tick(&ctx, false, false), (false, None));
        assert!(u.task.is_none() && u.next.is_none());
        let (tx, rx) = mpsc::channel();
        u.task = Some(rx);
        let work = tempfile::Builder::new().prefix(PREFIX).tempdir().unwrap();
        tx.send(Ok(Event::Prepared(Staged {
            work,
            hash: String::new(),
        })))
        .unwrap();
        let (quit, note) = u.tick(&ctx, false, true);
        assert!(!quit && note.is_some());
        assert_eq!(u.label(), "重启并安装");
        assert_eq!(u.tick(&ctx, false, false), (false, None));
        assert!(u.ready.is_some() && u.restart.is_none());
    }

    #[test]
    fn older_preferences_enable_checks_but_persist_opt_out() {
        let mut v = serde_json::to_value(crate::Library::default()).unwrap();
        v.as_object_mut().unwrap().remove("auto_update");
        let mut data: crate::Library = serde_json::from_value(v).unwrap();
        assert!(data.auto_update);
        data.auto_update = false;
        let restored: crate::Library =
            serde_json::from_value(serde_json::to_value(data).unwrap()).unwrap();
        assert!(!restored.auto_update);
    }
}
