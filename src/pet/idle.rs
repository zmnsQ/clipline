//! Seated cut-out rig. Positions are atlas pixels, x relative to the planted
//! front paws. Partition the coat once in the pose loader, never per frame.
use super::{Body, FRAMES, Pose, Sprite, WHITE};
use crate::motion::smooth;
use egui::{emath::Rot2, *};
use std::{f32::consts::TAU, time::Duration};

mod receive;
pub(crate) use receive::CatchPose;
mod rhythm;
use rhythm::Beat;
pub(super) use rhythm::Rhythm;

#[derive(Clone, Copy)]
struct Anatomy {
    neck: Pos2,
    ears: [Pos2; 2],
    root: Pos2,
    eyes: [Pos2; 2],
    // Lash centres in the corresponding closed-eye portrait.
    lids: [Pos2; 2],
}
const BONES: [Anatomy; 4] = [
    Anatomy {
        neck: pos2(6., 215.),
        ears: [pos2(-89., 83.), pos2(69., 72.)],
        root: pos2(-109., 303.),
        eyes: [pos2(-39., 151.), pos2(47., 143.)],
        lids: [pos2(171., 872.), pos2(263., 841.)],
    },
    Anatomy {
        neck: pos2(4., 211.),
        ears: [pos2(-88., 78.), pos2(82., 70.)],
        root: pos2(-99., 303.),
        eyes: [pos2(-41., 149.), pos2(48., 141.)],
        lids: [pos2(503., 872.), pos2(598., 843.)],
    },
    Anatomy {
        neck: pos2(8., 215.),
        ears: [pos2(-82., 81.), pos2(79., 66.)],
        root: pos2(-99., 304.),
        eyes: [pos2(-34., 143.), pos2(52., 134.)],
        lids: [pos2(829., 871.), pos2(927., 842.)],
    },
    Anatomy {
        neck: pos2(0., 200.),
        ears: [pos2(-93., 92.), pos2(90., 84.)],
        root: pos2(-105., 300.),
        eyes: [pos2(-54., 130.), pos2(42., 117.)],
        lids: [pos2(1182., 852.), pos2(1278., 822.)],
    },
];

// [local x, y, width, height, packed x, y]. Give each piece a clear gutter
// so linear sampling never picks up an adjacent piece.
const WIDTH: usize = 766;
const HEIGHT: usize = 640;
const PARTS: [[i32; 6]; 6] = [
    [-189, 174, 166, 182, 382, 268], // tail, behind the haunches
    [-189, 174, 378, 182, 1, 268],   // torso and planted paws
    [-102, 174, 204, 134, 554, 268], // breast and collar
    [-189, 0, 378, 262, 1, 1],       // head
    [-189, 0, 189, 262, 382, 1],     // ears
    [0, 0, 189, 262, 574, 1],
];
const LID: i32 = 68;
const LID_Y: i32 = 454;
const IRIS_X: i32 = 585;

