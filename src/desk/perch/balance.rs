//! Inertial response at the pet's own contact point. A distant hand can
//! move a long way without delivering much acceleration to the paws.
use super::*;

#[derive(Default)]
pub(super) struct Balance {
    last: Option<f64>,
    velocity: Vec2,
    fatigue: f32,
    clutch: Option<f64>,
    slip: Option<f64>,
    sway: f32,
    rate: f32,
    pub fall: Option<Fall>,
}

impl Balance {
    // Integrate excess speed and impulses, allowing grip to recover between
    // shakes. No frame counting or random drop chance.
    pub(super) fn sample(&mut self, now: f64, v: Vec2, armed: bool) {
        let dt = (now - self.last.replace(now).unwrap_or(now)) as f32;
        if dt > 0.25 {
            self.velocity = Vec2::ZERO;
            self.fatigue = 0.;
            self.sway = 0.;
            self.rate = 0.;
        }
        let dt = dt.clamp(0., 0.065);
        if dt <= 0. {
            return;
        }
        let impulse = v - self.velocity;
        self.velocity = v;
        self.fatigue *= (-1.48 * dt).exp();
        if armed {
            let excess = (v.length() - 185.).max(0.);
            let kick = (impulse.length() - 1850. * dt).max(0.);
            self.fatigue += excess * dt * 0.00345 + kick * 0.000032;
            self.rate += (impulse.x * 0.004 + impulse.y * 0.00085).clamp(-3., 3.);
        }
        // Damped angular response around the two forepaws.
        self.rate = (self.rate - 90. * self.sway * dt) * (-7.5 * dt).exp();
        self.sway = (self.sway + dt * self.rate).clamp(-0.39, 0.39);
        if armed && self.fatigue > 0.10 && self.clutch.is_none() {
            self.clutch = Some(now);
        }
        if let Some(start) = self.clutch {
            if self.fatigue > 0.45 && now - start >= 0.30 && self.slip.is_none() {
                self.slip = Some(now);
            } else if self.slip.is_none() && self.fatigue < 0.055 && now - start > 0.65 {
                self.clutch = None;
            }
        }
    }
    pub fn lean(&self) -> f32 {
        self.sway * 0.6
    }
    pub fn holding(&self) -> bool {
        self.clutch.is_some()
    }
    pub fn respond(&mut self, now: f64, anchor: Pos2, size: Vec2, home: Pos2) -> Option<Picture> {
        if let Some(fall) = &self.fall {
            return Some(fall.pose(now));
        }
        let start = self.clutch?;
        let t = (now - start) as f32;
        let sliding = self.slip.map_or(-1., |s| (now - s) as f32);
        let dangling = sliding >= 0.;
        let angle = self.sway + 0.055 * (t * 17.).sin() * (-2. * t).exp();
        // A short downward give before both forelegs straighten.
        let distance = if dangling {
            55.
        } else {
            7. - 5. * (1. - smooth(t / 0.11))
        };
        let at = anchor + emath::Rot2::from_angle(angle) * vec2(0., distance);
        let at = pos2(at.x, at.y.max(if dangling { 67. } else { 54. }));
        if sliding >= 0.31 {
            // Inherit both the cord velocity and the tangential velocity
            // from the last bit of pendulum motion.
            let mut velocity = self.velocity * 0.54;
            velocity.x -= self.rate * distance;
            self.fall = Some(Fall::new(now, at, velocity, size, home));
        }
        let action = if dangling { Action::Hang } else { Action::Hold };
        Some(Picture {
            at,
            right: false,
            angle,
            width: 106.,
            a: action,
            b: action,
            blend: 0.,
            sleep: 0.,
        })
    }
}

// Leave a usable catch window after the paws slip, while keeping one
// continuous ballistic trajectory (including the horizontal release speed).
const GRAVITY: f32 = 1760.;
pub(super) struct Fall {
    at: Pos2,
    speed: Vec2,
    start: f64,
    impact: f32,
    bounce: f32,
    pub landing: Pos2,
}

