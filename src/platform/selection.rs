mod crop;
use super::native;
use crate::editor::Gesture;
use crate::editor::quick::{Finish, Quick};

pub(crate) enum Capture {
    Cancelled,
    Failed(String),
    Image(Finish, RgbaImage),
}

#[derive(Clone, Copy)]
struct Request {
    command: Finish,
    crop: (u32, u32, u32, u32),
}
type Outcome = Option<Result<Request, ()>>;

const ACCENT: Color32 = Color32::from_rgb(29, 205, 170);
use egui::{
    Align2, Color32, ColorImage, Context, CursorIcon, FontId, Key, LayerId, Painter, Pos2, Rect,
    Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2, ViewportBuilder, ViewportCommand,
    ViewportId, pos2, vec2,
};
use image::{RgbaImage, imageops};
use std::time::{Duration, Instant};

const TITLE: &str = "晾剪 · 选择截图区域";

pub(super) struct Snapshot {
    pub source: native::Display,
    pub position: Pos2,
    pub size: Vec2,
    pub image: RgbaImage,
}

pub struct Selection {
    pixels: RgbaImage,
    source: native::Display,
    pending: Option<(Request, Instant)>,
    fallback: Option<TextureHandle>,
    window: ViewportBuilder,
    crop: crop::Crop,
    quick: Quick,
    #[cfg(target_os = "macos")]
    display: Rect,
    #[cfg(target_os = "macos")]
    placed: bool,
}

impl Selection {
    // X11 without a compositor cannot blend transparent windows. Only
    // this development fallback needs a full-screen texture.
    fn fallback(ctx: &Context, image: &RgbaImage) -> Option<TextureHandle> {
        if !cfg!(target_os = "linux") || !super::desktop::clips_drawing() {
            return None;
        }
        let max_side = ctx.input(|i| i.max_texture_side as u32);
        let longest = image.width().max(image.height());
        let scaled;
        let preview = if longest > max_side {
            let ratio = max_side as f32 / longest as f32;
            scaled = imageops::resize(
                image,
                (image.width() as f32 * ratio).max(1.0) as u32,
                (image.height() as f32 * ratio).max(1.0) as u32,
                imageops::FilterType::Triangle,
            );
            &scaled
        } else {
            image
        };
        Some(ctx.load_texture(
            "capture",
            ColorImage::from_rgba_unmultiplied(
                [preview.width() as usize, preview.height() as usize],
                preview.as_raw(),
            ),
            TextureOptions::LINEAR,
        ))
    }

    pub fn start(ctx: &Context) -> Result<Self, String> {
        // The initial native pixels are for the magnifier and mosaic preview
        // only. The compositor keeps playing the real desktop underneath.
        let snapshot = native::snapshot()?;
        let fallback = Self::fallback(ctx, &snapshot.image);
        let zoom = if cfg!(target_os = "linux") {
            ctx.pixels_per_point()
        } else {
            ctx.zoom_factor()
        };
        let window = ViewportBuilder::default()
            .with_title(TITLE)
            .with_position((snapshot.position.to_vec2() / zoom).to_pos2())
            .with_inner_size(snapshot.size / zoom)
            .with_resizable(false)
            .with_decorations(false)
            .with_titlebar_shown(false)
            .with_transparent(true)
            .with_taskbar(false)
            .with_active(true)
            .with_always_on_top();
        // AppKit must receive the full display frame and level before ordering
        // the overlay in. A standard floating window sits underneath the Dock.
        #[cfg(target_os = "macos")]
        let window = window
            .with_visible(false)
            .with_minimize_button(false)
            .with_has_shadow(false);
        ctx.request_repaint();
        Ok(Self {
            pixels: snapshot.image,
            source: snapshot.source,
            pending: None,
            fallback,
            window,
            crop: crop::Crop::default(),
            quick: Quick::default(),
            #[cfg(target_os = "macos")]
            display: Rect::from_min_size(snapshot.position, snapshot.size),
            #[cfg(target_os = "macos")]
            placed: false,
        })
    }

