//! Shared geometry for the independent web, paper and photo viewports.
//! Display enumeration is confined to opening, changing or crossing displays.
use crate::platform::desktop::{self, Display};
use egui::{Context, Pos2, Rect};

fn contains(work: Rect, p: Pos2) -> bool {
    // Shared boundaries belong to the display on the right or below.
    work.contains(p) && p.x < work.right() && p.y < work.bottom()
}

pub(crate) fn at(ctx: &Context, displays: &[Display], point: Pos2) -> Option<Display> {
    displays
        .iter()
        .find(|d| contains(d.full, point))
        .map(|d| d.for_surface(ctx))
}

pub(crate) fn preferred(ctx: &Context, displays: &[Display]) -> Option<Display> {
    if let [only] = displays {
        return Some(only.for_surface(ctx));
    }
    desktop::window_drag(ctx)
        .and_then(|(point, _)| at(ctx, displays, point))
        .or_else(|| {
            displays
                .iter()
                .find(|d| d.primary)
                .or_else(|| displays.first())
                .map(|d| d.for_surface(ctx))
        })
}

pub(crate) fn initial(ctx: &Context, frame: &eframe::Frame) -> (Rect, f32) {
    preferred(ctx, &desktop::displays(ctx))
        .map(|d| (d.work, d.scale))
        .unwrap_or_else(|| (desktop::work_area(frame, ctx), native_scale(ctx)))
}

pub(crate) fn same(a: Rect, b: Rect) -> bool {
    (a.min - b.min).abs().max_elem() < 1. && (a.max - b.max).abs().max_elem() < 1.
}

pub(crate) fn for_work(ctx: &Context, displays: &[Display], work: Rect) -> Option<Display> {
    displays
        .iter()
        .map(|d| d.for_surface(ctx))
        .find(|d| same(d.work, work))
}

// A user may deliberately drag the entire picture outside the screen.
// The last screen hosting its controls is authoritative, not its image box.
pub(crate) fn changed(
    ctx: &Context,
    before: &[Display],
    after: &[Display],
    work: Rect,
) -> Option<Display> {
    let old = for_work(ctx, before, work)?;
    if let Some(display) = after.iter().find(|d| d.id == old.id) {
        let new = display.for_surface(ctx);
        return (!same(old.work, new.work) || old.scale != new.scale).then_some(new);
    }
    preferred(ctx, after)
}

pub(crate) fn native_scale(ctx: &Context) -> f32 {
    ctx.native_pixels_per_point().unwrap_or(1.)
}

// On Windows, egui sends OuterPosition using the current window's DPI,
// even while the pointer (and therefore our model) is on another monitor.
// AppKit already provides a shared global coordinate space in Cocoa points.
pub(crate) fn to_window(ctx: &Context, scale: f32) -> f32 {
    if cfg!(target_os = "macos") {
        1.
    } else {
        scale / native_scale(ctx)
    }
}

pub(crate) fn drag(ctx: &Context, cursor: Pos2, work: Rect, scale: f32) -> (Rect, f32, Pos2) {
    let point = cursor / to_window(ctx, scale);
    if contains(work, point) || ctx.viewport_id() == egui::ViewportId::ROOT {
        return (work, scale, point);
    }
    // The menu bar and Dock are outside work, but still on this monitor.
    // Don't enumerate every display for each mouse event along those edges.
    let native = desktop::reference_work(ctx, cursor);
    if native.is_some_and(|area| same(area, work * to_window(ctx, scale))) {
        return (work, scale, point);
    }
    if let Some(target) = at(ctx, &desktop::displays(ctx), cursor) {
        let point = cursor / to_window(ctx, target.scale);
        return (target.work, target.scale, point);
    }
    if let Some(next) = native {
        return (next, native_scale(ctx), cursor);
    }
    (work, scale, point)
}

#[cfg(test)]
pub(crate) fn monitor(id: &str, work: Rect) -> Display {
    Display {
        id: id.into(),
        name: id.into(),
        full: work,
        work,
        primary: id == "main",
        scale: 1.,
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        native_id: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::art::rect;
    use egui::pos2;
    #[test]
    fn target_points_round_trip_through_a_different_dpi_window() {
        let ctx = Context::default();
        let mut target = monitor("external", rect(1920., 0., 2880., 1800.));
        target.scale = 2.;
        let destination = at(&ctx, std::slice::from_ref(&target), pos2(2190., 340.)).unwrap();
        let window_rect = destination.work * to_window(&ctx, destination.scale);
        assert_eq!(window_rect, target.work);
    }

    #[test]
    fn cursor_picks_left_and_above_displays_and_the_correct_side_of_shared_edges() {
        let ctx = Context::default();
        let monitors = [
            monitor("main", rect(0., 0., 1440., 900.)),
            monitor("left", rect(-1920., 0., 1920., 1080.)),
            monitor("above", rect(0., -900., 1440., 900.)),
        ];
        for (p, id) in [
            (pos2(-1., 0.), "left"),
            (pos2(0., 0.), "main"),
            (pos2(721., -1.), "above"),
        ] {
            assert_eq!(at(&ctx, &monitors, p).unwrap().id, id);
        }
        assert!(at(&ctx, &monitors, pos2(-120., -90.)).is_none());
    }
}
