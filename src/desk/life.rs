//! An outing is temporary; only a deliberate user drag changes the saved home.
//! Deadlines are absolute. Neither a sleeping pet nor a parked cursor needs
//! a stream of animation frames.
use super::*;
use crate::{motion::smooth, pet::Frame, platform::approach::Sample};

const NOTICE: f32 = 177.;
const MEET: f32 = 214.;
const STEP: f32 = 82.;

#[derive(Default)]
pub(super) struct Life {
    routine: Routine,
    pub(super) pose: Acting,
}

#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Acting {
    pub frame: Frame,
    pub raised: f32,
    pub sleep: f32,
    pub look: Vec2,
    pub expecting: bool,
    pub moving: bool,
}

#[derive(Clone, Copy, Debug)]
enum Phase {
    Wait(f64),
    Outing(f64, Action),
    Attention,
    Meet(Pos2),
    Return { start: f64, from: Pos2 },
}
impl Default for Phase {
    fn default() -> Self {
        Self::Wait(f64::INFINITY)
    }
}

#[derive(Default)]
struct Routine {
    home: Option<Pos2>,
    at: Option<Pos2>,
    phase: Phase,
    last: f64,
    walked: f32,
    right: bool,
    gaze: Vec2,
    rng: fastrand::Rng,
    napped: bool,
    available: bool,
    last_hint: f64,
    speed: f32,
}

#[derive(Clone, Copy)]
struct Input {
    home: Pos2,
    size: Vec2,
    now: f64,
    pointer: Option<Sample>,
    busy: bool,
    hover: bool,
}

struct Tick {
    at: Pos2,
    pose: Acting,
    next: f32,
}
impl Tick {
    fn after(&mut self, seconds: f32) {
        self.next = self.next.min(seconds.max(0.001));
    }
    fn animate(&mut self) {
        // egui subtracts an estimated frame from the requested delay.
        self.after(1. / 42.);
    }
}

// Sample all choices once, at the start of the action. The pose at any
// instant depends only on elapsed time, never on how often egui repaints.
#[derive(Clone, Copy, Debug)]
enum Action {
    Walk(Walk),
    Glance(f32),
    Listen(f32),
    Follow(f32),
    Sniff(f32),
    Stretch(f32),
    Nod(f32),
    Nap(f32),
}

#[derive(Clone, Copy, Debug)]
struct Walk {
    delta: Vec2,
    arc: f32,
    lane: bool,
    outward: f32,
    linger: f32,
    inward: f32,
    turn: Frame,
}

impl Walk {
    fn choose(home: Pos2, size: Vec2, rng: &mut fastrand::Rng) -> Self {
        let left = home.x - position(size, [0., 0.]).x;
        let right = position(size, [1., 1.]).x - home.x;
        // Either direction is possible in the open. Near an edge, walk
        // towards the roomier side instead of striding against the boundary.
        let east = if left.min(right) < 104. {
            right > left
        } else {
            rng.bool()
        };
        let room = (if east { right } else { -left }).clamp(-274., 274.);
        let lane = home.y < 334.;
        let dx = room * (0.47 + rng.f32() * 0.49) * if lane { 0.54 } else { 1. };
        let (dy, arc, distance) = if lane {
            // Descend beside the rope before turning into the open desktop.
            let depth = (size.y - 140.).min(386. + 62. * rng.f32());
            let dy = depth - home.y;
            (dy, 0., dy.abs().max(dx.abs() * 1.7))
        } else {
            let sign = if home.y > size.y - 178. || (home.y > 385. && rng.bool()) {
                -1.
            } else {
                1.
            };
            let dy = sign * (8. + 16. * rng.f32());
            (dy, sign * (6. + 16. * rng.f32()), dx.abs())
        };
        Self {
            delta: vec2(dx, dy),
            arc,
            lane,
            outward: (distance / (91. + rng.f32() * 49.)).max(0.94),
            inward: (distance / (97. + rng.f32() * 54.)).max(0.93),
            linger: 0.56 + rng.f32() * 2.08,
            turn: if rng.bool() {
                Frame::Look(rng.bool())
            } else {
                Frame::Sit
            },
        }
    }

