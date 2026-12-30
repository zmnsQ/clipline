//! Hit testing and handles use points for the pointer tolerance, source pixels
//! for geometry. Each drag is derived from its start, never from the last frame.
use super::*;
use egui::{CursorIcon, PointerButton};

/// A slow frame may contain the press, multiple moves, a release and more
/// hovering. Hit-test at the button-down position and stop at button-up.
/// PointerState::press_origin is already cleared on a same-frame release.
#[derive(Clone, Copy)]
pub(crate) struct Gesture {
    pub press: Option<Pos2>,
    pub position: Option<Pos2>,
}

impl Gesture {
    pub fn read(i: &egui::InputState) -> Self {
        let mut press = None;
        let mut position = i.pointer.interact_pos();
        for event in &i.events {
            if let egui::Event::PointerButton {
                button: PointerButton::Primary,
                pos,
                pressed,
                ..
            } = event
            {
                if *pressed {
                    press = Some(*pos);
                    position = i.pointer.interact_pos();
                } else {
                    position = Some(*pos);
                }
            }
        }
        Self { press, position }
    }

    pub fn target(self) -> Option<Pos2> {
        self.press.or(self.position)
    }
}

#[derive(Clone, Copy)]
pub(super) struct View {
    pub rect: Rect,
    pub clip: Rect,
    pub size: Vec2,
}
impl View {
    pub fn scale(self) -> f32 {
        self.rect.width() / self.size.x
    }
    pub fn point(self, p: Pos2) -> Pos2 {
        self.rect.min + p.to_vec2() * self.rect.size() / self.size
    }
    pub fn source(self, p: Pos2) -> Pos2 {
        ((p - self.rect.min) * self.size / self.rect.size()).to_pos2()
    }
    fn bounds(self) -> Rect {
        Rect::from_min_size(Pos2::ZERO, self.size)
    }
    pub fn project(self, r: Rect) -> Rect {
        Rect::from_min_max(self.point(r.min), self.point(r.max))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Body,
    Corner(usize),
    Endpoint(usize),
}

impl Part {
    fn cursor(self) -> CursorIcon {
        match self {
            Self::Body => CursorIcon::Grab,
            Self::Endpoint(_) => CursorIcon::Crosshair,
            Self::Corner(0 | 2) => CursorIcon::ResizeNwSe,
            Self::Corner(_) => CursorIcon::ResizeNeSw,
        }
    }
}
#[derive(Clone, Copy)]
pub(super) struct Grab {
    part: Part,
    start: Pos2,
}

fn segment_distance(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let d = b - a;
    let t = ((p - a).dot(d) / d.length_sq().max(f32::EPSILON)).clamp(0., 1.);
    p.distance(a + d * t)
}
fn corners(r: Rect) -> [Pos2; 4] {
    [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
    ]
}

impl Mark {
    pub fn translate(&mut self, d: Vec2) {
        for p in &mut self.points {
            *p += d;
        }
    }
    fn bounds(&self) -> Rect {
        match self.tool {
            Text => Rect::from_min_size(self.points[0], raster::text_size(&self.text, self.weight)),
            Badge => Rect::from_center_size(self.points[0], Vec2::splat(self.weight)),
            Pen => Rect::from_points(&self.points),
            _ => self.rect(),
        }
    }

    // Prefer painted edges and ink over an overlapping shape's empty centre.
    fn hit(&self, p: Pos2, tolerance: f32) -> Option<bool> {
        let r = self.bounds();
        let ink = tolerance + 0.5 * self.weight;
        let hit = match self.tool {
            Text | Mosaic => r.expand(tolerance).contains(p),
            Rectangle => r.signed_distance_to_pos(p).abs() <= ink,
            Ellipse => {
                let d = p - r.center();
                let ratio = (d / (r.size() * 0.5).max(Vec2::splat(0.01))).length();
                if ratio < 0.001 {
                    return Some(false);
                }
                (d - d / ratio).length() <= ink
            }
            Badge => p.distance(self.points[0]) <= ink,
            Arrow => {
                let a = self.points[0];
                let b = self.end();
                segment_distance(p, a, b) <= ink
                    || raster::arrow_head(a, b, self.weight)
                        .windows(2)
                        .any(|s| segment_distance(p, s[0], s[1]) <= ink)
            }
            Pen => {
                r.expand(ink).contains(p)
                    && (p.distance(self.points[0]) <= ink
                        || self
                            .points
                            .windows(2)
                            .any(|s| segment_distance(p, s[0], s[1]) <= ink))
            }
            _ => false,
        };
        if hit {
            Some(true)
        } else if self.tool == Rectangle && r.contains(p)
            || self.tool == Ellipse && ((p - r.center()) / (r.size() * 0.5)).length_sq() < 1.
        {
            Some(false)
        } else {
            None
        }
    }

