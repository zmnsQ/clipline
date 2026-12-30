//! Sprite sheets were drawn at different resolutions. Ground poses share
//! the same face scale and sole line, regardless of cell padding. A stride
//! changes limb extension, never the magnification of the animal.
use super::{Frame, Pos2, Rect, Vec2, pos2, vec2};

pub(super) const PORTRAIT: f32 = 140. / 375.;
const FOOT: f32 = 62.;
const WALK_SCALE: [f32; 4] = [0.572, 0.578, 0.571, 0.566];
const WALK_PIVOT: [f32; 4] = [166., 163., 156., 154.];
const SOLES: [[u16; 4]; 8] = [
    [307, 307, 307, 306],
    [291, 291, 290, 290],
    [243, 242, 243, 240],
    [227, 227, 226, 223],
    [234, 234, 234, 234],
    [235, 235, 235, 235],
    [227, 227, 228, 229],
    [233, 233, 234, 233],
];

pub(super) struct Ground {
    pub index: usize,
    pub flip: bool,
    magnification: f32,
    pivot: f32,
    sole: f32,
}

impl Ground {
    pub(super) fn pose(kind: u8, frame: Frame) -> Self {
        let k = kind.min(3) as usize;
        // Widths at the cheek/ears, with the paws measured in cell-local
        // coordinates. A resting back or a high tail would skew a bbox fit.
        let (index, flip, magnification, pivot) = match frame {
            Frame::Look(right) => (
                0,
                !right,
                [0.455, 0.454, 0.451, 0.467][k],
                [154., 167., 174., 178.][k],
            ),
            Frame::Stretch(right) => (
                1,
                right,
                [0.476, 0.478, 0.487, 0.465][k],
                [137., 139., 138., 145.][k],
            ),
            Frame::Drowsy => (
                2,
                false,
                [0.438, 0.439, 0.436, 0.438][k],
                [169., 174., 167., 169.][k],
            ),
            Frame::Nap => (
                3,
                false,
                [0.433, 0.436, 0.435, 0.434][k],
                [155., 150., 155., 152.][k],
            ),
            Frame::Trot(right, row) => (4 + row.min(3), right, WALK_SCALE[k], WALK_PIVOT[k]),
            Frame::Sit => unreachable!("sitting uses the portrait rig"),
        };
        Self {
            index,
            flip,
            magnification,
            pivot,
            sole: SOLES[index][k] as f32,
        }
    }

    pub(super) fn bounds(&self, at: Pos2, source: Vec2) -> (Rect, Pos2) {
        let size = source * self.magnification;
        let pivot = if self.flip {
            source.x - self.pivot
        } else {
            self.pivot
        };
        let foot = pos2(at.x, at.y + FOOT);
        let offset = vec2(pivot, self.sole) * self.magnification;
        (Rect::from_min_size(foot - offset, size), foot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pet::FRAMES;

    fn silhouette(img: &image::RgbaImage, x: u32, y: u32, w: u32, h: u32) -> (u32, u32, u32) {
        let opaque = |i, j| img.get_pixel(i + x, j + y)[3] > 85;
        let occupied = |j: &u32| (0..w).any(|i| opaque(i, *j));
        let top = (0..h).find(occupied).unwrap();
        let bottom = (0..h).rfind(occupied).unwrap();
        // Scan above the jawline so forward-reaching shoulders and
        // the long lower tips of floppy ears aren't counted as face width.
        let row = top + (bottom - top) * 34 / 100;
        let mut span = 0;
        let mut max_span = 0;
        for col in 0..w {
            span = if opaque(col, row) { span + 1 } else { 0 };
            max_span = max_span.max(span);
        }
        (max_span, top, bottom)
    }

    #[test]
    fn every_stride_keeps_the_portrait_scale_and_the_same_ground() {
        let sit = image::load_from_memory(include_bytes!("../../assets/companions.png"))
            .unwrap()
            .into_rgba8();
        let trot = image::load_from_memory(include_bytes!("../../assets/trot.png"))
            .unwrap()
            .into_rgba8();
        for (kind, frame) in FRAMES[0].iter().enumerate() {
            let [x, y, x2, y2, _] = frame.map(u32::from);
            let (face, top, foot) = silhouette(&sit, x, y, x2 - x, y2 - y);
            let height = (foot - top) as f32 * PORTRAIT;
            for row in 0..4 {
                let (x, y, w, h) = crate::pet::bounds(kind, 4 + row);
                let (span, start, end) = silhouette(&trot, x, y, w, h);
                for right in [true, false] {
                    let pose = Ground::pose(kind as u8, Frame::Trot(right, row));
                    let (rect, anchor) = pose.bounds(Pos2::ZERO, vec2(w as f32, h as f32));
                    let scale = rect.height() / h as f32;
                    let ratio = span as f32 * scale / (face as f32 * PORTRAIT);
                    assert!((0.94..=1.06).contains(&ratio), "{kind}:{row}: {ratio}");
                    assert!(((end - start) as f32 * scale - height).abs() < 6.);
                    assert!((rect.top() + end as f32 * scale - anchor.y).abs() < 0.05);
                }
            }
        }
    }
}