    fn route(self, home: Pos2, size: Vec2, progress: f32) -> Pos2 {
        let d = self.delta;
        let point = if self.lane {
            home + vec2(
                d.x * smooth((progress - 0.55) / 0.45),
                d.y * smooth(progress / 0.79),
            )
        } else {
            let t = smooth(progress);
            home + d * t + vec2(0., self.arc * (std::f32::consts::PI * t).sin())
        };
        point.clamp(position(size, [0., 0.]), position(size, [1., 1.]))
    }
}

impl Action {
    // The only continuous redraws are movement and short transitions. The
    // destination pause, steady glances, and settled naps use a single wakeup.
    fn play(self, age: f32, home: Pos2, size: Vec2, right: bool, out: &mut Tick) -> bool {
        match self {
            Self::Walk(walk) => {
                let back = walk.outward + walk.linger;
                let end = back + walk.inward;
                if age >= end {
                    return false;
                }
                let progress = if age < walk.outward {
                    age / walk.outward
                } else if age < back {
                    out.at = walk.route(home, size, 1.);
                    out.pose.frame = walk.turn;
                    out.after(back - age);
                    return true;
                } else {
                    (end - age) / walk.inward
                };
                out.at = walk.route(home, size, progress);
                out.pose.moving = progress > 0. && progress < 1.;
                out.animate();
            }
            // Short, seated gestures share the idle rig instead of changing
            // the entire pose. Each curve starts and ends with zero velocity.
            Self::Listen(seconds) | Self::Follow(seconds) | Self::Sniff(seconds)
                if age < seconds =>
            {
                let t = age / seconds;
                let side = if right { 1. } else { -1. };
                let ramp = |start: f32, end: f32| smooth((t - start) / (end - start));
                let pulse = |a, b, c, d| ramp(a, b) * (1. - ramp(c, d));
                let look = match self {
                    Self::Listen(_) => {
                        // A little tilt, a pause, then a smaller tilt the other way.
                        let a = pulse(0., 0.18, 0.34, 0.57);
                        let b = pulse(0.41, 0.63, 0.77, 1.);
                        vec2(0.91 * a - 0.58 * b, -0.48 * a - 0.20 * b)
                    }
                    Self::Follow(_) => {
                        // Follow an arc with the eyes before settling at home.
                        let f = ramp(0.08, 0.81);
                        let weight = pulse(0., 0.15, 0.80, 1.);
                        vec2(
                            0.82 - 1.64 * f,
                            -0.24 - 0.73 * (std::f32::consts::PI * f).sin(),
                        ) * weight
                    }
                    _ => {
                        let lean = pulse(0., 0.26, 0.69, 1.);
                        let nose = 0.28 * pulse(0.24, 0.33, 0.35, 0.44)
                            + 0.2 * pulse(0.48, 0.56, 0.59, 0.68);
                        vec2(0.36 * lean, 0.67 * lean + nose)
                    }
                };
                out.pose.look = look * vec2(side, 1.);
                out.animate();
            }
            Self::Glance(seconds) if age < seconds => {
                let gaze = smooth(age / 0.31) * smooth((seconds - age) / 0.30);
                out.pose.frame = Frame::Look(right);
                out.pose.look = vec2(if right { 0.74 } else { -0.74 }, -0.3) * gaze;
                if age < 0.31 || seconds - age < 0.31 {
                    out.animate()
                } else {
                    out.after(seconds - age - 0.30)
                }
            }
            Self::Stretch(seconds) if age < seconds => {
                let t = age / seconds;
                out.pose.frame = if (0.13..0.88).contains(&t) {
                    Frame::Stretch(right)
                } else {
                    Frame::Drowsy
                };
                out.pose.raised = -3.1 * (t * std::f32::consts::TAU).sin();
                out.animate();
            }
            Self::Nod(seconds) if age < seconds => {
                let t = age / seconds;
                out.pose.frame = Frame::Drowsy;
                out.pose.raised = -3.8 * (t * std::f32::consts::TAU).sin().powi(2);
                out.animate();
            }
            Self::Nap(seconds) if age < seconds => {
                if age < 0.48 || age > seconds - 0.51 {
                    out.pose.frame = Frame::Drowsy;
                    out.after(if age < 0.48 {
                        0.48 - age
                    } else {
                        seconds - age
                    });
                } else {
                    out.pose.frame = Frame::Nap;
                    out.pose.sleep = smooth((age - 0.48) / 0.6);
                    if out.pose.sleep < 1. {
                        out.animate()
                    } else {
                        out.after(seconds - age - 0.50)
                    }
                }
            }
            _ => return false,
        }
        true
    }
}

