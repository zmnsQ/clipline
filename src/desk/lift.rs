//! A catch claims the press while the last airborne pose is still visible.
//! After that, the pointer owns only the pet until release or cancellation.
use super::{carry::Carry, string::Line, *};
use crate::motion::smooth;

pub(super) struct Lift {
    body: Carry,
    mirror: bool,
    caught: Option<f64>,
    last: Pos2,
    previous: Option<usize>,
}

impl Lift {
    pub(super) fn pick(now: f64, press: Pos2, center: Pos2, angle: f32) -> Self {
        Self {
            body: Carry::new(now, press, center, Vec2::ZERO, angle),
            mirror: false,
            caught: None,
            last: press,
            previous: None,
        }
    }
}

impl Desk {
    pub(super) fn lift(&mut self, now: f64, hand: Lift, ctx: &Context) {
        if self.visits.active() {
            self.visits.interrupt(now);
        }
        self.grab = Some(hand);
        self.pet_press = None;
        self.picker = false;
        self.pat = None;
        self.greeting = None;
        self.play = None;
        self.destination = None;
        self.check_at = 0.;
        ctx.request_repaint();
    }

    pub(super) fn catch(&mut self, ctx: &Context, now: f64) {
        let Some(press) = ctx.input(|i| {
            if !i.pointer.primary_down() || i.key_pressed(Key::Escape) {
                return None;
            }
            i.events.iter().rev().find_map(|e| match e {
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    ..
                } => Some(*pos),
                _ => None,
            })
        }) else {
            return;
        };
        if self.player.body.contains(press)
            && let Some((at, angle, velocity, mirror)) = self.visits.catching(press, now)
        {
            self.lift(
                now,
                Lift {
                    body: Carry::new(now, press, at, velocity, angle),
                    mirror,
                    caught: Some(now),
                    last: press,
                    previous: None,
                },
                ctx,
            );
        }
    }
}

// Broader than the tug hit area: aiming a large moving animal at a two-point
// string shouldn't demand precision. This is queried only after picking it up.
fn perch_at(line: &Line, width: f32, mouse: Pos2) -> Option<f32> {
    if width < 550. || mouse.x < 0. || mouse.x > width || mouse.y < 0. {
        return None;
    }
    let (x, d) = tug::nearest(line.rect(width), line, mouse);
    (d <= 36.).then(|| x.clamp(82., width - 82.))
}

fn guide(p: &Painter, line: &Line, width: f32, x: f32, hits: &mut Vec<Rect>) {
    let mut points = Vec::with_capacity(13);
    for n in -6..=6 {
        let t = x + 11. * n as f32;
        points.push(line.point(width, t));
    }
    if desktop::clips_drawing() {
        hits.push(Rect::from_points(&points).expand(6.));
    }
    p.add(Shape::line(
        points.clone(),
        Stroke::new(11_f32, BLUE.gamma_multiply(0.17)),
    ));
    let ends = [points[0], points[12]];
    p.add(Shape::line(points, Stroke::new(3_f32, BLUE)));
    for at in ends {
        p.circle_filled(at, 5., WHITE);
        p.circle_filled(at, 3.5, BLUE);
    }
}

fn hint(p: &Painter, hits: &mut Vec<Rect>, at: Pos2, size: Vec2, over: bool, caught: Option<f32>) {
    let pop = caught.map_or(0., |age| 1. - smooth((age - 0.62) / 0.21));
    let text = if over {
        "松手放上绳子"
    } else if pop > 0. {
        "接住啦！"
    } else {
        "松手放在这里"
    };
    let side = if at.x < size.x - 208. { 1. } else { -1. };
    // Curve around the ears as headroom runs out near the top of the display.
    let side_shift = smooth((151. - at.y) / 49.);
    let x = at.x + 124. * side * side_shift;
    let y = (at.y - 91.).max(23.);
    let r = center(x, y, if over { 116. } else { 116. - 20. * pop }, 32.);
    if desktop::clips_drawing() {
        companion::rounded_hits(hits, r, 16., p.ctx().pixels_per_point());
    }
    shadow(p, r, 16);
    p.rect_filled(r, 16, BLUE);
    play::paw(p, r.left_center() + vec2(18., 0.), 0.74, WHITE);
    centered(p, r.center() + vec2(10., 0.), text, 13., WHITE);
}

