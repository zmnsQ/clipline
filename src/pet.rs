//! Shared interaction poses and lazy-loaded movement and sleep sequences.
//! Anchor each pose at its paws (tails and floppy ears are asymmetric).
use crate::art::{Rotation, WHITE};
use egui::*;
mod silhouette;
use silhouette::{Body, Sprite};

pub fn load_atlas(ctx: &Context) {
    let image = image::load_from_memory(include_bytes!("../assets/companions.png"))
        .expect("companion atlas")
        .into_rgba8();
    let source = ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    );
    let pets = Sprite::new(ctx, "companions", source);
    ctx.data_mut(|d| d.insert_temp(Id::new("companion-atlas"), pets));
}

fn quad(
    p: &Painter,
    sprite: &Sprite,
    bounds: Rect,
    uv: Rect,
    rotation: Rotation,
    body: Option<&mut Body>,
) {
    let mut mesh = Mesh::with_texture(sprite.texture.id());
    mesh.add_rect_with_uv(bounds, uv, WHITE);
    mesh.rotate(emath::Rot2::from_angle(rotation.angle), rotation.origin);
    if let Some(body) = body {
        body.record(p, sprite, &mesh);
    }
    p.add(mesh);
}

pub const NAMES: [&str; 4] = ["橘子", "牛奶", "豆柴", "可可"];
pub const TYPES: [&str; 4] = ["橘猫", "奶牛猫", "柴犬", "垂耳犬"];

#[derive(Default, Clone, Copy)]
pub struct Pose {
    pub welcome: f32,
    pub hug: f32,
    pub cheer: f32,
    pub wag: f32,
    pub blink: f32,
    pub look: Vec2,
}

// Each rectangle has a few pixels of padding around the fur. Keeping the
// frames together means switching expression never uploads another texture.
const FRAMES: [[[u16; 5]; 4]; 3] = [
    [
        [34, 0, 339, 353, 214],
        [390, 2, 676, 353, 546],
        [712, 0, 1008, 353, 873],
        [1047, 9, 1398, 353, 1226],
    ],
    [
        [35, 355, 344, 714, 212],
        [390, 355, 679, 714, 546],
        [713, 355, 1004, 714, 872],
        [1043, 358, 1415, 714, 1226],
    ],
    [
        [30, 716, 341, 1080, 214],
        [387, 716, 677, 1080, 545],
        [716, 716, 1018, 1080, 871],
        [1052, 728, 1415, 1080, 1226],
    ],
];

pub fn paint(p: &Painter, kind: u8, at: Pos2, size: f32, pose: Pose) {
    front(p, kind, at, size, pose, None);
}

fn front(p: &Painter, kind: u8, at: Pos2, size: f32, pose: Pose, body: Option<&mut Body>) {
    let Some(tex) = p
        .ctx()
        .data(|d| d.get_temp::<Sprite>(Id::new("companion-atlas")))
    else {
        return;
    };
    let index = kind.min(3) as usize;
    let row = if pose.blink > 0.28 || pose.cheer > 0.48 {
        2
    } else if pose.welcome > 0.46 || pose.hug > 0.12 {
        1
    } else {
        0
    };
    let [x, y, right, bottom, pivot] = FRAMES[row][index].map(f32::from);
    let frame = Rect::from_min_max(pos2(x, y), pos2(right, bottom));
    let uv = Rect::from_min_max(
        (frame.min.to_vec2() / tex.texture.size_vec2()).to_pos2(),
        (frame.max.to_vec2() / tex.texture.size_vec2()).to_pos2(),
    );
    let scale = size / 375.;
    let anchor = at
        + vec2(0., size * 0.45)
        + scale * (pose.look * 5. + vec2(0., -pose.cheer * 18. - pose.welcome * 4.));
    let bounds = Rect::from_min_size(
        anchor + vec2(x - pivot, y - bottom) * scale,
        frame.size() * scale,
    );
    let rot = Rotation {
        origin: anchor,
        angle: pose.wag * 0.039 + pose.look.x * 0.046,
    };
    quad(p, &tex, bounds, uv, rot, body);
}

/// A side view is symmetric across the walking direction; the gaze sheet
/// faces right and the walking/stretch sheets face left.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    #[default]
    Sit,
    Look(bool),
    Stretch(bool),
    Drowsy,
    Nap,
    Trot(bool, usize),
}

