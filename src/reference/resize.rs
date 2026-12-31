//! Direct manipulation in desktop points. The fixed transparent viewport may
//! have to slide under the photo; its local origin is NOT a stable pivot.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Grip(Vec2);

impl Grip {
    pub(super) fn hit(photo: Rect, at: Pos2) -> Option<Self> {
        if !photo.contains(at) {
            return None;
        }
        let corner = photo.size().min_elem().min(36.) * 0.48;
        let edge = (photo.size().min_elem() * 0.15).min(6.);
        let side = |a: f32, b: f32, band: f32| {
            if a <= band {
                -1.
            } else if b <= band {
                1.
            } else {
                0.
            }
        };
        let lo = at - photo.min;
        let hi = photo.max - at;
        let direction = |band| vec2(side(lo.x, hi.x, band), side(lo.y, hi.y, band));
        let mut dir = direction(corner);
        if dir.x == 0. || dir.y == 0. {
            dir = direction(edge);
        }
        (dir != Vec2::ZERO).then_some(Self(dir))
    }

    pub(super) fn cursor(self) -> CursorIcon {
        match self.0 {
            d if d.x == 0. => CursorIcon::ResizeVertical,
            d if d.y == 0. => CursorIcon::ResizeHorizontal,
            d if d.x == d.y => CursorIcon::ResizeNwSe,
            _ => CursorIcon::ResizeNeSw,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Resize {
    pub(super) grip: Grip,
    start: Pos2,
    fixed: Pos2,
    zoom: f32,
}

impl Resize {
    pub(super) fn new(grip: Grip, start: Pos2, photo: Rect, zoom: f32) -> Self {
        Self {
            grip,
            start,
            fixed: photo.center() - photo.size() * grip.0 * 0.5,
            zoom,
        }
    }

    pub(super) fn at(self, pointer: Pos2, initial: Vec2, limits: [f32; 2]) -> (f32, Rect) {
        // Project displacement from the *press*, not the inset handle's
        // center, onto the aspect-preserving diagonal (or the edge normal).
        let axis = initial * self.grip.0;
        let delta = (pointer - self.start).dot(axis) / axis.length_sq().max(f32::EPSILON);
        let zoom = (self.zoom + delta).clamp(limits[0], limits[1]);
        let size = initial * zoom;
        let center = self.fixed + size * self.grip.0 * 0.5;
        (zoom, Rect::from_center_size(center, size))
    }
}
