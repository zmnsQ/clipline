//! One clock and a shared point of contact for the cat/dog, paper and peg.
//! No offscreen buffers, physics threads or timers while the pet is idle.
mod cat;
mod dog;
use super::*;
use motion::{ease_out, smooth};
use std::f32::consts::PI;

// Only the visible front of a stack needs flying previews. The rest join
// the stagger on the line without loading a whole folder of thumbnails.
pub(super) const PREVIEWS: usize = 3;
pub(super) const HANDOFF: f32 = 0.055;

#[derive(Clone, Copy)]
pub(super) struct Target {
    pub id: u64,
    pub index: usize,
    pub rect: Rect,
    pub angle: f32,
    pub cover: bool,
}

/// The child viewport is presented first. If a slow frame skipped the
/// pre-roll, keep its sheet until there has been a complete parent frame.
/// Repeated layout passes for a single frame do not count as presents.
#[derive(Default)]
pub(super) struct Handoff {
    first: [Option<(f64, u64)>; PREVIEWS],
}
impl Handoff {
    pub(super) fn cover(&mut self, index: usize, start: f64, frame: u64) -> bool {
        let slot = &mut self.first[index];
        if let Some((batch, first)) = *slot
            && start == batch
        {
            return frame == first;
        }
        *slot = Some((start, frame));
        true
    }
}

#[derive(Clone, Copy)]
pub(super) struct Catch {
    pub center: Pos2,
    pub origin: Pos2,
    pub dest: Pos2,
    pub age: f32,
    pub kind: u8,
    pub reach: f32,
    pub count: usize,
    pub flair: incoming::Flair,
}

fn bell(t: f32, begin: f32, end: f32) -> f32 {
    if !(begin..end).contains(&t) {
        return 0.;
    }
    (PI * (t - begin) / (end - begin)).sin().powi(2)
}

fn arc(start: Pos2, end: Pos2, t: f32) -> Pos2 {
    let t = t.clamp(0., 1.);
    let rise = (start.y - end.y).max(0.);
    let clearance = (start.distance(end) * 0.12)
        .clamp(38., 92.)
        .min((end.y.min(start.y) - 53.).max(0.));
    // A quadratic with a specified apex, easing horizontal velocity into
    // the clip. Small throws near the top also stay below the menu bar.
    let up = (rise + clearance).sqrt();
    let down = ((end.y - start.y).max(0.) + clearance).sqrt();
    let lift = (up + down).powi(2) * t * (1. - t);
    pos2(
        lerp(start.x..=end.x, t + t * t * (1. - t)),
        lerp(start.y..=end.y, t) - lift,
    )
}

impl Catch {
    fn direction(self) -> f32 {
        ((self.dest.x - self.center.x) / 115.).clamp(-1., 1.)
    }
    fn aim(self) -> f32 {
        // On a nearly vertical throw, the pet can still cock its head.
        let x = self.direction();
        x + self.flair.lead * 0.47 * (1. - x.abs())
    }
    fn incoming(self) -> Vec2 {
        ((self.origin - self.center) / 78.).clamp(Vec2::splat(-1.), Vec2::splat(1.))
    }
    pub(super) fn pose(self) -> pet::CatchPose {
        if self.kind < 2 {
            self.cat()
        } else {
            self.dog()
        }
    }
    // Only while a file is actually hovering. Run this on the pointer
    // clock, independent of the as-yet unchosen release gesture.
    pub(super) fn anticipate(self, pose: &mut pet::CatchPose, now: f64) {
        let cycle = |speed: f64| (now * speed).sin() as f32 * self.reach;
        match self.kind {
            0 => {
                pose.paws[0].y += 1.8 * cycle(5.1);
                pose.paws[1].y += 1.8 * cycle(5.1);
                pose.swish += 0.11 * cycle(6.4);
            }
            1 => {
                pose.paws[1].y -= 4.2 * cycle(9.2);
                pose.tilt += 0.04 * cycle(4.1);
                pose.swish += 0.17 * cycle(10.8);
            }
            2 => {
                pose.swish += 0.24 * cycle(22.);
                pose.sink += 0.23 * cycle(12.);
                pose.ear[0] += 0.075 * cycle(9.);
            }
            _ => {
                pose.swish += 0.18 * cycle(13.);
                pose.tilt += 0.036 * cycle(4.6);
                pose.jaw += 0.11 * cycle(11.);
            }
        }
    }