fn coverage(kind: usize, point: Pos2) -> [f32; 6] {
    let bone = BONES[kind];
    let x = point.x;
    let y = point.y;
    let side = usize::from(x >= 0.);
    // Signed distance to the cartilage joint. Long ears hang in front of
    // the cheek. Upright ears grow out of the crown, in the opposite direction.
    let ear = if kind == 3 {
        let inside = if side == 0 { 85. } else { 78. };
        let tip = if side == 0 { 250. } else { 228. };
        let edge = (inside + (145. - y) * 0.13).max(inside - 10.);
        let rim = tip - (105. - x.abs()).max(0.) * 0.48;
        (x.abs() - edge).min(y - 73.).min(rim - y)
    } else {
        14. + x.abs() * 0.84 - y - if side == 1 { 8. } else { 0. }
    };
    // Follow the transparent channel between the curled tip and cheek.
    // Widen the overlap only once the tail reaches the solid haunch.
    let join = match kind {
        0 => (-104. + (y - 195.) * 1.13).min(-87.) - (y - 226.).clamp(0., 37.) * 0.67,
        1 => -83. - (y - 240.).clamp(0., 63.) * 0.35,
        2 => -70. - (y - 226.).clamp(0., 77.) * 0.44,
        _ => -103. - (y - 273.).clamp(0., 32.) * 0.31,
    };
    let tip = [187., 224., 220., 263.][kind];
    let tail = (join - x).min(y - tip).min(341. - y);
    let overlap = 2. + 13. * smooth((y - [263., 245., 231., 272.][kind]) / 13.);
    let under_ear = if kind == 3 {
        smooth((96. - x.abs()) / 13.)
    } else {
        smooth((13. - ear) / 9.)
    };
    let under_tail = smooth((overlap - tail) / overlap);
    let jaw = bone.neck.y + 4. - (x - bone.neck.x).powi(2) * 0.00164;
    let head = smooth((jaw + 4. - y) / 8.) * under_ear * under_tail;
    let shoulder = (73. + (y - bone.neck.y) * 0.81 - x.abs()).max(y - bone.neck.y - 22.);
    let chest = smooth((y - bone.neck.y + 17.) / 8.) * smooth((shoulder + 8.) / 12.);
    let scarf = if kind == 2 && x > 65. {
        smooth((y - 194.) / 7.)
    } else {
        0.
    };
    let sleeve = if kind == 3 {
        let edge = if side == 0 { 251. } else { 228. };
        under_ear.max(smooth((y - edge) / 7.))
    } else {
        1.
    };
    let torso = chest.max(scarf) * sleeve * under_tail;
    let breast = smooth((1. - ((point - bone.neck) / vec2(95., 87.)).length()) * 5.) * torso;
    let mut weights = [
        smooth((tail + overlap) / overlap),
        torso,
        breast,
        head,
        0.,
        0.,
    ];
    weights[4 + side] = smooth((ear + 7.) / 12.);
    weights
}

fn layers(kind: usize, source: &image::RgbaImage) -> ColorImage {
    let mut sheet = ColorImage::filled([WIDTH, HEIGHT], Color32::TRANSPARENT);
    let [x0, y0, x1, y1, pivot] = FRAMES[0][kind].map(i32::from);
    let pixel = |x: i32, y: i32| {
        let [r, g, b, a] = source.get_pixel(x as u32, y as u32).0;
        Color32::from_rgba_unmultiplied(r, g, b, a)
    };
    for y in y0..y1 {
        for col in x0..x1 {
            let color = pixel(col, y);
            if color.a() == 0 {
                continue;
            }
            let x = col - pivot;
            let weights = coverage(kind, pos2(x as f32, y as f32));
            for ([left, top, w, h, u, v], opacity) in PARTS.into_iter().zip(weights) {
                let i = x - left;
                let j = y - top;
                if opacity > 0. && (0..w).contains(&i) && (0..h).contains(&j) {
                    sheet[((u + i) as usize, (v + j) as usize)] = color.gamma_multiply(opacity);
                }
            }
        }
    }
    for (index, lash) in BONES[kind].lids.into_iter().enumerate() {
        // The closed portrait inclines its head further than the open one.
        let tilt = Rot2::from_angle(-0.19);
        for y in 0..LID {
            for x in 0..LID {
                let delta = vec2((x - LID / 2) as f32, (y - LID / 2) as f32);
                let at = lash + tilt * delta;
                let rim = smooth((1. - (delta / vec2(33., 31.)).length()) * 5.);
                let color = pixel(at.x.round() as i32, at.y.round() as i32);
                sheet[(
                    index * (LID as usize + 2) + 1 + x as usize,
                    (LID_Y + y) as usize,
                )] = color.gamma_multiply(rim);
                let eye = BONES[kind].eyes[index] + delta;
                sheet[(
                    (IRIS_X + index as i32 * (LID + 2) + x) as usize,
                    (LID_Y + y) as usize,
                )] = pixel(pivot + eye.x as i32, eye.y as i32).gamma_multiply(rim);
            }
        }
    }
    receive::prepare(&mut sheet, source, kind);
    sheet
}

