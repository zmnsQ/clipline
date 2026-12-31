//! Native geometry for the transparent desktop strip. All public coordinates
//! are in egui points; only the platform boundary uses physical pixels.
use egui::{Context, Pos2, Rect};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

mod displays;
#[cfg(any(target_os = "macos", test))]
mod picker;
pub(crate) use displays::{Display, displays, native_displays};

#[cfg_attr(windows, path = "desktop/windows.rs")]
#[cfg_attr(target_os = "macos", path = "desktop/macos.rs")]
#[cfg_attr(target_os = "linux", path = "desktop/linux.rs")]
mod native;
#[cfg(windows)]
pub(crate) use native::LibraryCorners;
#[cfg(target_os = "macos")]
pub(crate) use native::{offered_drop, wake_desktop};

#[cfg(any(target_os = "macos", test))]
fn accepts_pointer(
    window_visible: bool,
    window_alpha: f64,
    view_hidden: bool,
    view_alpha: f64,
) -> bool {
    window_visible && window_alpha > 0.01 && !view_hidden && view_alpha > 0.01
}

#[test]
fn invisible_desktop_surfaces_cannot_intercept_pointer_events() {
    assert!(accepts_pointer(true, 1., false, 1.));
    assert!(!accepts_pointer(false, 1., false, 1.));
    assert!(!accepts_pointer(true, 1., true, 1.));
    for alpha in [0., 0.01, f64::NAN] {
        assert!(!accepts_pointer(true, alpha, false, 1.));
        assert!(!accepts_pointer(true, 1., false, alpha));
    }
}

fn handle(frame: &eframe::Frame) -> Option<RawWindowHandle> {
    Some(frame.window_handle().ok()?.as_raw())
}

pub(crate) fn scale(ctx: &Context) -> f32 {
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

#[cfg(target_os = "macos")]
pub(crate) fn dock_height(frame: &eframe::Frame, ctx: &Context) -> f32 {
    handle(frame)
        .and_then(native::dock_height)
        .unwrap_or_default()
        / scale(ctx)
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

#[cfg(target_os = "macos")]
pub(crate) fn release_id(owner: egui::ViewportId) -> egui::Id {
    egui::Id::new(("native-release-at", owner))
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
    _reference: bool,
) -> bool {
    #[cfg(target_os = "macos")]
    {
        region.update(handle, scale(ctx), areas, ctx, _reference)
    }
    #[cfg(not(target_os = "macos"))]
    {
        region.update(handle, scale(ctx), areas)
    }
}

#[derive(Default)]
pub struct HitTest {
    native: native::Region,
}

impl HitTest {
    pub fn update(&mut self, frame: &eframe::Frame, ctx: &Context, interactive: &[Rect]) {
        if let Some(handle) = handle(frame) {
            update_region(&mut self.native, handle, ctx, interactive, false);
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
    #[cfg(target_os = "linux")]
    pub(crate) fn raw_handle(&self) -> Option<RawWindowHandle> {
        self.handle
    }

    pub fn pointer(&self, ctx: &Context) -> Option<Pos2> {
        Some(native::pointer(self.handle?)? / scale(ctx))
    }

    pub fn update(&mut self, ctx: &Context, frame: &eframe::Frame, areas: &[Rect], _below: bool) {
        if self.handle.is_none() {
            self.handle = native::owned_window(PET_TITLE);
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
            update_region(&mut self.region, handle, ctx, areas, false);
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

// Deferred viewport callbacks must be Send + Sync. Keep raw window handles
// and (on AppKit) monitor tokens on the UI thread, one per mounted photo.
#[derive(Default)]
struct ReferenceMask {
    handle: Option<RawWindowHandle>,
    region: native::Region,
    passthrough: bool,
}

thread_local! {
    static REFERENCES: std::cell::RefCell<std::collections::HashMap<String, ReferenceMask>>
        = Default::default();
}

pub(crate) fn reference_pointer(ctx: &Context, _title: &str) -> Option<Pos2> {
    // AppKit may stop dispatching moves without sending mouseExited. On
    // the repaint requested by Tracking::sync read the real cursor position.
    #[cfg(target_os = "macos")]
    if let Some(p) = REFERENCES.with_borrow(|items| native::pointer(items.get(_title)?.handle?)) {
        return Some(p / scale(ctx));
    }
    ctx.input(|i| i.pointer.hover_pos())
}

/// A moving window can receive local cursor coordinates from its previous
/// position. Sample the desktop only for the duration of a pin gesture.
pub(crate) fn reference_drag(ctx: &Context) -> Option<(Pos2, bool)> {
    if ctx.viewport_id() == egui::ViewportId::ROOT {
        return None;
    }
    window_drag(ctx)
}

/// Match the controls to the display under the grab, even when most of
/// the native surface is outside that display. Do not limit the image.
pub(crate) fn reference_work(ctx: &Context, pointer: Pos2) -> Option<Rect> {
    if ctx.viewport_id() == egui::ViewportId::ROOT {
        return None;
    }
    work_at(ctx, pointer)
}

pub(crate) fn work_at(ctx: &Context, pointer: Pos2) -> Option<Rect> {
    if !pointer.is_finite() {
        return None;
    }
    let factor = scale(ctx);
    let area = native::reference_work(pointer * factor).filter(Rect::is_positive)?;
    Some(Rect::from_min_max(area.min / factor, area.max / factor))
}

pub(crate) fn window_drag(ctx: &Context) -> Option<(Pos2, bool)> {
    #[cfg(target_os = "linux")]
    let (pos, down) = native::drag_pointer()?;
    #[cfg(any(windows, target_os = "macos"))]
    let (pos, down) = super::approach::drag_pointer()?;
    Some((pos / scale(ctx), down))
}

pub(crate) fn reference_mask(ctx: &Context, title: &str, hits: &[Rect]) {
    if ctx.viewport_id() == egui::ViewportId::ROOT || title == PET_TITLE {
        return;
    }
    REFERENCES.with_borrow_mut(|items| {
        let mask = match items.get_mut(title) {
            Some(mask) => mask,
            None => items.entry(title.to_owned()).or_default(),
        };
        if mask.handle.is_none() {
            mask.handle = native::owned_window(title);
        }
        if let Some(handle) = mask.handle
            && update_region(&mut mask.region, handle, ctx, hits, true)
        {
            // AppKit updates ignoresMouseEvents directly. On X11 enabling
            // full hit tests in winit would overwrite our shape on resize.
            #[cfg(windows)]
            if mask.passthrough {
                ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(false));
            }
            mask.passthrough = false;
            return;
        }
        // The OS may not have published the title yet. Never let the large
        // transparent part intercept clicks while waiting for the right window.
        mask.handle = None;
        mask.region = native::Region::default();
        if !mask.passthrough {
            ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(true));
            mask.passthrough = true;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(60));
    });
}

pub(crate) fn forget_reference(title: &str) {
    // Keep the native shape in place during the last frame before destruction.
    // AppKit also tears down both event monitors when dropping the region.
    REFERENCES.with_borrow_mut(|items| items.remove(title));
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn owned_window(title: &str) -> Option<RawWindowHandle> {
    native::owned_window(title)
}
