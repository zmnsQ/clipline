//! Coordinates stay in the unscaled document viewport even while pinned.
//! The chooser owns mouse input only for the duration of an explicit edit.
use super::*;

const MIN: Vec2 = Vec2::new(86., 42.);
#[derive(Clone, Copy)]
struct Drag {
    start: Pos2,
    before: Rect,
    kind: Action,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Action {
    Draw,
    Move,
    Resize(i8, i8),
}

fn hit(rect: Rect, point: Pos2) -> Action {
    if !rect.expand(8.).contains(point) {
        return Action::Draw;
    }
    let axis = |v: f32, a: f32, b: f32| {
        if (v - a).abs() <= 8. {
            -1
        } else if (v - b).abs() <= 8. {
            1
        } else {
            0
        }
    };
    match (
        axis(point.x, rect.left(), rect.right()),
        axis(point.y, rect.top(), rect.bottom()),
    ) {
        (0, 0) => Action::Move,
        (x, y) => Action::Resize(x, y),
    }
}

impl Drag {
    fn updated(self, p: Pos2, bounds: Rect) -> Rect {
        let p = bounds.clamp(p);
        let mut r = self.before;
        match self.kind {
            Action::Draw => {
                r = Rect::from_two_pos(self.start, p);
                for i in 0..2 {
                    if r.size()[i] < MIN[i] {
                        let min = if self.start[i] > p[i] {
                            self.start[i] - MIN[i]
                        } else {
                            self.start[i]
                        };
                        r.min[i] = min.clamp(bounds.min[i], bounds.max[i] - MIN[i]);
                        r.max[i] = r.min[i] + MIN[i];
                    }
                }
            }
            Action::Move => {
                r = r.translate((p - self.start).clamp(bounds.min - r.min, bounds.max - r.max));
            }
            Action::Resize(x, y) => {
                for (i, d) in [x, y].into_iter().enumerate() {
                    let delta = p[i] - self.start[i];
                    if d < 0 {
                        r.min[i] = (r.min[i] + delta).clamp(bounds.min[i], r.max[i] - MIN[i]);
                    }
                    if d > 0 {
                        r.max[i] = (r.max[i] + delta).clamp(r.min[i] + MIN[i], bounds.max[i]);
                    }
                }
            }
        }
        r
    }
}

pub(super) struct Selection {
    pub(super) region: Rect,
    drag: Option<Drag>,
    // Before the first gesture, pressing anywhere except a handle draws
    // a new rectangle. An existing clip is movable immediately.
    fresh: bool,
}
impl Selection {
    pub(super) fn new(size: Vec2, previous: Option<Rect>) -> Self {
        Self {
            region: previous.unwrap_or_else(|| {
                Rect::from_center_size((size / 2.).to_pos2(), (size * 0.58).max(MIN))
            }),
            drag: None,
            fresh: previous.is_none(),
        }
    }

    fn action(&self, point: Pos2) -> Action {
        match hit(self.region, point) {
            Action::Move if self.fresh => Action::Draw,
            kind => kind,
        }
    }

    // A busy browser can coalesce a press, motion, and release in one frame.
    // The frame's final pointer position is not the origin of a selection.
    fn track(&mut self, events: &[Event], bounds: Rect) {
        for event in events {
            match *event {
                Event::PointerButton {
                    button: PointerButton::Primary,
                    pressed: true,
                    pos,
                    ..
                } if bounds.contains(pos) => {
                    self.drag = Some(Drag {
                        start: pos,
                        before: self.region,
                        kind: self.action(pos),
                    });
                    self.fresh = false;
                }
                Event::PointerMoved(pos) => {
                    if let Some(drag) = self.drag {
                        self.region = drag.updated(pos, bounds);
                    }
                }
                Event::PointerButton {
                    button: PointerButton::Primary,
                    pressed: false,
                    pos,
                    ..
                } => {
                    if let Some(drag) = self.drag.take() {
                        self.region = drag.updated(pos, bounds);
                    }
                }
                Event::WindowFocused(false) => self.drag = None,
                _ => {}
            }
        }
    }

