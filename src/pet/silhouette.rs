//! Build a bit per texel while the original pixels are already in memory.
//! The same quads go to the GPU and to the desktop input region, including
//! flipped frames, crossfades and individually rotated paws.
use egui::{epaint::Vertex, *};
use std::sync::Arc;

#[derive(Clone)]
pub(super) struct Sprite {
    pub texture: TextureHandle,
    opaque: Arc<[u64]>,
}

impl Sprite {
    pub fn new(ctx: &Context, name: &str, image: ColorImage) -> Self {
        // Ignore barely visible antialiasing around fur.
        let mut bits = vec![0_u64; image.pixels.len().div_ceil(64)];
        for (i, p) in image.pixels.iter().enumerate() {
            if p.a() >= 32 {
                bits[i / 64] |= 1 << (i % 64);
            }
        }
        Self {
            texture: ctx.load_texture(name, image, TextureOptions::LINEAR),
            opaque: bits.into(),
        }
    }

    fn sample(&self, pixel: Vec2, width: usize) -> bool {
        let i = pixel.y as usize * width + pixel.x as usize;
        self.opaque
            .get(i / 64)
            .is_some_and(|word| word & (1 << (i % 64)) != 0)
    }
}

#[derive(PartialEq)]
struct Quad {
    texture: TextureId,
    vertices: [Vertex; 4],
    density: f32,
}

impl Quad {
    fn scan(&self, sprite: &Sprite, runs: &mut Vec<Rect>) {
        runs.clear();
        let scale = self.density;
        let [a, b, c, d] = self.vertices;
        let bounds = Rect::from_points(&[a.pos, b.pos, c.pos, d.pos]);
        let (x, y) = (b.pos - a.pos, c.pos - a.pos);
        if x.length_sq() < 0.01 || y.length_sq() < 0.01 {
            return;
        }
        // Inverse of the two perpendicular axes of Mesh::add_rect_with_uv.
        let (x, y) = (x / x.length_sq(), y / y.length_sq());
        let size = sprite.texture.size_vec2();
        let uv = a.uv.to_vec2() * size;
        let extent = (d.uv - a.uv) * size;
        let left = (bounds.left() * scale).floor() as i32;
        let right = (bounds.right() * scale).ceil() as i32;
        for row in (bounds.top() * scale).floor() as i32..(bounds.bottom() * scale).ceil() as i32 {
            let mut start = None;
            for col in left..=right {
                let delta = pos2(col as f32 + 0.5, row as f32 + 0.5) / scale - a.pos;
                let t = vec2(x.dot(delta), y.dot(delta));
                let solid = col < right
                    && (0.0..1.).contains(&t.x)
                    && (0.0..1.).contains(&t.y)
                    && sprite.sample(uv + t * extent, size.x as usize);
                if solid {
                    start.get_or_insert(col);
                } else if let Some(first) = start.take() {
                    // Coalesce consecutive identical spans without filling holes.
                    let (l, r) = (first as f32 / scale, col as f32 / scale);
                    let (top, bottom) = (row as f32 / scale, (row + 1) as f32 / scale);
                    if let Some(last) = runs.last_mut()
                        && last.left() == l
                        && last.right() == r
                        && last.bottom() == top
                    {
                        last.max.y = bottom;
                    } else {
                        runs.push(Rect::from_min_max(pos2(l, top), pos2(r, bottom)));
                    }
                }
            }
        }
    }
}

#[derive(Default)]
pub struct Body {
    // Reuse both the geometry and the allocations of a settled pose.
    layers: Vec<(Quad, Vec<Rect>)>,
    used: usize,
}

impl Body {
    pub fn begin(&mut self) {
        self.used = 0;
    }