    fn handles(&self, view: View) -> Vec<(Part, Pos2)> {
        if self.tool == Arrow {
            return vec![
                (Part::Endpoint(0), view.point(self.points[0])),
                (Part::Endpoint(1), view.point(self.end())),
            ];
        }
        let mut r = view.project(self.bounds());
        if self.tool == Pen && self.points.len() == 1 {
            r = r.expand(self.weight * view.scale() * 0.5);
        }
        // Keep the blue selection outline off the ink, particularly for
        // thin rectangles and the top/bottom tangents of an ellipse.
        r = r.expand(3.);
        r = r.expand2(((Vec2::splat(16.) - r.size()) * 0.5).max(Vec2::ZERO));
        corners(r)
            .into_iter()
            .enumerate()
            .map(|(i, p)| (Part::Corner(i), p))
            .collect()
    }

    fn transformed(&self, grab: Grab, pt: Pos2, view: View, shift: bool) -> Mark {
        let mut changed = self.clone();
        let delta = pt - grab.start;
        let r = self.bounds();
        match grab.part {
            Part::Body => {
                let min = -r.min.to_vec2();
                let max = view.size - r.max.to_vec2();
                // Allow moving a partially cropped item without snapping its edges.
                changed.translate(delta.clamp(min.min(Vec2::ZERO), max.max(Vec2::ZERO)));
            }
            Part::Endpoint(index) => {
                let other = self.points[1 - index];
                let to = view.bounds().clamp(self.points[index] + delta);
                changed.points = vec![other];
                changed.drag(to, shift, view.size);
                if index == 0 {
                    changed.points.reverse();
                }
            }
            Part::Corner(i) => {
                let min = 2. / view.scale();
                let fixed = corners(r)[(i + 2) % 4];
                let old = corners(r)[i] - fixed;
                let mut new = view.bounds().clamp(fixed + old + delta) - fixed;
                match self.tool {
                    Badge | Text => {
                        let ratio = (new.dot(old) / old.length_sq().max(1.)).max(0.);
                        changed.weight = (self.weight * ratio).clamp(
                            6. / view.scale(),
                            (256. / view.scale()).min(768.).max(6. / view.scale()),
                        );
                        let size = changed.bounds().size();
                        let min = fixed
                            - vec2(
                                if i == 0 || i == 3 { size.x } else { 0. },
                                if i < 2 { size.y } else { 0. },
                            );
                        changed.points[0] = if self.tool == Badge {
                            min + size * 0.5
                        } else {
                            min
                        };
                    }
                    Pen if self.points.len() == 1 => {
                        let dir = vec2(
                            if i == 0 || i == 3 { -1. } else { 1. },
                            if i < 2 { -1. } else { 1. },
                        );
                        changed.weight =
                            (self.weight + delta.dot(dir)).clamp(1., (128. / view.scale()).max(1.));
                    }
                    _ => {
                        for axis in 0..2 {
                            if old[axis] != 0. && old[axis].signum() * new[axis] < min {
                                new[axis] = old[axis].signum() * min;
                            }
                        }
                        if shift && self.tool != Pen {
                            new = vec2(new.x.signum(), new.y.signum()) * new.abs().min_elem();
                        }
                        for (p, q) in changed.points.iter_mut().zip(&self.points) {
                            for axis in 0..2 {
                                if old[axis].abs() > f32::EPSILON {
                                    p[axis] = fixed[axis]
                                        + (q[axis] - fixed[axis]) * new[axis] / old[axis];
                                }
                            }
                        }
                    }
                }
            }
        }
        changed
    }
}

impl Layers {
    fn hit(&self, pt: Pos2, view: View, tool: Option<Tool>) -> Option<(usize, Part)> {
        if tool == Some(Crop) {
            return None;
        }
        if let Some(i) = self.selected {
            let m = self.marks.get(i)?;
            if let Some((part, _)) = m
                .handles(view)
                .into_iter()
                .filter(|(_, p)| pt.distance(*p) <= 7.)
                .min_by(|a, b| pt.distance_sq(a.1).total_cmp(&pt.distance_sq(b.1)))
            {
                return Some((i, part));
            }
        }
        let mut inside = None;
        for (i, m) in self.marks.iter().enumerate().rev() {
            if matches!(tool, Some(Text | Badge)) && tool != Some(m.tool) && self.selected.is_none()
            {
                continue;
            }
            match m.hit(view.source(pt), 5. / view.scale()) {
                Some(true) => return Some((i, Part::Body)),
                Some(false) if inside.is_none() => inside = Some((i, Part::Body)),
                _ => {}
            }
        }
        inside
    }

