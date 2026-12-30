//! Articulated carry pose. Four independent rigid links rotate around their
//! shoulders and hips. The body and the paw layers share one GPU texture.
//! Build the coverage masks once in the existing per-companion worker.
use super::*;
use crate::motion::smooth;
use egui::emath::Rot2;

// Coordinates in the falling cel, relative to its center. Each row records
// (joint x, y, paw pad x, y, radius) from left foreleg to right hind leg.
type Bone = [i16; 5];
const JOINTS: [[Bone; 4]; 4] = [
    [
        [-49, 6, -99, -22, 28],
        [55, -10, 93, -43, 26],
        [-34, 72, -73, 66, 35],
        [54, 62, 98, 55, 34],
    ],
    [
        [-47, 4, -93, -26, 28],
        [54, -11, 90, -41, 26],
        [-31, 67, -67, 58, 35],
        [54, 58, 100, 44, 35],
    ],
    [
        [-44, 4, -99, -27, 28],
        [48, -11, 88, -46, 26],
        [-32, 66, -70, 52, 34],
        [54, 56, 98, 41, 35],
    ],
    [
        [-37, 8, -75, -20, 26],
        [53, -10, 87, -44, 26],
        [-31, 66, -66, 62, 34],
        [50, 56, 93, 40, 34],
    ],
];
const SIZE: Vec2 = vec2(296., 334.);
const CELL: usize = 144;
const WIDTH: usize = 296 + 2 * CELL;
const HEIGHT: usize = 334;

fn patch(i: usize) -> Pos2 {
    pos2((296 + CELL * (i % 2)) as f32, (CELL * (i / 2)) as f32)
}

struct Limb {
    joint: Vec2,
    end: Vec2,
    radius: f32,
}

impl Limb {
    fn new([x, y, a, b, r]: Bone) -> Self {
        Self {
            joint: vec2(x as f32, y as f32),
            end: vec2(a as f32, b as f32),
            radius: r as f32,
        }
    }
    fn top(&self) -> Vec2 {
        ((self.joint + self.end - Vec2::splat(CELL as f32)) * 0.5).round()
    }
}

fn layers(kind: usize, cel: &ColorImage) -> ColorImage {
    let mut out = ColorImage::filled([WIDTH, HEIGHT], Color32::TRANSPARENT);
    for y in 3..cel.height() {
        let i = y * cel.width();
        out.pixels[y * WIDTH..y * WIDTH + cel.width()]
            .copy_from_slice(&cel.pixels[i..i + cel.width()]);
    }
    for (index, limb) in JOINTS[kind].map(Limb::new).iter().enumerate() {
        let dst = patch(index);
        let origin = limb.top() + SIZE * 0.5;
        let direction = limb.end - limb.joint;
        let length = direction.length();
        let axis = direction / length;
        let r = limb.radius;
        for j in 1..CELL - 1 {
            for i in 1..CELL - 1 {
                let xy = origin + vec2(i as f32, j as f32);
                if xy.x < 0. || xy.y < 0. || xy.x >= SIZE.x || xy.y >= SIZE.y {
                    continue;
                }
                let src = (xy.x as usize, xy.y as usize);
                let color = cel[src];
                if color.a() == 0 {
                    continue;
                }
                let d = xy - SIZE * 0.5 - limb.joint;
                let along = d.dot(axis);
                let dist = (d - axis * along.clamp(0., length)).length();
                let xy = xy - SIZE * 0.5;
                let ellipse = |offset: Vec2, radius: Vec2| {
                    smooth((1. - ((xy - offset) / radius).length()) * 18. + 0.35)
                };
                let chest = ellipse(vec2(4., 31.), vec2(64., 69.));
                let head = ellipse(vec2(-10., -74.), vec2(83., 59.));
                let ears = if kind == 3 {
                    ellipse(vec2(-101., -64.), vec2(45., 33.))
                        .max(ellipse(vec2(94., -92.), vec2(46., 29.)))
                } else {
                    0.
                };
                let front = index < 2;
                let cover = match (front, kind) {
                    (true, 3) => 20.,
                    (true, _) => 22.,
                    _ => 30.,
                };
                let coverage =
                    smooth((cover + 2. - dist) / 5.) * smooth((along + 0.69 * r) / (0.72 * r));
                let cut = smooth((r + 7. - dist) / 3.)
                    * smooth((along + 0.5 * r) / (r * 0.8))
                    * (1. - chest.max(head).max(ears));
                // Overlapping rounded joints keep the coat closed as the
                // distal end swings away. No texture work on pointer moves.
                out[(dst.x as usize + i, dst.y as usize + j)] = color.gamma_multiply(coverage);
                out[src] = out[src].gamma_multiply(1. - cut);
            }
        }
    }
    out
}

