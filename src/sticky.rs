//! A sticky is one library entry whether it is on the line or in a native
//! window. The editor keeps a short-lived draft so keystrokes never rewrite
//! the entire library. Images are committed independently as local PNGs.
use crate::{
    art::*,
    card::sticky_color,
    history::{Library, StickyData, Store, Task},
    motion, platform,
    reference::screens,
};
use egui::{ViewportCommand as View, *};
use platform::desktop::Display;
use std::{
    collections::HashMap,
    io,
    time::{Duration, Instant},
};

mod paper;

#[derive(Default)]
pub(super) struct Notes {
    pending: Vec<Option<u64>>,
    papers: Vec<Paper>,
}

struct Paper {
    id: u64,
    data: StickyData,
    text: String,
    color: u8,
    thumbs: HashMap<u64, TextureHandle>,
    mounted: bool,
    work: Rect,
    scale: f32,
    relocate: Option<Rect>,
    focus: bool,
    focus_task: Option<usize>,
    modified: Option<Instant>,
    error: Option<(String, Instant)>,
    pasting_text: bool,
}

pub(super) fn contents(text: &str, note: &StickyData) -> String {
    let mut out = text.trim_end().to_owned();
    for task in note.tasks.iter().filter(|t| !t.text.trim().is_empty()) {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(if task.done { "☑ " } else { "☐ " });
        out.push_str(&task.text);
    }
    out
}

impl Notes {
    pub fn restore(store: &Store) -> Self {
        let mut result = Self::default();
        for (&id, note) in &store.data.stickies {
            if note.desktop
                && let Some(paper) = Paper::load(&store.data, id, false)
            {
                result.papers.push(paper);
            }
        }
        result
    }
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty() && self.papers.is_empty()
    }
    pub fn is_open(&self, id: u64) -> bool {
        self.papers.iter().any(|p| p.id == id)
    }
    pub fn create(&mut self) {
        self.pending.push(None);
    }
    pub fn open(&mut self, id: u64) {
        self.pending.push(Some(id));
    }
    pub fn recenter(&mut self, work: Rect, occupied: &mut Vec<Rect>) {
        for (index, paper) in self.papers.iter_mut().enumerate() {
            paper.work = work;
            paper.data.position = None;
            let target = bounds(&paper.data, work, index);
            paper.relocate = Some(crate::workspace::recovery_slot(work, target, occupied));
        }
    }
    pub fn displays_changed(&mut self, ctx: &Context, before: &[Display], after: &[Display]) {
        let mut occupied = Vec::new();
        for (index, paper) in self.papers.iter_mut().enumerate() {
            if paper.mounted
                && let Some(target) = screens::changed(ctx, before, after, paper.work)
            {
                if paper.data.display.as_deref() != Some(target.id.as_str()) {
                    paper.data.position = None;
                }
                paper.work = target.work;
                let r = bounds(&paper.data, target.work, index);
                paper.relocate = Some(crate::workspace::recovery_slot(
                    target.work,
                    r,
                    &mut occupied,
                ));
            }
        }
    }

    pub fn flush(&mut self, store: &mut Store) {
        for p in &mut self.papers {
            if store.data.find(p.id).is_some() && (p.modified.is_some() || p.data.is_blank(&p.text))
            {
                let _ = p.save(store, p.data.is_blank(&p.text));
            }
        }
    }

    pub fn show(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        store: &mut Store,
    ) -> io::Result<bool> {
        for request in std::mem::take(&mut self.pending) {
            let mut id = request.unwrap_or(0);
            if let Some(paper) = self.papers.iter_mut().find(|p| p.id == id) {
                paper.focus = true;
                continue;
            }
            store.change(|library| {
                if request.is_none() {
                    id = library.create_sticky();
                } else if let Some(data) = library.stickies.get_mut(&id) {
                    data.desktop = true;
                }
            })?;
            if let Some(paper) = Paper::load(&store.data, id, true) {
                self.papers.push(paper);
            }
            ctx.request_repaint();
        }
        let mut hung = false;
        let mut index = 0;
        let mut displays = None;
        self.papers.retain_mut(|paper| {
            if store.data.find(paper.id).is_none() {
                return false;
            }
            let id = ViewportId::from_hash_of(("clipline-sticky", paper.id));
            let mut window = ViewportBuilder::default()
                .with_title(format!("Clipline · 便利贴 #{}", paper.id))
                .with_decorations(false)
                .with_titlebar_shown(false)
                .with_transparent(true)
                .with_taskbar(false)
                .with_drag_and_drop(true)
                .with_resizable(true)
                .with_min_inner_size(MIN)
                .with_window_level(if paper.data.pinned {
                    WindowLevel::AlwaysOnTop
                } else {
                    WindowLevel::Normal
                });
            if !paper.mounted || paper.relocate.is_some() {
                let displays = displays.get_or_insert_with(|| platform::desktop::displays(ctx));
                let target = if paper.relocate.is_some() {
                    screens::for_work(ctx, displays, paper.work)
                } else {
                    saved_display(ctx, displays, &paper.data)
                        .or_else(|| screens::preferred(ctx, displays))
                };
                if let Some(target) = target {
                    paper.work = target.work;
                    paper.scale = target.scale;
                    if paper.data.display.as_ref() != Some(&target.id) {
                        paper.data.display = Some(target.id);
                        paper.changed();
                    }
                } else if !paper.mounted {
                    paper.work = platform::desktop::work_area(frame, ctx);
                    paper.scale = screens::native_scale(ctx);
                }
            }
            if !paper.mounted {
                let rect = bounds(&paper.data, paper.work, index);
                if cfg!(windows) || screens::to_window(ctx, paper.scale) != 1. {
                    paper.relocate = Some(rect);
                }
                window = window
                    .with_active(paper.focus)
                    .with_position(rect.min)
                    .with_inner_size(rect.size());
                paper.mounted = true;
            }
            index += 1;
            let close = ctx.show_viewport_immediate(id, window, |ctx, _| {
                let close = paper.render(ctx, store);
                #[cfg(windows)]
                crate::graphics::present(ctx, true);
                close
            });
            if close {
                hung |= store.data.find(paper.id).is_some();
                ctx.request_repaint();
            }
            !close
        });
        Ok(hung)
    }
}

