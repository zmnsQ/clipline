//! Cut on the transfer of weight, with a planted paw throughout. Each sample
//! describes exactly one opaque cel, also used as the native input mask.
use super::*;
use crate::motion::smooth;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cel {
    #[default]
    Seated,
    Welcome,
    Happy,
    Side(Frame),
}

impl Cel {
    pub fn choose(frame: Frame, pose: Pose) -> Self {
        if frame != Frame::Sit {
            Self::Side(frame)
        } else if pose.blink > 0.28 || pose.cheer > 0.48 {
            Self::Happy
        } else if pose.welcome > 0.46 || pose.hug > 0.12 {
            Self::Welcome
        } else {
            Self::Seated
        }
    }

    fn direction(self) -> f32 {
        match self {
            Self::Side(Frame::Trot(r, _) | Frame::Stretch(r) | Frame::Look(r)) => {
                if r {
                    1.
                } else {
                    -1.
                }
            }
            _ => 0.,
        }
    }

    fn runs(self) -> bool {
        matches!(self, Self::Side(Frame::Trot(..)))
    }

    fn bridge(self, to: Cel) -> Option<Cel> {
        use Cel::Side;
        match (self, to) {
            (Side(Frame::Nap), dst) if !matches!(dst, Side(Frame::Drowsy | Frame::Nap)) => {
                Some(Side(Frame::Drowsy))
            }
            (Side(Frame::Look(l)), Side(Frame::Look(r))) if l != r => Some(Cel::Seated),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Transition {
    from: Cel,
    to: Cel,
    displayed: Cel,
    start: f64,
}

#[derive(Debug)]
pub(super) struct Sample {
    pub cel: Cel,
    pub sink: f32,
    pub lean: f32,
    pub moving: bool,
}

impl Transition {
    pub fn sample(&mut self, now: f64, goal: Cel) -> Sample {
        if self.to != goal {
            // Footfalls are distance-driven. A new paw touching down doesn't
            // restart the impulse applied when the pet began to run.
            if !self.to.runs() || !goal.runs() {
                self.from = self.displayed;
                self.start = now;
            }
            self.to = goal;
        }
        if self.from == goal {
            self.displayed = goal;
            return Sample {
                cel: goal,
                sink: 0.,
                lean: 0.,
                moving: false,
            };
        }
        let bridge = self.from.bridge(goal);
        let duration = if goal.runs() {
            0.105
        } else if bridge.is_some() {
            0.29
        } else if self.from.runs() {
            0.168
        } else if matches!(
            goal,
            Cel::Side(Frame::Drowsy | Frame::Stretch(_) | Frame::Nap)
        ) {
            0.265
        } else {
            0.193
        };
        let t = ((now - self.start) as f32 / duration).clamp(0., 1.);
        let contact = if bridge.is_some() { 0.22 } else { 0.36 };
        let load = smooth(t / contact);
        let release = ((t - contact) / (1. - contact)).max(0.);
        let recovery = (release * std::f32::consts::TAU).cos() * (1. - release).powi(2);
        let sink = load * recovery;
        let direction = goal.direction() - self.from.direction() * 0.51;
        let lean = direction * (0.043 * load * (1. - release) + 0.027 * sink);
        let cel = if t < contact {
            self.from
        } else if let Some(mid) = bridge
            && t < 0.56
        {
            mid
        } else {
            goal
        };
        self.displayed = cel;
        if t >= 1. {
            self.from = goal;
        }
        Sample {
            cel,
            sink,
            lean,
            moving: t < 1.,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn turns_and_waking_have_intermediate_poses() {
        use Cel::Side;
        let mut movement = Transition::default();
        movement.sample(0., Side(Frame::Nap));
        movement.sample(0.5, Side(Frame::Nap));
        let look = Side(Frame::Look(true));
        assert_eq!(movement.sample(1., look).cel, Side(Frame::Nap));
        assert_eq!(movement.sample(1.1, look).cel, Side(Frame::Drowsy));
        assert_eq!(movement.sample(1.2, look).cel, look);
        assert!(!movement.sample(1.4, look).moving);
        let turn = Side(Frame::Look(false));
        movement.sample(2., turn);
        assert_eq!(movement.sample(2.1, turn).cel, Cel::Seated);
        assert_eq!(movement.sample(2.3, turn).cel, turn);
    }
    #[test]
    fn recovery_does_not_restart_on_each_stride() {
        let mut movement = Transition::default();
        let run = |i| Cel::Side(Frame::Trot(true, i));
        assert_eq!(movement.sample(0., run(0)).cel, Cel::Seated);
        let moving = movement.sample(0.040, run(1));
        assert_eq!(moving.cel, run(1));
        assert!(moving.sink > 0.8);
        assert!(movement.sample(0.070, run(2)).sink < 0.);
        let done = movement.sample(0.110, run(3));
        assert_eq!(done.cel, run(3));
        assert!(!done.moving);
    }
}
