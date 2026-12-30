//! Keep the UI responsive when a user drops a group of full-size screenshots.
//! Only one decoder runs at a time and no worker stays alive between drops.
use super::*;
use history::drops::{Batch, Prepared};
use std::{collections::VecDeque, io, sync::mpsc, thread};

struct Pending {
    batch: Batch,
    origin: Pos2,
    count: usize,
}

struct Active {
    receive: mpsc::Receiver<io::Result<Prepared>>,
    origin: Pos2,
    count: usize,
}

#[derive(Default)]
pub(super) struct Queue {
    waiting: VecDeque<Pending>,
    active: Option<Active>,
}

impl Queue {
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
        queue.waiting.push_back(Pending {
            count: files.len(),
            origin,
            batch: Batch::new(files),
        });
        self.tools.toast = None;
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    pub(crate) fn finish_drops(&mut self, ctx: &Context) {
        if let Some(active) = &self.desk.incoming.active {
            let prepared = match active.receive.try_recv() {
                Ok(value) => value,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => Err(io::Error::other("图片读取中断")),
            };
            let (count, origin) = (active.count, active.origin);
            self.desk.incoming.active = None;
            match prepared.and_then(|batch| self.store.accept_drop(batch)) {
                Err(e) => self.error(format!("无法接收文件，{e}")),
                Ok(ids) if ids.is_empty() => self.error("请拖入可读取的图片或本地文件"),
                Ok(ids) if self.store.data.immersive => {
                    let first = ids[0];
                    if self
                        .store
                        .data
                        .find(first)
                        .is_some_and(|item| item.kind.image())
                        && let Ok(image) = self.store.image(first, true)
                    {
                        self.thumbs.insert(first, texture(ctx, "parcel", &image));
                    }
                    self.desk.reveal_latest();
                    self.desk.parcel = Some(Parcel {
                        skipped: count.saturating_sub(ids.len()),
                        ids,
                        origin,
                        start: self.clock,
                    });
                    self.desk.play = None;
                    self.desk.pat = None;
                }
                Ok(ids) => self.message(format!("已挂好 {} 份内容", ids.len())),
            }
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        while let Some(Pending {
            batch,
            origin,
            count,
        }) = self.desk.incoming.waiting.pop_front()
        {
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
                self.desk.incoming.active = Some(Active {
                    receive,
                    origin,
                    count,
                });
                break;
            }
        }
    }
}