impl Routine {
    fn choose(&mut self, home: Pos2, size: Vec2) -> Action {
        // Weight short walks at 30%. The remaining choices stay home.
        // Don't go straight back to sleep after waking from a long nap.
        let rng = &mut self.rng;
        let choice = rng.u8(0..if self.napped { 17 } else { 20 });
        self.napped = choice >= 17;
        self.right = rng.bool();
        match choice {
            0..=5 => {
                let walk = Walk::choose(home, size, rng);
                self.right = walk.delta.x > 0.;
                Action::Walk(walk)
            }
            6..=7 => Action::Glance(1.2 + rng.f32() * 2.8),
            8..=9 => Action::Stretch(1.7 + rng.f32() * 1.2),
            10 => Action::Nod(1.55 + rng.f32() * 1.3),
            11..=12 => Action::Listen(1.5 + rng.f32() * 1.1),
            13..=14 => Action::Follow(1.8 + rng.f32() * 1.3),
            15..=16 => Action::Sniff(1.4 + rng.f32() * 0.65),
            _ => Action::Nap(17. + rng.f32() * 32.),
        }
    }

    fn reset(&mut self, home: Pos2, now: f64) {
        self.home = Some(home);
        self.at = Some(home);
        self.phase = Phase::Wait(now + 3.5 + self.rng.f64() * 2.75);
        self.available = true;
        self.walked = 0.;
        self.right = false;
        self.last = now;
        self.last_hint = 0.;
        self.speed = 0.;
        self.gaze = Vec2::ZERO;
    }
    fn tick(&mut self, input: Input) -> Tick {
        let Input {
            home,
            size,
            now,
            pointer,
            busy,
            hover,
        } = input;
        if self.home != Some(home) {
            self.reset(home, now)
        }
        let at = self.at.unwrap_or(home);
        let dt = ((now - self.last) as f32).clamp(0., 0.05);
        self.last = now;
        let mut out = Tick {
            at,
            pose: Acting::default(),
            next: f32::INFINITY,
        };
        let mouse = pointer.map(|s| s.pos);
        let delta = mouse.map_or(Vec2::splat(1e5), |p| p - at);
        let dist = delta.length();
        let down = pointer.is_some_and(|s| s.down);
        let near = dist
            < if matches!(self.phase, Phase::Attention) {
                NOTICE + 26.
            } else {
                NOTICE
            };
        let offered = hover || pointer.is_some_and(|s| s.drag && s.down);
        if offered {
            self.last_hint = now
        }
        // A native DragEnter can change the OS cursor and temporarily
        // obscure the initial drag hint. Bridge that gap, never a release.
        let keep = matches!(self.phase, Phase::Meet(_)) && down && now - self.last_hint < 0.18;
        let inside = mouse.is_some_and(|p| Rect::from_min_size(Pos2::ZERO, size).contains(p));
        let origin = if let Phase::Meet(start) = self.phase {
            start
        } else {
            at
        };
        let can_meet = (offered || keep)
            && inside
            && dist < MEET + if keep { 36. } else { 0. }
            && mouse.is_some_and(|p| p.distance(origin) < MEET + 65.);
        let away = at.distance(home) > 1.;
        self.available = !busy && !down && !offered && !near;
        if busy {
            // Return the tools to their familiar place after the delivery.
            // A nearby pointer still keeps them steady for a click.
            self.phase = Phase::Wait(now + if away { 0.36 } else { 6.5 });
        } else if can_meet {
            self.phase = Phase::Meet(origin);
        } else if near && !down {
            self.phase = Phase::Attention;
        } else if matches!(self.phase, Phase::Attention | Phase::Meet(_)) {
            self.phase = Phase::Wait(now + if away { 0.58 } else { 6.5 });
        }

        let target = if let Phase::Attention = self.phase {
            (delta / 111.).clamp(Vec2::splat(-1.), Vec2::splat(1.))
        } else {
            Vec2::ZERO
        };
        // Ease the glance, including when the pointer changes direction.
        self.gaze += (target - self.gaze) * (1. - (-dt * 19.).exp());
        if (self.gaze - target).length() < 0.01 {
            self.gaze = target
        } else {
            out.animate()
        }
        out.pose.look = self.gaze;

        if let Phase::Wait(until) = self.phase
            && now >= until
        {
            self.phase = if away {
                Phase::Return {
                    start: now,
                    from: at,
                }
            } else {
                Phase::Outing(now, self.choose(home, size))
            };
        }
        let mut speed = 0.;
        match self.phase {
            Phase::Wait(until) => out.after((until - now) as f32),
            Phase::Attention => {
                if delta.x.abs() > 18. {
                    self.right = delta.x > 0.
                }
                out.pose.frame = Frame::Look(self.right);
            }
            Phase::Meet(_) => {
                let goal = position(size, normalize(size, mouse.unwrap_or(at) - vec2(0., 24.)));
                let d = goal - at;
                let length = d.length();
                // Close the last few points softly and stop chasing jitter
                // once the file is close enough to sit between the paws.
                if length > 17. && dist > 43. {
                    // Start from rest even when the GUI was asleep between
                    // cursor samples. A long idle interval is not running time.
                    let dt = if self.speed == 0. { dt.min(0.016) } else { dt };
                    speed = (self.speed + dt * 7800.).min(630.);
                    let step = (length * (1. - (-dt * 13.).exp())).min(dt * speed);
                    out.at += d * (step / length);
                    out.pose.moving = true;
                    out.animate();
                }
                out.pose.expecting = true;
                if keep && !offered {
                    out.after(0.19 - (now - self.last_hint) as f32);
                }
            }
            Phase::Return { from, start } => {
                let t = (now - start) as f32 / (from.distance(home) / 185.).clamp(0.55, 2.25);
                out.at = from.lerp(home, smooth(t));
                out.pose.moving = t < 0.98;
                if t >= 1. {
                    self.phase = Phase::Wait(now + 6. + 8. * self.rng.f64());
                    out.at = home;
                }
                out.animate();
            }
            Phase::Outing(start, action) => {
                if !action.play((now - start) as f32, home, size, self.right, &mut out) {
                    out.at = home;
                    // Occasionally follow up soon, but usually leave the UI
                    // asleep for a longer interval before choosing anew.
                    let pause = if !self.napped && self.rng.f32() < 0.19 {
                        2.8 + self.rng.f64() * 3.
                    } else {
                        10. + self.rng.f64() * 20.
                    };
                    self.phase = Phase::Wait(now + pause);
                    out.after(pause as f32);
                }
            }
        }
        if out.pose.moving {
            let shift = out.at - at;
            if shift.x.abs() > 0.08 {
                self.right = shift.x > 0.
            }
            self.walked = (self.walked + shift.length() / STEP) % 1.;
            out.pose.frame = Frame::Trot(self.right, (self.walked * 4.) as usize);
            // Only the airborne stride lifts from the floor. The other
            // three cels already describe the vertical recoil of the gait.
            out.pose.raised = 1.6
                * (self.walked * std::f32::consts::PI * 4.)
                    .min(std::f32::consts::PI)
                    .sin()
                    .powi(2);
        }
        self.speed = speed;
        self.at = Some(out.at);
        out
    }
}

