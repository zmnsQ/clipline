//! Displacement from the painted rope's resting curve, in points.
use egui::{Color32, Mesh, Painter, Rect, TextureHandle, Vec2, epaint::Vertex, pos2};

pub(super) const N: usize = 30;
const STEP: f64 = 1. / 144.;
const DT: f32 = STEP as f32;
type Nodes = [Vec2; N + 1];

#[derive(Default)]
pub(crate) struct Line {
    width: f32,
    // The board works in local layout points. Only the desktop stretches
    // the resting curve in place while its displacement stays in screen points.
    desktop_scale: Option<f32>,
    last: Option<f64>,
    remainder: f64,
    awake: bool,
    load: Option<(f32, f32)>,
    grab: Option<(f32, Vec2)>,
    grip_changed: bool,
    grip: [f32; N + 1],
    equilibrium: Nodes,
    displacement: Nodes,
    velocity: Nodes,
    cards: Vec<Card>,
}

struct Card {
    id: u64,
    x: f32,
    length: f32,
    mass: f32,
    angle: f32,
    speed: f32,
}

impl Card {
    fn new(id: u64, x: f32) -> Self {
        // Stable per-card differences avoid synchronised motion after paging.
        let seed = id.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        Self {
            id,
            x,
            length: 91. + ((seed >> 32) % 23) as f32,
            mass: 0.94 + (seed % 13) as f32 * 0.01,
            angle: 0.,
            speed: 0.,
        }
    }
}

fn sample<T>(nodes: &[T; N + 1], t: f32) -> T
where
    T: Copy + std::ops::Mul<f32, Output = T> + std::ops::Add<Output = T>,
{
    let s = t.clamp(0., 1.) * N as f32;
    let i = (s as usize).min(N - 1);
    let w = s - i as f32;
    nodes[i] * (1. - w) + nodes[i + 1] * w
}

// Static string under a point load, rounded over the contact patch. An
// interpolated normalization keeps the grab accurate between mesh vertices.
fn profile(at: f32, radius: f32, minimum: f32) -> [f32; N + 1] {
    let distance = |t: f32| (t - at).hypot(radius);
    let (left, right) = (distance(0.), distance(1.));
    let mut shape = [0.; N + 1];
    for (i, value) in shape.iter_mut().enumerate().take(N).skip(1) {
        let t = i as f32 / N as f32;
        *value = egui::lerp(left..=right, t) - distance(t);
    }
    let peak = sample(&shape, at).max(minimum);
    shape.map(|v| v / peak)
}

// Bound local strain in both directions, reserving enough rope to reach
// the far pin. Even a fast reversal cannot invert a textured triangle.
fn constrain(nodes: &mut Nodes, width: f32, scale: f32) {
    let strain = width / N as f32 * 0.68;
    let mut previous = 0.;
    for (i, node) in nodes.iter_mut().enumerate().take(N).skip(1) {
        let reach = (strain * (N - i) as f32).min(105.);
        node.x = node
            .x
            .clamp(previous - strain, previous + strain)
            .clamp(-reach, reach);
        let rest = Line::y(width, width * i as f32 / N as f32);
        node.y = node.y.clamp((20. - rest) * scale, 155.);
        previous = node.x;
    }
}

impl Line {
    pub(super) fn scale(&self) -> f32 {
        self.desktop_scale.unwrap_or(1.)
    }

    pub(super) fn set_scale(&mut self, scale: f32) {
        if self.scale() != scale {
            self.desktop_scale = Some(scale);
            // A resting line can still be held or loaded during a resize.
            // Keep the displacement and momentum, updating only its bounds.
            if self.width > 0. {
                constrain(&mut self.displacement, self.width, scale);
                self.balance();
                self.awake = true;
            }
        }
    }

    pub(super) fn rect(&self, width: f32) -> Rect {
        let s = self.scale();
        Rect::from_min_size(pos2(0., 21. * s), Vec2::new(width, 38. * s))
    }

    pub(crate) fn y(width: f32, x: f32) -> f32 {
        let t = x / width.max(1.);
        21. + 38. * (0.07 + 3.31 * t * (1. - t))
    }

    pub(super) fn anchor(&self, width: f32, x: f32) -> f32 {
        Self::y(width, x) * self.scale()
    }

    pub(super) fn point(&self, width: f32, x: f32) -> egui::Pos2 {
        pos2(x, self.anchor(width, x)) + self.shift(x)
    }

    pub(crate) fn offset(&self, x: f32) -> f32 {
        self.shift(x).y
    }