    pub fn into_editor(self, image: RgbaImage) -> crate::editor::Editor {
        self.quick.into_editor(image)
    }

    // Only retire the selector. Give its last present and the compositor
    // time to remove the handles, shade and toolbar without blocking the UI.
    pub fn update(&mut self, ctx: &Context) -> Option<Capture> {
        if let Some((request, ready)) = self.pending {
            if let Some(delay) = ready.checked_duration_since(Instant::now()) {
                ctx.request_repaint_after(delay);
                return None;
            }
            // Release the lens buffer before allocating the final frame,
            // especially on 4K and Retina monitors.
            let dimensions = self.pixels.dimensions();
            self.pixels = RgbaImage::default();
            self.fallback = None;
            let pixels = match native::read_screen(self.source) {
                Ok(image) if image.dimensions() == dimensions => image,
                Ok(_) => return Some(Capture::Failed("显示器分辨率已变化，请重新截图".into())),
                Err(err) => return Some(Capture::Failed(err)),
            };
            return Some(request.finish(pixels, &mut self.quick));
        }
        let (cancel, capture) =
            ctx.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::Enter)));
        let result = ctx.show_viewport_immediate(
            ViewportId::from_hash_of("clipline-region"),
            self.window.clone(),
            |overlay, _| {
                let action = self.draw(overlay, cancel, capture);
                if action.is_some() {
                    overlay.send_viewport_cmd(ViewportCommand::Visible(false));
                }
                #[cfg(windows)]
                crate::graphics::present(overlay, true);
                action
            },
        )?;
        ctx.request_repaint();
        match result {
            Err(()) => Some(Capture::Cancelled),
            Ok(request) => {
                self.pending = Some((request, Instant::now() + Duration::from_millis(42)));
                None
            }
        }
    }

    fn draw(&mut self, ctx: &Context, cancel: bool, capture: bool) -> Outcome {
        if cancel
            || ctx.input(|i| {
                i.viewport().close_requested()
                    || i.key_pressed(Key::Escape)
                    || i.pointer.secondary_clicked()
            })
        {
            if self.quick.escape() {
                ctx.request_repaint();
                return None;
            }
            return Some(Err(()));
        }
        let enter = capture || ctx.input(|i| i.key_pressed(Key::Enter));
        if enter && self.crop.area.is_none() {
            return Some(Ok(Request {
                command: Finish::Edit,
                crop: (0, 0, self.pixels.width(), self.pixels.height()),
            }));
        }
        #[cfg(target_os = "macos")]
        if !self.placed {
            self.placed = true;
            let moved = native::place_selection(TITLE, self.display);
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            ctx.request_repaint_of(ViewportId::ROOT);
            if moved {
                // Input was sampled before the native resize. Leave this frame
                // clear and use the new viewport geometry on the very next one.
                return None;
            }
        }
        ctx.set_cursor_icon(CursorIcon::Crosshair);
        let rect = ctx.screen_rect();
        #[cfg(target_os = "macos")]
        let image_rect = preview_bounds(
            self.display,
            ctx.zoom_factor(),
            ctx.input(|i| i.viewport().inner_rect),
            rect.min,
        );
        #[cfg(not(target_os = "macos"))]
        let image_rect = rect;
        let paint = ctx.layer_painter(LayerId::background());
        if let Some(texture) = &self.fallback {
            paint.image(
                texture.id(),
                image_rect,
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            // Give clear areas a hit-testable alpha on layered windows.
            paint.rect_filled(rect, 0, Color32::from_black_alpha(1));
        }
        let mut gesture = ctx.input(Gesture::read);
        let screen = rect.intersect(image_rect);
        if screen.width() < 2. || screen.height() < 2. {
            return None;
        }
        let over_mark = self
            .crop
            .area
            .zip(gesture.target())
            .is_some_and(|(area, at)| self.quick.claims(image_rect, area, &self.pixels, at));
        if self.crop.adjusting() || !over_mark {
            self.crop.interact(ctx, screen, &self.quick, &mut gesture);
        }
        let Some(area) = self.crop.area else {
            if let Some(pt) = gesture.position {
                crop::lens(&paint, rect, image_rect, pt, &self.pixels);
            }
            label(
                &paint,
                pos2(rect.center().x, rect.bottom() - 58.),
                "拖动框选   ·   Enter 全屏   ·   Esc 取消",
            );
            return None;
        };
        let (x, y, w, h) = pixel_bounds(area, image_rect, self.pixels.dimensions());
        self.crop.paint(&paint, rect, area, w, h);
        if self.crop.adjusting() {
            if let Some(pt) = gesture.position {
                crop::lens(&paint, rect, image_rect, pt, &self.pixels);
            }
            return None;
        }
        let accept_text = enter && self.quick.editing_text();
        let keyboard = if enter && !accept_text {
            Some(Finish::Save)
        } else {
            self.quick.keyboard(ctx)
        };
        let command = egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                self.quick.draw(ui, &self.pixels, image_rect, area, gesture);
                // Let the text field consume characters (including an IME
                // commit) arriving in the same frame as Enter.
                if accept_text {
                    self.quick.commit();
                    ctx.request_repaint();
                }
                self.quick.bar(ui, area)
            })
            .inner
            .or(keyboard)?;
        if command == Finish::Cancel {
            return Some(Err(()));
        }
        if w == 0 || h == 0 {
            return None;
        }
        Some(Ok(Request {
            command,
            crop: (x, y, w, h),
        }))
    }
}