    pub fn claims(&self, pt: Pos2, view: View, tool: Option<Tool>) -> bool {
        self.drag.is_some() || self.draft.is_some() || self.hit(pt, view, tool).is_some()
    }

    pub fn input(
        &mut self,
        ctx: &Context,
        view: View,
        gesture: Gesture,
        allowed: bool,
        tool: Option<Tool>,
        style: (Color, f32),
    ) -> bool {
        let (down, double_click, shift, override_hit) = ctx.input(|i| {
            (
                i.pointer.primary_down(),
                i.pointer.button_double_clicked(PointerButton::Primary),
                i.modifiers.shift,
                i.modifiers.alt,
            )
        });
        let Some(pt) = gesture.target() else {
            if !down && self.drawing() {
                self.commit();
            }
            return false;
        };
        let source = |at| view.bounds().clamp(view.source(view.clip.clamp(at)));
        let mut picked = false;
        if allowed && !self.drawing() {
            let hit = if override_hit {
                None
            } else {
                self.hit(pt, view, tool)
            };
            if let Some((_, part)) = hit {
                ctx.set_cursor_icon(part.cursor());
            }
            if let Some(origin) = gesture.press {
                if self.typing() {
                    if !self.field.is_some_and(|r| r.contains(pt)) {
                        self.commit();
                        ctx.request_repaint();
                    }
                    return false;
                }
                let start = source(origin);
                if let Some((i, part)) = hit {
                    self.selected = Some(i);
                    self.drag = Some(Grab { part, start });
                    picked = true;
                } else if let Some(tool) = tool {
                    self.start(tool, start, style.0, style.1);
                } else {
                    self.escape();
                }
                ctx.request_repaint();
            }
        }
        let pos = source(gesture.position.unwrap_or(pt));
        if let Some(grab) = self.drag {
            let m = self.current().unwrap();
            if self.draft.is_some() || pos.distance(grab.start) * view.scale() > 2. {
                self.draft = Some(m.transformed(grab, pos, view, shift));
                ctx.set_cursor_icon(if grab.part == Part::Body {
                    CursorIcon::Grabbing
                } else {
                    grab.part.cursor()
                });
            }
            if !down {
                self.drag = None;
                if self.draft.is_none() && double_click && self.current().unwrap().tool == Text {
                    self.draft = self.current().cloned();
                    self.focus = true;
                } else {
                    self.commit();
                }
                ctx.request_repaint();
            }
        } else if self.creating
            && let Some(m) = &mut self.draft
        {
            m.drag(pos, shift, view.size);
            if !down {
                self.creating = false;
                if m.tool != Crop || !m.valid() {
                    self.commit();
                }
                ctx.request_repaint();
            }
        }
        picked
    }

