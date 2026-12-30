//! Native geometry for the transparent desktop strip. All public coordinates
//! are in egui points; only the platform boundary uses physical pixels.
use egui::{Context, Pos2, Rect};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[cfg_attr(windows, path = "desktop/windows.rs")]
#[cfg_attr(target_os = "macos", path = "desktop/macos.rs")]
#[cfg_attr(target_os = "linux", path = "desktop/linux.rs")]
mod native;

fn handle(frame: &eframe::Frame) -> Option<RawWindowHandle> {
    Some(frame.window_handle().ok()?.as_raw())
}

pub(super) fn scale(ctx: &Context) -> f32 {
    // AppKit works in Cocoa points, before the backing scale is applied.
    if cfg!(target_os = "macos") {
        ctx.zoom_factor()
    } else {
        ctx.pixels_per_point()
    }
}

pub fn work_area(frame: &eframe::Frame, ctx: &Context) -> Rect {
    if let Some(area) = handle(frame)
        .and_then(native::work_area)
        .filter(Rect::is_positive)
    {
        let factor = scale(ctx);
        return Rect::from_min_max(area.min / factor, area.max / factor);
    }
    let monitor = ctx.input(|input| input.viewport().monitor_size);
    Rect::from_min_size(
        Pos2::ZERO,
        monitor.unwrap_or_else(|| ctx.screen_rect().size()),
    )
}

pub fn background(frame: &eframe::Frame, active: bool) {
    #[cfg(windows)]
    if let Some(handle) = handle(frame) {
        native::background(handle, active);
    }
    #[cfg(not(windows))]
    let _ = (frame, active);
}

pub fn pointer(frame: &eframe::Frame, ctx: &Context) -> Option<Pos2> {
    Some(native::pointer(handle(frame)?)? / scale(ctx))
}

#[derive(Default)]
pub struct HitTest {
    native: native::Region,
}

impl HitTest {
    pub fn update(&mut self, frame: &eframe::Frame, ctx: &Context, interactive: &[Rect]) {
        if let Some(handle) = handle(frame) {
            self.native.update(handle, scale(ctx), interactive);
        }
    }

    pub fn reset(&mut self, frame: &eframe::Frame, _ctx: &Context) {
        if let Some(handle) = handle(frame) {
            self.native.reset(handle);
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn pixels(rects: &[Rect], factor: f32) -> impl Iterator<Item = [i32; 4]> + '_ {
    rects
        .iter()
        .filter(|r| r.is_positive() && r.is_finite())
        .map(move |r| {
            [
                (r.min.x * factor).floor() as i32,
                (r.min.y * factor).floor() as i32,
                (r.max.x * factor).ceil() as i32,
                (r.max.y * factor).ceil() as i32,
            ]
        })
}