impl App {
    /// Returns the center for ordinary desktop rendering on release. While
    /// carrying, the limbs are drawn here instead of the sit pose and controls.
    pub(super) fn hold_pet(
        &mut self,
        p: &Painter,
        size: Vec2,
        mouse: Option<Pos2>,
        hits: &mut Vec<Rect>,
    ) -> Option<Pos2> {
        let ctx = p.ctx();
        let now = self.clock;
        let kind = self.store.data.pet.min(3);
        let animate = motion::enabled(ctx);
        let free =
            animate && !self.store.data.pet_still && self.desk.rope_reachable(&self.store.data);
        let screens = &self.desk.screens;
        let global = (screens.native.len() > 1)
            .then(|| desktop::window_drag(ctx))
            .flatten()
            .map(|(pt, held)| (pt * desktop::scale(ctx), held));
        let down = global.map_or_else(|| ctx.input(|i| i.pointer.primary_down()), |(_, held)| held);
        let target = global
            .and_then(|(pt, _)| screens.at(pt))
            .unwrap_or(screens.pet);
        let crossed = target != screens.pet;
        let display = screens.native.get(target);
        let mut size = self.desk.pet_space(size);
        let hand = self.desk.grab.as_mut()?;
        let mut pointer = mouse.unwrap_or(hand.last);
        if let (Some((pt, _)), Some(d)) = (global, display) {
            let factor = screens::units(d, ctx);
            pointer = ((pt - d.work.min) / factor).to_pos2();
            if crossed {
                size = d.work.size() / factor;
                if cfg!(target_os = "macos") {
                    size.y += (d.full.bottom() - d.work.bottom()) / factor;
                }
            }
            let previous = hand.previous.replace(target).unwrap_or(screens.pet);
            if previous != target {
                hand.body.rebase(pointer - hand.last);
            }
        }
        let anchor = normalize(size, pointer - hand.body.offset());
        let home = position(size, anchor);
        hand.last = pointer;
        let width = ctx.screen_rect().width();
        if self
            .desk
            .parcel
            .as_ref()
            .is_some_and(|parcel| parcel.age(now) >= LAND)
        {
            self.desk.parcel = None;
        }
        let can_perch = if crossed {
            animate
                && !self.store.data.pet_still
                && target == screens.line
                && (!self.store.data.pet_on_top
                    || self.store.data.desktop_on_top
                    || self.desk.summon == summon::Summon::Focused)
        } else {
            free
        };
        let width = if crossed { size.x } else { width };
        let spot = if can_perch && !self.desk.folded && self.desk.parcel.is_none() {
            perch_at(&self.desk.line, width, pointer)
        } else {
            None
        };
        let pose = if animate {
            hand.body.update(now, pointer, size)
        } else {
            carry::Pose {
                at: home,
                ..Default::default()
            }
        };
        if !down {
            let speed = hand.body.velocity();
            let display = display.map(|d| d.id.clone());
            self.desk.grab = None;
            self.desk.check_at = 0.;
            ctx.request_repaint();
            ctx.request_repaint_of(ViewportId::ROOT);
            if crossed || spot.is_none() {
                self.change(|s| {
                    s.pet_position = Some(anchor);
                    s.pet_display = display;
                });
            }
            if crossed {
                self.desk.greeting = Some(now);
                if let Some(x) = spot {
                    self.desk.pending_perch = Some((x, pose, speed));
                }
                return None;
            }
            if let Some(x) = spot {
                self.desk
                    .visits
                    .place(now, width, x, pose.at, pose.angle, speed, kind);
                return Some(pose.at);
            }
            self.desk.greeting = Some(now);
            self.desk.life.rest(home, now);

            return Some(home);
        }
        ctx.set_cursor_icon(CursorIcon::Grabbing);
        if crossed && let Some(d) = display {
            self.desk.crossing = Some(Crossing {
                center: d.work.min + pose.at.to_vec2() * screens::units(d, ctx),
                factor: screens::units(d, ctx),
                pose,
                mirror: hand.mirror,
                animate,
                perch: spot.is_some(),
            });
            ctx.request_repaint_of(ViewportId::ROOT);
            return None;
        }
        if let Some(x) = spot {
            guide(p, &self.desk.line, width, x, hits);
        }

        if animate {
            self.desk.player.prepare(ctx, kind);
            if let Some(start) = hand.caught {
                let age = (now - start) as f32 / 0.30;
                if (0.0..1.).contains(&age) {
                    let radius = 46. + 31. * motion::ease_out(age);
                    let glow = 1. - smooth(age);
                    if desktop::clips_drawing() {
                        companion::rounded_hits(
                            hits,
                            Rect::from_center_size(pose.at, Vec2::splat(2. * radius)),
                            radius,
                            ctx.pixels_per_point(),
                        );
                    }
                    p.circle_filled(pose.at, radius, WHITE.gamma_multiply(0.28 * glow));
                    p.circle_stroke(
                        pose.at,
                        radius,
                        Stroke::new(2_f32, WHITE.gamma_multiply(0.84 * glow)),
                    );
                }
            }
            self.desk
                .player
                .carried(p, kind, pose.at, pose.angle, hand.mirror, pose.paws);
            ctx.request_repaint_after(Duration::from_secs_f32(1. / 60.));
        } else {
            self.desk.player.still(
                p,
                kind,
                home,
                140.,
                pet::Pose {
                    welcome: 1.,
                    ..Default::default()
                },
            );
        }
        hits.extend(self.desk.player.body.regions());
        hint(
            p,
            hits,
            pose.at,
            size,
            spot.is_some(),
            hand.caught.map(|t| (now - t) as f32),
        );
        None
    }
}