type Frames = [Sprite; 17];

#[derive(Clone, Copy, Debug)]
pub enum Action {
    Crouch = 2,
    Nap = 3,
    Leap = 8,
    Dive = 9,
    Rest = 10,
    Bat = 11,
    Hold = 12,
    Hang = 13,
    Fall = 14,
    Flop = 15,
}

// Native sprite boundaries, excluding the transparent gutters. The rows
// are not equally tall because the animals lie down to sleep.
fn bounds(kind: usize, n: usize) -> (u32, u32, u32, u32) {
    if n < 4 {
        let x = [
            [37, 325, 622, 925, 1249],
            [3, 315, 626, 930, 1249],
            [12, 311, 622, 922, 1249],
            [16, 320, 626, 932, 1249],
        ][n];
        let (y, h) = [(13, 315), (353, 298), (670, 253), (974, 236)][n];
        (x[kind], y, x[kind + 1] - x[kind], h)
    } else if n < 8 {
        let x = [42, 423, 802, 1176, 1518];
        let (y, h) = [(11, 242), (264, 243), (522, 234), (777, 240)][n - 4];
        (x[kind], y, x[kind + 1] - x[kind], h)
    } else if n < 12 {
        let x = [
            [36, 327, 629, 923, 1227],
            [3, 301, 608, 922, 1254],
            [23, 326, 624, 916, 1249],
            [10, 313, 609, 919, 1254],
        ][n - 8];
        let (y, h) = [(6, 334), (345, 314), (669, 249), (934, 296)][n - 8];
        (
            x[kind],
            y,
            (x[kind + 1] - x[kind] + if n == 9 || n == 11 { 18 } else { 0 }).min(1254 - x[kind]),
            h,
        )
    } else {
        let (centers, y, w, h) = [
            ([170, 481, 782, 1092], 8, 270, 336),
            ([166, 471, 782, 1091], 346, 270, 325),
            ([168, 472, 780, 1087], 671, 296, 334),
            ([162, 470, 779, 1088], 1008, 308, 246),
        ][n - 12];
        (centers[kind] - w / 2, y, w, h)
    }
}

fn load_frames(ctx: &Context, kind: usize) -> Frames {
    let mut textures = Vec::with_capacity(17);
    let mut carried = None;
    for (sheet, bytes) in [
        include_bytes!("../assets/rest.png").as_slice(),
        include_bytes!("../assets/trot.png").as_slice(),
        include_bytes!("../assets/leap.png").as_slice(),
        include_bytes!("../assets/grip.png").as_slice(),
    ]
    .into_iter()
    .enumerate()
    {
        let image = image::load_from_memory(bytes)
            .expect("embedded pet artwork")
            .into_rgba8();
        for row in 0..4 {
            let (x, y, w, h) = bounds(kind, sheet * 4 + row);
            let mut cell = image::imageops::crop_imm(&image, x, y, w, h).to_image();
            // The low paw extends below the tail of the preceding sprite.
            // The transparent gutter is stepped on these two rows.
            if sheet == 2 && (row == 1 || row == 3) {
                let cut = if row == 1 { 221 } else { 204 };
                for (i, j, pixel) in cell.enumerate_pixels_mut() {
                    if (kind > 0 && i < 18 && j < cut) || (kind < 3 && i >= w - 18 && j >= cut) {
                        *pixel = image::Rgba([0; 4]);
                    }
                }
            }
            let pixels =
                ColorImage::from_rgba_unmultiplied([w as usize, h as usize], cell.as_raw());
            if sheet * 4 + row == Action::Fall as usize {
                carried = Some(held::load(ctx, kind, &pixels));
            }
            textures.push(Sprite::new(ctx, "pet-action", pixels));
        }
    }
    textures.push(carried.expect("falling cel"));
    textures.try_into().ok().unwrap()
}

