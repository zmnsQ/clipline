//! The bag stores original paths, not copies or history records. The owner
//! viewport is the only surface that may arm or consume a drop action.
use super::*;
use std::{collections::HashSet, path::PathBuf};

const DWELL: f64 = 0.60;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Drop {
    Line,
    Bag,
    Convert,
    Cancel,
}

#[derive(Clone, Copy)]
struct Choices {
    bag: Rect,
    convert: Rect,
    bridge: Rect,
}

impl Choices {
    fn new(pet: Pos2, screen: Rect) -> Self {
        let row = panel(pet, screen, vec2(188., 38.));
        Self {
            bag: Rect::from_min_size(row.min, vec2(90., 38.)),
            convert: Rect::from_min_max(row.max - vec2(90., 38.), row.max),
            bridge: row.union(Rect::from_center_size(pet, vec2(118., 120.))),
        }
    }

    fn action(self, at: Pos2) -> Option<Drop> {
        let inside = |r: Rect| {
            let mid = r.shrink2(vec2(r.height() / 2., 0.));
            let x = at.x.clamp(mid.left(), mid.right());
            at.distance(pos2(x, r.center().y)) <= r.height() / 2.
        };
        if inside(self.bag) {
            Some(Drop::Bag)
        } else if inside(self.convert) {
            Some(Drop::Convert)
        } else {
            None
        }
    }
}

// Never clamp a large chooser on top of the pet. Flip below, or use the
// inside edge of the monitor when the companion window is a short strip.
fn panel(c: Pos2, bounds: Rect, size: Vec2) -> Rect {
    let bounds = bounds.shrink(5.);
    let half = size.min(bounds.size().max(Vec2::ZERO)) / 2.;
    let gap = half.y + 71.;
    let center = if c.y - gap - half.y >= bounds.top() {
        c - vec2(0., gap)
    } else if c.y + gap + half.y <= bounds.bottom() {
        c + vec2(0., gap)
    } else {
        let side = if c.x < bounds.center().x { 1. } else { -1. };
        c + vec2(side * (half.x + 71.), 0.)
    };
    let min = bounds.min + half;
    Rect::from_center_size(center.clamp(min, (bounds.max - half).max(min)), half * 2.)
}

struct Formats {
    files: Vec<PathBuf>,
    targets: Vec<&'static str>,
}

#[derive(Default)]
pub(super) struct Relay {
    files: Vec<PathBuf>,
    since: Option<f64>,
    choices: Option<Choices>,
    formats: Option<Formats>,
    bag: Option<Rect>,
    bubble: Option<Rect>,
    clear_until: f64,
    clear_bridge: Option<Rect>,
    cancelled: bool,
    left_menu: bool,
    owner: Option<ViewportId>,
}

impl Relay {
    pub(super) fn busy(&self) -> bool {
        self.since.is_some() || self.formats.is_some() || !self.files.is_empty()
    }

    pub(super) fn contains(&self, p: Pos2) -> bool {
        [self.bag, self.bubble, self.clear_bridge]
            .into_iter()
            .flatten()
            .any(|r| r.contains(p))
    }

    pub(super) fn close_panels(&mut self) {
        self.reset_drag();
        self.owner = None;
        self.bubble = None;
        self.bag = None;
        self.clear_bridge = None;
        self.clear_until = 0.;
        self.formats = None;
    }

    fn reset_drag(&mut self) {
        self.since = None;
        self.choices = None;
        self.cancelled = false;
        self.left_menu = false;
    }

    fn observe(&mut self, now: f64, pt: Option<Pos2>, on_pet: bool) {
        let within = self
            .choices
            .is_some_and(|m| pt.is_some_and(|p| m.bridge.contains(p)));
        if !on_pet && !within {
            self.left_menu |= self.choices.is_some();
            self.since = None;
            self.choices = None;
        } else if !self.cancelled && self.formats.is_none() && self.files.is_empty() {
            self.since.get_or_insert(now);
        }
    }

    fn reveal(&mut self, now: f64, c: Pos2, screen: Rect) {
        if self.since.is_some_and(|t| now - t >= DWELL) {
            self.choices = Some(Choices::new(c, screen));
        }
    }