impl Request {
    fn finish(self, pixels: RgbaImage, quick: &mut Quick) -> Capture {
        let (x, y, w, h) = self.crop;
        let mut image = if (w, h) == pixels.dimensions() {
            pixels
        } else {
            imageops::crop_imm(&pixels, x, y, w, h).to_image()
        };
        // Keep editable objects separate until a final copy, pin or export.
        quick.rebase(vec2(x as f32, y as f32));
        if self.command != Finish::Edit {
            quick.apply(&mut image);
        }
        Capture::Image(self.command, image)
    }
}

fn label(painter: &Painter, center: Pos2, text: &str) {
    let galley =
        painter.layout_no_wrap(text.to_owned(), FontId::proportional(14.0), Color32::WHITE);
    let pos = Align2::CENTER_CENTER.anchor_size(center, galley.size());
    painter.rect_filled(
        pos.expand2(vec2(14.0, 8.0)),
        10,
        Color32::from_black_alpha(201),
    );
    painter.galley(pos.min, galley, Color32::WHITE);
}

// Quartz and winit use the top left of the primary screen. Cocoa's origin
// is the bottom left of the primary screen, even for a secondary display.
#[cfg(any(target_os = "macos", test))]
pub(super) fn cocoa_origin(display: Rect, primary_top: f32) -> Pos2 {
    pos2(display.left(), primary_top - display.bottom())
}

// A constrained overlay is a viewport onto the display, not a scaled copy.
// Only the origin can shift; the full image retains its native point size.
// Use this same mapping to draw the preview and crop the original pixels.
#[cfg(any(target_os = "macos", test))]
fn preview_bounds(display: Rect, zoom: f32, window: Option<Rect>, local_origin: Pos2) -> Rect {
    let display = display / zoom;
    display.translate(local_origin - window.map_or(display.min, |w| w.min))
}

