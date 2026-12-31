//! Keep the UI responsive when a user drops a group of full-size screenshots.
//! Only one decoder runs at a time and no worker stays alive between drops.
use super::*;
use history::drops::{Batch, Prepared};
use std::{collections::VecDeque, io, sync::mpsc, thread};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Flair {
    pub(super) kind: u8,
    pub(super) take: u8,
    pub(super) energy: f32,
    pub(super) lead: f32,
}

pub(super) struct Offer {
    pub origin: Pos2,
    pub count: usize,
    pub start: f64,
    pub name: String,
    pub image: bool,
    pub folder: bool,
    pub(super) flair: Flair,
}
struct Pending {
    batch: Batch,
    offer: Option<Offer>,
}
struct Active {
    receive: mpsc::Receiver<io::Result<Prepared>>,
    offer: Option<Offer>,
}

#[derive(Default)]
pub(super) struct Queue {
    waiting: VecDeque<Pending>,
    active: Option<Active>,
    last_take: [Option<u8>; pet::NAMES.len()],
}

impl Queue {
    // Draw once on drop, so decoding and repeated paints keep the same gesture.
    fn next_flair(&mut self, kind: u8) -> Flair {
        let kind = kind.min(3);
        let last = &mut self.last_take[usize::from(kind)];
        let take = match *last {
            Some(previous) => (previous + fastrand::u8(1..=2)) % 3,
            None => fastrand::u8(0..3),
        };
        *last = Some(take);
        Flair {
            kind,
            take,
            energy: fastrand::f32() * 2. - 1.,
            lead: if fastrand::bool() { -1. } else { 1. },
        }
    }

    pub(super) fn offer(&self) -> Option<&Offer> {
        self.active
            .as_ref()
            .and_then(|a| a.offer.as_ref())
            .or_else(|| self.waiting.front()?.offer.as_ref())
    }

    pub(super) fn busy(&self) -> bool {
        self.offer().is_some()
    }
}

impl App {
    pub(crate) fn import_files(&mut self, ctx: &Context, files: Vec<DroppedFile>) {
        self.enqueue_files(ctx, files, None);
    }

    pub(super) fn receive_drop(&mut self, ctx: &Context, files: Vec<DroppedFile>, origin: Pos2) {
        self.enqueue_files(ctx, files, Some(origin));
    }

    // Picker, library, desktop line and pet all retain original documents.
    // Only a desktop delivery should animate the pet.
    fn enqueue_files(&mut self, ctx: &Context, files: Vec<DroppedFile>, origin: Option<Pos2>) {
        if files.is_empty() || self.outgoing.active() {
            return;
        }
        if self.desk.incoming.waiting.len() >= 4 {
            self.error("正在接收多批文件，请稍后再试");
            return;
        }
        let offer = origin.map(|origin| {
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
            let folder = files
                .first()
                .and_then(|f| f.path.as_deref())
                .is_some_and(|p| p.is_dir());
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
            let flair = self.desk.incoming.next_flair(self.store.data.pet);
            self.desk.pat = None;
            self.desk.play = None;
            Offer {
                count: files.len(),
                origin,
                start: self.clock,
                image: image && !folder,
                folder,
                name,
                flair,
            }
        });
        self.desk.incoming.waiting.push_back(Pending {
            offer,
            batch: Batch::new(files),
        });
        self.tools.toast = None;
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    pub(crate) fn finish_drops(&mut self, ctx: &Context) {
        if let Some(active) = &mut self.desk.incoming.active {
            // Hold a rapid second delivery in the decoder channel until the
            // last visible clip closes. Files were already opened on drop.
            if let Some(offer) = &mut active.offer
                && motion::enabled(ctx)
                && !self.store.data.pet_still
                && let Some(previous) = &self.desk.parcel
            {
                let ready = previous.ready_at();
                offer.start = offer.start.max(ready);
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
            let offer = active.offer.take();
            self.desk.incoming.active = None;
            match (
                prepared.and_then(|batch| self.store.accept_drop(batch)),
                offer,
            ) {
                (Err(e), _) => self.error(format!("无法接收文件，{e}")),
                (Ok(ids), _) if ids.is_empty() => self.error("请拖入可读取的图片、文件或文件夹"),
                (
                    Ok(ids),
                    Some(Offer {
                        count,
                        origin,
                        start,
                        flair,
                        ..
                    }),
                ) if self.store.data.immersive => {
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
                        flair,
                        start: start.max(self.clock - f64::from(GRASP)),
                    });
                    self.desk.play = None;
                    self.desk.pat = None;
                }
                (Ok(ids), _) => {
                    self.show_latest();
                    if self.store.data.immersive {
                        self.desk.reveal_latest();
                    }
                    self.message(format!("已挂好 {} 份内容", ids.len()));
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_pet_avoids_its_own_last_take_across_switches() {
        let mut queue = Queue::default();
        let mut previous = [None; pet::NAMES.len()];
        for _ in 0..32 {
            for (kind, last) in previous.iter_mut().enumerate() {
                let flair = queue.next_flair(kind as u8);
                assert_eq!(flair.kind as usize, kind);
                assert!(flair.take < 3 && (-1.0..=1.0).contains(&flair.energy));
                assert_eq!(flair.lead.abs(), 1.);
                assert_ne!(last.replace(flair.take), Some(flair.take));
            }
        }
    }
}