pub(super) fn load(ctx: &Context, kind: usize) -> Sprite {
    let source = image::load_from_memory(include_bytes!("../../assets/companions.png"))
        .expect("seated pets")
        .into_rgba8();
    Sprite::new(ctx, "pet-resting-parts", layers(kind, &source))
}

#[derive(Clone, Copy)]
pub(super) struct Stance {
    pub at: Pos2,
    pub pose: Pose,
    pub raised_paws: bool,
    pub sink: f32,
    pub lean: f32,
}

// The same neck transform is sampled by the renderer and the paper. A
// held sheet must stay in the mouth even during a sharp turn or a landing.
struct Head {
    shift: Vec2,
    turn: Rot2,
    neck: Pos2,
}
impl Head {
    fn map(&self, local: Pos2) -> Pos2 {
        self.neck + self.shift + self.turn * (local - self.neck)
    }
}

impl Stance {
    fn head(self, kind: usize, beat: Beat) -> Head {
        let pose = self.pose;
        let forward = pose.look.x * 5. + beat.turn * 3.8 + self.lean * 66.;
        let rise = beat.breath * 3.5 - pose.look.y * 4. - self.sink * 13.;
        let turn = beat.turn * 0.068 + pose.look.x * 0.071 + self.lean + pose.wag * 0.027;
        let limit = match kind {
            2 | 3 if self.raised_paws => 0.32,
            3 => 0.105,
            _ => 0.145,
        };
        Head {
            shift: vec2(forward, -rise + beat.nod * 4.7),
            turn: Rot2::from_angle(turn.clamp(-limit, limit)),
            neck: BONES[kind].neck,
        }
    }

    fn project(self, point: Pos2) -> Pos2 {
        self.at + vec2(0., 63.) + (point - pos2(0., 353.)) * super::scale::PORTRAIT
    }
}

fn geometry(kind: usize, id: TextureId, stance: Stance, beat: Beat) -> Mesh {
    let body = BONES[kind];
    let head = stance.head(kind, beat);
    let shoulders = vec2(head.shift.x * 0.46, (head.shift.y - beat.nod * 4.7) * 0.6);
    let atlas = vec2(WIDTH as f32, HEIGHT as f32);
    let mut mesh = Mesh::with_texture(id);
    mesh.vertices.reserve(40);
    mesh.indices.reserve(60);
    let mut part = |local: Pos2, uv: Pos2, size: Vec2, sample: Vec2, index: usize| {
        let start = mesh.vertices.len();
        mesh.add_rect_with_uv(
            Rect::from_min_size(local, size),
            Rect::from_min_size((uv.to_vec2() / atlas).to_pos2(), sample / atlas),
            WHITE,
        );
        for vertex in &mut mesh.vertices[start..] {
            let v = vertex.pos;
            let point = match index {
                0 => body.root + Rot2::from_angle(beat.swish) * (v - body.root),
                1 => v,
                2 => v + shoulders,
                4 | 5 => {
                    let joint = body.ears[index - 4];
                    let lag = if kind == 3 {
                        -beat.turn * 0.036 - stance.lean * 0.6
                    } else {
                        0.
                    };
                    head.map(joint + Rot2::from_angle(beat.ear[index - 4] + lag) * (v - joint))
                }
                _ => head.map(v),
            };
            vertex.pos = stance.project(point);
        }
    };
    for (index, part_bounds) in PARTS.into_iter().enumerate() {
        let [x, y, w, h, u, v] = if stance.raised_paws && index == 1 {
            receive::TORSO
        } else {
            part_bounds
        };
        part(
            pos2(x as f32, y as f32),
            pos2(u as f32, v as f32),
            vec2(w as f32, h as f32),
            vec2(w as f32, h as f32),
            index,
        );
    }
    // Cover the full eye with the matching closed portrait, then compress
    // the rounded eye patch vertically. A rectangular slit would leave
    // square black corners at the midpoint of a blink.
    if beat.blink > 0. {
        let side = LID as f32;
        let half = side * 0.5;
        let open = 1. - smooth(beat.blink / 0.89);
        for (i, eye) in body.eyes.into_iter().enumerate() {
            let x = (i * (LID as usize + 2)) as f32;
            let uv = pos2(x + 1., LID_Y as f32);
            part(
                eye - Vec2::splat(half),
                uv,
                Vec2::splat(side),
                Vec2::splat(side),
                3,
            );
            // Below this aperture the highlight and lashes collapse
            // into parallel dark lines. Leave the closed lash visible.
            if open > 0.27 {
                let height = side * open;
                part(
                    eye - vec2(half, height * 0.5),
                    pos2(IRIS_X as f32 + x, LID_Y as f32),
                    vec2(side, height),
                    Vec2::splat(side),
                    3,
                );
            }
        }
    }
    mesh
}