fn pixel_bounds(area: Rect, screen: Rect, (w, h): (u32, u32)) -> (u32, u32, u32, u32) {
    let pixel = |point: Pos2| {
        let norm = (point - screen.min) / screen.size();
        let x = ((norm.x * w as f32).round() as u32).min(w);
        let y = ((norm.y * h as f32).round() as u32).min(h);
        (x, y)
    };
    let (x, y) = pixel(area.min);
    let (right, bottom) = pixel(area.max);
    (x, y, right.saturating_sub(x), bottom.saturating_sub(y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn committing_a_live_selection_uses_the_new_frame_at_original_resolution() {
        let fresh = RgbaImage::from_fn(80, 64, |x, y| image::Rgba([x as u8, y as u8, 193, 255]));
        for command in [
            Finish::Save,
            Finish::Copy,
            Finish::Pin,
            Finish::Export,
            Finish::Edit,
        ] {
            let request = Request {
                command,
                crop: (12, 11, 42, 30),
            };
            let Capture::Image(action, crop) = request.finish(fresh.clone(), &mut Quick::default())
            else {
                panic!("expected a screenshot");
            };
            assert_eq!(action, command);
            assert_eq!(crop.dimensions(), (42, 30));
            assert_eq!(crop[(0, 0)], fresh[(12, 11)]);
            assert_eq!(crop[(41, 29)], fresh[(53, 40)]);
        }
        let request = Request {
            command: Finish::Edit,
            crop: (0, 0, 80, 64),
        };
        let Capture::Image(_, full) = request.finish(fresh.clone(), &mut Quick::default()) else {
            panic!("expected a full-screen screenshot");
        };
        assert_eq!(fresh, full);
    }

    #[test]
    fn toolbar_and_dock_insets_clip_the_preview_without_squashing_the_screen() {
        let display = Rect::from_min_size(Pos2::ZERO, vec2(2048., 1142.));
        let content = Rect::from_min_max(pos2(0., 46.), pos2(2048., 1088.));
        let image = preview_bounds(display, 1., Some(content), Pos2::ZERO);
        assert_eq!(image.min, pos2(0., -46.));
        assert_eq!(image.size(), display.size());
        let viewport = Rect::from_min_size(Pos2::ZERO, content.size());
        assert_eq!(
            pixel_bounds(viewport, image, (4096, 2284)),
            (0, 92, 4096, 2084)
        );
    }

    #[test]
    fn retina_display_above_and_left_of_primary_with_zoom_and_side_dock() {
        let display = Rect::from_min_size(pos2(-1600., -900.), vec2(1600., 900.));
        assert_eq!(cocoa_origin(display, 1080.), pos2(-1600., 1080.));
        let full = display / 1.25;
        let mut inset = full;
        inset.min.x += 48.;
        let image = preview_bounds(display, 1.25, Some(inset), Pos2::ZERO);
        assert_eq!(image.min, pos2(-48., 0.));
        let region = Rect::from_two_pos(pos2(272., 240.), pos2(32., 80.));
        assert_eq!(
            pixel_bounds(region, image, (3200, 1800)),
            (200, 200, 600, 400)
        );
        let image = preview_bounds(display, 1.25, Some(full), Pos2::ZERO);
        assert_eq!(image, Rect::from_min_size(Pos2::ZERO, full.size()));
        assert_eq!(pixel_bounds(image, image, (3200, 1800)), (0, 0, 3200, 1800));
    }

    #[test]
    fn high_dpi_crop_from_either_direction() {
        let screen = Rect::from_min_size(pos2(0., 10.), vec2(1920., 1080.));
        let area = Rect::from_two_pos(pos2(1440., 1090.), pos2(480., 118.));
        assert_eq!(
            pixel_bounds(area, screen, (3840, 2160)),
            (960, 216, 1920, 1944)
        );
    }

    #[test]
    fn crop_stays_inside_native_image() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1599., 999.));
        let area = Rect::from_two_pos(pos2(-5., -10.), pos2(1605., 1006.));
        assert_eq!(pixel_bounds(area, screen, (1600, 1000)), (0, 0, 1600, 1000));
    }
}