    pub(crate) fn shift(&self, x: f32) -> Vec2 {
        sample(&self.displacement, x / self.width.max(1.))
    }

    pub(crate) fn velocity(&self, x: f32) -> Vec2 {
        sample(&self.velocity, x / self.width.max(1.))
    }

    /// Material x stays fixed for a gesture. The vector is the absolute
    /// displacement from the texture, including any sag at mouse-down.
    pub(crate) fn pull(&mut self, grab: Option<(f32, Vec2)>) {
        if self.grab != grab {
            self.grab = grab;
            self.grip_changed = true;
        }
    }

    fn balance(&mut self) {
        self.equilibrium.fill(Vec2::ZERO);
        self.grip.fill(0.);
        if let Some((at, weight)) = self.load {
            let sag = 47.5 * weight.clamp(0., 1.1);
            self.equilibrium = profile(at, 0.048, 0.16).map(|v| Vec2::new(0., sag * v));
        }
        if let Some((x, target)) = self.grab {
            let at = (x / self.width).clamp(0., 1.);
            let delta = target - sample(&self.equilibrium, at);
            for (i, influence) in profile(at, 0.042, 0.025).into_iter().enumerate() {
                self.equilibrium[i] += delta * influence;
                let distance = (i as f32 / N as f32 - at) / 0.18;
                self.grip[i] = (1. - distance * distance).max(0.).powi(2);
            }
        }
        let scale = self.scale();
        constrain(&mut self.equilibrium, self.width, scale);
    }

    pub(crate) fn angle(&self, id: u64) -> f32 {
        self.cards
            .iter()
            .find(|c| c.id == id)
            .map_or(0., |c| c.angle)
    }

    pub(crate) fn update(
        &mut self,
        now: f64,
        width: f32,
        pegs: &[(u64, f32)],
        load: Option<(f32, f32)>,
    ) -> bool {
        self.update_tracking(now, width, pegs, load, |_, _| {})
    }

    // Sample velocity at the loaded point on each fixed step, even if an
    // entire reversal occurs between two desktop repaints.
    pub(super) fn update_tracking(
        &mut self,
        now: f64,
        width: f32,
        pegs: &[(u64, f32)],
        load: Option<(f32, f32)>,
        mut on_load: impl FnMut(f64, Vec2),
    ) -> bool {
        let resized = self.width != width.max(1.);
        self.width = width.max(1.);
        if resized {
            let scale = self.scale();
            constrain(&mut self.displacement, self.width, scale);
        }
        self.cards
            .retain(|c| pegs.iter().any(|&(id, _)| id == c.id));
        for &(id, x) in pegs {
            match self.cards.iter_mut().find(|c| c.id == id) {
                Some(c) => c.x = x,
                None => self.cards.push(Card::new(id, x)),
            }
        }
        self.cards.sort_unstable_by(|a, b| a.x.total_cmp(&b.x));

        let elapsed = if now.is_finite() {
            now - self.last.replace(now).unwrap_or(now)
        } else {
            0.
        };
        let load = load.map(|(x, weight)| ((x / self.width).clamp(0., 1.), weight));
        let grip_changed = std::mem::take(&mut self.grip_changed);
        if resized || grip_changed || self.load != load {
            self.load = load;
            self.balance();
            self.awake = true;
        }
        if self.awake {
            // Limit catch-up after sleep or a blocked native event loop.
            self.remainder += elapsed.clamp(0., 0.1);
            while self.remainder >= STEP {
                self.step();
                self.remainder -= STEP;
                if let Some((x, _)) = self.load {
                    on_load(now - self.remainder, self.velocity(x * self.width));
                }
            }
            if self.quiet() {
                self.displacement = self.equilibrium;
                self.velocity.fill(Vec2::ZERO);
                for card in &mut self.cards {
                    card.angle = 0.;
                    card.speed = 0.;
                }
                self.remainder = 0.;
                self.awake = false;
            }
        }

        if !self.awake && self.load.is_some() {
            on_load(now, Vec2::ZERO);
        }
        self.awake
    }

    fn impulse(&mut self, x: f32, speed: f32) {
        let at = x / self.width.max(1.);
        for (i, velocity) in self.velocity.iter_mut().enumerate().take(N).skip(1) {
            let d = (i as f32 / N as f32 - at) / 0.16;
            let profile = (1. - d * d).max(0.).powi(2);
            velocity.y = (velocity.y + speed * profile).clamp(-750., 750.);
        }
        self.awake = true;
    }

    pub(crate) fn land(&mut self, x: f32, velocity: f32) {
        self.impulse(x, velocity.clamp(0., 1000.) * 0.72);
    }

