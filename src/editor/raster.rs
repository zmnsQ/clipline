//! Rasterize annotations in source pixels. History consists of these small
//! commands, so editing a high-resolution shot does not store a bitmap per undo.
use super::{Mark, Tool};
use ab_glyph::{Font, FontRef, ScaleFont, point};
use egui::{Pos2, Rect, vec2};
use image::{Pixel, Rgba, RgbaImage, imageops};
use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

pub(super) fn apply(image: &mut RgbaImage, mark: &Mark, font: &[u8]) {
    match mark.tool {
        Tool::Crop => {
            let (x, y, width, height) = bounds(mark.rect());
            if width > 0 && height > 0 {
                *image = imageops::crop_imm(image, x, y, width, height).to_image();
            }
        }
        Tool::Mosaic => mosaic(image, mark),
        Tool::Text => text(image, mark, font),
        Tool::Badge => badge(image, mark, font),
        _ => stroke(image, mark),
    }
}

pub(super) fn bounds(r: Rect) -> (u32, u32, u32, u32) {
    let (x, y) = (r.min.x.round() as u32, r.min.y.round() as u32);
    (
        x,
        y,
        (r.max.x.round() as u32).saturating_sub(x),
        (r.max.y.round() as u32).saturating_sub(y),
    )
}

pub(super) fn arrow_head(a: Pos2, b: Pos2, width: f32) -> [Pos2; 3] {
    let d = b - a;
    let base = d.normalized() * (width * 4.).min(d.length() * 0.65);
    let side = vec2(-base.y, base.x) * 0.55;
    [b - base + side, b, b - base - side]
}

fn stroke(image: &mut RgbaImage, mark: &Mark) {
    let a = mark.points[0];
    let b = mark.end();
    let mut area = Rect::from_points(&mark.points);
    if mark.tool == Tool::Arrow {
        area = area.union(Rect::from_points(&arrow_head(a, b, mark.weight)));
    }
    let screen = Rect::from_min_size(
        Pos2::ZERO,
        vec2(image.width() as f32, image.height() as f32),
    );
    let (x, y, width, height) = bounds(area.expand(mark.weight + 1.).intersect(screen));
    let Some(mut mask) = Pixmap::new(width, height) else {
        return;
    };
    let mut builder = PathBuilder::new();
    let dot = mark.tool == Tool::Pen && mark.points.len() == 1;
    match mark.tool {
        Tool::Rectangle | Tool::Ellipse => {
            let r = mark.rect();
            let Some(box_) = tiny_skia::Rect::from_ltrb(r.min.x, r.min.y, r.max.x, r.max.y) else {
                return;
            };
            if mark.tool == Tool::Ellipse {
                builder.push_oval(box_);
            } else {
                builder.push_rect(box_);
            }
        }
        Tool::Arrow => {
            let [left, end, right] = arrow_head(a, b, mark.weight);
            builder.move_to(a.x, a.y);
            builder.line_to(b.x, b.y);
            builder.move_to(left.x, left.y);
            builder.line_to(end.x, end.y);
            builder.line_to(right.x, right.y);
        }
        _ if dot => builder.push_circle(a.x, a.y, mark.weight * 0.5),
        _ => {
            builder.move_to(a.x, a.y);
            for p in &mark.points[1..] {
                builder.line_to(p.x, p.y);
            }
        }
    }
    let Some(path) = builder.finish() else { return };
    let paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    let transform = Transform::from_translate(-(x as f32), -(y as f32));
    if dot {
        mask.fill_path(&path, &paint, tiny_skia::FillRule::Winding, transform, None);
    } else {
        let stroke = Stroke {
            width: mark.weight,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        mask.stroke_path(&path, &paint, &stroke, transform, None);
    }
    // tiny-skia uses premultiplied alpha. Use its coverage as a mask to avoid
    // changing the alpha representation of imported RGBA images.
    for (row, pixels) in mask.pixels().chunks(width as usize).enumerate() {
        for (col, pixel) in pixels.iter().enumerate() {
            if pixel.alpha() != 0 {
                image
                    .get_pixel_mut(x + col as u32, y + row as u32)
                    .blend(&rgba(mark, pixel.alpha()));
            }
        }
    }
}

fn rgba(mark: &Mark, alpha: u8) -> Rgba<u8> {
    let c = mark.color;
    Rgba([c.r(), c.g(), c.b(), alpha])
}

fn mosaic(image: &mut RgbaImage, mark: &Mark) {
    let size = vec2(image.width() as f32, image.height() as f32);
    let (x, y, w, h) = bounds(mark.rect().intersect(Rect::from_min_size(Pos2::ZERO, size)));
    let step = mark.weight.round().max(3.) as u32;
    for top in (y..y + h).step_by(step as usize) {
        for left in (x..x + w).step_by(step as usize) {
            let bottom = (top + step).min(y + h);
            let right = (left + step).min(x + w);
            let mut sum = [0_u64; 4];
            for py in top..bottom {
                for px in left..right {
                    for (s, &value) in sum.iter_mut().zip(image.get_pixel(px, py).0.iter()) {
                        *s += value as u64;
                    }
                }
            }
            let count = u64::from((right - left) * (bottom - top));
            let color = Rgba(sum.map(|v| (v / count) as u8));
            for py in top..bottom {
                for px in left..right {
                    image.put_pixel(px, py, color);
                }
            }
        }
    }
}

// Use one source-space advance for hit testing, typing and final rasterization.
fn line_height(font: &FontRef<'_>, weight: f32) -> f32 {
    weight * font.height_unscaled() / font.units_per_em().unwrap_or(font.height_unscaled())
}

pub(super) fn advances(text: &str, weight: f32) -> impl Iterator<Item = f32> + '_ {
    let font = FontRef::try_from_slice(crate::art::CJK).expect("bundled annotation font");
    let size = line_height(&font, weight);
    text.chars()
        .map(move |ch| font.as_scaled(size).h_advance(font.glyph_id(ch)))
}