impl App {
    pub(super) fn animate_pet(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        home: Pos2,
        hover: bool,
    ) -> Pos2 {
        let now = self.clock;
        let ped = self.desk.area.unwrap_or_else(|| ctx.screen_rect());
        let enabled = motion::enabled(ctx) && !self.store.data.pet_still;
        if !enabled || self.desk.grab.is_some() {
            self.desk.life = Life::default();
            return home;
        }
        let busy = self.desk.aim
            || self.desk.picker
            || self.desk.parcel.is_some()
            || self
                .desk
                .play
                .is_some_and(|then| now - then < play::DURATION as f64)
            || self.desk.pat.is_some_and(|then| now - then < 1.32)
            || self.outgoing.active()
            || ctx.input(|i| i.pointer.primary_down());
        let life = &mut self.desk.life;
        let at = life.routine.at.unwrap_or(home);
        let mut pointer = self.desk.watch.sample(ctx, ped, at);
        if hover && let Some(pos) = desktop::pointer(frame, ctx) {
            pointer = Some(Sample {
                pos,
                down: true,
                drag: true,
            });
        } else if let Some(pos) = ctx.input(|i| i.pointer.hover_pos())
            && pointer.is_none_or(|s| !s.down && s.pos.distance(pos) < 24.)
        {
            pointer = Some(Sample {
                pos,
                ..Default::default()
            });
        }
        // A separate pet viewport can be hovered while the root reports
        // no local cursor. Keep the pet at the menu until the user leaves.
        if let Some(pos) = self.desk.toolbar.parked
            && !hover
            && pointer.is_none_or(|sample| !sample.drag)
        {
            pointer = Some(Sample {
                pos,
                ..Default::default()
            });
        }
        let was_active = life.routine.at.is_some_and(|v| v != home);
        let tick = life.routine.tick(Input {
            home,
            size: ped.size(),
            now,
            pointer,
            busy,
            hover,
        });
        life.pose = tick.pose;
        if tick.next.is_finite() {
            ctx.request_repaint_after(Duration::from_secs_f32(tick.next));
        }
        if was_active != (tick.at != home) || tick.at.y + 122. > self.desk.surface_height {
            self.desk.check_at = 0.;
            ctx.request_repaint();
        }
        tick.at
    }
}