    fn progress(self, index: usize) -> f32 {
        let delay = landing_delay(index);
        // The whole stack leaves at once. Vary flight time, not release
        // time, so no page can hang in mid-air beside an open jaw.
        ((self.age - THROW) / (LAND - THROW + delay - HANDOFF)).clamp(0., 1.)
    }
    // Freeze the release pose when the paper leaves. Later head and
    // paw follow-through must not pull a flying sheet back to the pet.
    fn holding(self) -> Self {
        Self {
            age: self.age.min(THROW),
            ..self
        }
    }

    fn point(self, dest: Pos2, index: usize) -> Pos2 {
        let t = self.progress(index);
        let contact = self.holding();
        let dog = self.kind >= 2;
        let grip = if dog { contact.bite() } else { contact.hand() };
        let shift = index as f32 * 4. * (1. - smooth(t * 1.6));
        let stack = if dog {
            Vec2::ZERO
        } else {
            vec2(-shift, -shift)
        };
        if self.age < THROW {
            let f = if dog {
                self.approach()
            } else {
                smooth(self.age / 0.195)
            };
            let lift = if dog {
                0.
            } else {
                8. * bell(self.age, 0., 0.195)
            };
            return self.origin.lerp(grip, f) + stack - vec2(0., lift);
        }
        arc(grip, dest, t) + stack
    }
}

fn mark(p: &Painter, hits: &mut Vec<Rect>, at: Pos2, size: f32) {
    if size < 0.6 {
        return;
    }
    if desktop::clips_drawing() {
        hits.push(Rect::from_center_size(at, Vec2::splat(size * 2.4)));
    }
    for (r, c) in [(size, rgb(0xffb13d)), (size * 0.64, white(250))] {
        for sy in [-1., 1.] {
            for sx in [-1., 1.] {
                let v = vec2(sx * r, sy * r);
                let middle = at + v * 0.24;
                for tip in [vec2(v.x * 0.86, 0.), vec2(0., v.y * 1.1)] {
                    p.add(Shape::convex_polygon(
                        vec![at, middle, at + tip],
                        c,
                        Stroke::NONE,
                    ));
                }
            }
        }
    }
}

// A short pair of attention strokes, then tiny glints at contact. No
// background or broad drag-catching rectangle around the companion.
pub(super) fn accents(p: &Painter, hits: &mut Vec<Rect>, catch: Catch, pose: pet::CatchPose) {
    let t = catch.age;
    let alert = catch.reach * (1. - smooth(t / 0.14));
    if alert > 0.03 {
        let side = if catch.origin.x < catch.center.x {
            -1.
        } else {
            1.
        };
        let at = pose.at + vec2(49. * side, -46.);
        for (i, dir) in [vec2(0.36 * side, -0.93), vec2(0.91 * side, -0.42)]
            .into_iter()
            .enumerate()
        {
            let start = at + dir * (2. + 3. * alert);
            let end = start + dir * (12. - 3. * i as f32) * alert;
            if desktop::clips_drawing() {
                hits.push(Rect::from_two_pos(start, end).expand(3.));
            }
            p.line_segment(
                [start, end],
                Stroke::new(5.0_f32, WHITE.gamma_multiply(alert)),
            );
            p.line_segment(
                [start, end],
                Stroke::new(2.65_f32, rgb(0xff9d32).gamma_multiply(alert)),
            );
        }
    }
    let glint = if catch.kind >= 2 {
        pose.mouth(catch.kind) - vec2(0., 8.)
    } else {
        pose.at
    };
    for (side, dt) in [(-1., 0.), (1., 0.044)] {
        let f = bell(t, 0.13 + dt, 0.51 + dt);
        let d = ease_out((t - 0.13 - dt) / 0.42);
        mark(
            p,
            hits,
            glint + vec2(side * (34. + 17. * d), 22. - 17. * d),
            f * 7.4,
        );
        mark(
            p,
            hits,
            glint + vec2(side * (38. + 22. * d), 29. - 8. * d),
            f * 3.7,
        );
    }
}