    fn release(&self, pt: Option<Pos2>, on_pet: bool) -> Drop {
        if self.cancelled {
            return Drop::Cancel;
        }
        if let Some(menu) = self.choices {
            if let Some(action) = pt.and_then(|p| menu.action(p)) {
                return action;
            }
            if !on_pet {
                return Drop::Cancel;
            }
        }
        if !on_pet && self.left_menu {
            return Drop::Cancel;
        }
        if on_pet && !self.files.is_empty() {
            Drop::Bag
        } else if pt.is_some_and(|p| self.contains(p) && !on_pet) {
            Drop::Cancel
        } else {
            Drop::Line
        }
    }

    fn collect(&mut self, paths: Vec<PathBuf>) {
        let mut seen: HashSet<_> = self.files.iter().cloned().collect();
        self.files
            .extend(paths.into_iter().filter(|p| seen.insert(p.clone())));
    }

    fn clear(&mut self) {
        *self = Self::default();
    }
}

fn originals(files: &[DroppedFile]) -> Option<Vec<PathBuf>> {
    files
        .iter()
        .map(|f| {
            f.path
                .as_deref()?
                .to_str()
                .and_then(history::local_file)
                .map(PathBuf::from)
        })
        .collect()
}

impl App {
    #[cfg(target_os = "linux")]
    pub(crate) fn pet_drag_handle(
        &self,
        ctx: &Context,
    ) -> Option<raw_window_handle::RawWindowHandle> {
        if ctx.viewport_id() == ViewportId::from_hash_of("clipline-companion") {
            self.desk.pet_window.as_ref()?.raw_handle()
        } else {
            None
        }
    }

    /// True means the gesture was consumed. Off-pet drops keep their
    /// existing route to the line, even while the bag is open.
    pub(super) fn relay_input(
        &mut self,
        ctx: &Context,
        files: &[DroppedFile],
        pointer: Option<Pos2>,
        hovering: bool,
    ) -> bool {
        let relay = &mut self.desk.relay;
        if self.desk.editing
            || self.desk.picker
            || self.outgoing.active()
            || self.desk.grab.is_some()
        {
            relay.close_panels();
            return false;
        }
        if relay.owner != Some(ctx.viewport_id()) {
            relay.reset_drag();
            relay.owner = Some(ctx.viewport_id());
        }
        if ctx.input(|i| i.key_pressed(Key::Escape))
            && (relay.formats.take().is_some() || relay.since.is_some() || hovering)
        {
            relay.reset_drag();
            relay.cancelled = hovering;
            ctx.request_repaint_of(ViewportId::ROOT);
            return true;
        }
        let on_pet = pointer.is_some_and(|pt| {
            self.desk.player.body.contains(pt) || relay.bag.is_some_and(|r| r.contains(pt))
        });
        if files.is_empty() {
            if hovering {
                relay.observe(self.clock, pointer, on_pet);
                // OS-level drag events may not generate PointerMoved.
                ctx.request_repaint_after(Duration::from_millis(25));
            } else {
                relay.reset_drag();
            }
            return false;
        }
        let action = relay.release(pointer, on_pet);
        relay.reset_drag();
        ctx.request_repaint_of(ViewportId::ROOT);
        match action {
            Drop::Line => return false,
            Drop::Cancel => return true,
            _ => {}
        }
        let Some(paths) = originals(files) else {
            self.error("无法取得全部原文件，请从文件夹重新拖入");
            return true;
        };
        self.desk.play = None;
        self.desk.pat = None;
        if action == Drop::Bag {
            let previous = relay.files.len();
            relay.collect(paths);
            if relay.files.len() == previous {
                self.message("这些文件已在接力袋中");
            }
        } else if paths.iter().any(|p| p.is_dir()) {
            self.error("请直接拖入图片、音频或视频，暂不转换文件夹");
        } else {
            let targets = crate::convert::targets(&paths);
            if targets.is_empty() {
                self.error("没有共同的目标格式，请分批拖入同类图片、音频或视频");
            } else if self.conversion_label().is_some() {
                self.error("正在转格式，请稍后再试");
            } else {
                self.desk.relay.formats = Some(Formats {
                    files: paths,
                    targets,
                });
                ctx.send_viewport_cmd(View::Focus);
            }
        }
        true
    }

