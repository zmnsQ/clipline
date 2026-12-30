//! Transfer a carried pet onto the same material point that the user chose.
//! The strand and the cards keep their velocities throughout the hand-off.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Placement {
    from: Pos2,
    angle: f32,
    velocity: Vec2,
    parked: Option<Pos2>,
}

impl Placement {
    fn grip(self) -> Picture {
        Picture {
            at: self.from,
            right: false,
            angle: self.angle,
            width: 106.,
            a: Action::Hold,
            b: Action::Hold,
            blend: 0.,
            sleep: 0.,
        }
    }

    pub(super) fn impact(self, cord: Vec2) -> f32 {
        // The paws take up a few points of slack. A downward release onto a
        // rising cord transfers more momentum than lifting the pet up to it.
        let relative = self.velocity.y - cord.y;
        165. + 0.65 * relative.clamp(-240., 860.)
    }

    pub(super) fn settle(self, seated: Picture, anchor: Pos2, t: f32) -> Picture {
        // Keep the paws anchored to the current, moving strand. Retain
        // incoming linear momentum briefly, then rotate up over the paws.
        let mut pose = self.grip();
        let reach = smooth(t / 0.15);
        let climb = smooth((t - 0.13) / 0.19);
        let phase = 14. * t;
        let swing = (self.angle - seated.angle) * phase.cos()
            - self.velocity.x.clamp(-620., 620.) / 2200. * phase.sin();
        pose.angle = seated.angle + swing * (-8. * t).exp() * (1. - smooth((t - 0.25) / 0.20));
        let grip = anchor + emath::Rot2::from_angle(pose.angle) * vec2(0., 7.);
        let velocity = self.velocity * (410. / self.velocity.length().max(410.));
        let follow = velocity * (t * (1. - reach).powi(2));
        pose.at = (self.from.lerp(grip, reach) + follow).lerp(seated.at, climb);
        pose.at.y = pose.at.y.max(62. - 16. * climb);
        pose.width = egui::lerp(pose.width..=seated.width, climb);
        pose.right = seated.right;
        pose.b = Action::Rest;
        pose.blend = smooth((t - 0.20) / 0.085);
        pose
    }
}

impl Visits {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::desk) fn place(
        &mut self,
        now: f64,
        width: f32,
        x: f32,
        from: Pos2,
        angle: f32,
        velocity: Vec2,
        kind: u8,
    ) {
        self.interrupt(now);
        let placement = Placement {
            from,
            angle,
            velocity,
            parked: None,
        };
        let bed = 1.05 + self.rng.f32() * 0.45;
        self.last_x = Some(x);
        self.picture = Some(placement.grip());
        self.visit = Some(Visit {
            automatic: false,
            dismissed: false,
            balance: Default::default(),
            start: now,
            arrival: Arrival::Placed(placement),
            x,
            width,
            target: None,
            right: if velocity.x.abs() > 60. {
                velocity.x > 0.
            } else {
                x < width * 0.5
            },
            taps: Vec::new(),
            bed,
            leave: bed + 9. + self.rng.f32() * 7.,
            down: None,
            hit: 0,
            contact: false,
            pushed: false,
            weight: weight(kind),
        });
    }
}