    pub(super) fn paint(
        &mut self,
        root: &Context,
        id: u64,
        screen: Rect,
        source: Vec2,
        scale: f32,
    ) -> Option<bool> {
        let view = window("晾剪 · 选择网页区域", screen, true)
            .with_transparent(true)
            .with_active(true);
        root.show_viewport_immediate(
            ViewportId::from_hash_of(("web-choose", id)),
            view,
            |ctx, _| {
                let ratio = screens::to_window(ctx, scale);
                if ratio != 1. {
                    ctx.send_viewport_cmd(View::OuterPosition(screen.min * ratio));
                }
                let bounds = Rect::from_min_size(Pos2::ZERO, source);
                let p = ctx.layer_painter(LayerId::background());
                let mut cursor = CursorIcon::Crosshair;
                let intent = ctx.input(|i| {
                    if i.key_pressed(Key::Escape) || i.viewport().close_requested() {
                        return Some(false);
                    }
                    if i.key_pressed(Key::Enter) {
                        return Some(true);
                    }
                    self.track(&i.raw.events, bounds);
                    let current = self.drag.map_or_else(
                        || self.action(i.pointer.interact_pos().unwrap_or(Pos2::ZERO)),
                        |d| d.kind,
                    );
                    cursor = match current {
                        Action::Draw => CursorIcon::Crosshair,
                        Action::Move => CursorIcon::Move,
                        Action::Resize(0, _) => CursorIcon::ResizeVertical,
                        Action::Resize(_, 0) => CursorIcon::ResizeHorizontal,
                        Action::Resize(x, y) if x == y => CursorIcon::ResizeNwSe,
                        _ => CursorIcon::ResizeNeSw,
                    };
                    None
                });
                ctx.set_cursor_icon(cursor);
                let r = self.region;
                let shade = Color32::from_rgba_unmultiplied(12, 24, 50, 116);
                for mask in [
                    Rect::from_min_max(bounds.min, pos2(bounds.right(), r.top())),
                    Rect::from_min_max(pos2(bounds.left(), r.bottom()), bounds.max),
                    Rect::from_min_max(pos2(bounds.left(), r.top()), r.left_bottom()),
                    Rect::from_min_max(r.right_top(), pos2(bounds.right(), r.bottom())),
                ] {
                    p.rect_filled(mask, 0, shade);
                }
                // A nonzero alpha keeps the interior draggable on Windows.
                p.rect_filled(r, 0, Color32::from_black_alpha(2));
                p.rect_stroke(r, 1, Stroke::new(2_f32, BLUE), StrokeKind::Inside);
                for point in [
                    r.left_top(),
                    r.center_top(),
                    r.right_top(),
                    r.right_center(),
                    r.right_bottom(),
                    r.center_bottom(),
                    r.left_bottom(),
                    r.left_center(),
                ] {
                    p.circle_filled(point, 5., BLUE);
                    p.circle_filled(point, 3., WHITE);
                }
                let hint = format!("{} × {}", r.width().round(), r.height().round());
                let size_c = pos2(
                    r.center().x.clamp(56., bounds.right() - 56.),
                    if r.top() > 34. {
                        r.top() - 19.
                    } else {
                        r.top() + 19.
                    },
                );
                p.rect_filled(Rect::from_center_size(size_c, vec2(96., 25.)), 10, INK);
                centered(&p, size_c, &hint, 12., WHITE);
                #[cfg(windows)]
                crate::graphics::present(ctx, true);
                intent
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coalesced_drag_uses_the_press_and_release_coordinates() {
        let size = vec2(1100., 708.);
        let mut sel = Selection::new(size, None);
        let button = |pos, pressed| Event::PointerButton {
            button: PointerButton::Primary,
            pressed,
            pos,
            modifiers: Modifiers::NONE,
        };
        sel.track(
            &[
                button(pos2(135., 111.), true),
                Event::PointerMoved(pos2(249., 171.)),
                button(pos2(640., 377.), false),
                Event::PointerMoved(pos2(88., 57.)),
            ],
            Rect::from_min_size(Pos2::ZERO, size),
        );
        assert_eq!(sel.region, rect(135., 111., 505., 266.));
        assert!(sel.drag.is_none());
    }
    #[test]
    fn drag_inside_edges_reverse_and_corner_never_escape_document() {
        let bounds = rect(0., 0., 820., 420.);
        let before = rect(180., 125., 240., 130.);
        for (start, kind) in [
            (before.center(), Action::Move),
            (before.left_top(), Action::Resize(-1, -1)),
            (before.center_bottom(), Action::Resize(0, 1)),
            (pos2(785., 10.), Action::Draw),
        ] {
            assert_eq!(hit(before, start), kind);
            let drag = Drag {
                start,
                before,
                kind,
            };
            for p in [
                pos2(-90., 800.),
                pos2(51., 18.),
                pos2(1100., -55.),
                start + vec2(0.2, 1.),
            ] {
                let r = drag.updated(p, bounds);
                assert!(bounds.contains_rect(r) && r.width() >= MIN.x && r.height() >= MIN.y);
                if kind == Action::Move {
                    assert_eq!(r.size(), before.size());
                }
            }
        }
    }
}
