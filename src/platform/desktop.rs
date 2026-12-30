//! Native geometry for the transparent desktop strip. All public coordinates
//! are in egui points; only the platform boundary uses physical pixels.
use egui::{Context, Pos2, Rect};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[cfg_attr(windows, path = "desktop/windows.rs")]
#[cfg_attr(target_os = "macos", path = "desktop/macos.rs")]
#[cfg_attr(target_os = "linux", path = "desktop/linux.rs")]
mod native;
#[cfg(target_os = "macos")]
pub(crate) use native::offered_drop;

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

/// The macOS drag destination can also supply temporary files and image data
/// that winit's legacy filename-only handler never delivers.
pub fn incoming(ctx: &Context) -> (bool, Vec<egui::DroppedFile>) {
    #[cfg(target_os = "macos")]
    if let Some(input) = native::incoming(ctx) {
        return input;
    }
    ctx.input(|i| (!i.raw.hovered_files.is_empty(), i.raw.dropped_files.clone()))
}

/// SetWindowRgn and uncomposited X11 also crop the visible framebuffer.
/// Only those backends need the painted extent of transient effects.
pub fn clips_drawing() -> bool {
    #[cfg(target_os = "linux")]
    return native::clips_drawing();
    #[cfg(not(target_os = "linux"))]
    cfg!(windows)
}

fn update_region(
    region: &mut native::Region,
    handle: RawWindowHandle,
    ctx: &Context,
    areas: &[Rect],
) {
    #[cfg(target_os = "macos")]
    region.update(handle, scale(ctx), areas, ctx);
    #[cfg(not(target_os = "macos"))]
    region.update(handle, scale(ctx), areas);
}

#[derive(Default)]
pub struct HitTest {
    native: native::Region,
}

impl HitTest {
    pub fn update(&mut self, frame: &eframe::Frame, ctx: &Context, interactive: &[Rect]) {
        if let Some(handle) = handle(frame) {
            update_region(&mut self.native, handle, ctx, interactive);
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
    // A scanline starts and ends on physical pixel boundaries. Undo only
    // float roundoff from dividing by a fractional desktop scale.
    let pixel = move |v: f32| {
        let x = v * factor;
        if (x - x.round()).abs() < 0.001 {
            x.round()
        } else {
            x
        }
    };
    rects
        .iter()
        .filter(|r| r.is_positive() && r.is_finite())
        .map(move |r| {
            [
                pixel(r.min.x).floor() as i32,
                pixel(r.min.y).floor() as i32,
                pixel(r.max.x).ceil() as i32,
                pixel(r.max.y).ceil() as i32,
            ]
        })
}

/// eframe exposes a Frame handle for the root only. Resolve this application's
/// borderless companion once per mount, then apply the same native input mask
/// as the line. Never use the root handle to mask the companion.
pub const PET_TITLE: &str = "Clipline · 桌宠";

#[derive(Default)]
pub struct Companion {
    handle: Option<RawWindowHandle>,
    region: native::Region,
    #[cfg(windows)]
    below: Option<bool>,
    fallback: bool,
}

impl Companion {
    pub fn pointer(&self, ctx: &Context) -> Option<Pos2> {
        Some(native::pointer(self.handle?)? / scale(ctx))
    }

    pub fn update(&mut self, ctx: &Context, frame: &eframe::Frame, areas: &[Rect], _below: bool) {
        if self.handle.is_none() {
            self.handle = native::companion();
        }
        if let Some(handle) = self.handle {
            if std::mem::take(&mut self.fallback) {
                // winit may reset the whole input region when leaving
                // pass-through mode. Install the precise mask next frame.
                ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(false));
                ctx.request_repaint();
                return;
            }
            #[cfg(windows)]
            if self.below != Some(_below) {
                native::background(handle, _below);
                self.below = Some(_below);
            }
            update_region(&mut self.region, handle, ctx, areas);
        } else {
            // During creation a platform can delay publishing the new handle.
            // Leave the desktop usable even while waiting for its native mask.
            let can_click =
                pointer(frame, ctx).is_some_and(|p| areas.iter().any(|r| r.contains(p)));
            if can_click == self.fallback {
                self.fallback = !can_click;
                ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(!can_click));
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }
    }
}
