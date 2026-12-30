//! Durations in seconds. Only unfinished transitions schedule another frame.
use egui::{Color32, Context, Id};

pub fn set_enabled(ctx: &Context, value: bool) {
    if value != enabled(ctx) {
        ctx.data_mut(|data| data.insert_temp(Id::new("motion-enabled"), value));
        ctx.clear_animations();
        ctx.style_mut(|s| s.animation_time = if value { 0.14 } else { 0.0 });
    }
}

pub fn enabled(ctx: &Context) -> bool {
    ctx.data(|data| data.get_temp::<bool>(Id::new("motion-enabled")))
        .unwrap_or(true)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let [r, g, b, a] = std::array::from_fn(|i| {
        egui::lerp(a[i] as f32..=b[i] as f32, t.clamp(0., 1.)).round() as u8
    });
    Color32::from_rgba_premultiplied(r, g, b, a)
}

pub fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

pub fn hover(ctx: &Context, id: Id, on: bool) -> f32 {
    fade(ctx, id, on, 0.14)
}

pub fn fade(ctx: &Context, id: Id, on: bool, duration: f32) -> f32 {
    if enabled(ctx) {
        // Symmetric easing keeps direction changes continuous.
        smooth(ctx.animate_bool_with_time(id, on, duration))
    } else {
        u8::from(on) as f32
    }
}

use egui::{Rect, Vec2, vec2};

pub fn ease_out(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

/// Continuous transition between numeric targets, including interrupted clicks.
#[derive(Clone, Copy)]
struct Slide {
    from: f32,
    to: f32,
    start: f64,
}
impl Slide {
    fn sample(self, now: f64, seconds: f32) -> f32 {
        let t = ((now - self.start) as f32 / seconds).clamp(0., 1.);
        if t >= 1. {
            self.to
        } else {
            egui::lerp(self.from..=self.to, smooth(t))
        }
    }
}
pub fn glide(ctx: &Context, id: Id, target: f32, seconds: f32) -> f32 {
    let now = ctx.input(|i| i.time);
    let animate = enabled(ctx);
    let x = ctx.data_mut(|d| {
        let slide = d.get_temp_mut_or_insert_with(id, || Slide {
            from: target,
            to: target,
            start: now,
        });
        if !animate {
            slide.from = target;
            slide.to = target;
        }
        let x = slide.sample(now, seconds);
        if slide.to != target {
            *slide = Slide {
                from: x,
                to: target,
                start: now,
            };
        }
        x
    });
    if x != target {
        ctx.request_repaint();
    }
    x
}

/// Card identity is preserved across filtering. Cards travelling along a rope
/// follow its arc. On a row change, release one peg and fasten a new one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Rope(usize),
    Card(u64, usize),
    List(u64),
    Empty,
}

#[derive(Clone, Copy, Debug)]
pub struct Slot {
    pub key: Key,
    pub rect: Rect,
    pub index: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub rect: Rect,
    pub angle: f32,
    pub peg_angle: f32,
    pub peg_lift: f32,
    pub opacity: f32,
}