    pub fn paint(&mut self, ui: &mut Ui, image: &RgbaImage, view: View, include_committed: bool) {
        let p = ui.painter().with_clip_rect(view.clip);
        let hidden = self.hidden();
        // The full editor already has committed text in its canvas texture.
        // Only the active draft needs a separate GPU texture there.
        let draft_index = if include_committed {
            self.marks.len()
        } else {
            0
        };
        self.labels
            .truncate(draft_index + usize::from(self.draft.is_some()));
        let mut draw = |index: usize, m: &Mark| {
            if m.tool == Text {
                if self.labels.len() <= index {
                    self.labels.resize_with(index + 1, Default::default);
                }
                self.labels[index].paint(&p, m, view);
            } else {
                preview(&p, image, m, view);
            }
        };
        if include_committed {
            for (i, m) in self.marks.iter().enumerate() {
                if Some(i) != hidden {
                    draw(i, m);
                }
            }
        }
        if let Some(m) = &mut self.draft {
            if m.tool == Text && self.drag.is_none() && ui.is_enabled() {
                self.field = Some(lettering::input(ui, view, m, &mut self.focus));
            }
            draw(draft_index, m);
        }
        if self.selected.is_some() && (!self.typing() || self.drag.is_some()) {
            let m = self.draft.as_ref().or_else(|| self.current()).unwrap();
            let handles = m.handles(view);
            let p = ui.painter().with_clip_rect(view.clip.expand(6.));
            if m.tool != Arrow {
                let bounds = Rect::from_two_pos(handles[0].1, handles[2].1);
                p.rect_stroke(
                    bounds,
                    1,
                    Stroke::new(2.5_f32, Color::from_white_alpha(175)),
                    StrokeKind::Middle,
                );
                p.rect_stroke(bounds, 1, Stroke::new(1_f32, BLUE), StrokeKind::Middle);
            }
            for (_, q) in handles {
                p.circle_filled(q, 5., Color::WHITE);
                p.circle_stroke(q, 4., Stroke::new(1.6_f32, BLUE));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scaled_view() -> View {
        let rect = Rect::from_min_size(pos2(-32., -19.), vec2(800., 480.));
        View {
            rect,
            clip: rect,
            size: vec2(1600., 960.),
        }
    }

    #[test]
    fn hit_drag_and_resize_every_kind_in_retina_coordinates() {
        let view = scaled_view();
        let origin = pos2(312., 247.);
        for tool in [Text, Badge, Rectangle, Ellipse, Arrow, Pen, Mosaic] {
            let mut layers = Layers::default();
            layers.start(tool, origin, COLORS[4], 36.);
            if let Some(m) = &mut layers.draft {
                if tool == Text {
                    m.text = "示例 Ab".into();
                } else {
                    m.drag(origin + vec2(230., 134.), false, view.size);
                }
                layers.commit();
            }
            let m = &layers.marks[0];
            let r = m.bounds();
            let p = view.point(r.center());
            assert_eq!(layers.hit(p, view, None), Some((0, Part::Body)), "{tool:?}");
            let source = view.source(p);
            let next = source + vec2(54., 130.);
            let moved = m.transformed(
                Grab {
                    part: Part::Body,
                    start: source,
                },
                next,
                view,
                false,
            );
            assert!((moved.points[0] - (origin + vec2(54., 130.))).length() < 0.01);
            layers.selected = Some(0);
            let handles = m.handles(view);
            for (part, pt) in handles {
                assert_eq!(layers.hit(pt, view, None), Some((0, part)), "{tool:?}");
                let start = view.source(pt);
                let d = (start - r.center()).normalized() * 17.;
                let resized = m.transformed(Grab { part, start }, start + d, view, false);
                assert!(resized.valid());
                if let Part::Endpoint(i) = part {
                    assert_eq!(resized.points[1 - i], m.points[1 - i]);
                    assert!(resized.points[i].distance(m.points[i] + d) < 0.01);
                } else {
                    assert!(resized.bounds().width() > r.width(), "{tool:?}");
                }
            }
        }
    }
}