impl Target {
    fn geometry(self, catch: Catch, image: bool) -> (Rect, Rotation, f32) {
        let Target {
            rect, angle, index, ..
        } = self;
        let t = catch.progress(index);
        let opening = smooth((t - 0.57) / 0.43);
        let in_hand = 1. - smooth(t / 0.19);
        let size = if image {
            vec2(53., 43.)
        } else {
            vec2(40., 45.)
        };
        let grow = 0.67
            + 0.33 * ease_out(catch.age / 0.14)
            + 0.07 * bell(catch.age, 0.11, 0.245)
            + 0.40 * smooth(t / 0.5);
        let size = lerp(size * grow..=rect.size(), opening);
        let end = Rotation {
            origin: rect.center_top(),
            angle,
        }
        .at(rect.center());
        let mut at = catch.point(end, index);
        let bank = 0.24 * catch.direction() * (PI * t).sin() * (1. - opening);
        let held = catch.holding();
        let grip_angle = if catch.kind >= 2 {
            held.swing()
        } else {
            held.bank()
        };
        let angle = bank
            + (grip_angle - 0.148 * index as f32) * in_hand
            + 0.16 * (1. - smooth(catch.age / 0.235))
            + angle * opening;
        if catch.kind >= 2 {
            // Rotate all sheets about their common bite, not their centres.
            // As they leave the muzzle the pivot moves into the paper.
            let pivot = (size.y * 0.5 - 0.85) * catch.approach() * in_hand;
            at += emath::Rot2::from_angle(angle) * vec2(0., pivot);
        }
        let half = (size.y * angle.cos().abs() + size.x * angle.sin().abs()) * 0.5;
        let clearance = at.y - half;
        if clearance < 18. {
            at.y += 18. - clearance + 12. * ((clearance - 18.) / 12.).tanh();
        }
        let rot = Rotation { origin: at, angle };
        let r = Rect::from_center_size(at, size);
        (r, rot, opening)
    }
}

