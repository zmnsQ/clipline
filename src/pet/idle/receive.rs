//! Articulated forelegs and jaws for the seated rig. Paper sits in front
//! of the chest and behind the gripping pads or the upper lip.
//! All parts use the resting texture, including the native alpha hit mask.
use super::*;
use crate::pet::Player;

const PADS: [[[i32; 2]; 2]; 4] = [
    [[160, 569], [302, 564]],
    [[485, 572], [634, 568]],
    [[807, 567], [960, 565]],
    [[1168, 569], [1321, 570]],
];
const FUR: [[[i32; 2]; 2]; 4] = [
    [[187, 322], [260, 322]],
    [[522, 322], [585, 322]],
    [[851, 322], [921, 322]],
    [[1196, 323], [1265, 323]],
];
pub(super) const TORSO: [i32; 6] = [-124, 174, 248, 182, 145, 454];
const ARM: [usize; 2] = [405, 454];
const PAD_SIDE: usize = 80;
const ARM_HEIGHT: usize = 108;
const SLEEVE_Y: usize = ARM[1] + PAD_SIDE + 2;

// Two spare rectangles below the eye patches. Bite is in the local
// coordinates of the seated face. The open smile comes from row two.
const JAW: usize = 76;
const MOUTH: [Pos2; 2] = [pos2(15., 177.), pos2(2., 162.)];
const SMILE: [[i32; 2]; 2] = [[882, 518], [1239, 502]];
const LIP_UV: [usize; 2] = [584, 528];
const OPEN_UV: [usize; 2] = [664, 528];

// Reuse the same portrait's hind feet and belly. The collar, ears, eyes
// and tail remain driven by the normal seated skeleton.
pub(super) fn prepare(out: &mut ColorImage, source: &image::RgbaImage, kind: usize) {
    let read = |x: i32, y: i32| {
        let [r, g, b, a] = source.get_pixel(x as u32, y as u32).0;
        Color32::from_rgba_unmultiplied(r, g, b, a)
    };
    if kind >= 2 {
        let lip = MOUTH[kind - 2];
        let [x, y] = SMILE[kind - 2];
        let face = i32::from(FRAMES[0][kind][4]);
        for j in 0..JAW {
            for i in 0..JAW {
                let dx = i as i32 - 38;
                let dy = j as i32 - 32;
                let d = vec2(dx as f32, dy as f32);
                let rim = smooth((1. - ((d - vec2(0., 10.)) / vec2(31., 25.)).length()) * 5.);
                out[(OPEN_UV[0] + i, OPEN_UV[1] + j)] = read(x + dx, y + dy).gamma_multiply(rim);
                // Preserve the two round lobes above the edge of the paper.
                let r = vec2(d.x.abs() - 13., d.y + 10.).length();
                let alpha = smooth((16.5 - r) / 2.4);
                out[(LIP_UV[0] + i, LIP_UV[1] + j)] =
                    read(face + lip.x as i32 + dx, lip.y as i32 + dy).gamma_multiply(alpha);
            }
        }
    }
    let pivot = [218, 551, 877, 1230][kind];
    let [left, top, width, height, u, v] = TORSO;
    let [ox, oy, _, _, sx, sy] = PARTS[1];
    for j in 0..height {
        for i in 0..width {
            let x = i + left;
            let y = j + top;
            let shoulder = out[((sx + x - ox) as usize, (sy + y - oy) as usize)];
            let hip = (87. + 0.45 * (y - 256) as f32).clamp(66., 107.);
            let edge = smooth((hip - x.abs() as f32) / 6.);
            let belly = read(pivot + x, 359 + y).gamma_multiply(edge);
            // Carry the shoulder fur into the haunch instead of clipping
            // both sides on a horizontal line at the elbow.
            let blend = smooth(((y - 232) as f32 - 0.08 * x.abs() as f32) / 31.);
            out[((u + i) as usize, (v + j) as usize)] = crate::motion::mix(shoulder, belly, blend);
        }
    }
    for (side, [cx, cy]) in FUR[kind].into_iter().enumerate() {
        for j in 0..68 {
            for i in 0..68 {
                let x = i as i32 - 34;
                let y = j as i32 - 34;
                let opacity =
                    smooth((33. - (vec2(x as f32, y as f32) / vec2(1., 0.89)).length()) / 5.);
                out[(side * 70 + i + 1, 530 + j)] = read(cx + x, cy + y).gamma_multiply(opacity);
            }
        }
    }
    for (side, [cx, cy]) in PADS[kind].into_iter().enumerate() {
        for j in 0..ARM_HEIGHT {
            for i in 0..PAD_SIDE {
                let x = i as i32 - 40;
                let y = j as i32 - 40;
                let offset = vec2(x as f32, y as f32);
                let fur = smooth(
                    (if kind == 3 { 32. } else { 35. } - (offset / vec2(1., 1.055)).length()) / 4.,
                );
                let sleeve =
                    smooth((30. - (offset - vec2(0., y.clamp(0, 43) as f32)).length()) / 10.)
                        * smooth((66. - y as f32) / 18.);
                let sample = read(cx + x, cy + y);
                // Keep the wrist separate. Its straight cut would otherwise
                // overlap the paper each time the palm turns towards us.
                let u = ARM[0] + side * (PAD_SIDE + 2) + i;
                if j < PAD_SIDE {
                    out[(u, ARM[1] + j)] = sample.gamma_multiply(fur);
                }
                if j >= PAD_SIDE / 2 {
                    out[(u, SLEEVE_Y + j - PAD_SIDE / 2)] = sample.gamma_multiply(sleeve);
                }
            }
        }
    }
}

