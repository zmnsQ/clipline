//! Shared by the desktop and library. Read a real folder only when opened;
//! never enumerate it while rendering a card or composing the drag payload.
use super::*;
use crate::history::Manifest;
use egui::scroll_area::ScrollSource;
use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
};

type Listing = Result<Arc<Manifest>, String>;

pub(crate) struct FolderView {
    pending: mpsc::Receiver<Listing>,
    list: Option<Listing>,
}

impl FolderView {
    pub(crate) fn open(item: &Item) -> Option<Self> {
        if !item.is_folder() || item.collection.is_some() {
            return None;
        }
        let path = PathBuf::from(&item.text);
        let (sender, pending) = mpsc::channel();
        let list = thread::Builder::new()
            .name("folder-card".into())
            .spawn(move || {
                let _ = sender.send(Manifest::scan(path).map(Arc::new));
            })
            .err()
            .map(|e| Err(e.to_string()));
        Some(Self { pending, list })
    }

    fn poll(&mut self, ctx: &Context) -> Option<Listing> {
        if self.list.is_none() {
            self.list = match self.pending.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(40));
                    None
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("文件夹读取中断，请重新展开".into()))
                }
            };
        }
        self.list.clone()
    }
}

impl App {
    pub(crate) fn record_converted(&mut self, paths: Vec<PathBuf>) -> Result<(), String> {
        self.store.record_results(paths)?;
        self.show_latest();
        if self.store.data.immersive {
            self.desk.reveal_latest();
        }
        Ok(())
    }

    fn item_paths(&self, id: u64) -> Result<Vec<PathBuf>, String> {
        match self.store.data.collection_paths(id)? {
            Some(paths) => Ok(paths),
            None => Ok(vec![PathBuf::from(
                &self.store.data.find(id).ok_or("找不到文件记录")?.text,
            )]),
        }
    }