    pub fn regions(&self) -> impl Iterator<Item = Rect> + '_ {
        self.layers[..self.used]
            .iter()
            .flat_map(|(_, runs)| runs.iter().copied())
    }

    pub fn contains(&self, p: Pos2) -> bool {
        self.regions()
            .any(|r| r.min.x <= p.x && p.x < r.max.x && r.min.y <= p.y && p.y < r.max.y)
    }

    pub(super) fn record(&mut self, p: &Painter, sprite: &Sprite, mesh: &Mesh) {
        if p.opacity() < 0.08 {
            return;
        }
        for &vertices in mesh.vertices.as_chunks::<4>().0 {
            let quad = Quad {
                texture: mesh.texture_id,
                vertices,
                density: p.ctx().pixels_per_point(),
            };
            if let Some((old, spans)) = self.layers.get_mut(self.used) {
                if *old != quad {
                    quad.scan(sprite, spans);
                    *old = quad;
                }
            } else {
                let mut spans = Vec::new();
                quad.scan(sprite, &mut spans);
                self.layers.push((quad, spans));
            }
            self.used += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::emath::Rot2;

    fn sprite(ctx: &Context) -> Sprite {
        // One completely transparent hole, a nearly transparent fringe and
        // asymmetric corners. Sampling the convex hull would fill the hole.
        let mut image = ColorImage::filled([5, 4], Color32::WHITE);
        image[(0, 0)] = Color32::TRANSPARENT;
        image[(3, 2)] = Color32::TRANSPARENT;
        image[(4, 3)] = Color32::from_white_alpha(3);
        Sprite::new(ctx, "test", image)
    }

    #[test]
    fn hit_regions_follow_mirrored_rotations_and_preserve_holes_at_multiple_densities() {
        let ctx = Context::default();
        let sprite = sprite(&ctx);
        let r = Rect::from_min_size(pos2(100., 150.), vec2(50., 40.));
        for flip in [false, true] {
            for angle in [0., -0.38, 0.69] {
                let mut mesh = Mesh::with_texture(sprite.texture.id());
                let mut uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
                if flip {
                    std::mem::swap(&mut uv.min.x, &mut uv.max.x);
                }
                mesh.add_rect_with_uv(r, uv, Color32::WHITE);
                let turn = Rot2::from_angle(angle);
                mesh.rotate(turn, r.center());
                for density in [1., 1.25, 1.5, 2.] {
                    let quad = Quad {
                        texture: mesh.texture_id,
                        vertices: mesh.vertices.as_slice().try_into().unwrap(),
                        density,
                    };
                    let mut spans = vec![];
                    quad.scan(&sprite, &mut spans);
                    for y in 0..4 {
                        for x in 0..5 {
                            let local = vec2(
                                if flip { 2. - x as f32 } else { x as f32 - 2. },
                                y as f32 - 1.5,
                            );
                            let p = r.center() + turn * (local * 10.);
                            let solid = !matches!((x, y), (0, 0) | (3, 2) | (4, 3));
                            assert_eq!(spans.iter().any(|s| s.contains(p)), solid);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn old_pose_and_invisible_layers_leave_no_hit_regions() {
        let ctx = Context::default();
        let sprite = sprite(&ctx);
        let mut body = Body::default();
        let mut p = ctx.debug_painter();
        let mut mesh = Mesh::with_texture(sprite.texture.id());
        mesh.add_rect_with_uv(
            Rect::from_min_size(pos2(5., 5.), vec2(50., 40.)),
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            Color32::WHITE,
        );
        body.record(&p, &sprite, &mesh);
        assert!(body.contains(pos2(34., 30.)));
        assert!(!body.contains(pos2(35., 30.)));
        assert!(body.contains(pos2(45., 30.)));
        mesh.translate(vec2(100., 0.));
        body.record(&p, &sprite, &mesh);
        assert!(body.contains(pos2(134., 30.)));
        body.begin();
        body.record(&p, &sprite, &mesh);
        assert!(!body.contains(pos2(34., 30.)));
        assert!(body.contains(pos2(134., 30.)));
        body.begin();
        p.set_opacity(0.);
        body.record(&p, &sprite, &mesh);
        assert_eq!(body.regions().count(), 0);
    }
}
