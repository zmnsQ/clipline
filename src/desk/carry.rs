//! Only exists while the pet is in the user's hand. Coordinates are logical
//! screen points, with a positive angle swinging the feet to the left.
use egui::{Pos2, Vec2, vec2};
use std::f32::consts::TAU;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Pose {
    pub at: Pos2,
    pub angle: f32,
    /// Front left/right, hind left/right in screen order, each in [-1, 1].
    pub paws: [f32; 4],
}

pub(super) struct Carry {
    offset: Vec2,
    pointer: Pos2,
    hand_speed: Vec2,
    speed: Vec2,
    last: f64,
    pose: Pose,
    rate: f32,
    stretch: Vec2,
    stretch_speed: Vec2,
    age: f32,
    phase: [f32; 4],
    tempo: [f32; 4],
}

// The grip is near the neck. A distributed mass rotates more slowly than
// a point mass on a string of the same length.
const GRIP: f32 = 37.;
const EFFECTIVE_LENGTH: f32 = 68.;
const LIMIT: f32 = 0.78;

fn capped(v: Vec2, limit: f32) -> Vec2 {
    if v.length_sq() > limit * limit {
        v.normalized() * limit
    } else {
        v
    }
}

fn hanging(angle: f32) -> Vec2 {
    let (s, c) = angle.sin_cos();
    vec2(-s, c) * GRIP
}

impl Carry {
    pub fn new(now: f64, pointer: Pos2, center: Pos2, velocity: Vec2, angle: f32) -> Self {
        let offset = pointer - center;
        let angle = angle.clamp(-LIMIT, LIMIT);
        let speed = capped(velocity, 1700.);
        // Resolve the incoming momentum into rotation and a short elastic
        // give. Catching one side of a falling pet imparts a little spin.
        let moment = offset.y * speed.x - offset.x * speed.y;
        let rate = (moment / (EFFECTIVE_LENGTH * GRIP + offset.length_sq())).clamp(-7., 7.);
        let arm = hanging(angle);
        let first = fastrand::f32() * TAU;
        Self {
            offset,
            pointer,
            hand_speed: Vec2::ZERO,
            speed,
            last: now,
            pose: Pose {
                at: center,
                angle,
                paws: [0.; 4],
            },
            rate,
            stretch: -offset - arm,
            stretch_speed: speed - vec2(-arm.y, arm.x) * rate,
            age: 0.,
            phase: [0., 3.1, 4.3, 1.2].map(|p| first + p + fastrand::f32() * 0.6),
            tempo: [12.5, 13.8, 15.1, 12.1].map(|t| t + fastrand::f32() * 2.4),
        }
    }

    // Changing work-area origins must not inject a screen-width impulse.
    pub fn rebase(&mut self, delta: Vec2) {
        self.pointer += delta;
        self.pose.at += delta;
    }

    pub fn offset(&self) -> Vec2 {
        self.offset
    }

    pub fn velocity(&self) -> Vec2 {
        self.speed
    }

    fn step(&mut self, dt: f32, target: Vec2) {
        // Drive the pendulum by *changes* in hand velocity. Even while
        // travelling quickly, constant motion eventually hangs straight.
        let dv = (target - self.hand_speed) * (1. - (-32. * dt).exp());
        self.hand_speed += dv;
        let angle = self.pose.angle;
        let (s, c) = angle.sin_cos();
        let kick = (dv.x * c + dv.y * s) / EFFECTIVE_LENGTH;
        let restoring = 82. * s + 155. * angle.powi(3);
        self.rate = (self.rate + kick - dt * restoring) * (-7.4 * dt).exp();
        self.pose.angle = (angle + dt * self.rate).clamp(-LIMIT, LIMIT);
        if self.pose.angle.abs() >= LIMIT {
            self.rate = 0.;
        }

        // Most horizontal travel is already covered by the arc. A softer
        // vertical spring absorbs the fall and follows sudden changes in lift.
        self.stretch_speed -= vec2(0.12 * dv.x, 0.68 * dv.y);
        self.stretch_speed -= (520. * self.stretch + 37. * self.stretch_speed) * dt;
        self.stretch += self.stretch_speed * dt;
    }

    fn kick(&mut self, dt: f32) {
        self.age += dt;
        let energy = ((self.hand_speed.length() + self.stretch_speed.length()) / 930.
            + self.rate.abs() * 0.065)
            .min(1.);
        let onset = (self.age / 0.075).min(1.);
        for (i, paw) in self.pose.paws.iter_mut().enumerate() {
            // Drifting beats keep each leg independent without frame noise.
            let flutter = ((2.1 + i as f32 * 0.39) * self.age + self.tempo[i]).sin();
            let amplitude = (0.56 + 0.21 * flutter + energy * 0.42).min(1.);
            let phase = &mut self.phase[i];
            *phase = (*phase + dt * (self.tempo[i] + 2.8 * flutter + 7. * energy)) % TAU;
            *paw = onset * amplitude * (*phase + 0.26 * phase.sin()).sin();
        }
    }