    pub(super) fn copy_paths(&mut self, id: u64) {
        match self.item_paths(id) {
            Ok(paths) => {
                let text = paths
                    .iter()
                    .map(|p| p.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("\n");
                self.platform
                    .copy_text(&text, self.tools.copy_source(Some(id), None));
            }
            Err(msg) => self.error(msg),
        }
    }

    pub(super) fn reveal_item(&mut self, id: u64) {
        match self.item_paths(id) {
            Ok(paths) => {
                if let Err(e) = reveal_file(&paths[0].to_string_lossy()) {
                    self.error(e);
                }
            }
            Err(msg) => self.error(msg),
        }
    }

    pub(super) fn folder_details(&mut self, ui: &mut Ui, r: Rect, item: &Item) {
        let p = ui.painter().clone();
        let list = item
            .collection
            .clone()
            .map(Ok)
            .or_else(|| self.tools.folder.as_mut()?.poll(ui.ctx()));
        let list = match list {
            Some(Ok(list)) => list,
            Some(Err(e)) => {
                centered(
                    &p,
                    r.center(),
                    &short(&p, &e, font(14.), r.width() - 30.),
                    14.,
                    RED,
                );
                return;
            }
            None => {
                centered(&p, r.center(), "正在读取文件夹…", 14., DIM);
                return;
            }
        };
        let count = list.entries.len();
        let title = if list.origin.is_some() {
            &item.name
        } else {
            "转格式"
        };
        let title = short(
            &p,
            &title.replace(char::is_control, " "),
            font(14.),
            r.width() - 275.,
        );
        let caption = format!("{title}  ·  {count} 项");
        label(&p, r.left_top() + vec2(145., -38.), &caption, 14., SUB);
        let note = if item.collection.is_some() {
            "只带走清单中的项目，移除不会删除原件"
        } else {
            "拖动单项带走 · 移除后仅保留清单中的项目，原件不变"
        };
        label(&p, r.left_top() + vec2(12., 18.), note, 13., SUB);
        p.hline(
            r.shrink(10.).x_range(),
            r.top() + 35.,
            Stroke::new(1_f32, EDGE),
        );
        if count == 0 {
            centered(
                &p,
                r.center() + vec2(0., 12.),
                if item.collection.is_some() {
                    "清单已空 · 磁盘文件仍在原处"
                } else {
                    "空文件夹"
                },
                14.,
                DIM,
            );
            return;
        }
        let view = Rect::from_min_max(r.min + vec2(6., 40.), r.max - vec2(6., 6.));
        let mut remove = None;
        ui.scope_builder(UiBuilder::new().max_rect(view), |ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            ScrollArea::vertical()
                .id_salt(("members", item.id))
                .auto_shrink([false, false])
                .scroll_source(ScrollSource {
                    drag: false,
                    ..ScrollSource::ALL
                })
                .show_rows(ui, 36., count, |ui, range| {
                    for index in range {
                        let m = &list.entries[index];
                        let (row, _) = ui.allocate_exact_size(
                            vec2(ui.available_width() - 10., 36.),
                            Sense::hover(),
                        );
                        let row_id = ui.id().with((item.id, index, &m.path));
                        let drag_rect = Rect::from_min_max(row.min, row.max - vec2(42., 0.));
                        let response = ui
                            .interact(drag_rect, row_id, Sense::click_and_drag())
                            .on_hover_cursor(CursorIcon::Grab)
                            .on_hover_text(m.path.to_string_lossy());
                        let p = ui.painter();
                        if response.hovered() || response.dragged() {
                            p.rect_filled(row, 9, mix(WHITE, BLUE, 0.085));
                        }
                        let c = row.left_center();
                        let (glyph, ink) = if m.folder {
                            ("folder-open", crate::card::FOLDER)
                        } else {
                            ("file-text", crate::card::file_color(m.name()))
                        };
                        icon(p, glyph, c + vec2(19., 0.), 18., ink);
                        let name = short(
                            p,
                            &m.name().replace(char::is_control, " "),
                            font(14.),
                            row.width() - 88.,
                        );
                        label(p, c + vec2(38., 0.), &name, 14., INK);
                        let x = row.right_center() - vec2(17., 0.);
                        let clear = area(
                            ui,
                            row_id.with("remove"),
                            Rect::from_center_size(x, Vec2::splat(30.)),
                            "从卡片移除，不删除原件",
                        );
                        if clear.hovered() {
                            p.circle_filled(x, 12., mix(WHITE, RED, 0.09));
                        }
                        icon(p, "x", x, 15., if clear.hovered() { RED } else { DIM });
                        if clear.clicked() {
                            remove = Some(index);
                        }
                        if response.drag_started_by(PointerButton::Primary) {
                            match m.checked(list.origin.as_deref()) {
                                Ok(path) => {
                                    self.outgoing.begin_paths(
                                        vec![path],
                                        self.clock,
                                        ui.ctx().viewport_id(),
                                    );
                                }
                                Err(msg) => self.error(msg),
                            }
                        }
                    }
                });
        });
        if let Some(index) = remove {
            let mut result = Ok(());
            if self.change(|data| result = data.remove_member(item.id, &list, index)) {
                if let Err(e) = result {
                    self.error(e)
                } else {
                    self.tools.folder = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_folder_has_one_snapshot_per_open_and_no_scan_after_filtering() {
        let temp = tempfile::tempdir().unwrap();
        let mut data = Library::default();
        let id = data.add_file(temp.path().to_str().unwrap());
        std::fs::write(temp.path().join("first"), b"1").unwrap();
        let mut view = FolderView::open(data.find(id).unwrap()).unwrap();
        let ctx = Context::default();
        view.list = Some(view.pending.recv_timeout(Duration::from_secs(5)).unwrap());
        std::fs::write(temp.path().join("later"), b"2").unwrap();
        let snapshot = view.poll(&ctx).unwrap().unwrap();
        assert_eq!(snapshot.entries.len(), 1);
        let again = FolderView::open(data.find(id).unwrap()).unwrap();
        let refreshed = again
            .pending
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        assert_eq!(refreshed.entries.len(), 2);
        data.remove_member(id, &refreshed, 0).unwrap();
        assert!(FolderView::open(data.find(id).unwrap()).is_none());
    }
}