// Sticky positions are persisted in the paper's own logical coordinates.
// On mixed-DPI Windows displays these ranges may overlap. Prefer a known
// display ID; legacy records fall back to the largest visible intersection.
fn saved_display(ctx: &Context, displays: &[Display], note: &StickyData) -> Option<Display> {
    let origin = Pos2::from(note.position?);
    if let Some(id) = &note.display {
        return displays
            .iter()
            .find(|d| &d.id == id)
            .map(|d| d.for_surface(ctx));
    }
    let size = note.size.map(Vec2::from).unwrap_or(MIN);
    let r = Rect::from_min_size(origin, size);
    displays
        .iter()
        .map(|d| d.for_surface(ctx))
        .filter(|d| d.work.intersect(r).is_positive())
        .max_by(|a, b| {
            a.work
                .intersect(r)
                .area()
                .total_cmp(&b.work.intersect(r).area())
        })
}

const MIN: Vec2 = vec2(302., 244.);
fn bounds(note: &StickyData, work: Rect, index: usize) -> Rect {
    let size = note
        .size
        .map(Vec2::from)
        .filter(|s| s.is_finite())
        .unwrap_or(vec2(368., 382.))
        .min(work.size() - Vec2::splat(16.))
        .max(MIN);
    // Alternate sides so a pinned first note cannot cover the next one.
    let offset = (index / 2 % 5) as f32 * 26.;
    let center = (work.width() - size.x) * 0.5;
    let side = if index.is_multiple_of(2) { 1. } else { -1. };
    let fallback = work.min
        + vec2(
            center + side * (size.x * 0.5 + 10. + offset),
            (work.height() - size.y) * 0.58 + offset,
        );
    let min = work.min + Vec2::splat(6.);
    let origin = note
        .position
        .map(Pos2::from)
        .filter(|p| p.is_finite())
        .unwrap_or(fallback)
        .clamp(min, (work.max - size - Vec2::splat(6.)).max(min));
    Rect::from_min_size(origin, size)
}

impl Paper {
    fn load(lib: &Library, id: u64, focus: bool) -> Option<Self> {
        let item = lib.find(id)?;
        Some(Self {
            id,
            data: lib.stickies.get(&id)?.clone(),
            text: item.text.clone(),
            color: item.color,
            thumbs: HashMap::new(),
            mounted: false,
            work: Rect::NOTHING,
            scale: 1.,
            relocate: None,
            focus,
            focus_task: None,
            modified: None,
            error: None,
            pasting_text: false,
        })
    }

    fn save(&mut self, store: &mut Store, hang: bool) -> io::Result<()> {
        store.change(|lib| {
            if let Some(item) = lib.get_mut(self.id) {
                item.text.clone_from(&self.text);
                item.color = self.color;
                lib.stickies.insert(self.id, self.data.clone());
                if hang {
                    lib.hang_sticky(self.id);
                }
            }
        })?;
        self.modified = None;
        Ok(())
    }

    fn changed(&mut self) {
        self.modified = Some(Instant::now());
    }
    fn warn(&mut self, error: impl ToString) {
        self.error = Some((error.to_string(), Instant::now() + Duration::from_secs(4)));
    }