    pub fn update(&mut self, now: f64, pointer: Pos2, size: Vec2) -> Pose {
        let dt = (now - self.last) as f32;
        if dt <= 0. || !dt.is_finite() {
            return self.pose;
        }
        self.last = now;
        if dt > 0.25 {
            // No large impulse or catch-up loop after system sleep.
            self.hand_speed = Vec2::ZERO;
            self.stretch_speed = Vec2::ZERO;
            self.stretch = Vec2::ZERO;
            self.rate = 0.;
            self.pose.angle = 0.;
        } else {
            let target = capped((pointer - self.pointer) / dt.max(0.0001), 2300.);
            let steps = (dt * 144.).ceil() as usize;
            for _ in 0..steps {
                self.step(dt / steps as f32, target);
            }
        }
        self.pointer = pointer;
        self.kick(dt.min(0.065));
        let at = pointer + hanging(self.pose.angle) + self.stretch;
        let (s, c) = self.pose.angle.abs().sin_cos();
        let margin = (c * vec2(58., 68.) + s * vec2(68., 58.)).min(size * 0.5);
        let previous = self.pose.at;
        self.pose.at = at.clamp(margin.to_pos2(), (size - margin).to_pos2());
        self.speed = if dt > 0.25 {
            Vec2::ZERO
        } else {
            let velocity = (self.pose.at - previous) / dt.max(0.0001);
            self.speed + (capped(velocity, 2300.) - self.speed) * (1. - (-33. * dt).exp())
        };
        self.pose
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    const SIZE: Vec2 = Vec2::new(1440., 900.);
    const HAND: Pos2 = Pos2::new(500., 360.);

    #[test]
    fn catch_preserves_contact_then_absorbs_the_fall() {
        let center = HAND + vec2(-28., 12.);
        let speed = vec2(42., 1230.);
        let mut carry = Carry::new(7., HAND, center, speed, 0.14);
        let initial = carry.update(7., HAND, SIZE);
        assert_eq!(initial.at, center);
        assert_eq!(initial.angle, 0.14);
        assert_eq!(carry.velocity(), speed);
        let caught = carry.update(7.01, HAND, SIZE);
        assert!(caught.at.y > center.y && caught.at.y < center.y + 14.);
        assert!(caught.angle < initial.angle);
        for i in 1..=150 {
            let pose = carry.update(7.01 + i as f64 / 60., HAND, SIZE);
            assert!(pose.at.distance(HAND) < 64.);
        }
        assert_eq!(carry.offset(), HAND - center);
        assert!(carry.pose.at.distance(HAND + vec2(0., GRIP)) < 0.05);
        assert!(carry.velocity().length() < 0.5);
    }

    #[test]
    fn acceleration_tilts_and_braking_swings_back_at_different_display_rates() {
        let center = HAND + vec2(0., GRIP);
        for hz in [30, 45, 60, 120, 144] {
            let mut c = Carry::new(0., HAND, center, Vec2::ZERO, 0.);
            for i in 1..=hz * 3 {
                let t = i as f64 / hz as f64;
                let hand = HAND + vec2(750. * (t.min(0.4) as f32), 0.);
                let pose = c.update(t, hand, SIZE);
                if (0.11..0.16).contains(&t) {
                    assert!(pose.angle > 0.45 && pose.at.x < hand.x - 14.);
                }
                if (0.54..0.60).contains(&t) {
                    assert!(pose.angle < -0.42 && pose.at.x > hand.x + 14.);
                }
            }
            assert!(c.pose.angle.abs() < 0.001 && c.velocity().length() < 0.1);
        }
    }

    #[test]
    fn all_paws_kick_and_stalls_do_not_fling_the_pet() {
        let mut c = Carry::new(0., HAND, HAND, Vec2::ZERO, 0.);
        let mut ranges = [(1_f32, -1_f32); 4];
        let mut t = 0.;
        for i in 0..140 {
            t += [0.027, 0.005, 0.083, 0.016][i % 4];
            let hand = if i % 12 < 6 {
                Pos2::ZERO
            } else {
                SIZE.to_pos2()
            };
            let pose = c.update(t, hand, SIZE);
            assert!(pose.angle.abs() <= LIMIT);
            assert!((58.0..=SIZE.x - 58.).contains(&pose.at.x));
            assert!((68.0..=SIZE.y - 68.).contains(&pose.at.y));
            for (paw, (min, max)) in pose.paws.into_iter().zip(&mut ranges) {
                assert!((-1.0..=1.).contains(&paw));
                *min = min.min(paw);
                *max = max.max(paw);
            }
        }
        assert!(ranges.iter().all(|&(min, max)| min < -0.3 && max > 0.3));
        let resumed = c.update(t + 32., pos2(750., 50.), SIZE);
        assert_eq!(resumed.at, pos2(750., 50. + GRIP));
        assert_eq!(c.velocity(), Vec2::ZERO);
    }
}
