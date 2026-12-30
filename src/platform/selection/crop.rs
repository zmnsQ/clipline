use super::*;
use crate::editor::quick::Quick;

#[derive(Clone, Copy)]
enum Drag {
    Start(Pos2),
    Move(Rect, Pos2),
    Resize(Rect, Vec2),
}

fn handles(r: Rect) -> impl Iterator<Item = (Pos2, Vec2)> {
    [-1., 0., 1.].into_iter().flat_map(move |y| {
        [-1., 0., 1.].into_iter().filter_map(move |x| {
            let dir = vec2(x, y);
            (dir != Vec2::ZERO).then_some((r.center() + r.size() * 0.5 * dir, dir))
        })
    })
}

fn direction(r: Rect, pt: Pos2) -> Option<Vec2> {
    handles(r)
        .filter(|(at, _)| at.distance(pt) <= 8.)
        .min_by(|(a, _), (b, _)| a.distance_sq(pt).total_cmp(&b.distance_sq(pt)))
        .map(|(_, v)| v)
}

impl Drag {
    fn update(self, pt: Pos2, screen: Rect) -> Rect {
        let pt = screen.clamp(pt);
        match self {
            Self::Start(start) => Rect::from_two_pos(start, pt),
            Self::Move(r, start) => r.translate((pt - start).clamp(
                screen.min - r.min,
                (screen.max - r.max).max(screen.min - r.min),
            )),
            Self::Resize(mut r, v) => {
                for a in 0..2 {
                    if v[a] < 0. {
                        r.min[a] = pt[a].min(r.max[a] - 2.).max(screen.min[a]);
                    }
                    if v[a] > 0. {
                        r.max[a] = pt[a].max(r.min[a] + 2.).min(screen.max[a]);
                    }
                }
                r
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Crop {
    pub area: Option<Rect>,
    drag: Option<Drag>,
}

impl Crop {
    pub fn adjusting(&self) -> bool {
        self.drag.is_some()
    }

    pub fn interact(&mut self, ctx: &Context, screen: Rect, quick: &Quick, gesture: &mut Gesture) {
        let down = ctx.input(|i| i.pointer.primary_down());
        let Some(pt) = gesture.target() else {
            if !down {
                self.drag = None;
            }
            return;
        };
        if self.drag.is_none() {
            if let Some(area) = self.area {
                if quick.on_bar(ctx.screen_rect(), area, pt) || quick.drawing() {
                    return;
                }
                if let Some(dir) = direction(area, pt) {
                    ctx.set_cursor_icon(if dir.x == 0. {
                        CursorIcon::ResizeVertical
                    } else if dir.y == 0. {
                        CursorIcon::ResizeHorizontal
                    } else if dir.x == dir.y {
                        CursorIcon::ResizeNwSe
                    } else {
                        CursorIcon::ResizeNeSw
                    });
                    if gesture.press.is_some() {
                        self.drag = Some(Drag::Resize(area, dir));
                    }
                } else if area.contains(pt) {
                    if quick.moving() {
                        ctx.set_cursor_icon(CursorIcon::Grab);
                        if gesture.press.is_some() {
                            self.drag = Some(Drag::Move(area, pt));
                        }
                    }
                } else if gesture.press.is_some() {
                    self.drag = Some(Drag::Start(screen.clamp(pt)));
                }
            } else if gesture.press.is_some() {
                self.drag = Some(Drag::Start(screen.clamp(pt)));
            }
        }
        if let Some(drag) = self.drag {
            // A crop completed in one frame mustn't also start a mark.
            gesture.press = None;
            let r = drag.update(gesture.position.unwrap_or(pt), screen);
            if matches!(drag, Drag::Move(..)) {
                ctx.set_cursor_icon(CursorIcon::Grabbing);
            }
            self.area = Some(r);
            if !down {
                self.drag = None;
                if r.width() < 2. || r.height() < 2. {
                    self.area = None;
                }
                ctx.request_repaint();
            }
        }
    }

    pub fn paint(&self, paint: &Painter, rect: Rect, area: Rect, w: u32, h: u32) {
        for shade in [
            Rect::from_min_max(rect.min, pos2(rect.right(), area.top())),
            Rect::from_min_max(pos2(rect.left(), area.bottom()), rect.max),
            Rect::from_min_max(pos2(rect.left(), area.top()), area.left_bottom()),
            Rect::from_min_max(area.right_top(), pos2(rect.right(), area.bottom())),
        ] {
            paint.rect_filled(shade, 0, Color32::from_black_alpha(113));
        }
        paint.rect_stroke(area, 0, Stroke::new(1.55_f32, ACCENT), StrokeKind::Outside);
        if !self.adjusting() {
            for (at, _) in handles(area) {
                paint.circle_filled(at, 4., Color32::WHITE);
                paint.circle_stroke(at, 3.6, Stroke::new(1.5_f32, ACCENT));
            }
        }
        let tip = pos2(
            (area.left() + 57.).clamp(rect.left() + 70., rect.right() - 70.),
            if area.top() >= 44. {
                area.top() - 23.
            } else {
                area.top() + 24.
            },
        );
        if self.adjusting() || area.top() >= 44. {
            label(paint, tip, &format!("{w} × {h}"));
        }
    }
}

// Sample native pixels directly, including when a large display required
// a downsampled preview. Only the 11×11 neighborhood is read.
pub(super) fn lens(p: &Painter, area: Rect, screen: Rect, at: Pos2, image: &RgbaImage) {
    let size = vec2(108., 134.);
    let origin = pos2(
        if at.x + size.x + 32. < area.right() {
            at.x + 22.
        } else {
            at.x - size.x - 22.
        },
        if at.y + size.y + 32. < area.bottom() {
            at.y + 22.
        } else {
            at.y - size.y - 22.
        },
    );
    let r = Rect::from_min_size(
        origin.clamp(area.min, (area.max - size).max(area.min)),
        size,
    );
    let c = r.min + Vec2::splat(54.);
    let xy = (at - screen.min) / screen.size() * vec2(image.width() as f32, image.height() as f32);
    p.rect_filled(r, 12, Color32::from_black_alpha(224));
    let sample = |dx: i32, dy: i32| {
        let x = (xy.x.floor() as i32 + dx).clamp(0, image.width() as i32 - 1);
        let y = (xy.y.floor() as i32 + dy).clamp(0, image.height() as i32 - 1);
        let [r, g, b, _] = image.get_pixel(x as u32, y as u32).0;
        Color32::from_rgb(r, g, b)
    };
    for y in -5..=5 {
        for x in -5..=5 {
            let cell = Rect::from_center_size(c + vec2(x as f32, y as f32) * 9., Vec2::splat(9.));
            p.rect_filled(cell, 0, sample(x, y));
            if x == 0 || y == 0 {
                p.rect_filled(cell, 0, ACCENT.gamma_multiply(0.25));
            }
        }
    }
    let pixel = Rect::from_center_size(c, Vec2::splat(9.));
    p.rect_stroke(
        pixel,
        0,
        Stroke::new(2_f32, Color32::BLACK),
        StrokeKind::Outside,
    );
    p.rect_stroke(pixel, 0, Stroke::new(1.5_f32, ACCENT), StrokeKind::Outside);
    let color = sample(0, 0);
    p.circle_filled(c + vec2(-36., 64.), 5., color);
    p.circle_stroke(c + vec2(-36., 64.), 5., Stroke::new(1_f32, Color32::GRAY));
    p.text(
        c + vec2(9., 64.),
        Align2::CENTER_CENTER,
        format!("#{:02X}{:02X}{:02X}", color.r(), color.g(), color.b()),
        FontId::proportional(13.),
        Color32::WHITE,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn eight_handles_and_move_never_leave_the_display() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1440., 900.));
        let selection = Rect::from_min_max(pos2(140., 210.), pos2(720., 510.));
        assert_eq!(handles(selection).count(), 8);
        for (pt, dir) in handles(selection) {
            assert_eq!(direction(selection, pt), Some(dir));
            let r = Drag::Resize(selection, dir).update(pt + dir * 10000., screen);
            assert!(screen.contains_rect(r) && r.contains_rect(selection));
            let r = Drag::Resize(selection, dir).update(pt - dir * 10000., screen);
            assert!(r.width() >= 2. && r.height() >= 2.);
        }
        let r = Drag::Move(selection, selection.center()).update(pos2(1550., 914.), screen);
        assert_eq!(r.max, screen.max);
        assert_eq!(r.size(), selection.size());
    }
}