    pub(crate) fn tap(&mut self, id: u64, signed_strength: f32) {
        if let Some(c) = self.cards.iter_mut().find(|c| c.id == id) {
            let strength = signed_strength.clamp(-1.4, 1.4);
            let kick = 250. * strength / (c.mass * c.length);
            c.speed = (c.speed + kick).clamp(-3.6, 3.6);
            let x = c.x;
            self.impulse(x, 120. * strength.abs());
        }
    }

    fn step(&mut self) {
        // Fixed ends, nearest-neighbour tension and viscous damping. The
        // Courant number is 0.71, below the explicit wave stability limit.
        const TENSION: f32 = (3.4 * N as f32) * (3.4 * N as f32);
        let residual = |i: usize| self.displacement[i] - self.equilibrium[i];
        let mut next = self.displacement;
        for (i, node) in next.iter_mut().enumerate().take(N).skip(1) {
            let bend = residual(i - 1) + residual(i + 1) - 2. * residual(i);
            let v = self.velocity[i];
            let viscosity = self.velocity[i - 1] + self.velocity[i + 1] - 2. * v;
            let force = TENSION * bend + 16. * viscosity - 7.6 * v;
            // Integrate the local hand spring implicitly. It responds quickly
            // without adding stiffness to the free wave or teleporting a node.
            let k = 6000. * self.grip[i];
            let damping = 108. * self.grip[i];
            let speed = (v + DT * (force - k * residual(i))) / (1. + DT * (damping + DT * k));
            *node += DT * speed.clamp(Vec2::new(-1150., -1500.), Vec2::new(1150., 1500.));
        }
        constrain(&mut next, self.width, self.scale());
        let mut acceleration = [Vec2::ZERO; N + 1];
        for (i, a) in acceleration.iter_mut().enumerate().take(N).skip(1) {
            let speed = (next[i] - self.displacement[i]) / DT;
            *a = (speed - self.velocity[i]) / DT;
            self.velocity[i] = speed;
        }
        self.displacement = next;

        // Pendula share a weak torsion spring at adjacent pegs. A travelling
        // wave rocks each pivot through the acceleration gradient at its jaws.
        for i in 0..self.cards.len() {
            let card = &self.cards[i];
            let t = card.x / self.width;
            let dx = 1. / N as f32;
            let gradient = sample(&acceleration, t - dx) - sample(&acceleration, t + dx);
            // The clips hang slightly askew, so even a vertical jolt imparts
            // torque to a card directly under the load.
            let tilt = if card.id % 2 == 0 { 0.105 } else { -0.105 };
            let pivot = sample(&acceleration, t);
            let drive = 0.16 * gradient.y + tilt * pivot.y + 0.31 * pivot.x;
            let mut coupling = 0.;
            for neighbour in [i.wrapping_sub(1), i + 1] {
                if let Some(other) = self.cards.get(neighbour) {
                    coupling += other.angle - card.angle;
                }
            }
            let gravity = -11500. * card.angle.sin() / card.length;
            let torque = 21. * coupling / card.mass + drive / card.length;
            self.cards[i].speed =
                (card.speed + DT * (gravity + torque - 5.1 * card.speed)).clamp(-5., 5.);
        }
        for card in &mut self.cards {
            card.angle = (card.angle + DT * card.speed).clamp(-0.25, 0.25);
        }
    }

    fn quiet(&self) -> bool {
        (1..N).all(|i| {
            self.velocity[i].length_sq() < 0.55 * 0.55
                && (self.displacement[i] - self.equilibrium[i]).length_sq() < 0.06 * 0.06
        }) && self
            .cards
            .iter()
            .all(|c| c.angle.abs() < 0.0006 && c.speed.abs() < 0.007)
    }

