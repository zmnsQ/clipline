use super::native;
use egui::{
    Align2, Color32, ColorImage, Context, CursorIcon, FontId, Key, LayerId, Painter, Pos2, Rect,
    Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2, ViewportBuilder, ViewportCommand,
    ViewportId, pos2, vec2,
};
use image::{RgbaImage, imageops};
use raw_window_handle::HasWindowHandle;

pub(super) struct Snapshot {
    pub position: Pos2,
    pub size: Vec2,
    pub image: RgbaImage,
}

pub struct Selection {
    pixels: RgbaImage,
    texture: TextureHandle,
    window: ViewportBuilder,
    start: Option<Pos2>,
}

impl Selection {
    pub fn start(ctx: &Context, frame: &eframe::Frame) -> Result<Self, String> {
        let handle = frame.window_handle().map_err(|e| e.to_string())?;
        let snapshot = native::snapshot(handle.as_raw())?;
        let max_side = ctx.input(|i| i.max_texture_side as u32);
        let image = &snapshot.image;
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
        let texture = ctx.load_texture(
            "capture",
            ColorImage::from_rgba_unmultiplied(
                [preview.width() as usize, preview.height() as usize],
                preview.as_raw(),
            ),
            TextureOptions::LINEAR,
        );
        let zoom = ctx.zoom_factor();
        let window = ViewportBuilder::default()
            .with_title("晾剪 · 选择截图区域")
            .with_position((snapshot.position.to_vec2() / zoom).to_pos2())
            .with_inner_size(snapshot.size / zoom)
            .with_resizable(false)
            .with_decorations(false)
            .with_titlebar_shown(false)
            .with_taskbar(false)
            .with_active(true)
            .with_always_on_top();
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.request_repaint();
        Ok(Self {
            pixels: snapshot.image,
            texture,
            window,
            start: None,
        })
    }

    /// None while selecting. A completed interaction returns the original-size
    /// crop, or Err(()) if cancelled. Never crop the potentially scaled preview.
    pub fn update(&mut self, ctx: &Context) -> Option<Result<RgbaImage, ()>> {
        // The window manager may give the freshly restored root keyboard
        // focus. During selection both windows route these two keys here.
        let (cancel, capture) =
            ctx.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::Enter)));
        let result = ctx.show_viewport_immediate(
            ViewportId::from_hash_of("clipline-region"),
            self.window.clone(),
            |overlay, _| self.draw(overlay, cancel, capture),
        );
        if result.is_some() {
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            ctx.request_repaint();
        }
        result
    }

    fn draw(
        &mut self,
        ctx: &Context,
        cancel: bool,
        capture: bool,
    ) -> Option<Result<RgbaImage, ()>> {
        if cancel
            || ctx.input(|i| {
                i.viewport().close_requested()
                    || i.key_pressed(Key::Escape)
                    || i.pointer.secondary_clicked()
            })
        {
            return Some(Err(()));
        }
        if capture || ctx.input(|i| i.key_pressed(Key::Enter)) {
            return Some(Ok(std::mem::take(&mut self.pixels)));
        }
        ctx.set_cursor_icon(CursorIcon::Crosshair);
        let rect = ctx.screen_rect();
        let paint = ctx.layer_painter(LayerId::background());
        paint.image(
            self.texture.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        let pointer = ctx.input(|i| i.pointer.clone());
        if pointer.primary_pressed() {
            self.start = pointer.press_origin().or_else(|| pointer.interact_pos());
        }
        let Some((start, end)) = self.start.zip(pointer.interact_pos()) else {
            label(
                &paint,
                pos2(rect.center().x, rect.bottom() - 68.0),
                "拖动框选截图   ·   Enter 全屏   ·   Esc 取消",
            );
            return None;
        };
        let area = Rect::from_two_pos(start, end).intersect(rect);
        let (x, y, w, h) = pixel_bounds(area, rect, self.pixels.dimensions());
        if pointer.primary_released() {
            self.start = None;
            if w >= 2 && h >= 2 {
                return Some(Ok(imageops::crop_imm(&self.pixels, x, y, w, h).to_image()));
            }
            return None;
        }

        for shade in [
            Rect::from_min_max(rect.min, pos2(rect.right(), area.top())),
            Rect::from_min_max(pos2(rect.left(), area.bottom()), rect.max),
            Rect::from_min_max(pos2(rect.left(), area.top()), area.left_bottom()),
            Rect::from_min_max(area.right_top(), pos2(rect.right(), area.bottom())),
        ] {
            paint.rect_filled(shade, 0, Color32::from_black_alpha(117));
        }
        paint.rect_stroke(
            area,
            0,
            Stroke::new(2.0_f32, Color32::from_rgb(57, 120, 246)),
            StrokeKind::Outside,
        );
        let tip = pos2(
            area.left().max(75.0).min(rect.right() - 75.0),
            if area.top() >= 48.0 {
                area.top() - 24.0
            } else {
                area.top() + 25.0
            },
        );
        label(&paint, tip, &format!("{w} × {h}"));
        None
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