    pub(super) fn relay_overlay(
        &mut self,
        ui: &mut Ui,
        c: Pos2,
        pointer: Option<Pos2>,
        hits: &mut Vec<Rect>,
    ) -> bool {
        let ctx = ui.ctx();
        let p = ui.painter();
        let bounds = ctx.screen_rect();
        let now = self.clock;
        let status = self.conversion_label();
        let relay = &mut self.desk.relay;
        relay.bubble = None;
        relay.clear_bridge = None;
        relay.bag = None;
        relay.reveal(now, c, bounds);
        if let Some(menu) = relay.choices {
            hits.push(menu.bridge);
            let focus = pointer.and_then(|pt| menu.action(pt));
            for (area, text, action) in [
                (menu.bag, "接力袋", Drop::Bag),
                (menu.convert, "转格式", Drop::Convert),
            ] {
                pill(p, area, text, focus == Some(action));
            }
            return true;
        }
        if let Some(t) = relay.since {
            let area = panel(c, bounds, vec2(158., 34.));
            pill(p, area, "松手挂上 · 悬停更多", false);
            let start = area.left_bottom() + vec2(19., -3.);
            let fraction = ((now - t) / DWELL).clamp(0., 1.) as f32;
            p.line_segment(
                [start, start + vec2(fraction * (area.width() - 38.), 0.)],
                Stroke::new(2_f32, BLUE),
            );
            if desktop::clips_drawing() {
                rounded_hits(hits, area, 17., ctx.pixels_per_point());
            }
            return true;
        }
        if let Some(formats) = &relay.formats {
            let rows = formats.targets.len().div_ceil(3);
            let area = panel(c, bounds, vec2(270., 69. + 36. * rows as f32));
            relay.bubble = Some(area);
            hits.push(area);
            shadow(p, area, 16);
            p.rect_filled(area, 16, WHITE);
            label(
                p,
                area.min + vec2(14., 18.),
                &format!("转格式 · {} 个文件", formats.files.len()),
                14.,
                INK,
            );
            let cancel = center(area.right() - 31., area.top() + 18., 48., 27.);
            let close = ui
                .interact(cancel, ui.id().with("cancel-format"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            centered(
                p,
                cancel.center(),
                "取消",
                13.,
                if close.hovered() { BLUE } else { SUB },
            );
            let mut selected = None;
            for (i, &target) in formats.targets.iter().enumerate() {
                let button = Rect::from_min_size(
                    area.min + vec2(12. + 83. * (i % 3) as f32, 36. + 36. * (i / 3) as f32),
                    vec2(80., 31.),
                );
                let res = ui
                    .interact(
                        button,
                        ui.id().with(("select-format", target)),
                        Sense::click(),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand);
                let hot = res.hovered();
                p.rect_filled(button, 10, if hot { BLUE } else { FAINT });
                let lossy = crate::convert::lossy(target);
                centered(
                    p,
                    button.center() - vec2(0., if lossy { 6. } else { 0. }),
                    target,
                    12.,
                    if hot { WHITE } else { INK },
                );
                if lossy {
                    centered(
                        p,
                        button.center() + vec2(0., 7.),
                        "可能有损",
                        10.,
                        if hot { WHITE } else { SUB },
                    );
                }
                if res.clicked() {
                    selected = Some(target)
                }
            }
            centered(
                p,
                area.center_bottom() - vec2(0., 17.),
                if formats
                    .targets
                    .iter()
                    .any(|s| matches!(*s, "JPG" | "WebP" | "PNG"))
                {
                    "新文件留在原件旁，不覆盖原件"
                } else {
                    "首次可能下载转换组件，原文件不上传"
                },
                12.,
                SUB,
            );
            if close.clicked() {
                relay.formats = None;
                ctx.request_repaint_of(ViewportId::ROOT);
            } else if let Some(target) = selected {
                let formats = relay.formats.take().unwrap();
                self.start_conversion(ctx, formats.files, target);
                ctx.request_repaint_of(ViewportId::ROOT);
            }
            return true;
        }
        if !relay.files.is_empty() {
            let bag = center(c.x + 24., c.y + 34., 54., 55.);
            relay.bag = Some(bag);
            hits.push(bag);
            let res = ui
                .interact(bag, ui.id().with("relay-bag"), Sense::click_and_drag())
                .on_hover_cursor(CursorIcon::Grab);
            let over = pointer.is_some_and(|pt| bag.contains(pt));
            satchel(p, bag, over || res.dragged());
            if res.drag_started_by(PointerButton::Primary) && !self.outgoing.active() {
                self.outgoing
                    .begin_paths(relay.files.clone(), now, ctx.viewport_id());
                ctx.request_repaint_of(ViewportId::ROOT);
            }
            let bubble = panel(
                c,
                bounds,
                vec2(214., if status.is_some() { 82. } else { 62. }),
            );
            relay.bubble = Some(bubble);
            hits.push(bubble);
            shadow(p, bubble, 16);
            p.rect_filled(bubble, 16, WHITE);
            let title = format!("接力袋 · {} 项", relay.files.len());
            label(p, bubble.min + vec2(12., 17.), &title, 13., INK);
            let bridge = bag.union(bubble);
            if over || (now < relay.clear_until && pointer.is_some_and(|pt| bridge.contains(pt))) {
                relay.clear_until = now + 0.30;
            }
            let clearing = now < relay.clear_until && !self.outgoing.active();
            let clear = center(bubble.right() - 52., bubble.top() + 17., 94., 26.);
            let clicked = if clearing {
                relay.clear_bridge = Some(bridge);
                hits.push(bridge);
                let button = ui
                    .interact(clear, ui.id().with("relay-clear"), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                p.rect_filled(
                    clear,
                    13,
                    if button.hovered() {
                        rgb(0xffe6df)
                    } else {
                        rgb(0xfff4f0)
                    },
                );
                centered(p, clear.center(), "清空并退出", 12., RED);
                ctx.request_repaint_after(Duration::from_millis(90));
                button.clicked()
            } else {
                centered(p, clear.center(), "拖袋子发出", 12., BLUE);
                false
            };
            let names = relay
                .files
                .iter()
                .take(2)
                .filter_map(|f| f.file_name())
                .map(|s| {
                    short(
                        p,
                        &s.to_string_lossy().replace(['\n', '\r'], " "),
                        font(12.),
                        if relay.files.len() > 1 { 86. } else { 188. },
                    )
                })
                .collect::<Vec<_>>()
                .join("、");

            label(p, bubble.min + vec2(12., 42.), &names, 12., SUB);
            if let Some(text) = status {
                label(
                    p,
                    bubble.min + vec2(12., 63.),
                    &short(p, &text, font(12.), 188.),
                    12.,
                    BLUE,
                );
            }
            if clicked {
                relay.clear();
                ctx.request_repaint_of(ViewportId::ROOT);
            }
            return true;
        }
        if let Some(text) = status {
            let area = panel(c, bounds, vec2(215., 34.));
            pill(p, area, &short(p, &text, font(13.), 188.), false);
            if desktop::clips_drawing() {
                rounded_hits(hits, area, 17., ctx.pixels_per_point());
            }
            return true;
        }
        false
    }
}

fn pill(p: &Painter, area: Rect, title: &str, hot: bool) {
    shadow(p, area, 18);
    p.rect_filled(area, 19, if hot { BLUE } else { WHITE });
    p.rect_stroke(
        area,
        19,
        Stroke::new(1.5_f32, if hot { WHITE } else { EDGE }),
        StrokeKind::Inside,
    );
    let symbol = match title {
        "接力袋" => Some("inbox"),
        "转格式" => Some("rotate-ccw"),
        _ => None,
    };
    let offset = if let Some(symbol) = symbol {
        icon(
            p,
            symbol,
            area.center() - vec2(24., 0.),
            16.,
            if hot { WHITE } else { BLUE },
        );
        vec2(10., 0.)
    } else {
        Vec2::ZERO
    };
    centered(
        p,
        area.center() + offset,
        title,
        13.,
        if hot { WHITE } else { INK },
    );
}

fn satchel(p: &Painter, area: Rect, hot: bool) {
    let c = area.center() + vec2(0., 7.);
    let canvas = center(c.x, c.y, 51., 36.);
    shadow(p, canvas, 10);
    let leather = rgb(0xab5829);
    p.rect_stroke(
        center(c.x, c.y - 18., 24., 16.),
        7,
        Stroke::new(4_f32, leather),
        StrokeKind::Inside,
    );
    p.rect_filled(canvas, 10, leather);
    for (offset, color) in [(-3., rgb(0xffe9a5)), (3., WHITE)] {
        p.rect_filled(
            center(c.x + offset, c.y - 11. + offset * 0.5, 34., 22.),
            3,
            color,
        );
    }
    p.rect_filled(
        canvas.translate(vec2(0., 4.)).shrink2(vec2(1., 4.)),
        8,
        if hot { rgb(0xffcb66) } else { GOLD },
    );
    p.line_segment(
        [c - vec2(23., 8.), c + vec2(23., -8.)],
        Stroke::new(2_f32, leather),
    );
    p.rect_filled(center(c.x, c.y - 4., 10., 14.), 4, leather);
    p.circle_filled(c - vec2(0., 1.), 2.2, WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_releasing_in_a_visible_capsule_selects_an_action() {
        let screen = rect(0., 0., 1000., 620.);
        let pet = pos2(300., 345.);
        let mut state = Relay::default();
        state.observe(0., Some(pet), true);
        state.reveal(0.59, pet, screen);
        assert!(state.choices.is_none());
        assert_eq!(state.release(Some(pet), true), Drop::Line);
        state.reveal(0.60, pet, screen);
        let choices = state.choices.unwrap();
        for step in 1..=8 {
            let pt = pet.lerp(choices.bag.center(), step as f32 / 8.);
            state.observe(0.61, Some(pt), false);
            assert!(state.choices.is_some());
        }
        assert_eq!(state.release(Some(choices.bag.center()), false), Drop::Bag);
        assert_eq!(
            state.release(Some(choices.convert.center()), false),
            Drop::Convert
        );
        assert_eq!(
            state.release(Some(choices.convert.min), false),
            Drop::Cancel
        );
        assert_eq!(state.release(Some(pet), true), Drop::Line);
        assert_eq!(state.release(None, false), Drop::Cancel);
        let outside = screen.left_top();
        state.observe(0.8, Some(outside), false);
        assert_eq!(state.release(Some(outside), false), Drop::Cancel);
        assert_eq!(state.release(Some(pet), true), Drop::Line);
        state.reset_drag();
        assert!(state.choices.is_none() && !state.busy());
    }

    #[test]
    fn leaving_before_dwell_resets_the_clock_and_escape_blocks_both_actions() {
        let screen = rect(0., 0., 650., 320.);
        let pet = pos2(100., 200.);
        let mut relay = Relay::default();
        relay.observe(0., Some(pet), true);
        relay.observe(0.5, None, false);
        relay.observe(0.6, Some(pet), true);
        relay.reveal(0.7, pet, screen);
        assert!(relay.choices.is_none());
        relay.cancelled = true;
        assert_eq!(relay.release(Some(pet), true), Drop::Cancel);
        relay.reset_drag();
        assert_eq!(relay.release(Some(pet), true), Drop::Line);
    }

    #[test]
    fn bag_accumulates_in_order_until_explicit_exit_without_touching_originals() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("A.png");
        let b = dir.path().join("B.pdf");
        std::fs::write(&a, b"photo").unwrap();
        std::fs::write(&b, b"document").unwrap();
        let mut relay = Relay::default();
        relay.collect(vec![a.clone()]);
        relay.reset_drag();
        assert_eq!(relay.release(Some(pos2(11., 22.)), true), Drop::Bag);
        assert_eq!(relay.release(Some(pos2(1., 2.)), false), Drop::Line);
        relay.collect(vec![a.clone(), b.clone()]);
        let for_native = relay.files.clone();
        relay.reset_drag();
        assert_eq!(relay.files, for_native);
        assert_eq!(relay.files, vec![a.clone(), b.clone()]);
        relay.clear();
        assert_eq!(relay.release(Some(pos2(11., 22.)), true), Drop::Line);
        assert_eq!(std::fs::read(a).unwrap(), b"photo");
        assert_eq!(std::fs::read(b).unwrap(), b"document");
    }

    #[test]
    fn missing_or_pathless_files_do_not_silently_create_a_partial_bag() {
        let dir = tempfile::tempdir().unwrap();
        let mut batch = vec![DroppedFile {
            path: Some(dir.path().to_owned()),
            ..Default::default()
        }];
        assert!(originals(&batch).is_some());
        batch.push(DroppedFile {
            name: "photo.png".into(),
            bytes: Some(vec![1, 2, 3].into()),
            ..Default::default()
        });
        assert_eq!(originals(&batch), None);
        batch[1].path = Some(dir.path().join("photo.png"));
        assert_eq!(originals(&batch), None);
    }

    #[test]
    fn chooser_fits_short_windows_and_corner_placements() {
        for height in [300., 430., 720.] {
            let screen = rect(0., 0., 890., height);
            for y in [66., height / 2., height - 66.] {
                for x in [60., 445., 830.] {
                    let pet = pos2(x, y);
                    for size in [vec2(188., 38.), vec2(270., 141.), vec2(214., 62.)] {
                        let popup = panel(pet, screen, size);
                        assert!(screen.contains_rect(popup));
                        assert!(!popup.intersects(Rect::from_center_size(pet, 2. * PET_EDGE)));
                    }
                }
            }
        }
    }
}