impl Visit {
    pub(super) fn can_recall(&mut self, now: f64, pointer: Pos2) -> bool {
        // A sagging line moves away from a stationary release cursor. Only
        // interpret a subsequent approach as a request to come back down.
        let Arrival::Placed(placement) = &mut self.arrival else {
            return true;
        };
        if now - self.start < 1.2 {
            placement.parked = Some(pointer);
            return false;
        }
        if placement
            .parked
            .is_some_and(|at| at.distance(pointer) < 12.)
        {
            return false;
        }
        placement.parked = None;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HOME: Pos2 = Pos2::new(1160., 620.);
    const WIDTH: f32 = 1440.;

    #[test]
    fn placed_pet_sags_and_rebounds_even_without_cards_then_naps_and_returns_home() {
        for kind in 0..4 {
            let mut line = Line::default();
            let mut visits = Visits::default();
            let x = 635.;
            let at = pos2(x - 14., 92.);
            line.update(0., WIDTH, &[], None);
            visits.place(50., WIDTH, x, at, 0.27, vec2(90., 80.), kind);
            assert_eq!(visits.center_angle(), Some((at, 0.27)));
            let v = visits.visit.as_mut().unwrap();
            let mut highest_load = 0_f32;
            let mut prev = at;
            let mut moving = true;
            let mut slept = false;
            for step in 0..=300 {
                let now = 50. + step as f64 / 60.;
                moving = line.update(now, WIDTH, &[], v.load(now));
                highest_load = highest_load.max(line.offset(x));
                let (pose, wait) = v.frame(&mut line, HOME, now, false);
                if step == 0 {
                    assert_eq!(pose.at, at);
                    assert_eq!(line.shift(x), Vec2::ZERO);
                    assert!(matches!(pose.a, Action::Hold));
                }
                assert!(prev.distance(pose.at) < 21.);
                prev = pose.at;
                slept = pose.sleep == 1. && wait > 1.;
            }
            let sag = 47.5 * weight(kind);
            assert!(highest_load > sag + 4. && (line.offset(x) - sag).abs() < 0.01);
            assert!(!moving && slept);
            let done = 50. + v.leave as f64 + 0.015;
            v.frame(&mut line, HOME, done, false);
            assert_eq!(v.down.unwrap().to, HOME);
            assert_eq!(v.load(done), None);
        }
    }

    #[test]
    fn placement_impact_depends_on_speed_and_is_applied_only_once() {
        let impulse = |vy| {
            let mut line = Line::default();
            let mut visits = Visits::default();
            let x = 680.;
            visits.place(0., WIDTH, x, pos2(x, 95.), 0., vec2(0., vy), 0);
            let v = visits.visit.as_mut().unwrap();
            line.update(0., WIDTH, &[], v.load(0.));
            v.frame(&mut line, HOME, 0., false);
            let transferred = line.velocity(x).y;
            v.frame(&mut line, HOME, 0., false);
            assert_eq!(transferred, line.velocity(x).y);
            transferred
        };
        assert!(impulse(520.) > impulse(0.) && impulse(0.) > impulse(-300.));
    }

    #[test]
    fn regrabbing_and_replacing_on_a_moving_line_preserves_the_chosen_material_point() {
        let mut line = Line::default();
        let mut visits = Visits::default();
        let pegs = [(5, 382.), (4, 628.)];
        let mut now = 0.;
        line.pull(Some((587., vec2(-65., 80.))));
        for _ in 0..60 {
            line.update(now, WIDTH, &pegs, None);
            now += 1. / 60.;
        }
        line.pull(None);
        for x in [505., 750., 995., 261.] {
            visits.pulling = true;
            visits.released = Some(now);
            let anchor = line.point(WIDTH, x);
            visits.place(
                now,
                WIDTH,
                x,
                anchor + vec2(0., 35.),
                0.23,
                vec2(-230., 125.),
                2,
            );
            assert!(!visits.pulling && visits.released.is_none());
            let v = visits.visit.as_mut().unwrap();
            assert!(!v.can_recall(now + 0.55, anchor));
            assert!(!v.can_recall(now + 1.55, anchor));
            assert!(v.can_recall(now + 1.56, anchor + vec2(0., 32.)));
            for step in 0..=34 {
                line.update(now, WIDTH, &pegs, v.load(now));
                let (pic, _) = v.frame(&mut line, HOME, now, false);
                if step > 28 {
                    assert_eq!(pic.at.x, x + line.shift(x).x);
                    assert!(!v.balance.holding());
                }
                now += 1. / 60.;
            }
            visits.interrupt(now);
            assert!(!visits.active() && visits.extended() && visits.center_angle().is_none());
            now += 1. / 60.;
            visits.ringing = line.update(now, WIDTH, &pegs, None);
            assert!(visits.ringing);
            now += 1. / 60.;
        }
        for _ in 0..300 {
            visits.ringing = line.update(now, WIDTH, &pegs, None);
            now += 1. / 60.;
        }
        assert!(!visits.extended());
    }
}
