//! Only a primary press directly on exposed twine starts a pull. The material
//! coordinate, mouse offset and owner stay fixed until release.
use super::string::{Line, N};
use egui::*;

#[derive(Default)]
pub(crate) struct Tug {
    held: Option<Grip>,
    hot: Option<f32>,
    native: Option<Pos2>,
}

#[derive(Clone, Copy)]
struct Grip {
    x: f32,
    press: Pos2,
    shift: Vec2,
    rect: Rect,
}

fn point(r: Rect, line: &Line, x: f32) -> Pos2 {
    let t = x / r.width().max(1.);
    r.min + vec2(x, r.height() * (0.07 + 3.31 * t * (1. - t))) + line.shift(x)
}

// Search the actual deformed curve, including horizontal movement. This is
// small and constant cost, and avoids a wide bounding box over the cards.
pub(super) fn nearest(r: Rect, line: &Line, pos: Pos2) -> (f32, f32) {
    let dx = r.width() / N as f32;
    let mut prev = point(r, line, 0.);
    let mut best = (0., f32::INFINITY);
    for i in 0..N {
        let x = dx * i as f32;
        let next = point(r, line, x + dx);
        let d = next - prev;
        let f = ((pos - prev).dot(d) / d.length_sq().max(0.01)).clamp(0., 1.);
        let dist = pos.distance_sq(prev + f * d);
        if dist < best.1 {
            best = (x + dx * f, dist);
        }
        prev = next;
    }
    (best.0, best.1.sqrt())
}

impl Tug {
    pub(crate) fn held(&self) -> bool {
        self.held.is_some()
    }
    pub(super) fn native_cursor(&mut self, pos: Option<Pos2>) {
        self.native = pos;
    }
    pub(crate) fn input(
        &mut self,
        ui: &Ui,
        rect: Rect,
        line: &mut Line,
        allowed: bool,
        limit: f32,
        blocked: impl Fn(Pos2) -> bool,
    ) {
        let ctx = ui.ctx();
        let (pressed, down, cursor, cancel) = ctx.input(|i| {
            (
                i.pointer
                    .button_pressed(PointerButton::Primary)
                    .then(|| i.pointer.press_origin())
                    .flatten(),
                i.pointer.primary_down(),
                i.pointer.latest_pos(),
                i.key_pressed(Key::Escape)
                    || i.events
                        .iter()
                        .any(|ev| matches!(ev, Event::WindowFocused(false))),
            )
        });
        let cursor = self.native.take().or(cursor);
        let allowed = allowed && ui.is_enabled() && !cancel && crate::motion::enabled(ctx);
        if !allowed || !down || pressed.is_some() || self.held.is_some_and(|g| g.rect != rect) {
            self.held = None;
        }
        self.hot = None;
        if allowed
            && self.held.is_none()
            && let Some(p) = pressed.or(cursor)
            && (pressed.is_some() || !down)
            && ui.clip_rect().contains(p)
            && !blocked(p)
        {
            let (x, distance) = nearest(rect, line, p);
            if distance <= 6.5 && x > 10. && x < rect.width() - 10. {
                self.hot = Some(x);
                if pressed.is_some() && down {
                    self.held = Some(Grip {
                        x,
                        press: p,
                        shift: line.shift(x),
                        rect,
                    });
                }
            }
        }
        let pull = self.held.map(|g| {
            let d = cursor.unwrap_or(g.press) - g.press + g.shift;
            (g.x, d.clamp(vec2(-90., -20.), vec2(90., limit.max(0.))))
        });
        line.pull(pull);
        if self.held() {
            ctx.set_cursor_icon(CursorIcon::Grabbing);
        } else if self.hot.is_some() {
            ctx.set_cursor_icon(CursorIcon::Grab);
        }
    }
    pub(crate) fn paint(&self, p: &Painter, rect: Rect, line: &Line) -> Option<Rect> {
        if let Some(x) = self.held.map(|g| g.x).or(self.hot) {
            let center = point(rect, line, x);
            let r = if self.held() { 6.5 } else { 4.5 };
            p.circle_filled(center, r + 4., crate::art::BLUE.gamma_multiply(0.18));
            p.circle_filled(center, r, crate::art::WHITE);
            p.circle_filled(center, r - 1.7, crate::art::BLUE);
            // On Windows the native hit shape also clips the blue halo.
            Some(Rect::from_center_size(center, Vec2::splat(2. * (r + 4.5))))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_keeps_its_owner_until_released_or_cancelled() {
        let ctx = Context::default();
        let line_rect = Rect::from_min_size(pos2(0., 21.), vec2(1200., 38.));
        let mut line = Line::default();
        let mut tug = Tug::default();
        let rope = pos2(602., 55.);
        let card = pos2(609., 100.);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let mut frame = |events: Vec<Event>| {
            let _ = ctx.run(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        tug.input(ui, line_rect, &mut line, true, 145., |p| p.y > 61.);
                        line.update(ui.input(|i| i.time), 1200., &[], None);
                    });
                },
            );
            tug.held()
        };
        assert!(!frame(vec![button(card, true), Event::PointerMoved(rope)]));
        assert!(!frame(vec![button(rope, false)]));
        assert!(frame(vec![button(rope, true)]));
        assert!(frame(vec![Event::PointerMoved(card)]));
        assert!(!frame(vec![Event::WindowFocused(false)]));
        assert!(!frame(vec![
            Event::WindowFocused(true),
            Event::PointerMoved(rope)
        ]));
        assert!(!frame(vec![button(rope, false)]));
        // Let the displaced line return before pressing at its old coordinate.
        for _ in 0..180 {
            assert!(!frame(vec![]));
        }
        assert!(frame(vec![button(rope, true)]));
        assert!(!frame(vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]));
        assert!(!frame(vec![button(rope, false)]));
        crate::motion::set_enabled(&ctx, false);
        assert!(!frame(vec![button(rope, true)]));
    }

    #[test]
    fn hit_testing_follows_material_and_protects_the_rotated_corner() {
        let mut line = Line::default();
        let rect = Rect::from_min_size(pos2(80., 148.), vec2(1200., 46.));
        line.pull(Some((516., vec2(75., 90.))));
        for i in 0..180 {
            line.update(i as f64 / 60., 1200., &[], None);
        }
        let tip = point(rect, &line, 516.);
        let (x, distance) = nearest(rect, &line, tip);
        assert!((x - 516.).abs() < 0.1 && distance < 0.1);
        let r = Rect::from_center_size(pos2(425., 328.), vec2(212., 180.));
        let corner =
            r.center_top() + emath::Rot2::from_angle(0.18) * (r.left_top() - r.center_top());
        assert!(!r.contains(corner));
        let paper = crate::card::Paper::new(r, 0.18);
        assert!(paper.covers(corner));
        assert!(paper.covers(r.center_top() - vec2(0., 25.)));
        assert!(!paper.covers(r.center_top() - vec2(65., 36.)));
        // A loaded line can run just three points above a card. Protect
        // the edge only when the paper has actually been lifted into it.
        let p = r.center_top() + vec2(36., -3.);
        assert!(!crate::card::Paper::new(r, -0.02).covers(p));
        assert!(crate::card::Paper::new(r.translate(vec2(0., -3.)), -0.02).covers(p));
    }
}