    pub(crate) fn paint(&self, p: &Painter, tex: &TextureHandle, rect: Rect, hits: &mut Vec<Rect>) {
        let mut mesh = Mesh::with_texture(tex.id());
        mesh.vertices.reserve((N + 1) * 2);
        mesh.indices.reserve(N * 6);
        let mut last = pos2(rect.left(), rect.top() + 0.07 * rect.height());
        for i in 0..=N {
            let t = i as f32 / N as f32;
            let shift = self.shift(t * self.width);
            let x = rect.left() + rect.width() * t + shift.x;
            let top = rect.top() + shift.y;
            for v in [0., 1.] {
                mesh.vertices.push(Vertex {
                    pos: pos2(x, top + v * rect.height()),
                    uv: pos2(t, v),
                    color: Color32::WHITE,
                });
            }
            let point = pos2(x, top + rect.height() * (0.07 + 3.31 * t * (1. - t)));
            if i > 0 {
                let j = (i - 1) as u32 * 2;
                mesh.add_triangle(j, j + 1, j + 2);
                mesh.add_triangle(j + 2, j + 1, j + 3);
                let parts = ((point.y - last.y).abs() / 8.).ceil().max(1.) as usize;
                let from = last;
                for j in 1..=parts {
                    let end = from.lerp(point, j as f32 / parts as f32);
                    hits.push(Rect::from_two_pos(last, end).expand2(egui::vec2(0.5, 6.5)));
                    last = end;
                }
            }
            last = point;
        }
        p.add(mesh);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PEGS: [(u64, f32); 5] = [(1, 150.), (2, 325.), (3, 500.), (4, 675.), (5, 850.)];

    #[test]
    fn resizing_a_held_line_preserves_clearance_for_the_clips() {
        let mut line = Line::default();
        assert_eq!(line.scale(), 1.);
        let width = 1200.;
        let x = width * 0.5;
        line.pull(Some((x, Vec2::new(0., -180.))));
        let mut now = 0.;
        for scale in [1.4, 0.7, 1., 0.85] {
            line.set_scale(scale);
            let rect = line.rect(width);
            assert_eq!(rect.min, pos2(0., 21. * scale));
            for _ in 0..120 {
                now += 1. / 60.;
                line.update(now, width, &[], None);
                for i in 0..=N {
                    let t = i as f32 / N as f32;
                    let rest = rect.top() + rect.height() * (0.07 + 3.31 * t * (1. - t));
                    assert!((line.anchor(width, width * t) - rest).abs() < 0.001);
                    assert!(line.point(width, width * t).y >= 20. * scale - 0.001);
                }
            }
            assert!((line.point(width, x).y - 20. * scale).abs() < 0.01);
        }
    }

    #[test]
    fn held_rope_follows_absolute_target_then_returns_to_pet_load() {
        let mut line = Line::default();
        let load = Some((620., 1.));
        let target = Vec2::new(74., 127.);
        for i in 0..=600 {
            let held = (200..400).contains(&i);
            line.pull(held.then_some((437., target)));
            let repaint = line.update(i as f64 / 60., 1000., &PEGS, load);
            if i == 206 {
                assert!((line.shift(437.) - target).length() < 6.);
                assert!(line.angle(3).abs() > 0.01);
            }
            if i == 399 {
                assert!(!repaint);
                assert!((line.shift(437.) - target).length() < 0.01);
                assert_eq!(line.velocity(437.), Vec2::ZERO);
            }
        }
        assert!(!line.awake);
        assert!((line.shift(620.) - Vec2::new(0., 47.5)).length() < 0.01);
    }

    #[test]
    fn fling_keeps_momentum_then_reverses_without_folding_the_mesh() {
        let mut line = Line::default();
        line.update(0., 1000., &PEGS, None);
        line.pull(Some((500., Vec2::new(90., 145.))));
        line.update(0.03, 1000., &PEGS, None);
        let released = line.shift(500.);
        line.pull(None);
        line.update(0.03 + STEP, 1000., &PEGS, None);
        assert!(line.shift(500.).x > released.x && line.shift(500.).y > released.y);
        let mut reversed = false;
        for n in 1..=180 {
            line.update(0.04 + n as f64 / 60., 1000., &PEGS, None);
            reversed |= line.shift(500.).x < 0.;
        }
        assert!(reversed && !line.awake);
        for i in 1..=120 {
            let direction = if i % 20 < 10 { 1. } else { -1. };
            line.pull(Some((
                50.,
                Vec2::new(90. * direction, 60. + 85. * direction),
            )));
            line.update(4. + i as f64 / 60., 500., &PEGS, None);
            let mut prev = -1.;
            for j in 0..=N {
                let x = j as f32 * 500. / N as f32;
                let shift = line.shift(x);
                assert!(x + shift.x > prev);
                assert!(Line::y(500., x) + shift.y >= 19.99 && shift.y <= 155.01);
                assert!(line.velocity(x).length() < 1900.);
                prev = x + shift.x;
            }
            assert_eq!(line.shift(0.), Vec2::ZERO);
            assert_eq!(line.shift(500.), Vec2::ZERO);
        }
    }

    #[test]
    fn hit_segments_follow_the_deformed_texture() {
        let mut line = Line::default();
        let load = Some((500., 1.));
        line.update(0., 1000., &PEGS, load);
        line.land(500., 700.);
        line.update(0.1, 1000., &PEGS, load);
        let mut hits = Vec::new();
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            let tex = ctx.load_texture(
                "test-rope",
                egui::ColorImage::filled([2, 2], Color32::WHITE),
                Default::default(),
            );
            let rect = Rect::from_min_max(pos2(-4., 21.), pos2(1004., 59.));
            line.paint(&ctx.debug_painter(), &tex, rect, &mut hits);
        });
        let contains = |p| hits.iter().any(|r| r.contains(p));
        for x in 0..=1000 {
            let x = x as f32;
            assert!(contains(pos2(x, Line::y(1000., x) + line.offset(x))));
        }
        assert!(!contains(pos2(500., Line::y(1000., 500.))));
    }

    #[test]
    fn translated_board_hits_follow_both_axes() {
        let mut line = Line::default();
        line.pull(Some((365., Vec2::new(-85., 135.))));
        for n in 0..=90 {
            line.update(n as f64 / 60., 1000., &PEGS, None);
        }
        let rect = Rect::from_min_max(pos2(165., 342.), pos2(1165., 395.));
        let mut hits = Vec::new();
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            let tex = ctx.load_texture(
                "board-string",
                egui::ColorImage::filled([2, 2], Color32::WHITE),
                Default::default(),
            );
            line.paint(&ctx.debug_painter(), &tex, rect, &mut hits);
        });
        for x in 0..=1000 {
            let x = x as f32;
            let t = x / rect.width();
            let y = rect.height() * (0.07 + 3.31 * t * (1. - t));
            let point = rect.min + Vec2::new(x, y) + line.shift(x);
            assert!(hits.iter().any(|r| r.contains(point)));
        }
    }

    #[test]
    fn landing_sags_then_sleeps_and_rebounds_on_departure() {
        for (x, weight) in [(250., 0.9), (500., 1.1), (750., 1.)] {
            let mut line = Line::default();
            let load = Some((x, weight));
            line.update(0., 1000., &PEGS, load);
            line.land(x, 900.);
            let mut peak = 0f32;
            let mut swing = 0f32;
            for i in 1..=360 {
                line.update(i as f64 / 120., 1000., &PEGS, load);
                assert_eq!(line.offset(0.), 0.);
                assert_eq!(line.offset(1000.), 0.);
                peak = peak.max(line.offset(x));
                swing = swing.max(line.angle(3).abs());
            }
            let sag = line.offset(x);
            assert!((42. ..=54.).contains(&sag));
            assert!(peak > sag + 3. && peak < 71.);
            assert!(swing > 0.01);
            assert!(!line.update(4., 1000., &PEGS, load));
            assert!(line.update(4., 1000., &PEGS, None));
            let mut rebound = false;
            for i in 1..=180 {
                line.update(4. + i as f64 / 60., 1000., &PEGS, None);
                rebound |= line.offset(x) < -1.;
            }
            assert!(rebound);
            assert!(!line.awake);
            assert_eq!(line.offset(x), 0.);
        }
    }

    #[test]
    fn tap_has_direction_and_propagates_to_neighbours() {
        for direction in [-1., 1.] {
            let mut line = Line::default();
            assert!(!line.update(0., 1000., &PEGS, None));
            line.tap(3, direction);
            let mut peaks = [0f32; 3];
            for i in 1..=180 {
                line.update(i as f64 / 60., 1000., &PEGS, None);
                if i == 3 {
                    assert!(line.angle(3) * direction > 0.);
                }
                for (index, peak) in peaks.iter_mut().enumerate() {
                    *peak = peak.max(line.angle(index as u64 + 1).abs());
                }
            }
            assert!((0.12..0.19).contains(&peaks[2]));
            assert!(peaks[0] < peaks[1] && peaks[1] > 0.01 && peaks[1] < peaks[2] * 0.4);
            assert!(!line.awake);
            assert_eq!(line.angle(3), 0.);
        }
    }

    #[test]
    fn fixed_steps_match_across_frame_rates_and_bound_large_time_jumps() {
        let run = |frames: usize| {
            let mut line = Line::default();
            line.update(0., 1000., &PEGS, None);
            line.tap(2, 1.);
            for i in 1..=frames {
                line.update(0.251 * i as f64 / frames as f64, 1000., &PEGS, None);
            }
            line
        };
        let mut slow = run(8);
        let fast = run(36);
        assert_eq!(slow.displacement, fast.displacement);
        assert_eq!(slow.angle(2), fast.angle(2));
        for now in [0.1, f64::NAN, 2000.] {
            slow.update(now, 1000., &PEGS, None);
            assert!(slow.angle(2).is_finite() && slow.offset(325.).is_finite());
        }
    }
}
