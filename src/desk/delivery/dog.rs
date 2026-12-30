//! Dogs meet a sheet in the air. Its upper edge hangs from the jaw until
//! the upward snap. Front paws tuck during the leap, never touch the sheet.
use super::*;

impl Catch {
    fn bite_time(self) -> f32 {
        if self.kind == 2 { 0.185 } else { 0.205 }
    }

    fn windup(self) -> f32 {
        // The floppy-eared dog takes a wider backswing. The Shiba gives a quicker flick.
        let t = self.age;
        match self.flair.take {
            1 => bell(t, GRASP, 0.48) * 0.46 + bell(t, 0.438, 0.625),
            2 => bell(t, 0.39, 0.625) * 1.26,
            _ => bell(t, 0.355, if self.kind == 2 { 0.61 } else { 0.65 }),
        }
    }

    fn snap(self) -> f32 {
        let begin = if self.kind == 2 { 0.548 } else { 0.502 };
        let swing = smooth((self.age - begin) / (0.700 - begin));
        swing * (1. - smooth((self.age - 0.70) / 0.27))
    }

    pub(super) fn bite(self) -> Pos2 {
        self.dog().mouth(self.kind)
    }

    // Let the free end trail the muzzle when the head changes direction.
    pub(super) fn swing(self) -> f32 {
        let t = self.age;
        let twist = if self.kind == 2 { 0.36 } else { 0.47 };
        self.flair.lead * (0.17 * bell(t, 0.10, 0.32) - 0.12 * bell(t, 0.26, 0.48))
            + self.aim() * twist * (self.snap() - self.windup() * 0.67)
    }

    pub(super) fn approach(self) -> f32 {
        smooth(self.age / self.bite_time())
    }

    pub(super) fn dog(self) -> pet::CatchPose {
        let t = self.age;
        let shiba = self.kind == 2;
        let bite = self.bite_time();
        let takeoff = if shiba { 0.048 } else { 0.078 };
        let prep = bell(t, 0., takeoff + 0.04);
        // Plant all four feet before a slow decode can pause at GRASP.
        let air = ((t - takeoff) / (GRASP - takeoff)).clamp(0., 1.);
        let flight = 4. * air * (1. - air);
        let land = bell(t, GRASP - 0.025, GRASP + 0.135);
        let wind = self.windup();
        let snap = self.snap();
        let side = self.aim();
        let lead = self.flair.lead;
        let incoming = self.incoming();
        let reach = self.reach.max(smooth(t / 0.065));
        let ready = reach * (1. - smooth(t / 0.15));
        let follow = 1. - smooth((t - LAND - 0.045) / 0.32);
        let strength = self.flair.energy;
        let mut height = if shiba { 32. } else { 22. };
        height += [0., -3., 3.][self.flair.take as usize] + strength * 3.;
        let bound = (self.center.y - 90.).clamp(0., height);
        let second = if shiba {
            [4., 1., 10.][self.flair.take as usize]
        } else {
            [0., 4., 1.][self.flair.take as usize]
        };
        let push = bell(t, 0.552, 0.828);
        let skip = second * push;
        let tuck = bell(t, takeoff, GRASP + 0.04);
        let at = self.center
            + vec2(
                (incoming.x * 10. + lead * 2.4) * flight + side * (6. * snap - 3. * wind),
                -bound * flight - skip,
            );

        let cock = if shiba { 0.055 } else { 0.158 };
        let ask = (incoming.x * 1.85 - 0.40).clamp(-1., 1.);
        let lunge = 0.198 + strength * 0.022;
        let up = lerp(incoming..=vec2(0., -0.88), smooth(t / bite));
        let down = lerp(up..=vec2(0., 0.82), smooth((t - bite) / 0.165));
        let look = lerp(down..=vec2(side, -1.), smooth((t - 0.458) / 0.20)) * follow;
        let recoil = bell(t, 0.77, 1.12);
        let tilt = ask * cock * ready
            + lead * 0.08 * tuck
            + side * (lunge * snap - if shiba { 0.135 } else { 0.175 } * wind - 0.048 * recoil);
        let sink = 0.45 * ready + 1.46 * prep - 0.68 * tuck + 1.32 * land + 0.95 * wind
            - 1.13 * push
            + 0.88 * recoil
            + 0.50 * bell(t, LAND, LAND + 0.27);
        // The floppy ears fan out, then swing past vertical twice. The
        // pointed ears prick at the catch and track the destination separately.
        let ear = |sign: f32| {
            let delay = 0.014 * sign * lead;
            let u = t - delay;
            if shiba {
                sign * (0.088 * ready - 0.16 * bell(u, 0.09, 0.32) + 0.14 * land - 0.12 * push)
                    + 0.058 * side * recoil
            } else {
                -sign
                    * (0.195 * bell(u, 0.10, 0.39) - 0.08 * bell(u, 0.30, 0.56)
                        + 0.134 * bell(u, 0.58, 0.89)
                        - 0.066 * bell(u, 0.81, 1.14))
                    + side * (0.068 * wind - 0.105 * bell(u, 0.60, 0.90))
            }
        };
        let paws = [-1., 1.].map(|sign| {
            let late = sign * lead;
            let curl = bell(t - late * 0.018, takeoff, GRASP + 0.045);
            at + vec2(
                sign * (13. + (if shiba { 7. } else { 13. }) * curl + 3. * push),
                50. - (13. + late * 4.) * curl - (6. + sign * side * 3.) * push,
            )
        });
        let wag = if shiba { 25. } else { 14. };
        let grin = if shiba { 0.58 } else { 0.86 };
        pet::CatchPose {
            at,
            paws,
            look,
            tilt,
            sink,
            planted: t >= 0.96,
            curl: 1.,
            ear: [ear(-1.), ear(1.)],
            blink: (bell(t, bite - 0.03, bite + 0.112) * 1.22)
                .min(1.)
                .max(bell(t, LAND, LAND + 0.24)),
            jaw: (grin * reach + 0.38 * tuck).min(1.) * (1. - smooth((t - bite + 0.053) / 0.061))
                + grin * bell(t, THROW, if shiba { 1.07 } else { 1.32 }),
            bite: t >= bite - 0.035 && t < THROW,
            swish: (0.21 + 0.042 * strength) * (t * (wag + strength * 3.)).sin() * follow,
        }
    }
}
