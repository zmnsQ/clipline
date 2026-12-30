//! Independent clocks prevent an ear flick, a glance and a blink from always
//! happening on the same breath. Only a brief accent needs full frame rate.
use super::*;

#[derive(Clone, Copy, Default)]
pub(super) struct Beat {
    pub breath: f32,
    pub turn: f32,
    pub nod: f32,
    pub ear: [f32; 2],
    pub blink: f32,
    pub swish: f32,
    pub delay: f32,
}

#[derive(Default)]
struct Cue {
    start: f64,
    length: f32,
    amplitude: f32,
}

impl Cue {
    fn tick(&mut self, rng: &mut fastrand::Rng, now: f64, pause: [f32; 2], span: [f32; 2]) -> f32 {
        if now >= self.start + self.length as f64 {
            let wait = egui::lerp(pause[0]..=pause[1], rng.f32());
            self.start = now + wait as f64;
            self.length = egui::lerp(span[0]..=span[1], rng.f32());
            self.amplitude = (if rng.bool() { 1. } else { -1. }) * (0.62 + 0.38 * rng.f32());
        }
        ((now - self.start) as f32 / self.length).clamp(0., 1.)
    }
}

#[derive(Default)]
pub(in crate::pet) struct Rhythm {
    rng: fastrand::Rng,
    origin: Option<f64>,
    glance: Cue,
    twitch: Cue,
    blink: Cue,
    tail: Cue,
}

impl Rhythm {
    pub(super) fn sample(&mut self, now: f64, kind: usize) -> Beat {
        let start = *self.origin.get_or_insert_with(|| now - self.rng.f64() * 8.);
        let age = (now - start) as f32;
        let phase = TAU * age / [3.75, 4.16, 3.34, 3.55][kind] + 0.22 * (age * 0.67).sin();
        let mut result = Beat {
            breath: phase.sin() * 0.92 - (phase * 2.).cos() * 0.13,
            delay: 0.15,
            ..Default::default()
        };
        let t = self
            .glance
            .tick(&mut self.rng, now, [2.1, 6.7], [1.26, 2.84]);
        if t > 0. {
            result.turn = self.glance.amplitude * smooth(t / 0.23) * smooth((1. - t) / 0.36);
            result.nod = (t * TAU).sin() * smooth(t / 0.19) * smooth((1. - t) / 0.29);
            result.delay = 0.05;
        }
        let t = self
            .tail
            .tick(&mut self.rng, now, [0.62, 3.4], [0.83, 1.83]);
        if t > 0. {
            let swings = if kind < 2 { 1.1 } else { 2.1 };
            let tip = (TAU * t * swings).sin() * smooth((1. - t) / 0.46) * smooth(t / 0.16);
            result.swish = tip * self.tail.amplitude * [0.19, 0.20, 0.17, 0.11][kind];
            result.delay = result.delay.min(1. / 24.);
        }
        let t = self
            .twitch
            .tick(&mut self.rng, now, [1.8, 5.9], [0.43, 0.72]);
        if t > 0. {
            let lead = usize::from(self.twitch.amplitude.is_sign_negative());
            let flick = |u: f32| {
                let u = u.clamp(0., 1.);
                (u * TAU).sin() * (1. - u).powi(2) * smooth(u / 0.12)
            };
            let angle = if kind == 3 { 0.13 } else { 0.28 };
            result.ear[lead] = angle * self.twitch.amplitude * flick(t);
            result.ear[lead ^ 1] = -0.36 * angle * self.twitch.amplitude * flick(t - 0.20);
            result.delay = result.delay.min(1. / 30.);
        }
        let t = self
            .blink
            .tick(&mut self.rng, now, [1.8, 5.3], [0.175, 0.285]);
        if t > 0. {
            result.blink = smooth(t / 0.33) * smooth((1. - t) / 0.49);
            result.nod += result.blink * 0.33;
            result.delay = 1. / 60.;
        } else {
            result.delay = result.delay.min((self.blink.start - now) as f32 + 0.008);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clocks_pause_gracefully_and_stay_sparse_when_resting() {
        let mut rhythm = Rhythm {
            rng: fastrand::Rng::with_seed(29),
            ..Default::default()
        };
        let mut now = 0.;
        let mut samples = 0;
        let mut blink = false;
        let mut tail = false;
        while now < 60. {
            let beat = rhythm.sample(now, 0);
            assert!((0.006..=0.16).contains(&beat.delay));
            assert!(beat.turn.abs() <= 1. && beat.swish.abs() < 0.21);
            tail |= beat.swish.abs() > 0.1;
            blink |= beat.blink > 0.98;
            now += beat.delay as f64;
            samples += 1;
        }
        assert!(tail && blink);
        assert!(samples < 60 * 26);
        let resumed = rhythm.sample(800., 0);
        assert_eq!(resumed.blink, 0.);
        assert_eq!(resumed.swish, 0.);
    }
}