/// Screen-space pose for one instant of a catch, shared with the paper.
#[derive(Default, Clone, Copy)]
pub(crate) struct CatchPose {
    pub at: Pos2,
    pub paws: [Pos2; 2],
    pub curl: f32,
    pub planted: bool,
    pub look: Vec2,
    pub sink: f32,
    pub tilt: f32,
    pub blink: f32,
    pub ear: [f32; 2],
    pub swish: f32,
    pub jaw: f32,
    pub bite: bool,
}

impl CatchPose {
    fn stance(self) -> Stance {
        Stance {
            raised_paws: !self.planted,
            at: self.at,
            pose: Pose {
                look: self.look,
                ..Default::default()
            },
            sink: self.sink,
            lean: self.tilt,
        }
    }

    pub(crate) fn mouth(self, kind: u8) -> Pos2 {
        let stance = self.stance();
        stance.project(
            stance
                .head(kind as usize, Beat::default())
                .map(MOUTH[kind as usize - 2]),
        )
    }
}

// A lifted dog's paws stay behind the paper. Only the upper lip is in
// front of the sheet. Compress the tongue into the closed jaw on contact.
fn muzzle(kind: usize, pose: CatchPose, back: &mut Mesh, front: &mut Mesh) {
    let anchor = pose.mouth(kind as u8);
    let turn = pose.stance().head(kind, Beat::default()).turn;
    let sheet = vec2(WIDTH as f32, HEIGHT as f32);
    let patch = |mesh: &mut Mesh, [x, y]: [usize; 2], open: f32| {
        let start = mesh.vertices.len();
        let offset = vec2(38., 32.);
        let uv = Rect::from_min_size(
            (vec2(x as f32, y as f32) / sheet).to_pos2(),
            Vec2::splat(JAW as f32) / sheet,
        );
        mesh.add_rect_with_uv(
            Rect::from_min_size((-offset).to_pos2(), Vec2::splat(JAW as f32)),
            uv,
            WHITE,
        );
        for v in &mut mesh.vertices[start..] {
            let mut local = v.pos.to_vec2();
            local.y *= open;
            v.pos = anchor + turn * local * crate::pet::scale::PORTRAIT;
        }
    };
    // Avoid sampling a full tongue into a single row of pixels.
    if pose.jaw > 0.24 {
        patch(back, OPEN_UV, pose.jaw);
    }
    if pose.bite {
        patch(front, LIP_UV, 1.);
    }
}

fn rig(kind: usize, id: TextureId, pose: CatchPose, mut beat: Beat) -> (Mesh, Mesh) {
    beat.blink = pose.blink;
    beat.swish = (beat.swish * 0.16 + pose.swish).clamp(-0.28, 0.28);
    beat.nod = 0.;
    beat.turn = 0.;
    beat.ear = pose.ear;
    if kind >= 2 {
        // The paper samples this exact neck transform, including the bite.
        beat.breath = 0.;
    }
    let stance = pose.stance();
    let mut back = geometry(kind, id, stance, beat);
    let mut front = Mesh::with_texture(id);
    if pose.planted {
        if kind >= 2 && pose.jaw > 0. {
            muzzle(kind, pose, &mut back, &mut front);
        }
        return (back, front);
    }
    let scale = crate::pet::scale::PORTRAIT;
    let sheet = vec2(WIDTH as f32, HEIGHT as f32);
    let patch = |[x, y]: [usize; 2], size: Vec2| {
        Rect::from_min_size((vec2(x as f32, y as f32) / sheet).to_pos2(), size / sheet)
    };
    for (i, pad) in pose.paws.into_iter().enumerate() {
        let side = i as f32 * 2. - 1.;
        let shoulder = pose.at + vec2(side * 18., 35.);
        let delta = shoulder - pad;
        let turn = (-delta.x).atan2(delta.y.max(7.)).clamp(-1.18, 1.18);
        // The elbow is above a resting paw, below an outstretched paw.
        // Point the sleeve at the shoulder even when the foot is planted.
        let sleeve = if delta.length_sq() > 0.1 {
            (-delta.x).atan2(delta.y)
        } else {
            turn
        };
        let x = ARM[0] + i * (PAD_SIDE + 2);
        let width = PAD_SIDE as f32 * scale;
        let length = delta.length().clamp(12., 34.);
        let start = back.vertices.len();
        back.add_rect_with_uv(
            Rect::from_min_size(pad - vec2(width * 0.5, 0.), vec2(width, length + 4.)),
            patch(
                [x, SLEEVE_Y],
                vec2(PAD_SIDE as f32, ARM_HEIGHT as f32 - 40.),
            ),
            WHITE,
        );
        for v in &mut back.vertices[start..] {
            v.pos = pad + Rot2::from_angle(sleeve) * (v.pos - pad);
        }
        // Roll the pink pad inward, showing the fur on the back of the
        // paw as it grips. The elbow stays connected through the turn.
        let curl = pose.curl;
        let palm_width = width * (1. - 0.18 * (curl * std::f32::consts::PI).sin());
        let palm = Rect::from_center_size(pad, vec2(palm_width, width));
        let start = front.vertices.len();
        if curl < 1. {
            front.add_rect_with_uv(
                palm,
                patch([x, ARM[1]], Vec2::splat(PAD_SIDE as f32)),
                WHITE,
            );
        }
        if curl > 0. {
            front.add_rect_with_uv(
                palm.shrink(1.6),
                patch([i * 70 + 1, 530], Vec2::splat(68.)),
                WHITE.gamma_multiply(curl),
            );
        }
        for v in &mut front.vertices[start..] {
            v.pos = pad + Rot2::from_angle(turn * 0.69 - side * curl * 0.46) * (v.pos - pad);
        }
    }
    if kind >= 2 {
        back.append(front);
        front = Mesh::with_texture(id);
        muzzle(kind, pose, &mut back, &mut front);
    }
    (back, front)
}