// Keep the pointer capture on its original native window. Only the small
// transparent drawing surface follows the pointer to the other display.
pub(super) struct Crossing {
    center: Pos2,
    factor: f32,
    pose: carry::Pose,
    mirror: bool,
    animate: bool,
    perch: bool,
}

impl Desk {
    pub(super) fn draw_crossing(&mut self, root: &Context, kind: u8) {
        let Some(crossing) = self.crossing.take() else {
            return;
        };
        let id = ViewportId::from_hash_of("clipline-carry");
        let mid = vec2(102., 134.);
        let top_left = crossing.center - mid * crossing.factor;
        let window = ViewportBuilder::default()
            .with_title("Clipline · 拖动桌宠")
            .with_position(top_left / crossing.factor)
            .with_inner_size(vec2(204., 236.))
            .with_resizable(false)
            .with_transparent(true)
            .with_decorations(false)
            .with_titlebar_shown(false)
            .with_active(false)
            .with_taskbar(false)
            .with_mouse_passthrough(true)
            .with_always_on_top();
        root.show_viewport_immediate(id, window, |ctx, _| {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.grab = None;
                self.check_at = 0.;
                ctx.request_repaint_of(ViewportId::ROOT);
                return;
            }
            let origin = top_left / desktop::scale(ctx);
            if ctx
                .input(|i| i.viewport().inner_rect)
                .is_none_or(|r| r.min.distance(origin) > 1.)
            {
                ctx.send_viewport_cmd(View::OuterPosition(origin));
            }
            let p = ctx.layer_painter(LayerId::background());
            let at = mid.to_pos2();
            self.player.prepare(ctx, kind);
            if crossing.animate {
                self.player.carried(
                    &p,
                    kind,
                    at,
                    crossing.pose.angle,
                    crossing.mirror,
                    crossing.pose.paws,
                );
            } else {
                self.player.still(&p, kind, at, 140., Default::default());
            }
            if crossing.perch {
                let bubble = center(102., 26., 126., 30.);
                p.rect_filled(bubble, 15, BLUE);
                centered(&p, bubble.center(), "松手放上绳子", 13., WHITE);
            }
            #[cfg(windows)]
            crate::graphics::present(ctx, true);
        });
        root.request_repaint_after(Duration::from_secs_f32(1. / 60.));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drop_uses_the_deformed_rope_and_stays_inside_the_work_area() {
        let mut line = Line::default();
        let w = 1440.;
        let x = 508.;
        line.pull(Some((x, vec2(70., 102.))));
        for i in 0..240 {
            line.update(i as f64 / 60., w, &[], None);
        }
        for scale in [0.7, 1., 1.4] {
            line.set_scale(scale);
            let rest = pos2(x, Line::y(w, x) * scale);
            let point = rest + line.shift(x);
            let actual = perch_at(&line, w, point).unwrap();
            assert!((actual - x).abs() < 0.1);
            assert!(perch_at(&line, w, point + vec2(0., 15.)).is_some());
            assert!(perch_at(&line, w, rest).is_none());
        }
        assert!(perch_at(&line, w, pos2(200., 510.)).is_none());
        assert!(perch_at(&line, w, pos2(-5., 30.)).is_none());
        assert_eq!(perch_at(&line, w, pos2(8., 26.)), Some(82.));
    }
}