impl Visits {
    /// Use the last picture the user could see, before stepping the fall.
    /// Waiting for egui's drag threshold would miss a stationary catch.
    pub(in crate::desk) fn catching(
        &self,
        press: Pos2,
        now: f64,
    ) -> Option<(Pos2, f32, Vec2, bool)> {
        let picture = self.picture?;
        if !matches!(picture.a, Action::Fall | Action::Hang)
            || !picture
                .bounds(picture.a)
                .union(picture.bounds(picture.b))
                .expand(11.)
                .contains(press)
        {
            return None;
        }
        let balance = &self.visit.as_ref()?.balance;
        let velocity = balance.fall.as_ref().map_or(balance.velocity, |fall| {
            let t = ((now - fall.start) as f32).clamp(0., fall.impact);
            fall.speed + vec2(0., GRAVITY * t)
        });
        Some((picture.at, picture.angle, velocity, picture.right))
    }
}

impl Fall {
    fn new(start: f64, at: Pos2, velocity: Vec2, size: Vec2, home: Pos2) -> Self {
        let ground = floor(size.y, home.y);
        let y = velocity
            .y
            .clamp(-210., 510.)
            .max(-((at.y - 72.).max(0.) * 2. * GRAVITY).sqrt());
        let strike = (y * y + 2. * GRAVITY * (ground - at.y).max(0.)).sqrt();
        let impact = ((strike - y) / GRAVITY).max(0.05);
        let bounce = (2. * 0.18 * strike / GRAVITY).clamp(0.09, 0.28);
        let x =
            (at.x + velocity.x.clamp(-510., 510.) * impact).clamp(108., (size.x - 108.).max(108.));
        Self {
            at,
            speed: vec2((x - at.x) / impact, y),
            start,
            impact,
            bounce,
            landing: pos2(x, ground),
        }
    }
    pub fn done(&self, now: f64) -> bool {
        now - self.start >= (self.impact + self.bounce + 0.55) as f64
    }
    fn pose(&self, now: f64) -> Picture {
        let t = (now - self.start) as f32;
        let age = t - self.impact;
        let mut pose = Picture {
            at: self.at,
            right: self.speed.x > 0.,
            angle: 0.,
            width: 119.,
            a: Action::Fall,
            b: Action::Flop,
            blend: 0.,
            sleep: 0.,
        };
        if age < 0. {
            pose.at += self.speed * t + vec2(0., 0.5 * GRAVITY * t * t);
            pose.angle =
                (self.speed.x * 0.00072 + 0.17) * (t / self.impact * std::f32::consts::PI).sin();
        } else {
            pose.at = self.landing;
            let pass = age.min(self.bounce);
            let lift = 0.5 * GRAVITY * pass * (self.bounce - pass);
            pose.at.y += 17. - lift;
            pose.width = 128. + 7. * (-9. * age).exp() * (34. * age).cos();
            pose.a = Action::Flop;
            pose.b = Action::Crouch;
            pose.blend = smooth((age - self.bounce - 0.20) / 0.12);
        }
        pose
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SCREEN: Vec2 = Vec2::new(1440., 900.);
    const HOME: Pos2 = Pos2::new(1160., 620.);

    // Run real hand and contact dynamics, sampling at different display rates.
    fn swing(hz: i32, x: f32, hand: f32, distance: Vec2, fast: bool) -> (bool, bool, bool) {
        let mut balance = Balance::default();
        let mut line = Line::default();
        let mut seen = (false, false, false);
        let mut origin = Vec2::ZERO;
        for i in -3 * hz..4 * hz {
            let time = i as f64 / hz as f64;
            if i == 0 {
                origin = line.shift(hand);
            }
            let pull = if fast && (0.0..1.2).contains(&time) {
                Some(0.5 - 0.5 * (time as f32 * 5. * std::f32::consts::PI).cos())
            } else if !fast && (0.0..0.75).contains(&time) {
                Some(smooth(time as f32 / 0.65))
            } else {
                None
            };
            line.pull(pull.map(|t| (hand, origin + t * distance)));
            line.update_tracking(
                time,
                SCREEN.x,
                &[(6, 628.)],
                Some((x, 1.)),
                |t, velocity| {
                    balance.sample(t, velocity, time >= 0.);
                },
            );
            let anchor = line.point(SCREEN.x, x);
            if let Some(pic) = balance.respond(time, anchor, SCREEN, HOME) {
                match pic.a {
                    Action::Hold => seen.0 = true,
                    Action::Hang => {
                        assert!(seen.0);
                        seen.1 = true;
                    }
                    Action::Fall => {
                        assert!(seen.1);
                        seen.2 = true;
                    }
                    _ => {}
                }
            }
        }
        assert!(!balance.holding() || balance.fall.is_some());
        seen
    }

    #[test]
    fn slow_pull_and_release_is_safe_but_reversals_break_the_grip() {
        for hz in [30, 45, 60, 120] {
            for x in [262., 506., 750., 994.] {
                let hand = if x < 720. { x + 86. } else { x - 86. };
                let slow = swing(hz, x, hand, vec2(0., 44.), false);
                let release = swing(hz, x, hand, vec2(0., 99.), false);
                let quick = swing(hz, x, hand, vec2(0., 104.), true);
                let side = swing(hz, x, hand, vec2(90., 0.), true);
                assert_eq!(slow, (false, false, false), "{hz} fps x={x}");
                assert_eq!(release, (true, false, false), "{hz} fps x={x}");
                assert_eq!(quick, (true, true, true), "{hz} fps x={x}");
                assert_eq!(side, (true, true, true), "{hz} fps x={x}");
            }
        }
    }
    #[test]
    fn local_stress_recovers_and_automatic_motion_never_triggers_a_drop() {
        let mut b = Balance::default();
        for i in 0..=180 {
            let v = if i % 2 == 0 { 900. } else { -900. };
            b.sample(i as f64 / 60., vec2(0., v), false);
        }
        assert!(!b.holding());
        b.sample(3.02, vec2(0., -650.), true);
        b.sample(3.04, vec2(0., -650.), true);
        assert!(b.holding());
        for i in 1..120 {
            b.sample(3.04 + i as f64 / 60., Vec2::ZERO, true);
        }
        assert!(!b.holding() && b.slip.is_none());
        let distant = swing(60, 262., 1320., vec2(0., 104.), true);
        assert!(!distant.2);
    }

    #[test]
    fn catching_is_immediate_and_requires_a_new_press_on_the_airborne_pet() {
        let mut desk = Desk::default();
        desk.visits.choose(
            0.,
            &desk.line,
            SCREEN.x,
            HOME,
            &[],
            None,
            &Library::default(),
        );
        let fall = Fall::new(1., pos2(615., 140.), vec2(140., 120.), SCREEN, HOME);
        let airborne = fall.pose(1.38);
        let landing = fall.pose(1.92);
        desk.visits.visit.as_mut().unwrap().balance.fall = Some(fall);
        desk.visits.picture = Some(landing);
        assert!(desk.visits.catching(landing.at, 1.92).is_none());
        desk.visits.picture = Some(airborne);
        let press = airborne.at + vec2(4., -11.);
        let (_, _, speed, _) = desk.visits.catching(press, 1.39).unwrap();
        assert!((speed.y - 120. - GRAVITY * 0.39).abs() < 0.1);
        let ctx = Context::default();
        pet::load_atlas(&ctx);
        airborne.paint(&ctx.debug_painter(), &mut desk.player, 0, &mut Vec::new());
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let frame = |desk: &mut Desk, events: Vec<Event>| {
            let _ = ctx.run(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| desk.catch(ctx, 1.39),
            );
        };
        frame(&mut desk, vec![button(HOME, true)]);
        frame(&mut desk, vec![Event::PointerMoved(press)]);
        assert!(desk.grab.is_none() && desk.visits.falling());
        frame(&mut desk, vec![button(press, false)]);
        frame(&mut desk, vec![button(press, true)]);
        assert!(desk.grab.is_some());
        assert!(!desk.visits.active() && !desk.visits.falling() && desk.visits.extended());
    }

    #[test]
    fn fall_inherits_momentum_bounces_and_stays_on_screen() {
        for speed in [vec2(-480., -610.), vec2(210., 340.), vec2(2100., 100.)] {
            let start = pos2(115., 147.);
            let f = Fall::new(0., start, speed, SCREEN, HOME);
            assert_eq!(f.pose(0.).at, start);
            assert_eq!((f.landing.x - start.x).signum(), speed.x.signum());
            assert!((108.0..=SCREEN.x - 108.).contains(&f.landing.x));
            for t in 0..240 {
                let p = f.pose(t as f64 / 120.);
                assert!(p.at.y >= 71.99 && p.at.y <= SCREEN.y - 72.);
            }
            let rebound = f.pose((f.impact + f.bounce * 0.5) as f64);
            assert!(rebound.at.y < f.landing.y + 17.);
            assert!(!f.done(f.impact as f64) && f.done(2.));
        }
    }
}