impl Player {
    pub(crate) fn receive(
        &mut self,
        p: &Painter,
        kind: u8,
        pose: CatchPose,
        parcel: impl FnOnce(),
    ) {
        self.transition = Default::default();
        let Some(images) = self.loaded.get() else {
            self.still(
                p,
                kind,
                pose.at,
                140.,
                Pose {
                    welcome: if kind < 2 { 1. } else { 0. },
                    look: pose.look,
                    ..Default::default()
                },
            );
            parcel();
            return;
        };
        let sprite = &images[crate::pet::RESTING];
        let beat = self.rhythm.sample(p.ctx().input(|i| i.time), kind as usize);
        let (back, front) = rig(kind as usize, sprite.texture.id(), pose, beat);
        self.body.record(p, sprite, &back);
        p.add(back);
        parcel();
        if !front.is_empty() {
            self.body.record(p, sprite, &front);
            p.add(front);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_muzzle_overlaps_a_dogs_paper_and_the_elbows_clear_the_floor() {
        let pixels = image::load_from_memory(include_bytes!("../../../assets/companions.png"))
            .unwrap()
            .into_rgba8();
        let ctx = Context::default();
        let painter = ctx.debug_painter();
        for kind in [2, 3] {
            let sprite = Sprite::new(&ctx, "dog-grip", layers(kind, &pixels));
            let mut hit = Body::default();
            for tilt in [-0.22, 0., 0.22] {
                let at = pos2(135., 130.);
                let pose = CatchPose {
                    at,
                    tilt,
                    bite: true,
                    curl: 1.,
                    paws: [at + vec2(-13., 50.), at + vec2(13., 50.)],
                    ..Default::default()
                };
                let (back, front) = rig(
                    kind,
                    sprite.texture.id(),
                    pose,
                    Beat {
                        breath: 1.,
                        turn: 1.,
                        ..Default::default()
                    },
                );
                hit.begin();
                hit.record(&painter, &sprite, &front);
                assert!(hit.contains(pose.mouth(kind as u8) - vec2(0., 2.)));
                assert!(!hit.contains(pose.paws[0]) && !hit.contains(pose.paws[1]));
                hit.record(&painter, &sprite, &back);
                assert!(hit.contains(pose.paws[0]) && hit.contains(pose.paws[1]));
                assert!(hit.regions().all(|r| r.bottom() <= at.y + 65.));
            }
        }
    }

    #[test]
    fn every_companion_keeps_the_fingertips_clickable_and_the_air_clear() {
        let pixels = image::load_from_memory(include_bytes!("../../../assets/companions.png"))
            .unwrap()
            .into_rgba8();
        let ctx = Context::default();
        let painter = ctx.debug_painter();
        for kind in 0..4 {
            let sprite = Sprite::new(&ctx, "test-delivery", layers(kind, &pixels));
            let mut body = Body::default();
            for curl in [0., 0.5, 1.] {
                let at = pos2(105., 110.);
                let pose = CatchPose {
                    at,
                    paws: [at + vec2(-39., 3.), at + vec2(38., 4.)],
                    curl,
                    ..Default::default()
                };
                let (back, front) = rig(kind, sprite.texture.id(), pose, Beat::default());
                body.begin();
                body.record(&painter, &sprite, &back);
                body.record(&painter, &sprite, &front);
                assert!(body.contains(at + vec2(0., 30.)));
                assert!(body.contains(at - vec2(0., 20.)));
                for paw in pose.paws {
                    assert!(body.contains(paw));
                }
                assert!(!body.contains(at + vec2(69., 44.)));
                assert!(!body.contains(at + vec2(-70., -65.)));
                assert!(!body.contains(at + vec2(72., -65.)));
            }
        }
    }
}