pub(super) struct Paper<'a> {
    pub target: Target,
    pub photo: Option<&'a TextureHandle>,
    pub name: &'a str,
    pub folder: bool,
    pub shot: bool,
    pub developing: bool,
    pub art: &'a Art,
}
impl Paper<'_> {
    pub(super) fn draw(&self, p: &Painter, hits: &mut Vec<Rect>, catch: Catch) {
        let Target { rect, index, .. } = self.target;
        let remaining = LAND + landing_delay(index) - catch.age;
        if remaining <= 0. && !self.target.cover {
            let u = -remaining;
            let k = bell(u, 0., 0.29);
            for side in [-1., 1.] {
                mark(
                    p,
                    hits,
                    rect.center_top() + vec2(side * (14. + 20. * ease_out(u / 0.31)), 0.),
                    6.7 * k,
                );
            }
            return;
        }
        let image = self.photo.is_some() || self.developing;
        let (r, rot, opening) = self.target.geometry(catch, image);
        if desktop::clips_drawing() {
            hits.push(Rect::from_points(&rot.polygon(r, 3.)).expand(4.));
        }
        let scale = rect.height() / 184.;
        let radius = lerp(5.0..=10. * scale, opening);
        let margin = lerp(3.0..=9. * scale, opening);
        let bottom = if image { 44. } else { 104. };
        let base = lerp(3.0..=bottom * scale, opening);
        let cap = Rect::from_min_max(r.min + Vec2::splat(margin), r.max - vec2(margin, base));
        // The same photo aperture, rotation and paper edge as Tile::hang.
        // The sheet reaches the peg at full size before controls appear.
        rot.quad(
            p,
            &self.art.penumbra,
            r.expand(7. + opening * 10.)
                .translate(vec2(0., 2. + 4. * opening)),
            crate::art::rect(0., 0., 1., 1.),
            rgb(0x24436c).gamma_multiply(0.25),
        );
        rot.paper(p, r, radius, WHITE, Stroke::new(0.75_f32, white(203)));
        if self.developing {
            rot.paper(p, cap, 4., rgb(0xe1edfe), Stroke::NONE);
            icon(
                p,
                "image",
                rot.at(cap.center()),
                cap.height() * 0.68,
                rgb(0x568bee),
            );
        } else if let Some(photo) = self.photo {
            let shown = if self.shot { contain(photo, cap) } else { cap };
            rot.photo(p, photo, shown, 3.);
        } else {
            let hue = if self.folder {
                card::FOLDER
            } else {
                card::file_color(self.name)
            };
            rot.paper(p, cap, 4., motion::mix(WHITE, hue, 0.105), Stroke::NONE);
            let h = lerp(cap.height() * 0.89..=cap.height() * 0.68, opening);
            card::document(
                p,
                rot,
                cap.center() + vec2(0., 3. * scale * opening),
                h,
                self.name,
                self.folder,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(kind: u8, at: Pos2, end: Pos2, age: f32) -> Catch {
        Catch {
            kind,
            center: at,
            origin: at + vec2(-32., 8.),
            dest: end,
            age,
            count: 3,
            reach: 1.,
            flair: incoming::Flair {
                kind,
                lead: 1.,
                ..Default::default()
            },
        }
    }

    #[test]
    fn a_skipped_landing_frame_still_has_a_visible_sheet() {
        let mut pass = Handoff::default();
        for i in 0..PREVIEWS {
            assert!(pass.cover(i, 2., 155));
            assert!(pass.cover(i, 2., 155));
            assert!(!pass.cover(i, 2., 156));
            assert!(!pass.cover(i, 2., 180));
            assert!(pass.cover(i, 5., 211));
        }
    }

    #[test]
    fn the_paper_is_held_between_two_paws_until_the_push() {
        let pet = pos2(770., 530.);
        for kind in 0..2 {
            for x in [140., 1400.] {
                let end = pos2(x, 130.);
                let frame = |age| sample(kind, pet, end, age);
                let start = frame(0.);
                assert_eq!(start.point(end, 0), start.origin);
                let hug = frame(GRASP).pose();
                assert_eq!(hug.curl, 1.);
                assert!(hug.blink < 0.20);
                assert_eq!(hug.at.y, pet.y);
                assert!((hug.at.x - pet.x).abs() < 0.05);
                for n in 23..=66 {
                    let f = frame(n as f32 * 0.01);
                    let pad = f.pose().paws;
                    let paper = f.point(end, 0);
                    assert!(paper.x > pad[0].x && paper.x < pad[1].x);
                    assert!(pad[0].lerp(pad[1], 0.5).distance(paper) < 1.1);
                }
                for i in 0..PREVIEWS {
                    let a = frame(THROW - 0.0001).point(end, i);
                    let b = frame(THROW).point(end, i);
                    assert!(a.distance(b) < 0.1);
                }
                let release = frame(THROW).pose();
                assert!(release.at.y < pet.y);
                assert!((release.at.x - pet.x) * (end.x - pet.x) > 0.);
                assert_eq!(frame(1.2).pose().at, pet);
                assert!(frame(1.2).pose().planted);
            }
        }
    }

    #[test]
    fn each_dog_jumps_bites_the_top_edge_and_turns_into_the_throw() {
        let at = pos2(512., 419.);
        for kind in [2, 3] {
            for x in [118., 945.] {
                let side = (x - at.x).signum();
                let dest = pos2(x, 156.);
                for take in 0..3 {
                    let frame = |age| Catch {
                        flair: incoming::Flair {
                            kind,
                            take,
                            lead: -side,
                            energy: side,
                        },
                        ..sample(kind, at, dest, age)
                    };
                    let grab = frame(0.21).pose();
                    assert!(grab.bite && grab.at.y < at.y - 14.);
                    assert!(grab.paws.iter().all(|paw| paw.y > grab.mouth(kind).y + 20.));
                    assert_eq!(frame(GRASP).pose().at.y, at.y);
                    let swing = frame(THROW).pose();
                    assert!(!swing.bite);
                    assert!(side * (swing.mouth(kind).x - frame(0.51).bite().x) > 10.);
                    assert_eq!(frame(1.2).pose().at, at);
                    for index in 0..PREVIEWS {
                        assert!(frame(THROW + 0.001).progress(index) > 0.);
                        let target = Target {
                            index,
                            id: 9,
                            rect: Rect::from_center_size(dest, vec2(210., 184.)),
                            angle: 0.05,
                            cover: false,
                        };
                        for photo in [false, true] {
                            for n in 21..=65 {
                                let c = frame(n as f32 / 100.);
                                let (r, rot, _) = target.geometry(c, photo);
                                assert!(c.pose().bite);
                                assert!(rot.at(r.center_top()).distance(c.pose().mouth(kind)) < 1.);
                            }
                            let before = target.geometry(frame(THROW - 0.0001), photo);
                            let after = target.geometry(frame(THROW + 0.0001), photo);
                            assert!(before.0.center().distance(after.0.center()) < 0.5);
                            assert!((before.1.angle - after.1.angle).abs() < 0.002);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn gestures_vary_by_pet_and_batch_without_changing_the_landing() {
        let at = pos2(817., 609.);
        let slot = Layout::scaled(1080., 1.).slot(0, 24);
        let target = Target {
            index: 0,
            id: 24,
            rect: slot.rect,
            angle: slot.landing(0.51).angle,
            cover: false,
        };
        let mut signatures: Vec<Vec<f32>> = Vec::new();
        for kind in 0..4 {
            for take in 0..3 {
                let frame = |age| Catch {
                    flair: incoming::Flair {
                        kind,
                        take,
                        lead: 1.,
                        energy: 0.,
                    },
                    ..sample(kind, at, target.rect.center(), age)
                };
                let sample = |t| {
                    let pose = frame(t).pose();
                    let (paper, turn, _) = target.geometry(frame(t), true);
                    [
                        pose.at.x,
                        pose.at.y,
                        pose.paws[0].x,
                        pose.paws[1].y,
                        paper.center().x,
                        paper.center().y,
                        turn.angle * 30.,
                    ]
                };
                let signature: Vec<f32> = [0.18, 0.32, 0.42, 0.51, 0.68, 0.77]
                    .into_iter()
                    .flat_map(sample)
                    .collect();
                for prior in &signatures {
                    assert!(signature.iter().zip(prior).any(|(a, b)| (a - b).abs() > 2.));
                }
                signatures.push(signature);
                let (paper, turn, _) = target.geometry(frame(LAND), true);
                assert!(
                    turn.at(paper.center_top())
                        .distance(target.rect.center_top())
                        < 0.002
                );
            }
        }
    }

    #[test]
    fn rotated_preview_clears_the_screen_edge_and_meets_the_exact_card() {
        for width in [850., 1440., 3840.] {
            for scale in [0.7, 1., 1.4] {
                let layout = Layout::scaled(width, scale);
                for i in 0..PREVIEWS.min(layout.count) {
                    let slot = layout.slot(i, 24);
                    let target = Target {
                        rect: slot.rect,
                        id: 24,
                        index: i,
                        angle: slot.landing(0.51).angle,
                        cover: false,
                    };
                    for at in [
                        pos2(width - 108., 155.),
                        pos2(108., 560.),
                        pos2(width - 108., 980.),
                    ] {
                        let time = LAND + landing_delay(i);
                        let frame = |age| sample(0, at, slot.rect.center(), age);
                        for photo in [false, true] {
                            for n in 0..=120 {
                                let age = lerp(THROW..=time, n as f32 / 120.);
                                let (box_, turn, _) = target.geometry(frame(age), photo);
                                for v in [box_.left_top(), box_.right_top()] {
                                    assert!(turn.at(v).y >= 5.9, "{v:?} at age {age}");
                                }
                            }
                            for t in [time - HANDOFF + 0.001, time] {
                                let (r, rot, opening) = target.geometry(frame(t), photo);
                                assert_eq!(opening, 1.);
                                assert!((rot.angle - target.angle).abs() < 0.001);
                                assert!((r.size() - slot.rect.size()).length() < 0.001);
                                assert!(
                                    rot.at(r.center_top()).distance(slot.rect.center_top()) < 0.002
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}
