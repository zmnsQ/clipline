//! Orange squeezes the parcel to the collar. Milk intercepts from one
//! side, rolls it between her paws, then bats upwards with a leading paw.
use super::*;

impl Catch {
    fn wind(self) -> f32 {
        let start = if self.kind == 0 { 0.36 } else { GRASP };
        bell(self.age, start, 0.65)
    }

    fn push(self) -> f32 {
        let start = if self.kind == 0 { 0.49 } else { 0.535 };
        smooth((self.age - start) / (THROW - start))
    }

    fn body(self) -> Pos2 {
        let milk = self.kind == 1;
        let t = self.age;
        let boost = self.flair.energy;
        let height = if milk { [14., 7., 19.] } else { [8., 11., 5.] }[self.flair.take as usize];
        let flight = ((t - 0.56) / (if milk { 0.30 } else { 0.36 })).clamp(0., 1.);
        let jump = 4. * flight * (1. - flight) * (height + 2. * boost);
        let push = self.push() * (1. - smooth((t - 0.74) / 0.24));
        let stride = if milk { 9. } else { 4.6 };
        self.center + vec2(self.aim() * (stride * push - 2.8 * self.wind()), -jump)
    }

    fn nuzzle(self) -> f32 {
        let t = self.age;
        match self.flair.take {
            1 => bell(t, 0.16, 0.46) - bell(t, 0.385, 0.57) * 0.52,
            2 => -bell(t, 0.18, 0.55),
            _ => bell(t, 0.135, 0.37) * 0.42,
        }
    }

    pub(super) fn bank(self) -> f32 {
        let turn = self.flair.lead;
        if self.kind == 1 {
            turn * (0.30 * bell(self.age, 0.06, 0.325) - 0.22 * self.nuzzle())
                + self.aim() * (0.22 * self.push() - 0.19 * self.wind())
        } else {
            turn * 0.14 * self.nuzzle() - 0.10 * self.aim() * self.wind()
        }
    }

    pub(super) fn hand(self) -> Pos2 {
        let t = self.age;
        let side = self.aim();
        let lead = self.flair.lead;
        let pull = self.nuzzle();
        let push = self.push();
        let shift = if self.kind == 0 {
            vec2(
                lead * 4.6 * pull + side * (16. * push - 4. * self.wind()),
                4. * bell(t, 0.095, 0.29) - 5. * pull.abs() + 5.5 * self.wind() - 25. * push,
            )
        } else {
            let scoop = bell(t, 0.042, 0.32);
            vec2(
                lead * (10. * scoop - 6. * pull) + side * (22. * push - 8. * self.wind()),
                -9. * scoop + 3. * pull + 3.5 * self.wind() - 30. * push,
            )
        };
        self.body() + vec2(5. * self.incoming().x * (1. - smooth(t / 0.30)), 31.) + shift
    }

    pub(super) fn cat(self) -> pet::CatchPose {
        let t = self.age;
        let step = self.aim();
        let at = self.body();
        let incoming = self.incoming();
        let follow = self.point(self.dest, 0);
        let track = ((follow - at + vec2(0., 15.)) / 95.).clamp(Vec2::splat(-1.), Vec2::splat(1.));
        let settle = smooth((t - LAND - 0.04) / 0.35);
        let down = lerp(incoming..=vec2(0., 1.), smooth(t / 0.2));
        let focus = lerp(down..=vec2(step, -1.), smooth((t - 0.48) / 0.22));
        let look = lerp(focus..=track, smooth((t - 0.59) / 0.16)) * (1. - settle);
        let milk = self.kind == 1;
        let lead = self.flair.lead;
        let reach = self.reach.max(smooth(t / 0.095));
        let hand = self.hand();
        let grip = emath::Rot2::from_angle(self.bank());
        let pads = [-1., 1.].map(|side| {
            let rest = at + vec2(side * 13., 50.);
            let first = side * lead;
            let early = if milk { 0.045 * first } else { 0.011 * first };
            let close = smooth((t - 0.054 + early) / 0.13);
            let open_y = if milk { 15. - 9. * side } else { 10. };
            let ready = rest.lerp(
                at + vec2(
                    side * 33. + 4. * incoming.x,
                    open_y + 6. * incoming.y + side * incoming.x * 2.,
                ),
                reach,
            );
            let grasp = hand
                + grip
                    * vec2(
                        side * (19.5 + (self.count.min(3) as f32 - 1.).max(0.) + 7. * self.push()),
                        side * 1.6,
                    );
            let finish = if milk {
                vec2(side * 26. + step * 10., 6. - first * 15.)
            } else {
                vec2(side * 30. + step * 10., 4. - 5. * side * step)
            };
            let bat = if milk {
                first * 0.09
            } else {
                0.025 * side * step
            };
            ready
                .lerp(grasp, close)
                .lerp(at + finish, smooth((t - THROW) / 0.104))
                .lerp(rest, smooth((t - 0.78 - bat) / 0.272))
        });
        let press = if milk { 0.75 } else { 1.50 };
        let sink = press * bell(t, 0.085, 0.345) + 1.65 * self.wind() - 0.58 * bell(t, 0.59, 0.83)
            + 1.05 * bell(t, 0.82, 1.075)
            + 0.52 * bell(t, LAND - 0.055, LAND + 0.23);
        let flick = |side: f32| {
            side * (0.10 * bell(t, 0.12, 0.39) - 0.15 * bell(t, 0.54, 0.81)
                + 0.09 * bell(t, 0.84, 1.06))
                + 0.048 * step * bell(t, 0.56, 1.03)
                + 0.12 * lead * bell(t, 1.02, 1.31)
        };
        let blink = if milk {
            (bell(t, 0.205, GRASP) * 1.16).min(1.)
        } else {
            (bell(t, 0.114, GRASP) * 1.58).min(1.)
        };
        let tail = if milk { 14. } else { 8. };
        pet::CatchPose {
            at,
            paws: pads,
            planted: t >= 1.15,
            curl: (1. - reach)
                .max(smooth((t - 0.117) / 0.105) * (1. - smooth((t - 0.584) / 0.10)))
                .max(smooth((t - 0.78) / 0.165)),
            look,
            sink,
            tilt: step * (0.072 * bell(t, 0.51, 0.97) - 0.046 * self.wind())
                + lead * 0.114 * self.nuzzle(),
            blink: blink.max(bell(t, LAND - 0.01, LAND + 0.21)),
            ear: [flick(-1.), flick(1.)],
            swish: 0.18 * ((tail + self.flair.energy * 2.) * t).sin() * (1. - settle),
            ..Default::default()
        }
    }
}
