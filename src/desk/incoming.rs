//! Keep the UI responsive when a user drops a group of full-size screenshots.
//! Only one decoder runs at a time and no worker stays alive between drops.
use super::*;
use history::drops::{Batch, Prepared};
use std::{collections::VecDeque, io, sync::mpsc, thread};

pub(super) struct Offer {
    pub origin: Pos2,
    pub count: usize,
    pub start: f64,
    pub name: String,
    pub image: bool,
}
struct Pending {
    batch: Batch,
    offer: Offer,
}
struct Active {
    receive: mpsc::Receiver<io::Result<Prepared>>,
    offer: Offer,
}

#[derive(Default)]
pub(super) struct Queue {
    waiting: VecDeque<Pending>,
    active: Option<Active>,
}

impl Queue {
    pub(super) fn offer(&self) -> Option<&Offer> {
        self.active
            .as_ref()
            .map(|a| &a.offer)
            .or_else(|| self.waiting.front().map(|v| &v.offer))
    }

    pub(super) fn busy(&self) -> bool {
        self.active.is_some() || !self.waiting.is_empty()
    }
}

impl App {
    pub(super) fn receive_drop(&mut self, ctx: &Context, files: Vec<DroppedFile>, origin: Pos2) {
        let queue = &mut self.desk.incoming;
        if queue.waiting.len() >= 4 {
            self.error("正在接收多批文件，请稍后再试");
            return;
        }
        let name = files
            .first()
            .map(|f| {
                f.path
                    .as_deref()
                    .and_then(|p| p.file_name())
                    .and_then(|s| s.to_str())
                    .unwrap_or(&f.name)
                    .to_owned()
            })
            .unwrap_or_default();
        let image = files
            .first()
            .is_some_and(|f| f.bytes.is_some() || f.mime.starts_with("image/"))
            || std::path::Path::new(&name)
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|ext| {
                    ["jpg", "jpeg", "jfif", "png"]
                        .iter()
                        .any(|suffix| ext.eq_ignore_ascii_case(suffix))
                });
        queue.waiting.push_back(Pending {
            offer: Offer {
                count: files.len(),
                origin,
                start: self.clock,
                image,
                name,
            },
            batch: Batch::new(files),
        });
        self.desk.pat = None;
        self.desk.play = None;
        self.tools.toast = None;
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    pub(crate) fn finish_drops(&mut self, ctx: &Context) {
        if let Some(active) = &mut self.desk.incoming.active {
            // Hold a rapid second delivery in the decoder channel until the
            // last visible clip closes. Files were already opened on drop.
            if motion::enabled(ctx)
                && let Some(previous) = &self.desk.parcel
            {
                let ready = previous.ready_at();
                active.offer.start = active.offer.start.max(ready);
                if ready > self.clock {
                    ctx.request_repaint_after(Duration::from_secs_f64(ready - self.clock));
                    return;
                }
            }
            let prepared = match active.receive.try_recv() {
                Ok(value) => value,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => Err(io::Error::other("图片读取中断")),
            };
            let Offer {
                count,
                origin,
                start,
                ..
            } = active.offer;
            self.desk.incoming.active = None;
            match prepared.and_then(|batch| self.store.accept_drop(batch)) {
                Err(e) => self.error(format!("无法接收文件，{e}")),
                Ok(ids) if ids.is_empty() => self.error("请拖入可读取的图片或本地文件"),
                Ok(ids) if self.store.data.immersive => {
                    for &id in ids.iter().take(delivery::PREVIEWS) {
                        if self
                            .store
                            .data
                            .find(id)
                            .is_some_and(|item| item.kind.image())
                            && !self.thumbs.contains_key(&id)
                            && let Ok(image) = self.store.image(id, true)
                        {
                            self.thumbs.insert(id, texture(ctx, "parcel", &image));
                        }
                    }
                    self.desk.reveal_latest();
                    self.desk.parcel = Some(Parcel {
                        skipped: count.saturating_sub(ids.len()),
                        ids,
                        origin,
                        start: start.max(self.clock - f64::from(GRASP)),
                    });
                    self.desk.play = None;
                    self.desk.pat = None;
                }
                Ok(ids) => self.message(format!("已挂好 {} 份内容", ids.len())),
            }
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        while let Some(Pending { batch, offer }) = self.desk.incoming.waiting.pop_front() {
            let dir = self.store.drop_directory();
            let (send, receive) = mpsc::channel();
            let wake = ctx.clone();
            let result = thread::Builder::new()
                .name("clipline-drop".into())
                .spawn(move || {
                    let _ = send.send(batch.prepare(&dir));
                    wake.request_repaint_of(ViewportId::ROOT);
                });
            if let Err(err) = result {
                self.error(format!("无法读取文件，{err}"));
            } else {
                self.desk.incoming.active = Some(Active { receive, offer });
                break;
            }
        }
    }
}
