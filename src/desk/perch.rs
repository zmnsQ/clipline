//! Rope visits are decisions at rest, not a repeating animation track.
//! Ballistic flight, contact impulses and the hanging load share a clock.
use super::{string::Line, *};
use crate::{motion::smooth, pet::Action};
use fastrand::Rng;
mod balance;
mod placement;
use placement::Placement;

pub(super) fn floor(height: f32, home: f32) -> f32 {
    home.max((height * 0.72).min(650.)).min(height - PET_EDGE.y)
}

#[derive(Default)]
pub(super) struct Visits {
    rng: Rng,
    next: f64,
    armed: bool,
    last_x: Option<f32>,
    pub(super) request: Option<Call>,
    waiting_for_line: Option<(Call, f64)>,
    visit: Option<Visit>,
    picture: Option<Picture>,
    ringing: bool,
    delivery: Delivery,
    pulling: bool,
    released: Option<f64>,
}

#[derive(Default)]
struct Delivery {
    start: Option<f64>,
    attached: usize,
    settling: bool,
}

impl Delivery {
    // Advance past every contact crossed since the last repaint. In particular,
    // do not replay hidden paper when the user pages back or restores motion.
    fn contacts<'a>(&mut self, parcel: Option<&'a Parcel>, now: f64, animate: bool) -> &'a [u64] {
        let start = parcel.map(|p| p.start);
        if self.start != start {
            self.start = start;
            self.attached = 0;
        }
        let Some(parcel) = parcel else {
            return &[];
        };
        let age = parcel.age(now);
        if !animate || age >= SETTLED {
            self.attached = parcel.ids.len();
            return &[];
        }
        self.attached = self.attached.min(parcel.ids.len());
        let first = self.attached;
        while self.attached < parcel.ids.len() && age >= LAND + landing_delay(self.attached) {
            self.attached += 1;
        }
        &parcel.ids[first..self.attached]
    }

    // Contacts must follow update_tracking: that is where freshly visible
    // pegs get their pendula. Positive rotation carries the bottom to the left.
    fn attach(line: &mut Line, pegs: &[(u64, f32)], ids: &[u64], from_x: f32, width: f32) -> bool {
        let mut hit = false;
        for &(id, x) in pegs {
            if ids.contains(&id) {
                let travel = ((from_x - x) / width.max(1.)).clamp(-1., 1.);
                line.tap(id, 0.32 * travel.signum() + 0.26 * travel);
                hit = true;
            }
        }
        hit
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Call {
    Play,
    Sleep,
}

#[derive(Clone, Copy)]
struct Flight {
    from: Pos2,
    to: Pos2,
    start: f64,
    duration: f32,
    gravity: f32,
}

impl Flight {
    fn new(from: Pos2, to: Pos2, start: f64, g: f32) -> Self {
        // Solve the two halves at the apex, leaving headroom under the
        // top edge. Scale time for unusually long horizontal jumps.
        let peak = 46_f32.min(from.y.min(to.y) - 9.);
        Self::over(from, to, start, g, peak)
    }
    fn over(from: Pos2, to: Pos2, start: f64, g: f32, peak: f32) -> Self {
        let span = (from.y - peak).sqrt() + (to.y - peak).sqrt();
        let duration = (span * (2. / g).sqrt())
            .max((to.x - from.x).abs() / 1240.)
            .max(0.49);
        Self {
            from,
            to,
            start,
            duration,
            gravity: 2. * (span / duration).powi(2),
        }
    }
    fn end(self) -> f64 {
        self.start + self.duration as f64
    }
    fn velocity(self, t: f32) -> f32 {
        (self.to.y - self.from.y) / self.duration + self.gravity * self.duration * (t - 0.5)
    }
    fn sample(self, now: f64) -> Picture {
        let t = ((now - self.start) as f32 / self.duration).clamp(0., 1.);
        let mut at = self.from.lerp(self.to, t);
        at.y -= 0.5 * self.gravity * self.duration.powi(2) * t * (1. - t);
        let right = self.to.x > self.from.x;
        let bank = if right { 1. } else { -1. };
        let dive = smooth((t - 0.50) / 0.055);
        let size = (110. + 6. * (std::f32::consts::PI * t).sin()).min((at.y - 1.) * 1.94);
        Picture {
            at,
            right,
            angle: bank * (self.velocity(t) / 5500.).clamp(-0.18, 0.16),
            width: size * (0.84 + 0.16 * dive),
            a: Action::Leap,
            b: Action::Dive,
            blend: dive,
            sleep: 0.,
        }
    }
}

// Releasing a carried pet starts in contact. It never goes through the
// on-ground crouch or flight used for a spontaneous jump.
#[derive(Clone, Copy)]
enum Arrival {
    Jump(Flight),
    Placed(Placement),
}

// The dive is taller than the seated pose. Keep ears clear of the screen
// edge as the paws touch the strand, then relax the clearance while settling.
fn landing_y(surface: f32) -> f32 {
    (surface + 6.).max(54.)
}

fn weight(kind: u8) -> f32 {
    [0.94, 0.91, 1.09, 1.025][kind.min(3) as usize]
}

struct Tap {
    at: f32,
    force: f32,
}
struct Visit {
    automatic: bool,
    dismissed: bool,
    balance: balance::Balance,
    start: f64,
    arrival: Arrival,
    x: f32,
    down: Option<Flight>,
    weight: f32,
    width: f32,
    target: Option<u64>,
    contact: bool,
    pushed: bool,
    right: bool,
    taps: Vec<Tap>,
    hit: usize,
    bed: f32,
    leave: f32,
}

#[derive(Clone, Copy)]
struct Picture {
    at: Pos2,
    right: bool,
    angle: f32,
    width: f32,
    a: Action,
    b: Action,
    blend: f32,
    sleep: f32,
}

impl Picture {
    fn bounds(self, frame: Action) -> Rect {
        // Match the shoulders in the two batting poses. The paw reaches
        // out beyond the edge of the torso on the last cel.
        let (dx, dy, aspect) = match frame {
            Action::Leap => (0., 0., 1.13),
            Action::Dive => (0., 0., 0.98),
            Action::Rest => (0., 0., 0.785),
            Action::Bat => (0.055, 0.095, 0.96),
            Action::Crouch => (0., 0., 0.824),
            Action::Nap => (0., 0., 0.769),
            Action::Hold => (0., 0., 336. / 270.),
            Action::Hang => (0., 0., 325. / 270.),
            Action::Fall => (0., 0., 334. / 296.),
            Action::Flop => (0., 0., 246. / 308.),
        };
        let shift = vec2(if self.right { dx } else { -dx }, dy) * self.width;
        Rect::from_center_size(self.at + shift, vec2(self.width, self.width * aspect))
    }

    fn paint(self, p: &Painter, player: &mut pet::Player, kind: u8, hits: &mut Vec<Rect>) {
        // Keep a single silhouette through the weight transfer. The
        // crouch bridges lying down and rising while the line moves.
        let frame = match (self.a, self.b) {
            (Action::Rest, Action::Nap) if (0.24..0.70).contains(&self.blend) => Action::Crouch,
            (_, Action::Bat) if self.blend > 0.43 => Action::Bat,
            _ if self.blend >= 0.5 => self.b,
            _ => self.a,
        };
        player.action(p, kind, frame, self.bounds(frame), self.right, self.angle);
        if self.sleep > 0. {
            let side = if self.right { -1. } else { 1. };
            for i in 0..3 {
                let n = i as f32;
                let alpha = smooth(self.sleep * 1.7 - n * 0.35);
                let pt = self.at + vec2(side * (47. + 12. * n), -17. - 13. * n + 7. * (1. - alpha));
                let size = 12. + n * 2.5;
                if desktop::clips_drawing() && alpha > 0.01 {
                    hits.push(Rect::from_center_size(pt, Vec2::splat(size + 2.)));
                }
                let font = bold(size);
                for (dy, color) in [(1.4, rgb(0x344f74)), (0., WHITE)] {
                    p.text(
                        pt + vec2(0., dy),
                        Align2::CENTER_CENTER,
                        "Z",
                        font.clone(),
                        color.gamma_multiply(alpha),
                    );
                }
            }
        }
    }
}

impl Visits {
    fn automatic_enabled(data: &Library, has_card: bool) -> bool {
        data.auto_perch_sleep || data.auto_perch_play && has_card
    }

    // Draw one deadline on activation, not on every animation frame. Hiding
    // the line or disabling automatic visits must not bank an overdue jump.
    fn automatic_deadline(&mut self, now: f64, allowed: bool, interacting: bool) -> Option<f64> {
        const QUIET: f64 = 10. * 60.;
        if !allowed {
            self.armed = false;
            return None;
        }
        if !self.armed {
            self.next = self.next.max(now + QUIET * (1. + self.rng.f64()));
            self.armed = true;
        }
        if interacting {
            self.next = self.next.max(now + QUIET);
            return None;
        }
        Some(self.next)
    }

    pub(super) fn active(&self) -> bool {
        self.visit.is_some()
    }
    pub(super) fn center_angle(&self) -> Option<(Pos2, f32)> {
        self.picture.map(|p| (p.at, p.angle))
    }

    pub(super) fn extended(&self) -> bool {
        self.active() || self.ringing || self.pulling
    }
    pub(super) fn falling(&self) -> bool {
        self.visit
            .as_ref()
            .is_some_and(|v| v.balance.fall.is_some())
    }
    pub(super) fn show(
        &self,
        p: &Painter,
        player: &mut pet::Player,
        kind: u8,
        hits: &mut Vec<Rect>,
    ) -> bool {
        let Some(pose) = self.picture else {
            return false;
        };
        pose.paint(p, player, kind, hits);
        hits.extend(player.body.regions());
        true
    }

    pub(super) fn interrupt(&mut self, now: f64) {
        self.request = None;
        self.waiting_for_line = None;
        self.released = None;
        self.pulling = false;
        if let Some(visit) = &mut self.visit {
            visit.dismissed = true;
            self.finish(now);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn choose(
        &mut self,
        now: f64,
        line: &Line,
        width: f32,
        start: Pos2,
        slots: &[Slot],
        call: Option<Call>,
        data: &Library,
    ) {
        let rng = &mut self.rng;
        // A gap is within reach of either neighbouring sheet. On a sparse
        // line the outer edge of the last card is a valid perch too.
        let mut choices = Vec::new();
        for slot in slots {
            let SlotKey::Card(id, _) = slot.key else {
                continue;
            };
            for dir in [-1., 1.] {
                let x = slot.rect.center().x + dir * (slot.rect.width() / 2. + 17.);
                if (0.155 * width..0.844 * width).contains(&x) {
                    choices.push((x, Some(id), dir < 0.));
                }
            }
        }
        if call.is_none() && !Self::automatic_enabled(data, !choices.is_empty()) {
            // A play-only visit needs a reachable card.
            self.armed = false;
            return;
        }
        if choices.is_empty() {
            choices.push((width * (0.34 + 0.32 * rng.f32()), None, rng.bool()));
        }
        // Prefer a reachable nearby gap and avoid the previous perch.
        let closest = choices
            .iter()
            .map(|p| (p.0 - start.x).abs())
            .fold(f32::INFINITY, f32::min);
        choices.retain(|p| (p.0 - start.x).abs() <= (closest + 590.).max(1050.));
        if let Some(last) = self.last_x
            && choices.iter().any(|p| (p.0 - last).abs() > 100.)
        {
            choices.retain(|p| (p.0 - last).abs() > 100.);
        }
        let (gap, target, right) = choices[rng.usize(..choices.len())];
        let x = gap + (rng.f32() - 0.5) * 12.;
        self.last_x = Some(x);
        let outcome = rng.f32();
        let (play, sleep) = match call {
            Some(Call::Play) => (true, target.is_none()),
            Some(Call::Sleep) => (false, true),
            None => (data.auto_perch_play, data.auto_perch_sleep),
        };
        let nap = sleep && (!play || target.is_none() || outcome < 0.58);
        let bat = play && target.is_some() && (!nap || outcome > 0.44);
        let mut taps = Vec::new();
        let mut end = 0.;
        if bat {
            let amount = if rng.bool() { 1 } else { rng.usize(2..=3) };
            for _ in 0..amount {
                end += 0.72 + 0.46 * rng.f32();
                // A leftward push makes a positive angle in screen space.
                let force = (0.80 + rng.f32() * 0.52) * if right { -1. } else { 1. };
                taps.push(Tap { at: end, force });
            }
        }
        let bed = if nap {
            end + 0.72 + rng.f32() * 0.47
        } else {
            f32::INFINITY
        };
        let leave = if nap {
            bed + 9. + rng.f32() * 7.
        } else {
            (end + 0.98 + rng.f32() * 0.5).max(2.38)
        };
        let up = Flight::new(
            start,
            pos2(x, landing_y(line.anchor(width, x))),
            now + 0.28 + 0.14 * rng.f64(),
            2050. + rng.f32() * 430.,
        );
        self.visit = Some(Visit {
            automatic: call.is_none(),
            dismissed: false,
            balance: Default::default(),
            start: now,
            arrival: Arrival::Jump(up),
            x,
            width,
            target,
            right,
            taps,
            bed,
            leave,
            down: None,
            hit: 0,
            contact: false,
            pushed: false,
            weight: weight(data.pet),
        });
    }
    fn finish(&mut self, now: f64) {
        // Even a perfectly still loaded line must wake when the pet is
        // picked up, or an incoming file interrupts a nap.
        self.ringing = true;
        let dismissed = self
            .visit
            .take()
            .is_some_and(|v| v.dismissed || v.balance.fall.is_some());
        self.picture = None;
        let minutes = if dismissed {
            45. + self.rng.f64() * 30.
        } else {
            20. + self.rng.f64() * 20.
        };
        self.next = self.next.max(now + 60. * minutes);
        self.armed = true;
    }
}

impl Visit {
    fn allowed(&self, data: &Library) -> bool {
        !self.automatic
            || ((data.auto_perch_play || self.taps.is_empty())
                && (data.auto_perch_sleep || !self.bed.is_finite()))
    }

    /// Stop loading the line immediately. A crouching pet has not jumped
    /// yet. An airborne pet turns back from its last drawn position, with a
    /// low arc so it never rises all the way to a now-hidden perch.
    fn withdraw(&mut self, at: Pos2, home: Pos2, now: f64) -> bool {
        if self.down.is_some() || self.balance.fall.is_some() {
            return true;
        }
        if matches!(self.arrival, Arrival::Jump(up) if now < up.start) {
            return false;
        }
        let high = at.y.min(home.y);
        let peak = (high - 18.).max(46.).min(high - 4.);
        self.down = Some(Flight::over(at, home, now, 2220., peak));
        true
    }

    fn contact_time(&self) -> f64 {
        match self.arrival {
            Arrival::Jump(up) => up.end(),
            Arrival::Placed(_) => self.start,
        }
    }

    fn age(&self, now: f64) -> f32 {
        (now - self.contact_time()) as f32
    }

    fn load(&self, now: f64) -> Option<(f32, f32)> {
        // First advance any old, unloaded motion up to the actual placement
        // time. Otherwise an idle line can integrate 100 ms of weight at once.
        let attached = match self.arrival {
            Arrival::Jump(_) => self.age(now) >= 0.,
            Arrival::Placed(_) => self.contact,
        };
        (attached && self.down.is_none() && self.balance.fall.is_none())
            .then_some((self.x, self.weight))
    }

    fn perched(&self, line: &Line, age: f32) -> Picture {
        let x = self.x;
        let surface = |at: f32| line.anchor(self.width, at) + line.offset(at);
        let settle = smooth(age / 0.24);
        let tilt = ((surface(x + 30.) - surface(x - 30.)) / 60.)
            .atan()
            .clamp(-0.21, 0.21);
        let sleep = smooth((age - self.bed) / 0.30) * smooth((self.leave - age) / 0.52);
        let mut reach = 0_f32;
        let mut gather = 0_f32;
        for tap in &self.taps {
            let t = age - tap.at;
            gather = gather.max(smooth((t + 0.35) / 0.16) * smooth(-t / 0.19));
            reach = reach.max(smooth((t + 0.16) / 0.125) * smooth((0.26 - t) / 0.20));
        }
        let dir = if self.right { 1. } else { -1. };
        let lean = reach * 0.12 - gather * 0.095;
        let nudge = 7. * reach - 4. * gather;
        let width = 108. + 5. * settle;
        let launch = smooth((age - self.leave + 0.26) / 0.16) * smooth((self.leave - age) / 0.10);
        let surface = surface(x);
        let y = egui::lerp(landing_y(surface)..=surface - 19. - 15. * sleep, settle)
            + nudge
            + 6. * launch;
        let mut pose = Picture {
            at: pos2(x + line.shift(x).x + dir * nudge, y.max(46.)),
            right: self.right,
            angle: tilt * 0.64 + dir * lean + self.balance.lean(),
            width,
            a: Action::Rest,
            b: if sleep > 0. { Action::Nap } else { Action::Bat },
            blend: sleep.max(reach),
            sleep: smooth((age - self.bed - 0.10) / 0.56) * sleep,
        };
        match self.arrival {
            Arrival::Jump(up) if age < 0.10 => {
                pose.a = Action::Dive;
                pose.b = Action::Rest;
                pose.blend = smooth(age / 0.10);
                if pose.blend < 0.5 {
                    pose.right = up.from.x < x;
                }
            }
            Arrival::Placed(placement) if age < 0.45 => {
                let anchor = line.point(self.width, x);
                return placement.settle(pose, anchor, age);
            }
            _ => {}
        }
        pose
    }

    fn frame(&mut self, line: &mut Line, home: Pos2, now: f64, recall: bool) -> (Picture, f32) {
        if let Some(flight) = self.down {
            let mut pic = flight.sample(now);
            let landed = (now - flight.end()) as f32;
            if landed >= 0. {
                let compression = smooth(landed / 0.09) * smooth((0.23 - landed) / 0.14);
                pic.at.y += 7. + 8. * compression;
                pic.a = Action::Dive;
                pic.b = Action::Crouch;
                pic.blend = smooth(landed / 0.08);
                pic.width = 116. + 6. * compression;
                pic.angle *= 1. - pic.blend;
            }
            return (pic, 0.);
        }
        let age = self.age(now);
        if let Arrival::Jump(up) = self.arrival
            && age < 0.
        {
            if now >= up.start {
                let mut pic = up.sample(now);
                // Follow the same moving strand through the final approach,
                // including a resize or a tug while the pet is airborne.
                if age > -0.20 {
                    let at = line.point(self.width, self.x);
                    let delta = pos2(at.x, landing_y(at.y)) - up.to;
                    let follow = smooth(1. + age / 0.20);
                    pic.at.x += delta.x * follow;
                    // A shrinking line can rise past the planned apex.
                    // Compress only the descent, keeping the arc on-screen.
                    let descent = ((pic.at.y - 45.) / (up.to.y - 45.)).clamp(0., 1.);
                    pic.at.y += delta.y
                        * if delta.y < 0. {
                            descent * follow
                        } else {
                            follow
                        };
                    pic.width = pic.width.min((pic.at.y - 1.) * 1.94);
                }
                return (pic, 0.);
            }
            let t = smooth(1. - (up.start - now) as f32 / 0.27);
            let right = up.to.x > up.from.x;
            return (
                Picture {
                    at: up.from + vec2(0., 14. * t),
                    width: 123.,
                    angle: 0.,
                    right,
                    a: Action::Crouch,
                    b: Action::Crouch,
                    blend: 0.,
                    sleep: 0.,
                },
                0.,
            );
        }
        if !self.contact {
            self.contact = true;
            let impact = match self.arrival {
                Arrival::Jump(up) => up.velocity(1.),
                Arrival::Placed(p) => p.impact(line.velocity(self.x)),
            };
            line.land(self.x, impact * self.weight);
        }
        if recall {
            self.leave = self.leave.min(age.max(0.25) + 0.48);
            self.taps.truncate(self.hit);
        }
        while let Some(tap) = self.taps.get(self.hit)
            && age >= tap.at
        {
            // Never replay an old swat after OS sleep or during a page change.
            if age - tap.at < 0.22
                && let Some(id) = self.target
            {
                line.tap(id, tap.force);
            }
            self.hit += 1;
        }
        let pose = self.perched(line, age);
        if !self.pushed && age >= self.leave - 0.13 {
            self.pushed = true;
            line.land(self.x, 185. * self.weight);
        }
        if age >= self.leave {
            self.down = Some(Flight::new(
                pose.at,
                home,
                now,
                match self.arrival {
                    Arrival::Jump(up) => up.gravity.clamp(1800., 2550.),
                    Arrival::Placed(_) => 2220.,
                },
            ));
        }
        let wait = if pose.sleep >= 1. {
            (self.leave - age - 0.55).max(0.)
        } else {
            0.
        };
        (pose, wait)
    }
}

pub(super) fn shortcut(ctx: &Context) -> Option<Call> {
    ctx.input(|i| {
        i.events.iter().find_map(|ev| match ev {
            Event::Key {
                key: Key::J,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } if !modifiers.alt && !modifiers.command && !modifiers.ctrl => {
                Some(if modifiers.shift {
                    Call::Sleep
                } else {
                    Call::Play
                })
            }
            _ => None,
        })
    })
}

impl Desk {
    /// An independent floating companion must not rest on a background line.
    /// A temporary lift only counts once the OS has focused the line.
    pub(super) fn rope_reachable(&self, data: &Library) -> bool {
        !self.screens.split()
            && (!data.pet_on_top || data.desktop_on_top || self.summon == summon::Summon::Focused)
    }

    /// Reserve one explicit command during the OS focus transfer. Never
    /// replay it later when the user happens to return to the desktop.
    fn visit_command(
        &mut self,
        ctx: &Context,
        now: f64,
        call: Option<Call>,
        supported: bool,
        ready: bool,
    ) -> Option<Call> {
        if !ready || self.visits.active() {
            self.visits.waiting_for_line = None;
            return if ready { call } else { None };
        }
        if let Some(call) = call {
            // Clicking to focus the pet starts a short pat. It should not
            // swallow an immediate J or Shift+J.
            self.pat = None;
            if self.folded || !supported {
                if self.screens.split() || self.folded || !self.summon.active() {
                    self.call_to_pet(ctx);
                }
                self.visits.waiting_for_line = Some((call, now + 1.5));
                return None;
            }
            self.visits.waiting_for_line = None;
            return Some(call);
        }
        let (call, deadline) = self.visits.waiting_for_line?;
        if self.folded || now > deadline || (!supported && !self.summon.active()) {
            self.visits.waiting_for_line = None;
            return None;
        }
        if supported {
            self.visits.waiting_for_line = None;
            return Some(call);
        }
        None
    }
}

impl App {
    pub(super) fn rope_pet(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        home: Pos2,
        hover: bool,
        slots: &[Slot],
        width: f32,
    ) -> Pos2 {
        let now = self.clock;
        let before = self.desk.visits.extended();
        let was_falling = self.desk.visits.falling();
        let pulling = self.desk.tug.held();
        let released = self.desk.visits.pulling && !pulling;
        if released {
            self.desk.visits.released = Some(now);
        }
        self.desk.visits.pulling = pulling;
        let recent = pulling || self.desk.visits.released.is_some_and(|t| now - t < 1.4);
        let animate = motion::enabled(ctx);
        let enabled = animate && !self.store.data.pet_still;
        let request = self.desk.visits.request.take().or_else(|| {
            if self.desk.editing {
                return None;
            }
            shortcut(ctx)
        });
        let supported = self.desk.rope_reachable(&self.store.data);
        let busy = self.desk.grab.is_some()
            || self.desk.aim
            || self.desk.relay.busy()
            || self.desk.incoming.busy()
            || self.desk.parcel.is_some()
            || self
                .desk
                .play
                .is_some_and(|t| now - t < play::DURATION as f64)
            || self.outgoing.active();
        let ready = enabled && !busy && !hover && !self.desk.editing && width >= 550.;
        let request = self.desk.visit_command(ctx, now, request, supported, ready);
        let locked = busy || self.desk.pat.is_some_and(|t| now - t < 1.32);
        let area = self.desk.pet_area(ctx);
        let mut ground = home;
        let mut recall = false;
        if let Some(visit) = &mut self.desk.visits.visit {
            let at = self.desk.visits.picture.map_or(home, |p| p.at);
            let pointer = self
                .desk
                .watch
                .sample(ctx, area, at, self.desk.screens.pet_scale(ctx));
            let drag_near =
                !pulling && pointer.is_some_and(|s| s.drag && s.down && s.pos.distance(at) < 216.);
            let permitted = visit.allowed(&self.store.data);
            let cancelled = (!supported || !permitted) && !visit.withdraw(at, home, now);
            if cancelled || locked || !enabled || hover || drag_near || self.desk.folded {
                visit.dismissed |= locked || hover || drag_near || self.desk.folded;
                self.desk.visits.finish(now);
                self.desk.life.resume(home, at, now);
                self.desk.check_at = 0.;
            } else {
                recall = request.is_some()
                    || (!recent
                        && pointer.is_some_and(|s| {
                            visit.can_recall(now, s.pos)
                                && s.pos.distance(at) < 108.
                                && !s.down
                                && tug::nearest(self.desk.line.rect(width), &self.desk.line, s.pos)
                                    .1
                                    > 45.
                        }));
                // A pointer parked at the takeoff position after a manual
                // command should not recall the pet before it has landed.
                if recall && visit.age(now) >= 0. && visit.down.is_none() {
                    visit.dismissed = true;
                }
            }
        }
        if !self.desk.visits.active() {
            ground = self.animate_pet(ctx, frame, home, hover);
            let visits = &mut self.desk.visits;
            let data = &self.store.data;
            let visible = enabled && supported && !self.desk.folded && width >= 550.;
            let allowed = visible
                && !self.desk.separate
                && Visits::automatic_enabled(data, !slots.is_empty());
            let interacting = allowed
                && (self.desk.toolbar.parked.is_some()
                    || locked
                    || recent
                    || hover
                    || self.desk.editing
                    || self.desk.picker
                    || self.desk.life.pose.expecting
                    || ctx.input(|i| {
                        i.pointer.any_down()
                            || i.pointer.any_click()
                            || i.raw_scroll_delta != Vec2::ZERO
                            || i.pointer.hover_pos().is_some_and(|p| {
                                p.y < HEIGHT * self.desk.line.scale() || p.distance(ground) < 170.
                            })
                    }));
            let deadline = visits.automatic_deadline(now, allowed, interacting);
            let automatic = deadline.is_some_and(|t| t <= now) && self.desk.life.may_visit();
            if visible
                && !locked
                && !hover
                && (request.is_some() || automatic)
                && !ctx.input(|i| i.pointer.any_down())
            {
                self.desk.picker = false;
                self.desk.pat = None;
                visits.choose(now, &self.desk.line, width, ground, slots, request, data);
            } else if let Some(next) = deadline.filter(|&t| t > now) {
                // A walk or a nap already schedules its own end. Once due,
                // wait for that event instead of polling a busy pet.
                ctx.request_repaint_after(Duration::from_secs_f64(next - now));
            }
        }
        let visits = &mut self.desk.visits;
        let line = &mut self.desk.line;
        let contacts = visits.delivery.contacts(
            self.desk.parcel.as_ref(),
            now,
            enabled && !self.desk.folded && !pulling && !self.outgoing.active(),
        );
        let extended = visits.extended() || released;
        if extended || visits.delivery.settling || !contacts.is_empty() {
            let pegs: Vec<_> = slots
                .iter()
                .filter_map(|s| match s.key {
                    SlotKey::Card(id, _) => Some((id, s.rect.center().x)),
                    _ => None,
                })
                .collect();
            let load = visits.visit.as_ref().and_then(|v| v.load(now));
            let moving = line.update_tracking(now, width, &pegs, load, |t, velocity| {
                if let Some(v) = &mut visits.visit
                    && v.age(t) > 0.24
                {
                    v.balance.sample(t, velocity, recent);
                }
            });
            let hit = Delivery::attach(line, &pegs, contacts, ground.x, width);
            // A light paper impact fits inside the normal strip. Avoid growing
            // the native window for a pet jump just to let the paper settle.
            visits.ringing = extended && moving;
            visits.delivery.settling = hit || (!extended && moving);
            if moving || hit {
                ctx.request_repaint_after(Duration::from_secs_f32(1. / 45.));
            }
            if let Some(visit) = &mut visits.visit {
                let finished = visit.down.is_some_and(|f| now >= f.end() + 0.23)
                    || visit.balance.fall.as_ref().is_some_and(|f| f.done(now))
                    || (width - visit.width).abs() > 1.;
                if finished {
                    let landing = visit.balance.fall.as_ref().map(|f| f.landing);
                    visits.finish(now);
                    if let Some(at) = landing {
                        self.desk.life.land(home, at, now);
                        self.desk.check_at = 0.;
                        ground = at;
                    } else {
                        self.desk.life.rest(home, now);
                    }
                    ctx.request_repaint();
                } else {
                    if let Some(id) = visit.target
                        && !pegs
                            .iter()
                            .any(|&(key, x)| key == id && (x - visit.x).abs() < 170.)
                    {
                        recall = true;
                    }
                    let age = visit.age(now);
                    let reaction = if age > 0.24 && visit.down.is_none() {
                        let x = visit.x;
                        let anchor = line.point(width, x);
                        let reaction = visit.balance.respond(now, anchor, area.size(), home);
                        if pulling || visit.balance.holding() {
                            visit.leave = visit.leave.max(age + 1.6);
                        }
                        if reaction.is_some() {
                            visit.taps.truncate(visit.hit);
                            if visit.bed.is_finite() {
                                visit.bed = age + 1.05;
                            }
                        }
                        reaction
                    } else {
                        None
                    };
                    let (pic, delay) = if let Some(pose) = reaction {
                        (pose, 0.)
                    } else {
                        visit.frame(line, home, now, recall)
                    };
                    // Let the usual pet controls fade out during the crouch
                    // and back in only once the feet have settled at home.
                    if let Arrival::Jump(up) = visit.arrival
                        && now - visit.start < 0.185
                    {
                        ground = up.from;
                        visits.picture = None;
                    } else {
                        ground = pic.at;
                        visits.picture = Some(pic);
                    }
                    self.desk.life.pose = life::Acting {
                        frame: pet::Frame::Drowsy,
                        ..Default::default()
                    };
                    ctx.request_repaint_after(Duration::from_secs_f32(delay.max(1. / 45.)));
                }
            }
        }
        if before != visits.extended() || was_falling != visits.falling() {
            self.desk.check_at = 0.;
            ctx.request_repaint();
        }
        ground
    }
}

impl Visits {
    pub(super) fn reset_surface(&mut self) {
        *self = Self {
            waiting_for_line: self.waiting_for_line.take(),
            request: self.request.take(),
            ..Default::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paper_contacts_are_staggered_once_even_after_skipped_frames() {
        let mut delivery = Delivery::default();
        let mut parcel = Parcel {
            ids: (1..=9).collect(),
            start: 0.,
            origin: Pos2::ZERO,
            skipped: 0,
            flair: Default::default(),
        };
        let at = |index| f64::from(LAND + landing_delay(index));
        let batch = Some(&parcel);
        assert!(delivery.contacts(batch, at(0) - 0.01, true).is_empty());
        assert_eq!(delivery.contacts(batch, at(0), true), &[1]);
        assert!(delivery.contacts(batch, at(0), true).is_empty());
        assert_eq!(delivery.contacts(batch, at(3), true), &[2, 3, 4]);
        assert_eq!(delivery.contacts(batch, at(8), true), &[5, 6, 7, 8, 9]);
        assert!(delivery.contacts(batch, at(8) + 0.02, true).is_empty());

        // Re-dropping an existing file can reuse its history ID.
        parcel.start = 3.;
        assert_eq!(delivery.contacts(Some(&parcel), 3. + at(0), true), &[1]);
        assert!(
            delivery
                .contacts(Some(&parcel), 3. + at(1), false)
                .is_empty()
        );
        assert!(
            delivery
                .contacts(Some(&parcel), 3. + at(3), true)
                .is_empty()
        );
    }

    #[test]
    fn a_clipped_file_carries_its_direction_into_the_pendulum_and_rebounds() {
        let pegs = [(1, 260.), (2, 500.), (3, 740.)];
        for (from, sign) in [(100., -1.), (900., 1.)] {
            let mut line = Line::default();
            line.update(0., 1000., &pegs, None);
            assert!(!Delivery::attach(&mut line, &pegs, &[4], from, 1000.));
            assert_eq!(line.velocity(500.), Vec2::ZERO);
            assert!(Delivery::attach(&mut line, &pegs, &[2], from, 1000.));
            assert!(line.velocity(500.).y > 0.);
            let mut peak = 0_f32;
            let mut rebound = false;
            for frame in 1..=240 {
                line.update(frame as f64 / 60., 1000., &pegs, None);
                peak = peak.max(line.offset(500.));
                rebound |= line.velocity(500.).y < -0.5;
                if frame == 5 {
                    assert!((0.02..0.13).contains(&(sign * line.angle(2))));
                }
            }
            assert!(rebound && (0.3..5.).contains(&peak));
            assert!(!line.update(4.1, 1000., &pegs, None));
            assert_eq!(line.angle(2), 0.);
            assert_eq!(line.offset(500.), 0.);
        }
    }

    #[test]
    fn floating_pet_needs_a_visible_rope_even_during_focus_transfer() {
        let mut data = Library::default();
        data.pet_on_top = true;
        let mut desk = Desk::default();
        assert!(!desk.rope_reachable(&data));
        desk.summon_line(&Context::default());
        assert!(!desk.rope_reachable(&data));
        desk.summon.sync(true, false, false);
        assert!(!desk.rope_reachable(&data));
        desk.summon.sync(true, false, true);
        assert!(desk.rope_reachable(&data));
        desk.summon.sync(true, false, false);
        assert!(!desk.rope_reachable(&data));
        data.desktop_on_top = true;
        assert!(desk.rope_reachable(&data));
    }

    #[test]
    fn explicit_sleep_waits_for_focus_once_and_expires_if_not_granted() {
        let ctx = Context::default();
        let mut desk = Desk {
            pat: Some(1.),
            ..Default::default()
        };
        assert_eq!(
            desk.visit_command(&ctx, 1.1, Some(Call::Sleep), false, true),
            None
        );
        assert!(desk.pat.is_none() && desk.summon.active());
        assert_eq!(desk.visit_command(&ctx, 1.2, None, false, true), None);
        assert_eq!(
            desk.visit_command(&ctx, 1.3, None, true, true),
            Some(Call::Sleep)
        );
        assert_eq!(desk.visit_command(&ctx, 1.4, None, true, true), None);
        desk.visit_command(&ctx, 2., Some(Call::Play), false, true);
        assert_eq!(desk.visit_command(&ctx, 20., None, true, true), None);
    }

    #[test]
    fn losing_support_cancels_takeoff_or_redirects_the_current_flight() {
        let mut line = Line::default();
        let mut visits = Visits::default();
        let home = pos2(1300., 670.);
        visits.choose(
            0.,
            &line,
            1440.,
            home,
            &[],
            Some(Call::Sleep),
            &Library::default(),
        );
        let mut visit = visits.visit.unwrap();
        assert!(!visit.withdraw(home, home, 0.1));
        assert!(visit.down.is_none());
        let at = pos2(1080., 440.);
        assert!(visit.withdraw(at, home, 0.65));
        let flight = visit.down.unwrap();
        assert!(visit.load(visit.contact_time() + 1.).is_none());
        for step in 0..=30 {
            let now = 0.65 + f64::from(flight.duration) * f64::from(step) / 30.;
            assert!(visit.withdraw(at, home, now));
            let (pic, delay) = visit.frame(&mut line, home, now, false);
            assert!(pic.at.y >= at.y - 18.001 && pic.sleep == 0. && delay == 0.);
        }
        assert_eq!(flight.sample(0.65).at, at);
        assert!(flight.sample(flight.end()).at.distance(home) < 0.01);
        assert_eq!(visit.down.unwrap().start, 0.65);
    }

    fn slots(width: f32) -> Vec<Slot> {
        let layout = Layout::new(width);
        (0..layout.count)
            .map(|i| layout.slot(i, i as u64 + 1))
            .collect()
    }
    fn pet(kind: u8) -> Library {
        let mut data = Library::default();
        data.pet = kind;
        data
    }

    #[test]
    fn idle_deadlines_are_stable_and_do_not_catch_up_after_a_pause() {
        let mut planner = Visits {
            rng: Rng::with_seed(19),
            ..Default::default()
        };
        let first = planner.automatic_deadline(5., true, false).unwrap();
        assert!((600. ..1200.).contains(&(first - 5.)));
        assert_eq!(planner.automatic_deadline(10., true, false), Some(first));
        assert_eq!(planner.automatic_deadline(first + 1., true, true), None);
        assert_eq!(planner.automatic_deadline(first + 5., true, true), None);
        assert_eq!(
            planner.automatic_deadline(first + 6., true, false),
            Some(first + 605.)
        );
        assert_eq!(planner.automatic_deadline(3000., false, false), None);
        let rearmed = planner.automatic_deadline(5000., true, false).unwrap();
        assert!((5600. ..6200.).contains(&rearmed));
        planner.finish(rearmed);
        let next = planner.next;
        assert!((1200. ..2400.).contains(&(next - rearmed)));
        assert_eq!(planner.automatic_deadline(rearmed + 5., true, true), None);
        assert_eq!(
            planner.automatic_deadline(rearmed + 6., true, false),
            Some(next)
        );
    }

    #[test]
    fn automatic_play_and_sleep_are_independent_and_require_a_valid_target() {
        let line = Line::default();
        let cards = slots(1440.);
        let home = pos2(1100., 550.);
        let mut data = Library::default();
        for (play, sleep) in [(true, false), (false, true), (false, false)] {
            data.auto_perch_play = play;
            data.auto_perch_sleep = sleep;
            for list in [&cards[..], &[]] {
                let permitted = sleep || play && !list.is_empty();
                assert_eq!(
                    Visits::automatic_enabled(&data, !list.is_empty()),
                    permitted
                );
                let mut planner = Visits {
                    rng: Rng::with_seed(12),
                    ..Default::default()
                };
                for _ in 0..24 {
                    planner.choose(0., &line, 1440., home, list, None, &data);
                    assert_eq!(planner.active(), permitted);
                    if let Some(visit) = planner.visit.take() {
                        assert!(visit.automatic && visit.allowed(&data));
                        assert_eq!(visit.bed.is_finite(), sleep);
                        assert_eq!(!visit.taps.is_empty(), play);
                        data.auto_perch_sleep = false;
                        data.auto_perch_play = false;
                        assert!(!visit.allowed(&data));
                        data.auto_perch_sleep = sleep;
                        data.auto_perch_play = play;
                    }
                }
            }
        }
    }

    #[test]
    fn explicit_calls_and_placement_survive_disabled_switches_and_long_cooldowns() {
        let mut data = Library::default();
        data.auto_perch_play = false;
        data.auto_perch_sleep = false;
        let line = Line::default();
        let home = pos2(1100., 550.);
        let mut planner = Visits::default();
        for call in [Call::Play, Call::Sleep] {
            planner.choose(1., &line, 1440., home, &slots(1440.), Some(call), &data);
            let visit = planner.visit.as_ref().unwrap();
            assert!(visit.allowed(&data));
            assert_eq!(visit.bed.is_finite(), call == Call::Sleep);
            assert_eq!(!visit.taps.is_empty(), call == Call::Play);
            planner.interrupt(2.);
            assert!((2700. ..4500.).contains(&(planner.next - 2.)));
        }
        let next = planner.next;
        planner.place(3., 1440., 530., home, 0., Vec2::ZERO, 0);
        assert!(planner.visit.as_ref().unwrap().allowed(&data));
        planner.finish(20.);
        assert_eq!(planner.next, next);
        assert_eq!(planner.automatic_deadline(30., false, false), None);
        assert_eq!(planner.automatic_deadline(40., true, false), Some(next));
    }

    #[test]
    fn ballistic_arc_matches_both_endpoints_and_lands_falling() {
        for h in [122., 550., 1250.] {
            let home = pos2(108., h);
            let peg = pos2(1260., 56.);
            for (from, to) in [(home, peg), (peg, home)] {
                let jump = Flight::new(from, to, 3.5, 2140.);
                assert_eq!(jump.sample(jump.start).at, from);
                assert!(jump.sample(jump.end()).at.distance(to) < 0.001);
                assert!(jump.velocity(0.) < 0. && jump.velocity(1.) > 0.);
                let s = jump.duration as f64 / 64.;
                let pts: Vec<_> = (0..=64)
                    .map(|i| jump.sample(jump.start + i as f64 * s).at)
                    .collect();
                assert!(pts.iter().all(|p| p.y >= 45.99));
                for chunk in pts.windows(3) {
                    let accel = chunk[2] - chunk[1] - (chunk[1] - chunk[0]);
                    assert!(accel.x.abs() < 0.001);
                    assert!((accel.y - jump.gravity * s.powi(2) as f32).abs() < 0.001);
                }
            }
        }
    }
    #[test]
    fn visits_vary_and_never_swat_an_empty_line() {
        for w in [850., 1440., 3840.] {
            let line = Line::default();
            let mut planner = Visits {
                rng: Rng::with_seed(45),
                ..Default::default()
            };
            let cards = slots(w);
            let data = pet(2);
            let mut outcomes = [false; 3];
            let mut prev: Option<f32> = None;
            for round in 0..120 {
                planner.choose(
                    100. * round as f64,
                    &line,
                    w,
                    pos2(w - 108., 122.),
                    &cards,
                    None,
                    &data,
                );
                let visit = planner.visit.as_ref().unwrap();
                let x = visit.x;
                if let Some(previous) = prev {
                    assert!((x - previous).abs() > 90.);
                }
                prev = Some(x);
                let id = visit.target.unwrap();
                let r = cards[id as usize - 1].rect;
                let edge = if visit.right { r.left() } else { r.right() };
                assert!((10.0..24.0).contains(&(edge - x).abs()));
                assert!(
                    visit
                        .taps
                        .iter()
                        .all(|t| t.at < visit.leave && t.force.abs() <= 1.32)
                );
                outcomes[if visit.taps.is_empty() {
                    0
                } else if visit.bed.is_finite() {
                    1
                } else {
                    2
                }] = true;
            }
            assert!(outcomes.into_iter().all(|v| v));
            planner.choose(
                0.,
                &line,
                w,
                pos2(108., 122.),
                &[],
                Some(Call::Play),
                &Library::default(),
            );
            let v = planner.visit.unwrap();
            assert!(v.target.is_none() && v.taps.is_empty() && v.bed.is_finite());
        }
    }
    #[test]
    fn approach_and_sleep_track_a_resized_moving_line() {
        let mut line = Line::default();
        let width = 1440.;
        let home = pos2(1120., 620.);
        let mut visits = Visits {
            rng: Rng::with_seed(19),
            ..Default::default()
        };
        line.set_scale(0.7);
        visits.choose(0., &line, width, home, &[], Some(Call::Sleep), &pet(1));
        let mut v = visits.visit.unwrap();
        let x = v.x;
        let t = v.contact_time();
        let Arrival::Jump(up) = v.arrival else {
            unreachable!()
        };
        assert_eq!(up.to.y, (Line::y(width, x) * 0.7 + 6.).max(54.));
        line.set_scale(1.4);
        line.pull(Some((x, vec2(40., 60.))));
        for i in 0..=120 {
            line.update(t - 2. + i as f64 / 60., width, &[], None);
        }
        let before = v.frame(&mut line, home, t - 0.0001, false).0;
        let contact = v.frame(&mut line, home, t, false).0;
        assert!(before.at.distance(contact.at) < 0.1);
        assert!(contact.at.distance(line.point(width, x) + vec2(0., 6.)) < 0.01);
        for scale in [0.7, 1., 1.4] {
            line.set_scale(scale);
            let nap = v.perched(&line, v.bed + 1.);
            assert_eq!(nap.sleep, 1.);
            assert!((nap.at.y - (Line::y(width, x) * scale + line.offset(x) - 34.)).abs() < 0.01);
        }
    }

    #[test]
    fn shrinking_midair_keeps_the_dive_on_screen_until_contact() {
        let width = 1440.;
        let home = pos2(1120., 620.);
        let mut line = Line::default();
        let mut visits = Visits::default();
        line.set_scale(1.4);
        visits.choose(0., &line, width, home, &[], Some(Call::Sleep), &pet(1));
        let mut v = visits.visit.unwrap();
        line.set_scale(0.7);
        let time = v.contact_time();
        let mut prev = v.frame(&mut line, home, time - 0.2, false).0;
        for i in 1..=20 {
            let pose = v
                .frame(&mut line, home, time - (20 - i) as f64 * 0.01, false)
                .0;
            assert!(pose.bounds(Action::Dive).top() > 0.);
            assert!(pose.at.distance(prev.at) < 18.);
            prev = pose;
        }
    }

    #[test]
    fn a_swat_is_one_impulse_at_contact_even_with_uneven_frames() {
        let mut visits = Visits::default();
        let home = pos2(1120., 620.);
        let mut line = Line::default();
        visits.choose(
            0.,
            &line,
            1440.,
            home,
            &slots(1440.),
            Some(Call::Play),
            &pet(1),
        );
        let mut v = visits.visit.unwrap();
        let id = v.target.unwrap();
        let t = v.contact_time() + v.taps[0].at as f64;
        let pegs = [(id, 400.)];
        line.update(t - 0.03, 1440., &pegs, None);
        v.frame(&mut line, home, t - 0.03, false);
        assert_eq!(v.hit, 0);
        for _ in 0..4 {
            v.frame(&mut line, home, t + 0.01, false);
            assert_eq!(v.hit, 1);
        }
        line.update(t + 0.08, 1440., &pegs, None);
        assert_eq!(line.angle(id).signum(), v.taps[0].force.signum());
    }
    #[test]
    fn sleeping_has_one_deadline_and_an_interruption_releases_the_load() {
        let mut visits = Visits::default();
        let home = pos2(1120., 620.);
        let mut line = Line::default();
        visits.choose(
            0.,
            &line,
            1440.,
            home,
            &slots(1440.),
            Some(Call::Sleep),
            &pet(1),
        );
        let v = visits.visit.as_mut().unwrap();
        let t = v.contact_time() + v.bed as f64 + 3.;
        let x = v.x;
        for n in 0..=180 {
            line.update(t - 3. + n as f64 / 60., 1440., &[], Some((x, v.weight)));
        }
        assert!(line.offset(x) > 36.);
        let (pic, wait) = v.frame(&mut line, home, t, false);
        assert_eq!(pic.sleep, 1.);
        assert!(wait >= 5.);
        assert_eq!(v.frame(&mut line, home, t + 0.2, true).1, 0.);
        visits.finish(t + 0.24);
        assert!(!visits.active() && visits.extended());
        for n in 0..=240 {
            visits.ringing = line.update(t + 0.24 + n as f64 / 60., 1440., &[], None);
        }
        assert!(!visits.extended());
        assert_eq!(line.offset(x), 0.);
    }
}