pub(super) fn text_size(text: &str, weight: f32) -> egui::Vec2 {
    vec2(advances(text, weight).sum(), weight)
}

// The upper-left source anchor never moves to fit text. The image boundary
// clips glyphs in exactly the same way as any other kind of annotation.
fn text(image: &mut RgbaImage, mark: &Mark, bytes: &[u8]) {
    let Ok(font) = FontRef::try_from_slice(bytes) else {
        return;
    };
    let size = line_height(&font, mark.weight);
    let f = font.as_scaled(size);
    let mut x = mark.points[0].x.round();
    let y = mark.points[0].y.round() - (size - mark.weight) * 0.5;
    if y + size < 0. || y > image.height() as f32 {
        return;
    }
    let contrast = if mark.color.g() < 140 { 255 } else { 0 };
    let offset = (size * 0.035).round().max(1.) as i32;
    for c in mark.text.chars() {
        if x > image.width() as f32 + size {
            break;
        }
        let mut glyph = f.scaled_glyph(c);
        glyph.position = point(x, y + f.ascent());
        x += f.h_advance(glyph.id);
        if let Some(shape) = f.outline_glyph(glyph) {
            let origin = shape.px_bounds().min;
            // A thin contrasting edge keeps light or dark text legible on photos.
            shape.draw(|dx, dy, coverage| {
                if coverage < 0.35 {
                    return;
                }
                let px = origin.x as i32 + dx as i32;
                let py = origin.y as i32 + dy as i32;
                let edge = Rgba([contrast, contrast, contrast, (coverage * 150.) as u8]);
                for (x, y) in [
                    (px - offset, py),
                    (px + offset, py),
                    (px, py - offset),
                    (px, py + offset),
                ] {
                    if let Some(pixel) = image.get_pixel_mut_checked(x as u32, y as u32) {
                        pixel.blend(&edge);
                    }
                }
            });
            shape.draw(|dx, dy, coverage| {
                let px = origin.x as i32 + dx as i32;
                let py = origin.y as i32 + dy as i32;
                if let Some(pixel) = image.get_pixel_mut_checked(px as u32, py as u32) {
                    pixel.blend(&rgba(mark, (coverage * 255.).round() as u8));
                }
            });
        }
    }
}

pub(super) fn contrast(mark: &Mark) -> egui::Color32 {
    if mark.color.g() > 176 {
        super::INK
    } else {
        egui::Color32::WHITE
    }
}

pub(super) fn digit_size(mark: &Mark) -> f32 {
    match mark.text.len() {
        0 | 1 => 0.62,
        2 => 0.53,
        _ => 1.26 / mark.text.len() as f32,
    }
}

// Rasterize a numbered marker directly at source scale. Clip to the image
// instead of shifting the badge when its centre is close to an edge.
fn badge(image: &mut RgbaImage, mark: &Mark, bytes: &[u8]) {
    let c = mark.points[0];
    let r = 0.5 * mark.weight;
    let top = (c.y - r - 1.).floor() as u32;
    let left = (c.x - r - 1.).floor() as u32;
    for y in top..image.height().min((c.y + r + 1.).ceil() as u32) {
        for x in left..image.width().min((c.x + r + 1.).ceil() as u32) {
            let d = egui::pos2(x as f32 + 0.5, y as f32 + 0.5).distance(c);
            let coverage = (r + 0.5 - d).clamp(0., 1.);
            image
                .get_pixel_mut(x, y)
                .blend(&rgba(mark, (255. * coverage) as u8));
        }
    }
    let Ok(font) = FontRef::try_from_slice(bytes) else {
        return;
    };
    let f = font.as_scaled(mark.weight * digit_size(mark) * 1.19);
    let width: f32 = mark
        .text
        .chars()
        .map(|ch| f.h_advance(f.glyph_id(ch)))
        .sum();
    let mut x = c.x - width / 2.;
    let color = contrast(mark);
    for ch in mark.text.chars() {
        let mut g = f.scaled_glyph(ch);
        let advance = f.h_advance(g.id);
        let b = f.glyph_bounds(&g);
        g.position = point(x, c.y - (b.min.y + b.max.y) / 2.);
        x += advance;
        if let Some(outline) = f.outline_glyph(g) {
            let p = outline.px_bounds().min;
            outline.draw(|dx, dy, a| {
                let x = p.x as i32 + dx as i32;
                let y = p.y as i32 + dy as i32;
                if let Some(pixel) = image.get_pixel_mut_checked(x as u32, y as u32) {
                    pixel.blend(&Rgba([color.r(), color.g(), color.b(), (a * 255.) as u8]));
                }
            });
        }
    }
}