/// Only the current pet's extra cels are resident, only while in
/// desktop mode. Decode outside the render loop, including during switches.
#[derive(Default)]
pub struct Player {
    pub body: Body,
    kind: Option<u8>,
    loaded: std::sync::Arc<std::sync::OnceLock<Frames>>,
    frame: Frame,
    previous: Frame,
    since: f64,
}
impl Player {
    pub fn still(&mut self, p: &Painter, kind: u8, at: Pos2, size: f32, pose: Pose) {
        front(p, kind, at, size, pose, Some(&mut self.body));
    }
    pub fn action(
        &mut self,
        p: &Painter,
        kind: u8,
        action: Action,
        bounds: Rect,
        mirror: bool,
        angle: f32,
    ) {
        let Some(images) = self.loaded.get() else {
            self.still(p, kind, bounds.center(), bounds.height(), Pose::default());
            return;
        };
        let mut uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
        if mirror {
            std::mem::swap(&mut uv.min.x, &mut uv.max.x);
        }
        let rot = Rotation {
            origin: bounds.center(),
            angle,
        };
        quad(
            p,
            &images[action as usize],
            bounds,
            uv,
            rot,
            Some(&mut self.body),
        );
    }
    pub fn prepare(&mut self, ctx: &Context, kind: u8) {
        let kind = kind.min(3);
        if self.kind == Some(kind) {
            return;
        }
        *self = Self {
            kind: Some(kind),
            ..Default::default()
        };
        let loaded = std::sync::Arc::downgrade(&self.loaded);
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("clipline-poses".into())
            .spawn(move || {
                let textures = load_frames(&ctx, kind.into());
                if let Some(target) = loaded.upgrade() {
                    let _ = target.set(textures);
                    ctx.request_repaint();
                }
            });
    }
    pub fn draw(&mut self, p: &Painter, kind: u8, at: Pos2, pose: Pose, frame: Frame) {
        let Some(images) = self.loaded.get() else {
            self.still(p, kind, at, 140., pose);
            return;
        };
        let now = p.ctx().input(|i| i.time);
        if self.frame != frame {
            // Keep the first transition running across successive footfalls.
            if !matches!((self.frame, frame), (Frame::Trot(..), Frame::Trot(..))) {
                self.previous = self.frame;
                self.since = now;
            }
            self.frame = frame;
        }
        let mut paint_one = |p: &Painter, f| {
            let (idx, flip, height, bias) = match f {
                Frame::Sit => {
                    front(p, kind, at, 140., pose, Some(&mut self.body));
                    return;
                }
                Frame::Look(right) => (0, !right, 138., -0.042),
                Frame::Stretch(right) => (1, right, 117., 0.),
                Frame::Drowsy => (2, false, 110., -0.034),
                Frame::Nap => (3, false, 91., 0.),
                Frame::Trot(right, row) => (4 + row, right, 109., -0.06),
            };
            let tex = &images[idx];
            let size = tex.texture.size_vec2() * (height / tex.texture.size_vec2().y);
            let origin = at + vec2(0., 65.);
            let left = if flip { 0.5 - bias } else { 0.5 + bias };
            let bounds = Rect::from_min_size(origin - vec2(size.x * left, size.y), size);
            let mut uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
            if flip {
                std::mem::swap(&mut uv.min.x, &mut uv.max.x)
            }
            let angle = if idx == 0 {
                pose.look.x * (0.08 + pose.look.y * 0.06)
            } else {
                0.
            };
            quad(
                p,
                tex,
                bounds,
                uv,
                Rotation { origin, angle },
                Some(&mut self.body),
            );
        };
        // Wake with one sleepy blink before looking up. A file delivery can
        // interrupt this at once, without finishing a queued animation.
        let elapsed = (now - self.since) as f32;
        let (from, to, time) = if self.previous == Frame::Nap && matches!(frame, Frame::Look(_)) {
            if elapsed < 0.11 {
                (Frame::Nap, Frame::Drowsy, elapsed / 0.11)
            } else {
                (Frame::Drowsy, frame, (elapsed - 0.11) / 0.14)
            }
        } else if matches!(frame, Frame::Trot(..)) || matches!(self.previous, Frame::Trot(..)) {
            (self.previous, frame, elapsed / 0.072)
        } else {
            (self.previous, frame, elapsed / 0.135)
        };
        let t = crate::motion::smooth(time);
        if t < 1. && from != to {
            let mut old = p.clone();
            old.multiply_opacity(1. - t * t);
            paint_one(&old, from);
            let mut new = p.clone();
            new.multiply_opacity(t);
            paint_one(&new, to);
            p.ctx().request_repaint();
        } else {
            paint_one(p, frame)
        }
    }
}

mod held;