pub(super) fn load(ctx: &Context, kind: usize, cel: &ColorImage) -> Sprite {
    Sprite::new(ctx, "pet-limbs", layers(kind, cel))
}

fn geometry(
    kind: usize,
    id: TextureId,
    at: Pos2,
    angle: f32,
    mirror: bool,
    paws: [f32; 4],
) -> Mesh {
    let mut mesh = Mesh::with_texture(id);
    mesh.vertices.reserve(20);
    mesh.indices.reserve(30);
    let rotate = Rot2::from_angle(angle);
    let scale = 119. / SIZE.x;
    let extent = vec2(WIDTH as f32, HEIGHT as f32);
    let mut part = |origin: Vec2, uv: Pos2, size: Vec2, pivot: Vec2, turn: f32| {
        let patch = Rect::from_min_size(uv, size);
        let coords = Rect::from_min_max(
            (patch.min.to_vec2() / extent).to_pos2(),
            (patch.max.to_vec2() / extent).to_pos2(),
        );
        let first = mesh.vertices.len();
        mesh.add_rect_with_uv(Rect::from_min_size(origin.to_pos2(), size), coords, WHITE);
        let local = Rot2::from_angle(turn);
        for v in &mut mesh.vertices[first..] {
            let mut offset = pivot + local * (v.pos.to_vec2() - pivot);
            if mirror {
                offset.x = -offset.x;
            }
            v.pos = at + rotate * (offset * scale);
        }
    };
    part(-SIZE * 0.5, Pos2::ZERO, SIZE, Vec2::ZERO, 0.);
    for (i, bone) in JOINTS[kind].map(Limb::new).iter().enumerate() {
        let k = if mirror { i ^ 1 } else { i };
        let outward = if i % 2 == 0 { -1. } else { 1. };
        // Shoulders reach, hind paws bicycle forward and back. Both retain
        // the rounded shape of the pads during the fastest kicks.
        let turn = if i < 2 {
            0.13 + 0.45 * paws[k]
        } else {
            0.24 + 0.54 * paws[k]
        };
        part(
            bone.top(),
            patch(i),
            Vec2::splat(CELL as f32),
            bone.joint,
            turn * outward,
        );
    }
    mesh
}

impl Player {
    pub fn carried(
        &mut self,
        p: &Painter,
        kind: u8,
        at: Pos2,
        angle: f32,
        mirror: bool,
        paws: [f32; 4],
    ) {
        let Some(images) = self.loaded.get() else {
            self.still(
                p,
                kind,
                at,
                140.,
                Pose {
                    welcome: 1.,
                    ..Default::default()
                },
            );
            return;
        };
        let mesh = geometry(
            kind.min(3) as usize,
            images[16].texture.id(),
            at,
            angle,
            mirror,
            paws,
        );
        self.body.record(p, &images[16], &mesh);
        p.add(mesh);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_kick_changes_only_its_own_link_in_both_directions() {
        for kind in 0..4 {
            for mirror in [false, true] {
                let rig = |paws| {
                    geometry(
                        kind,
                        TextureId::Managed(0),
                        pos2(211., 333.),
                        0.26,
                        mirror,
                        paws,
                    )
                };
                let still = rig([0.; 4]);
                for paw in 0..4 {
                    let mut kicks = [0.; 4];
                    kicks[paw] = 1.;
                    let moved = rig(kicks);
                    assert!(moved.is_valid());
                    let expected = 1 + if mirror { paw ^ 1 } else { paw };
                    for (i, (a, b)) in still.vertices.iter().zip(&moved.vertices).enumerate() {
                        assert_eq!(a.uv, b.uv);
                        assert_eq!(a.pos != b.pos, i / 4 == expected);
                    }
                }
            }
        }
    }
    #[test]
    fn every_paw_pad_is_present_only_on_its_own_layer() {
        let sheet = image::load_from_memory(include_bytes!("../../assets/grip.png"))
            .unwrap()
            .into_rgba8();
        for (kind, bones) in JOINTS.iter().enumerate() {
            let (x, y, w, h) = bounds(kind, Action::Fall as usize);
            let cel = image::imageops::crop_imm(&sheet, x, y, w, h).to_image();
            let image = layers(
                kind,
                &ColorImage::from_rgba_unmultiplied([w as usize, h as usize], cel.as_raw()),
            );
            for (i, limb) in bones.map(Limb::new).iter().enumerate() {
                let tip = limb.end + SIZE * 0.5;
                let moved = patch(i) + (limb.end - limb.top());
                assert!(image[(moved.x as usize, moved.y as usize)].a() > 240);
                assert!(image[(tip.x as usize, tip.y as usize)].a() < 12);
            }
        }
    }
}
