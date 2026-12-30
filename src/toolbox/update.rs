//! The break screen only paints into its own viewport. No update services,
//! restart commands, downloaded assets, or wall clock changes are involved.
use egui::{
    Align2, Color32, ColorImage, Context, FontId, Id, LayerId, Painter, Pos2, Rect, Shape, Stroke,
    TextureHandle, TextureOptions, pos2, vec2,
};
use std::{f32::consts::TAU, time::Duration};

pub(super) fn paint(ctx: &Context, elapsed: f32, apple: bool) {
    let screen = ctx.screen_rect();
    let painter = ctx.layer_painter(LayerId::background());
    painter.rect_filled(screen, 0., Color32::BLACK);
    ctx.set_cursor_icon(egui::CursorIcon::None);
    let progress = progress(elapsed);
    let interval = if apple {
        mac(&painter, screen, progress);
        if elapsed < 15. { 250 } else { 1_000 }
    } else {
        windows(&painter, screen, progress, elapsed);
        33
    };
    ctx.request_repaint_after(Duration::from_millis(interval));
}

// A few quick early steps give immediate feedback. Longer stages slow down
// near the end, so the screen never suggests a real update has finished.
fn progress(seconds: f32) -> f32 {
    const STAGES: &[(f32, f32)] = &[
        (0., 0.06),
        (5., 0.11),
        (30., 0.15),
        (150., 0.22),
        (420., 0.29),
        (500., 0.41),
        (960., 0.48),
        (1_800., 0.64),
        (1_960., 0.78),
        (3_600., 0.91),
        (5_400., 0.99),
    ];
    for pair in STAGES.windows(2) {
        let ((a, from), (b, to)) = (pair[0], pair[1]);
        if seconds < b {
            let t = (seconds.max(a) - a) / (b - a);
            return from + (to - from) * t * t * (3. - 2. * t);
        }
    }
    0.99
}

// Layout reference: https://support.apple.com/102535. On the current
// startup screen the mark is centered independently of the lower track.
fn mac(p: &Painter, screen: Rect, progress: f32) {
    let scale = (screen.height() / 832.)
        .min(screen.width() / 420.)
        .min(1.45);
    let mark = apple_mark(p.ctx());
    p.image(
        mark.id(),
        Rect::from_center_size(screen.center(), vec2(78., 96.) * scale),
        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
        Color32::WHITE,
    );
    let bar = Rect::from_center_size(
        screen.center() + vec2(0., 0.4 * screen.height()),
        vec2(234., 6.) * scale,
    );
    p.rect_filled(bar, 8., Color32::from_gray(71));
    p.rect_filled(bar.shrink(scale), 8., Color32::from_gray(39));
    let clip = Rect::from_min_size(bar.min, bar.size() * vec2(progress, 1.));
    p.with_clip_rect(clip)
        .rect_filled(bar, 8., Color32::from_gray(220));
}

fn apple_mark(ctx: &Context) -> TextureHandle {
    use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};
    let key = Id::new("update-apple-mark");
    if let Some(texture) = ctx.data(|data| data.get_temp::<TextureHandle>(key)) {
        return texture;
    }
    // Rasterize the two outlines once at high resolution. Drawing the small
    // cached texture also keeps the concave edge smooth on Retina displays.
    let mut path = PathBuilder::new();
    path.move_to(38.5, 23.);
    path.cubic_to(37.2, 13.1, 47.9, 1.8, 57.6, 1.1);
    path.cubic_to(58.6, 11.6, 48., 23.7, 38.5, 23.);
    path.close();
    path.move_to(39.6, 27.7);
    path.cubic_to(34.8, 27.7, 30.9, 23.7, 24.1, 23.7);
    path.cubic_to(10.9, 23.7, 1.1, 35.5, 1.1, 51.4);
    path.cubic_to(1.1, 65.9, 7.7, 79.6, 16.1, 89.1);
    path.cubic_to(24.7, 99.2, 29.1, 90.1, 39.9, 90.1);
    path.cubic_to(50.7, 90.1, 55.4, 99.1, 64.6, 88.8);
    path.cubic_to(70.1, 82.6, 74.1, 75.8, 76.6, 69.1);
    path.cubic_to(61.6, 62.5, 59.6, 42.6, 74., 32.8);
    path.cubic_to(69.1, 26., 62., 23.4, 55.1, 23.4);
    path.cubic_to(49.1, 23.4, 42.7, 27.7, 39.6, 27.7);
    path.close();
    let mut pixmap = Pixmap::new(78 * 3, 96 * 3).unwrap();
    let mut ink = Paint::default();
    ink.set_color_rgba8(255, 255, 255, 255);
    pixmap.fill_path(
        &path.finish().unwrap(),
        &ink,
        FillRule::Winding,
        Transform::from_scale(3., 3.),
        None,
    );
    let image = ColorImage::from_rgba_premultiplied(
        [pixmap.width() as usize, pixmap.height() as usize],
        pixmap.data(),
    );
    let mark = ctx.load_texture("update-apple", image, TextureOptions::LINEAR);
    ctx.data_mut(|data| data.insert_temp(key, mark.clone()));
    mark
}

fn windows(p: &Painter, screen: Rect, progress: f32, elapsed: f32) {
    let scale = (screen.height() / 900.)
        .min(screen.width() / 450.)
        .min(1.45);
    let center = screen.center();
    let percent = (100. * progress).floor() as u32;
    let text = |pos, size, label: &str| {
        p.text(
            pos,
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(size * scale),
            Color32::WHITE,
        );
    };
    spinner(p, center - vec2(0., 75. * scale), scale, elapsed);
    text(center, 22., &format!("正在进行更新。已完成 {percent}%"));
    text(
        center + vec2(0., 34. * scale),
        22.,
        "请保持计算机处于开机状态。",
    );
    text(
        center + vec2(0., screen.height() * 0.4),
        17.,
        "你的计算机可能会重启几次。",
    );
}

// Fluent-style indeterminate ProgressRing. The leading edge accelerates
// before the tail catches up. Both continue clockwise through every wrap.
fn spinner(p: &Painter, center: Pos2, scale: f32, seconds: f32) {
    let phase = (seconds / 1.8).fract() * TAU;
    let angle = phase - TAU * 0.25;
    let spread = 0.26 + 0.96 * (1. - phase.cos());
    let radius = 20. * scale;
    let stroke = Stroke::new(3.6 * scale, Color32::WHITE);
    let point = |t: f32| center + egui::Vec2::angled(angle + t * spread) * radius;
    let arc = (0..=48).map(|i| point(i as f32 / 24. - 1.)).collect();
    p.add(Shape::line(arc, stroke));
    for end in [-1., 1.] {
        p.circle_filled(point(end), stroke.width * 0.5, stroke.color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_progress_never_rolls_back_or_finishes() {
        let mut previous = 0.;
        for second in 0..=10_000 {
            let value = progress(second as f32);
            assert!((previous..1.).contains(&value));
            previous = value;
        }
        assert_eq!(previous, 0.99);
    }

    #[test]
    fn both_update_screens_paint_and_reuse_the_apple_texture() {
        let ctx = Context::default();
        for (apple, second) in [(true, 0.), (true, 60.), (false, 1.7)] {
            let out = ctx.run(Default::default(), |ctx| paint(ctx, second, apple));
            assert!(!out.shapes.is_empty());
            if apple && second > 0. {
                assert!(out.textures_delta.set.is_empty());
            }
        }
    }
}