    fn render(&mut self, ctx: &Context, store: &mut Store) -> bool {
        let close = ctx.input(|i| i.viewport().close_requested());
        if close {
            ctx.send_viewport_cmd(View::CancelClose);
        }
        if self.focus {
            ctx.send_viewport_cmd(View::Minimized(false));
            ctx.send_viewport_cmd(View::Focus);
        }
        let (pos, size) = ctx.input(|i| {
            let v = i.viewport();
            (v.outer_rect.map(|r| r.min), v.inner_rect.map(|r| r.size()))
        });
        if let Some(target) = self.relocate.take() {
            ctx.send_viewport_cmd(View::Minimized(false));
            ctx.send_viewport_cmd(View::InnerSize(target.size()));
            ctx.send_viewport_cmd(View::OuterPosition(
                target.min * screens::to_window(ctx, self.scale),
            ));
            self.data.position = Some(target.min.into());
            self.data.size = Some(target.size().into());
            self.changed();
            ctx.request_repaint();
        } else if let (Some(p), Some(s)) = (pos, size)
            && s.x >= MIN.x - 1.
            && s.y >= MIN.y - 1.
            && p.is_finite()
            && s.is_finite()
            && (self.data.position != Some((p / screens::to_window(ctx, self.scale)).into())
                || self.data.size != Some(s.into()))
        {
            let center = p + s * 0.5;
            if (!self.work.contains(center) || self.scale != screens::native_scale(ctx))
                && let Some(target) = screens::at(ctx, &platform::desktop::displays(ctx), center)
            {
                self.work = target.work;
                self.scale = target.scale;
                self.data.display = Some(target.id);
            }
            // A monitor crossing may arrive one event before the native
            // DPI change. Persist the origin in the destination's units.
            self.data.position = Some((p / screens::to_window(ctx, self.scale)).into());
            self.data.size = Some(s.into());
            self.changed();
        }
        let hang = CentralPanel::default()
            .frame(Frame::NONE)
            .show(ctx, |ui| self.sheet(ui, store))
            .inner
            || close
            || ctx.input(|i| i.modifiers.command && i.key_pressed(Key::W));
        self.focus = false;
        let save = ctx.input(|i| i.modifiers.command && i.key_pressed(Key::S));
        let interval = Duration::from_millis(400);
        let due = self.modified.is_some_and(|t| t.elapsed() >= interval);
        if hang || due || save {
            if let Err(err) = self.save(store, hang) {
                self.modified = None;
                self.warn(format!("未保存 · {err}"));
            } else if hang {
                return true;
            }
        }
        if let Some(t) = self.modified {
            ctx.request_repaint_after(interval.saturating_sub(t.elapsed()));
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pasteable_checklist_has_stable_order() {
        let note = StickyData {
            tasks: vec![
                Task {
                    text: "查资料".into(),
                    done: true,
                },
                Task::default(),
                Task {
                    text: "画草稿".into(),
                    done: false,
                },
            ],
            ..Default::default()
        };
        assert_eq!(contents("周一\n", &note), "周一\n☑ 查资料\n☐ 画草稿");
    }
    #[test]
    fn sticky_respects_its_saved_monitor_including_legacy_positions() {
        let ctx = Context::default();
        let screens = [
            screens::monitor("main", rect(0., 0., 1440., 900.)),
            screens::monitor("other", rect(-1920., 0., 1920., 1080.)),
        ];
        let mut note = StickyData {
            position: Some([-1050., 122.]),
            ..Default::default()
        };
        let saved = saved_display(&ctx, &screens, &note).unwrap();
        assert_eq!(saved.id, "other");
        assert_eq!(bounds(&note, saved.work, 0).min, pos2(-1050., 122.));
        assert!(saved_display(&ctx, &screens[..1], &note).is_none());
        note.display = Some("other".into());
        note.position = Some([1180., 222.]);
        assert_eq!(saved_display(&ctx, &screens, &note).unwrap().id, "other");
        assert!(saved_display(&ctx, &screens[..1], &note).is_none());
    }

    #[test]
    fn sticky_reopens_in_the_current_work_area() {
        let work = rect(-1440., 26., 1440., 780.);
        let note = StickyData {
            position: Some([3580., -9.]),
            size: Some([1240., 960.]),
            ..Default::default()
        };
        assert!(work.contains_rect(bounds(&note, work, 1)));
        assert_ne!(
            bounds(&StickyData::default(), work, 1),
            bounds(&StickyData::default(), work, 0)
        );
    }
    #[test]
    fn relaunch_and_rehang_keep_a_single_note_and_unsaved_changes() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().into()).unwrap();
        store
            .change(|data| {
                data.create_sticky();
            })
            .unwrap();
        let mut notes = Notes::restore(&store);
        let first = &mut notes.papers[0];
        let id = first.id;
        first.text = "整理计划".into();
        first.changed();
        notes.flush(&mut store);
        drop(store);
        let mut next = Store::open(dir.path().into()).unwrap();
        let mut notes = Notes::restore(&next);
        assert_eq!(notes.papers[0].text, "整理计划");
        notes.papers[0].save(&mut next, true).unwrap();
        assert!(Notes::restore(&next).is_empty());
        assert_eq!(next.data.items.len(), 1);
        assert_eq!(next.data.items[0].id, id);
    }
}
