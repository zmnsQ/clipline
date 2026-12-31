//! One snapshot of the desktop. Never mix the scale of the window that
//! chose a display with the scale of the window about to open there.
use egui::{Context, Pos2, Rect};

#[cfg(target_os = "linux")]
use super::native::enumerate;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos::enumerate;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::enumerate;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Display {
    /// Persist this key, never the display's array index or bounds.
    pub id: String,
    pub name: String,
    pub full: Rect,
    pub work: Rect,
    /// Native pixels per point, independent of egui zoom.
    pub scale: f32,
    pub primary: bool,
    /// CGDirectDisplayID / X11 root, valid only for this live snapshot.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub native_id: u32,
}

impl Display {
    fn scaled(mut self, factor: f32) -> Self {
        for r in [&mut self.full, &mut self.work] {
            *r = Rect::from_min_max(r.min * factor, r.max * factor);
        }
        self
    }

    /// Convert a cached native snapshot to the calling viewport's egui
    /// coordinates, matching desktop::work_area and desktop::drag_pointer.
    pub(crate) fn in_context(&self, ctx: &Context) -> Self {
        self.clone().scaled(super::scale(ctx).recip())
    }

    /// Convert a display returned by displays(ctx) to egui coordinates for
    /// a surface on that display. Cocoa already uses scale-independent points.
    pub(crate) fn for_surface(&self, ctx: &Context) -> Self {
        let target = if cfg!(target_os = "macos") {
            ctx.zoom_factor()
        } else {
            self.scale * ctx.zoom_factor()
        };
        self.clone().scaled(super::scale(ctx) / target)
    }
}

/// Quartz points on macOS, virtual-desktop pixels elsewhere. All origins
/// are relative to the primary screen's top left on macOS and Windows.
/// Return no fake capture targets when the platform is unavailable.
pub(crate) fn native_displays() -> Vec<Display> {
    normalize(enumerate())
}

fn normalize(mut screens: Vec<Display>) -> Vec<Display> {
    screens.retain(|s| s.full.is_finite() && s.full.is_positive());
    // Prefer the primary member of a mirrored pair. Stable tie-breaking
    // also keeps duplicate monitor models in the same order across calls.
    screens.sort_by(|a, b| b.primary.cmp(&a.primary).then(a.id.cmp(&b.id)));
    let mut distinct = Vec::with_capacity(screens.len());
    for mut s in screens {
        if distinct.iter().any(|d: &Display| d.full == s.full) {
            continue;
        }
        s.work = s.work.intersect(s.full);
        if !s.work.is_finite() || !s.work.is_positive() {
            s.work = s.full;
        }
        if !s.scale.is_finite() || s.scale <= 0. {
            s.scale = 1.;
        }
        if s.name.trim().is_empty() {
            s.name = format!("显示器 {}", distinct.len() + 1);
        }
        // Some monitors report identical/missing hardware serials.
        if distinct.iter().any(|d| d.id == s.id) {
            s.id = format!("{}#{}", s.id, distinct.len() + 1);
        }
        distinct.push(s);
    }
    // RandR can have no designated primary. Use the origin in that case.
    if !distinct.iter().any(|s| s.primary)
        && let Some(index) = distinct.iter().position(|s| {
            // Right/bottom belong to the adjacent screen.
            s.full.contains(Pos2::ZERO) && s.full.right() > 0. && s.full.bottom() > 0.
        })
    {
        distinct.swap(0, index);
    }
    for (index, s) in distinct.iter_mut().enumerate() {
        s.primary = index == 0;
    }
    distinct
}

pub(crate) fn displays(ctx: &Context) -> Vec<Display> {
    let native = native_displays();
    if !native.is_empty() {
        return native.iter().map(|s| s.in_context(ctx)).collect();
    }

    let size = ctx
        .input(|input| input.viewport().monitor_size)
        .unwrap_or_else(|| ctx.screen_rect().size());
    let full = Rect::from_min_size(Pos2::ZERO, size);
    vec![Display {
        id: "default".into(),
        name: "主显示器".into(),
        full,
        work: full,
        scale: ctx.native_pixels_per_point().unwrap_or(1.),
        primary: true,
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        native_id: 0,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    fn monitor(id: &str, x: f32, y: f32) -> Display {
        let full = Rect::from_min_size(pos2(x, y), vec2(2400., 1600.));
        Display {
            id: id.into(),
            name: id.into(),
            full,
            work: full.shrink(40.),
            scale: 2.,
            primary: false,
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            native_id: 1,
        }
    }

    #[test]
    fn mirrored_outputs_keep_the_primary_and_disjoint_work_areas_are_repaired() {
        let mirror = monitor("a", 0., 0.);
        let mut main = monitor("b", 0., 0.);
        main.primary = true;
        let mut other = monitor("c", -2400., -800.);
        other.work = main.work;
        other.scale = f32::NAN;
        let result = normalize(vec![mirror, other, main.clone()]);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0], main);
        assert_eq!(result[1].work, result[1].full);
        assert_eq!(result[1].scale, 1.);
    }

    #[test]
    fn unmarked_x11_primary_owns_the_first_pixel_not_the_shared_edge() {
        let mut left = monitor("a", -2400., 0.);
        left.work = Rect::from_min_max(pos2(-2400., 48.), pos2(2400., 1600.));
        let screens = normalize(vec![left, monitor("b", 0., 0.)]);
        assert_eq!(screens[0].id, "b");
        assert!(screens[0].primary);
        assert_eq!(screens[1].work.right(), 0.);
        assert_eq!(screens[1].work.top(), 48.);
    }

    #[test]
    fn mixed_dpi_preserves_negative_origins_and_scales_the_work_insets_once() {
        let ctx = Context::default();
        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.5);
        ctx.set_zoom_factor(1.25);
        let _ = ctx.run(input, |ctx| {
            let native = monitor("left", -2400., -800.);
            let current = native.in_context(ctx);
            let target = current.for_surface(ctx);
            let source_factor = if cfg!(target_os = "macos") {
                1.25
            } else {
                1.875
            };
            let target_factor = if cfg!(target_os = "macos") { 1.25 } else { 2.5 };
            assert!(current.full.min.distance(native.full.min / source_factor) < 0.001);
            assert!(target.full.min.distance(native.full.min / target_factor) < 0.001);
            assert!(target.work.max.distance(native.work.max / target_factor) < 0.001);
            assert_eq!(target.scale, 2.);
        });
    }
}