impl Rhythm {
    pub(super) fn draw(
        &mut self,
        p: &Painter,
        sprite: &Sprite,
        kind: usize,
        stance: Stance,
        hit: &mut Body,
    ) {
        let now = p.ctx().input(|input| input.time);
        let beat = self.sample(now, kind);
        let mesh = geometry(kind, sprite.texture.id(), stance, beat);
        hit.record(p, sprite, &mesh);
        p.add(mesh);
        p.ctx()
            .request_repaint_after(Duration::from_secs_f32(beat.delay));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ears_and_tail_move_but_the_soles_stay_planted() {
        for kind in 0..BONES.len() {
            let at = pos2(127., 93.);
            let draw = |beat| {
                geometry(
                    kind,
                    TextureId::Managed(0),
                    Stance {
                        at,
                        pose: Pose::default(),
                        raised_paws: false,
                        sink: 0.,
                        lean: 0.,
                    },
                    beat,
                )
            };
            let rest = draw(Beat::default());
            let perk = draw(Beat {
                ear: [0.11, 0.],
                swish: -0.15,
                ..Default::default()
            });
            let stretch = draw(Beat {
                turn: 0.75,
                breath: 1.,
                blink: 1.,
                ..Default::default()
            });
            assert_ne!(rest.vertices[0], perk.vertices[0]);
            assert_ne!(rest.vertices[16], perk.vertices[16]);
            assert_eq!(rest.vertices[20], perk.vertices[20]);
            assert_ne!(rest.vertices[8], stretch.vertices[8]);
            assert_ne!(rest.vertices[12], stretch.vertices[12]);
            assert_eq!(rest.vertices[4..8], stretch.vertices[4..8]);
            assert_eq!(stretch.vertices.len(), 32);
        }
    }

    #[test]
    fn a_blink_preserves_the_click_through_space_and_face() {
        let ctx = Context::default();
        let source = image::load_from_memory(include_bytes!("../../assets/companions.png"))
            .unwrap()
            .into_rgba8();
        for kind in 0..BONES.len() {
            let sprite = Sprite::new(&ctx, "test-rig", layers(kind, &source));
            let mut hit = Body::default();
            let at = pos2(80., 80.);
            for blink in [0., 0.35, 1.] {
                let mesh = geometry(
                    kind,
                    sprite.texture.id(),
                    Stance {
                        at,
                        pose: Pose::default(),
                        raised_paws: false,
                        sink: 0.,
                        lean: 0.,
                    },
                    Beat {
                        blink,
                        turn: 0.9,
                        breath: 1.,
                        ..Default::default()
                    },
                );
                hit.begin();
                hit.record(&ctx.debug_painter(), &sprite, &mesh);
                assert!(hit.contains(at - vec2(0., 23.)));
                assert!(hit.contains(at + vec2(0., 32.)));
                assert!(!hit.contains(at - vec2(65., 65.)));
                assert!(!hit.contains(at + vec2(65., 60.)));
            }
        }
    }
}