impl Slot {
    /// Use the board's own attachment curve after the pet hands off a file.
    pub fn landing(self, age: f32) -> Pose {
        Track {
            slot: self,
            from: self.detached(),
            start: 0.,
            movement: Move::Attach,
        }
        .pose(age as f64, 0., 1.)
    }
    fn resting(self) -> Pose {
        let k = self.index % 8;
        let card = matches!(self.key, Key::Card(..));
        Pose {
            rect: self.rect,
            angle: if card {
                [-3.1_f32, 2., -2.35, 2.85, 2.3, -2.7, 2.15, -2.55][k].to_radians()
            } else {
                0.
            },
            peg_angle: [-0.092, 0.078, -0.06, 0.102, 0.075, -0.062, 0.067, -0.084][k],
            peg_lift: 0.,
            opacity: 1.,
        }
    }
    fn detached(self) -> Pose {
        let mut from = self.resting();
        from.opacity = 0.;
        match self.key {
            Key::Card(..) => {
                from.rect = from.rect.translate(vec2(0., -15.));
                from.peg_lift = 13.;
                from.angle += from.angle.signum() * 0.115;
                from.peg_angle *= 2.;
            }
            Key::Rope(_) => from.rect = from.rect.translate(vec2(0., -6.)),
            Key::Empty => {}
            Key::List(_) => from.rect = from.rect.translate(vec2(0., 9.)),
        }
        from
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Move {
    Rest,
    Attach,
    Slide,
    Exit,
    Sweep,
}
struct Track {
    slot: Slot,
    from: Pose,
    start: f64,
    movement: Move,
}
impl Track {
    fn duration(&self) -> f32 {
        match (self.movement, self.slot.key) {
            (Move::Rest, _) => 0.,
            (Move::Exit, _) => 0.15,
            (Move::Sweep, _) => 0.26,
            (Move::Attach, Key::Card(..)) => 0.51,
            (Move::Slide, Key::Card(..)) => 0.4,
            (_, Key::List(_)) => 0.22,
            _ => 0.26,
        }
    }
    fn progress(&self, time: f64) -> f32 {
        if self.movement == Move::Rest {
            1.
        } else {
            ((time - self.start) as f32 / self.duration()).clamp(0., 1.)
        }
    }
    fn pose(&self, now: f64, sag: f32, width: f32) -> Pose {
        let t = self.progress(now);
        let mut to = self.slot.resting();
        if self.movement == Move::Sweep {
            // Lift the clip first, then let the paper drift free.
            let mut pose = self.from;
            let fall = t * t;
            pose.peg_lift += 20. * ease_out(t * 1.7);
            pose.peg_angle -= 0.25 * smooth(t);
            pose.angle += 0.16 * fall;
            pose.rect = pose.rect.translate(vec2(48. * fall, 56. * fall - 7. * t));
            pose.opacity *= 1. - smooth((t - 0.15) / 0.85);
            return pose;
        }
        if self.movement == Move::Exit {
            to = self.from;
            to.opacity = 0.;
            to.rect = to.rect.translate(vec2(
                0.,
                if matches!(self.slot.key, Key::Card(..)) {
                    12.
                } else {
                    -5.
                },
            ));
            to.peg_lift = 9.;
            to.angle *= 1.6;
        }
        if t >= 1. {
            return to;
        }
        let from = self.from;
        let (travel, opacity) = match self.movement {
            Move::Attach => (ease_out(t * 1.65), smooth(t * 2.45)),
            Move::Slide => (smooth(t * 1.28), smooth(t * 2.)),
            _ => (smooth(t), smooth(t)),
        };
        let delta = to.rect.center() - from.rect.center();
        let mut pos = from.rect.center() + delta * travel;
        let mut angle = egui::lerp(from.angle..=to.angle, travel);
        if matches!(self.slot.key, Key::Card(..)) {
            if self.movement == Move::Attach {
                // Swing fades to exactly zero. The pivot stays under the spring.
                let sway = (t * 8.5).cos() * (-4.6 * t).exp() * (1. - t * t);
                angle = to.angle + (from.angle - to.angle) * sway;
            }
            if self.movement == Move::Slide {
                pos.y += sag * (delta.x / width).powi(2) * travel * (1. - travel);
                angle += (delta.x / 270.).clamp(-1., 1.)
                    * 0.044
                    * (t * std::f32::consts::TAU).sin()
                    * (1. - t);
            }
        }
        Pose {
            rect: Rect::from_center_size(pos, to.rect.size()),
            angle,
            peg_angle: egui::lerp(from.peg_angle..=to.peg_angle, travel),
            peg_lift: egui::lerp(from.peg_lift..=to.peg_lift, travel),
            opacity: egui::lerp(from.opacity..=to.opacity, opacity),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Visual {
    pub slot: Slot,
    pub pose: Pose,
    pub leaving: bool,
}

#[derive(Default)]
pub struct Stage {
    tracks: Vec<Track>,
    order: Vec<u64>,
    list: bool,
    size: Vec2,
    started: bool,
}

impl Stage {
    pub fn sweep(&mut self, now: f64, scroll: f32) {
        // An empty collection resets the scroll area immediately. Preserve
        // the on-screen locations of both the paper and the old ropes.
        for track in &mut self.tracks {
            let shift = vec2(0., -scroll);
            track.from.rect = track.from.rect.translate(shift);
            track.slot.rect = track.slot.rect.translate(shift);
        }
        let mut cards: Vec<_> = self
            .tracks
            .iter_mut()
            .filter(|track| matches!(track.slot.key, Key::Card(..) | Key::List(_)))
            .collect();
        // Start at the broom, even if the visible row is halfway down a
        // large collection. Duration is bounded by the visible cards only.
        cards.sort_by(|a, b| b.slot.rect.center().x.total_cmp(&a.slot.rect.center().x));
        for (i, track) in cards.into_iter().enumerate() {
            track.from = track.pose(now, 100., self.size.x.max(1.));
            track.movement = Move::Sweep;
            track.start = now + i.min(7) as f64 * 0.03;
        }
    }

    /// Coordinates are relative to the scroll origin. Scrolling and window
    /// resizing never trigger a fresh entrance or chase a moving scroll offset.
    pub fn arrange(
        &mut self,
        ctx: &Context,
        order: &[u64],
        list: bool,
        size: Vec2,
        targets: &[Slot],
        sag: f32,
    ) -> Vec<Visual> {
        let now = ctx.input(|i| i.time);
        let first = !self.started;
        let animate = enabled(ctx) && (first || self.size == size);
        let changed = first || self.list != list || self.order != order;
        let switch_view = !first && self.list != list;
        let mut old = std::mem::take(&mut self.tracks);
        let mut next = Vec::with_capacity(targets.len() + 4);
        let mut onscreen = Vec::with_capacity(targets.len() + 4);
        let mut animating = false;
        let mut count = 0;
        for &slot in targets {
            let prev = old
                .iter()
                .position(|a| a.slot.key == slot.key)
                .map(|i| old.swap_remove(i));
            let rest = || Track {
                slot,
                from: slot.resting(),
                start: now,
                movement: Move::Rest,
            };
            let mut track = match prev {
                _ if !animate => rest(),
                Some(mut current)
                    if current.slot.rect == slot.rect
                        && !matches!(current.movement, Move::Exit | Move::Sweep) =>
                {
                    current.slot = slot;
                    current
                }
                Some(current) if changed => {
                    let from = current.pose(now, sag, size.x);
                    Track {
                        slot,
                        from,
                        start: now,
                        movement: Move::Slide,
                    }
                }
                None if changed => {
                    let stagger = if first { 0.035 } else { 0.017 };
                    let delay = if matches!(slot.key, Key::Rope(_)) {
                        0.
                    } else {
                        count += 1;
                        (count - 1).min(7) as f64 * stagger
                            + if switch_view {
                                0.078
                            } else if first {
                                0.05
                            } else {
                                0.03
                            }
                    };
                    Track {
                        slot,
                        from: slot.detached(),
                        start: now + delay,
                        movement: Move::Attach,
                    }
                }
                _ => rest(),
            };
            if track.progress(now) >= 1. {
                track = rest();
            } else {
                animating = true;
            }
            let pose = track.pose(now, sag, size.x);
            onscreen.push(Visual {
                slot,
                pose,
                leaving: false,
            });
            next.push(track);
        }
        if animate {
            for mut ghost in old {
                if !matches!(ghost.movement, Move::Exit | Move::Sweep) {
                    if !changed {
                        continue;
                    }
                    ghost.from = ghost.pose(now, sag, size.x);
                    ghost.movement = Move::Exit;
                    ghost.start = now;
                }
                let pose = ghost.pose(now, sag, size.x);
                if pose.opacity > 0.001 {
                    animating = true;
                    onscreen.push(Visual {
                        slot: ghost.slot,
                        pose,
                        leaving: true,
                    });
                    next.push(ghost);
                }
            }
        }
        if changed {
            self.order.clear();
            self.order.extend_from_slice(order);
        }
        self.tracks = next;
        self.size = size;
        self.list = list;
        self.started = true;
        if animating {
            ctx.request_repaint();
        }
        // Always paint cords first, departing paper behind the remaining cards.
        onscreen.sort_by_key(|v| (!matches!(v.slot.key, Key::Rope(_)), !v.leaving));
        onscreen
    }
}

#[cfg(test)]
mod tests;