impl Life {
    pub(super) fn land(&mut self, home: Pos2, at: Pos2, now: f64) {
        self.resume(home, at, now);
        self.routine.phase = Phase::Wait(now + 0.65);
    }

    pub(super) fn resume(&mut self, home: Pos2, at: Pos2, now: f64) {
        self.rest(home, now);
        self.routine.at = Some(at);
    }

    pub(super) fn may_visit(&self) -> bool {
        let routine = &self.routine;
        routine.available
            && routine.gaze == Vec2::ZERO
            && matches!(routine.phase, Phase::Wait(_))
            && routine
                .home
                .zip(routine.at)
                .is_some_and(|(a, b)| a.distance_sq(b) <= 1.)
    }

    // Preserve the proximity watcher and RNG stream across rope visits.
    pub(super) fn rest(&mut self, home: Pos2, now: f64) {
        self.routine.reset(home, now);
        self.pose = Acting::default();
    }

    pub(super) fn away(&self) -> bool {
        self.routine.home != self.routine.at
    }

    pub(super) fn travel_bottom(&self, home: Pos2) -> f32 {
        if !self.away() {
            return home.y;
        }
        // Reserve a lane for the entire outing once. Most walks from the top
        // of a large screen only need the first few hundred points of it.
        let y = self.routine.at.unwrap_or(home).y;
        if matches!(self.routine.phase, Phase::Meet(_)) {
            home.y.max(y) + MEET
        } else {
            home.y.max(y).max(450.) + 48.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn idle(now: f64) -> Input {
        Input {
            now,
            home: pos2(1080., 550.),
            size: vec2(1440., 900.),
            pointer: None,
            busy: false,
            hover: false,
        }
    }
    fn cursor(now: f64, x: f32, down: bool, drag: bool) -> Input {
        Input {
            pointer: Some(Sample {
                pos: pos2(x, 550.),
                down,
                drag,
            }),
            ..idle(now)
        }
    }
    fn seeded() -> Routine {
        Routine {
            rng: fastrand::Rng::with_seed(42),
            ..Default::default()
        }
    }

    #[test]
    fn varied_plans_and_no_consecutive_naps() {
        let mut r = seeded();
        let base = idle(0.);
        let mut seen = [false; 9];
        let mut slept = false;
        for _ in 0..128 {
            let action = r.choose(base.home, base.size);
            let index = match action {
                Action::Walk(walk) => usize::from(walk.delta.x > 0.),
                Action::Glance(_) => 2,
                Action::Stretch(_) => 3,
                Action::Nod(_) => 4,
                Action::Nap(_) => 5,
                Action::Listen(_) => 6,
                Action::Follow(_) => 7,
                Action::Sniff(_) => 8,
            };
            assert!(!slept || index != 5);
            slept = index == 5;
            seen[index] = true;
        }
        assert!(seen.into_iter().all(|v| v));
    }

    #[test]
    fn seated_gestures_come_to_rest_and_yield_to_the_pointer() {
        for action in [Action::Listen(2.), Action::Sniff(2.), Action::Follow(2.)] {
            let mut r = seeded();
            r.tick(idle(0.));
            r.phase = Phase::Outing(1., action);
            let mut previous = Vec2::ZERO;
            let mut maximum = 0_f32;
            for n in 0..=120 {
                let input = idle(1. + f64::from(n) / 60.);
                let tick = r.tick(input);
                assert_eq!(tick.at, input.home);
                assert_eq!(tick.pose.frame, Frame::Sit);
                let look = tick.pose.look;
                maximum = maximum.max(look.length());
                assert!((look - previous).length() < 0.12);
                previous = look;
            }
            assert!(maximum > 0.7);
            assert_eq!(previous, Vec2::ZERO);
            r.phase = Phase::Outing(3., action);
            assert!(matches!(
                r.tick(cursor(3.5, 1150., false, false)).pose.frame,
                Frame::Look(true)
            ));
        }
    }

    #[test]
    fn rope_visit_requires_quiet_home() {
        let mut life = Life::default();
        let home = idle(0.).home;
        assert!(!life.may_visit());
        life.rest(home, 0.);
        assert!(life.may_visit());
        life.pose = life.routine.tick(cursor(1., 1170., false, false)).pose;
        assert!(!life.may_visit());
        life.rest(home, 2.);
        assert!(life.may_visit());
        assert!(!life.away());
        assert_eq!(life.pose.frame, Frame::Sit);
    }

    #[test]
    fn walk_stretch_doze_sleep_then_stop_rendering() {
        let mut r = seeded();
        let home = idle(0.).home;
        assert!((3.5..=6.25).contains(&r.tick(idle(0.)).next));
        let walk = Walk::choose(home, idle(0.).size, &mut r.rng);
        r.phase = Phase::Outing(3.5, Action::Walk(walk));
        let mut seen = [false; 4];
        let mut prev = home;
        let frames = ((walk.outward + walk.linger + walk.inward) * 60.).ceil() as usize;
        for n in 0..=frames {
            let t = r.tick(idle(3.5 + n as f64 / 60.));
            assert!(t.at.distance(prev) < 7., "{n} {}", t.at.distance(prev));
            prev = t.at;
            match t.pose.frame {
                Frame::Trot(_, id) => seen[id] = true,
                Frame::Stretch(_) | Frame::Drowsy | Frame::Nap => assert_eq!(t.at, home),
                _ => {}
            }
        }
        assert!(seen.into_iter().all(|v| v));
        assert_eq!(prev, home);
        r.phase = Phase::Outing(12., Action::Stretch(2.));
        assert!(matches!(r.tick(idle(13.)).pose.frame, Frame::Stretch(_)));
        r.phase = Phase::Outing(14., Action::Nap(30.));
        assert_eq!(r.tick(idle(14.)).pose.frame, Frame::Drowsy);
        let asleep = r.tick(idle(25.));
        assert!(asleep.next > 9.);
        assert_eq!(asleep.pose.frame, Frame::Nap);
        assert_eq!(asleep.pose.sleep, 1.);
        let awake = r.tick(cursor(25.1, 936., false, false));
        assert_eq!(awake.pose.frame, Frame::Look(false));
        assert_eq!(awake.pose.sleep, 0.);
        assert_eq!(
            r.tick(cursor(25.24, 1224., false, false)).pose.frame,
            Frame::Look(true)
        );
        for i in 1..=30 {
            r.tick(cursor(25.24 + i as f64 / 60., 1224., false, false));
        }
        assert!(r.tick(cursor(26., 1224., false, false)).next.is_infinite());
    }

    #[test]
    fn cursor_interrupts_walk_without_jumping_and_the_pet_walks_back() {
        let mut r = seeded();
        r.tick(idle(0.));
        let walk = Walk::choose(idle(0.).home, idle(0.).size, &mut r.rng);
        r.phase = Phase::Outing(5. - f64::from(walk.outward), Action::Walk(walk));
        let p = r.tick(idle(5.)).at;
        assert!(p.distance(idle(0.).home) > 80.);
        assert_eq!(r.tick(cursor(5.01, p.x - 60., false, false)).at, p);
        let stop = r.tick(idle(5.12));
        assert_eq!(stop.at, p);
        assert!(stop.next < 1.);
        r.tick(idle(5.71));
        assert_eq!(r.tick(idle(8.)).at, idle(0.).home);
    }

    #[test]
    fn meet_only_near_external_drags_and_hold_still_for_drop() {
        let mut r = seeded();
        let home = idle(0.).home;
        r.tick(idle(0.));
        assert_eq!(r.tick(cursor(0.2, 1210., true, false)).at, home);
        assert_eq!(r.tick(cursor(0.3, 1360., true, true)).at, home);
        let mut pos = home;
        for n in 1..=35 {
            let tick = r.tick(cursor(0.3 + n as f64 / 60., 1220., true, true));
            assert!(tick.pose.expecting);
            assert!(tick.at.distance(pos) < 11.2);
            pos = tick.at;
        }
        assert!(pos.distance(pos2(1220., 550.)) < 44.);
        let next = r.tick(cursor(1., 1220., true, true));
        assert_eq!(next.at, pos);
        assert!(next.next.is_infinite());
        let dropped = r.tick(Input {
            busy: true,
            ..idle(1.1)
        });
        assert!(!dropped.pose.expecting);
        assert_eq!(dropped.at, pos);
        assert_eq!(r.home, Some(home));
        r.tick(idle(1.51));
        assert_eq!(r.tick(idle(2.51)).at, home);
    }

    #[test]
    fn route_stays_on_the_current_screen() {
        let mut rng = fastrand::Rng::with_seed(99);
        for size in [vec2(850., 600.), vec2(1440., 900.), vec2(3840., 2160.)] {
            for base in [[0., 0.], [1., 1.], [0.5, 0.6], [1., 0.]] {
                let home = position(size, base);
                for _ in 0..12 {
                    let walk = Walk::choose(home, size, &mut rng);
                    for n in 0..=60 {
                        let at = walk.route(home, size, n as f32 / 60.);
                        assert!(
                            at.x >= 107.99
                                && at.y >= 121.99
                                && at.x <= size.x - 107.99
                                && at.y <= size.y - 125.99
                        );
                    }
                }
            }
        }
    }
}
