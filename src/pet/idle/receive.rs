//! A second pair of forelegs for the seated rig. The shoulders stay under
//! the chin, the paper passes in front of the chest and behind the pads.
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

// Reuse the same portrait's hind feet and belly. The collar, ears, eyes
// and tail remain driven by the normal seated skeleton.
pub(super) fn prepare(out: &mut ColorImage, source: &image::RgbaImage, kind: usize) {
    let read = |x: i32, y: i32| {
        let [r, g, b, a] = source.get_pixel(x as u32, y as u32).0;
        Color32::from_rgba_unmultiplied(r, g, b, a)
    };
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
                out[(ARM[0] + side * (PAD_SIDE + 2) + i, ARM[1] + j)] =
                    sample.gamma_multiply(fur.max(sleeve));
            }
        }
    }
}

/// Coordinates are in screen points. A common hand target makes the pads
/// and the parcel stay together even when a frame is skipped.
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
}

fn rig(kind: usize, id: TextureId, pose: CatchPose, mut beat: Beat) -> (Mesh, Mesh) {
    beat.blink = pose.blink;
    beat.swish = (beat.swish * 0.16 + pose.swish).clamp(-0.28, 0.28);
    beat.nod = 0.;
    beat.turn = 0.;
    beat.ear = pose.ear;
    let stance = Stance {
        raised_paws: !pose.planted,
        at: pose.at,
        pose: Pose {
            look: pose.look,
            ..Default::default()
        },
        sink: pose.sink,
        lean: pose.tilt,
    };
    let mut back = geometry(kind, id, stance, beat);
    if pose.planted {
        return (back, Mesh::with_texture(id));
    }
    let scale = crate::pet::scale::PORTRAIT;
    let sheet = vec2(WIDTH as f32, HEIGHT as f32);
    let patch = |[x, y]: [usize; 2], size: Vec2| {
        Rect::from_min_size((vec2(x as f32, y as f32) / sheet).to_pos2(), size / sheet)
    };
    let mut front = Mesh::with_texture(id);
    for (i, pad) in pose.paws.into_iter().enumerate() {
        let side = i as f32 * 2. - 1.;
        let shoulder = pose.at + vec2(side * 18., 35.);
        let delta = shoulder - pad;
        let turn = (-delta.x).atan2(delta.y.max(7.)).clamp(-1.18, 1.18);
        let x = ARM[0] + i * (PAD_SIDE + 2);
        let width = PAD_SIDE as f32 * scale;
        let length = delta.length().clamp(12., 34.);
        let start = back.vertices.len();
        back.add_rect_with_uv(
            Rect::from_min_size(pad - vec2(width * 0.5, 0.), vec2(width, length + 4.)),
            patch(
                [x, ARM[1] + 40],
                vec2(PAD_SIDE as f32, ARM_HEIGHT as f32 - 40.),
            ),
            WHITE,
        );
        for v in &mut back.vertices[start..] {
            v.pos = pad + Rot2::from_angle(turn) * (v.pos - pad);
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
                    welcome: 1.,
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
