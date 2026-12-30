//! A hanging sweep control. Its attachment and the right end of the
//! countdown stay in place when the capsule unfolds towards the left.
use crate::{
    art::{WHITE, bold, font, rgb},
    motion::{fade, mix},
    platform::desktop,
};
use egui::*;
use std::{
    f32::consts::{FRAC_PI_2, PI, TAU},
    time::Duration,
};

const RADIUS: f32 = 20.;
const EXTEND: f32 = 72.;

fn pill(anchor: Pos2, clip: Rect, s: f32, open: f32) -> Rect {
    let radius = RADIUS * s;
    let width = (2. * RADIUS + EXTEND * open) * s;
    let right = (anchor.x + radius).clamp(
        (clip.left() + width + 3.).min(clip.right() - 3.),
        clip.right() - 3.,
    );
    // Leave the cord itself free for a tug, even at the smallest rope scale.
    let top = anchor.y + 8. + 2. * s;
    Rect::from_min_size(pos2(right - width, top), vec2(width, 2. * radius))
}

fn inside(rect: Rect, pos: Pos2) -> bool {
    let radius = rect.height() * 0.5;
    let x = rect.left() + radius;
    let nearest = pos.x.clamp(x, (rect.right() - radius).max(x));
    pos.distance_sq(pos2(nearest, rect.center().y)) <= radius * radius
}

// Short strokes with round caps are also used for the wood grain and binding.
fn stroke(p: &Painter, a: Pos2, b: Pos2, width: f32, color: Color32) {
    p.line_segment([a, b], Stroke::new(width, color));
    for tip in [a, b] {
        p.circle_filled(tip, width * 0.5, color);
    }
}

fn sparkle(p: &Painter, c: Pos2, size: f32, color: Color32) {
    for i in 0..4 {
        let turn = emath::Rot2::from_angle(i as f32 * FRAC_PI_2);
        let at = |x, y| c + turn * vec2(x, y) * size;
        p.add(Shape::convex_polygon(
            vec![c, at(0., -1.), at(0.27, -0.27), at(1., 0.)],
            color,
            Stroke::NONE,
        ));
    }
}

fn broom(p: &Painter, center: Pos2, s: f32, hot: f32, sweep: f32) {
    // Rotate around the wrapped neck. The straws splay slightly as they sweep.
    let turn = emath::Rot2::from_angle(0.69 - hot * 0.12 + sweep * 0.32);
    let at = |x, y| center + turn * vec2(x, y) * s;
    let line = |x, y, u, v, w: f32, color| stroke(p, at(x, y), at(u, v), w * s, rgb(color));
    line(0., -13., 0., 2., 4.6, 0x985331);
    line(-0.25, -13., -0.25, 1.5, 3.3, 0xe8914f);
    line(-0.85, -12., -0.85, -4., 1.05, 0xffcea0);
    line(0., -13.5, 0., -11., 4.8, 0xf46c64);
    let flare = sweep.abs();
    let fan = |dx: f32, dy: f32, ink| {
        let mut points = vec![at(-3.7 + dx, -0.4 + dy), at(3.7 + dx, -0.4 + dy)];
        for i in -5..=5 {
            let f = i as f32 / 5.;
            points.push(at(dx - f * (9. + flare), dy + 14.2 - 2.55 * f * f));
        }
        p.add(Shape::convex_polygon(points, rgb(ink), Stroke::NONE));
    };
    fan(0., 0.9, 0xc87922);
    fan(0., 0., 0xffb334);
    for (i, color) in [
        (0.77, 0xed8c20),
        (0.4, 0xffd34f),
        (0., 0xffdf72),
        (-0.4, 0xffe491),
        (-0.75, 0xffcd44),
    ] {
        line(
            i * 3.7,
            3.1,
            i * (8.5 + flare),
            12.9 - 2.5 * i * i,
            1.9,
            color,
        );
    }
    line(-3.4, 1., 3.4, 1., 5., 0x177d81);
    line(-3.4, 0.35, 3.4, 0.35, 4.4, 0x28c2af);
    line(-3.6, -0.5, 0.45, -0.5, 1.15, 0xa1f5da);
    sparkle(
        p,
        center + vec2(-8.5, -8.) * s,
        (3.6 + hot + sweep) * s,
        rgb(0x35bdaa),
    );
    sparkle(
        p,
        center + vec2(10., 6.) * s,
        (2.5 + hot - sweep) * s,
        rgb(0xff9a30),
    );
}

fn timer(p: &Painter, r: Rect, s: f32, seconds: f32, hot: f32) {
    let remaining = seconds.ceil().clamp(1., 10.);
    let c = r.right_center() - vec2(RADIUS * s, 0.);
    let accent = if remaining <= 3. {
        rgb(0xf07a37)
    } else {
        rgb(0x147f85)
    };
    let radius = (12.9 + 0.6 * hot) * s;
    let width = s * 2.2;
    p.circle_stroke(c, radius, Stroke::new(width, mix(WHITE, accent, 0.15)));
    let arc = (0..=36)
        .map(|j| c + Vec2::angled(-FRAC_PI_2 + TAU * (j as f32 / 36.) * (remaining / 10.)) * radius)
        .collect();
    p.add(Shape::line(arc, Stroke::new(width, accent)));
    p.text(
        c,
        Align2::CENTER_CENTER,
        remaining as u8,
        bold(13. * s),
        accent,
    );
    let arrow = c - vec2((71. + hot) * s, 0.);
    crate::art::icon(p, "undo-2", arrow, 18. * s, rgb(0x178881));
    p.text(
        c - vec2(43. * s, 0.),
        Align2::CENTER_CENTER,
        "撤销",
        bold(14. * s),
        rgb(0x19435a),
    );
}

fn caption(p: &Painter, button: Rect, s: f32, count: usize, alpha: f32) -> Rect {
    let mut p = p.clone();
    p.multiply_opacity(alpha);
    let s = s.clamp(0.92, 1.);
    let title = p.layout_no_wrap(format!("清空晾衣绳 · {count} 张"), bold(13. * s), WHITE);
    let detail = p.layout_no_wrap(
        "全部页面 · 含收藏".to_owned(),
        font(11.5 * s),
        rgb(0xbdd2e9),
    );
    let size = vec2(title.size().x.max(detail.size().x) + 24. * s, 47. * s);
    let clip = p.clip_rect().shrink(4.);
    let x = button.left() - (8. + 4. * alpha) * s - size.x;
    let min =
        pos2(x, button.center().y - size.y * 0.5).clamp(clip.min, (clip.max - size).max(clip.min));
    let r = Rect::from_min_size(min, size);
    let ink = rgb(0x25384e);
    p.rect_filled(r, 12, ink);
    let edge = r.right_center();
    p.add(Shape::convex_polygon(
        vec![
            edge - vec2(1., 5.),
            edge + vec2(5., 0.),
            edge + vec2(-1., 5.),
        ],
        ink,
        Stroke::NONE,
    ));
    for (text, dy) in [(title, -8.5), (detail, 8.5)] {
        p.galley(
            r.center() + vec2(0., dy * s) - text.size() * 0.5,
            text,
            WHITE,
        );
    }
    r.expand2(vec2(5., 0.))
}

pub(super) fn show(
    ui: &Ui,
    anchor: Pos2,
    scale: f32,
    count: usize,
    undo: Option<f32>,
    enabled: bool,
) -> (bool, Rect) {
    let ctx = ui.ctx();
    let id = ui.id().with(("sweep", ctx.viewport_id()));
    let s = scale.clamp(0.84, 1.12);
    let pending = undo.is_some();
    let open_id = id.with("open");
    let pass = ctx.cumulative_pass_nr();
    let last = ctx.data(|d| d.get_temp::<(u64, f32)>(id));
    // Empty ropes omit the whole control after expiry. A new card might
    // arrive hours later: don't replay a stale Undo animation over it.
    if !pending && last.is_some_and(|(prev, _)| prev + 1 < pass) {
        ctx.animate_bool_with_time(open_id, false, 0.);
    }
    let open = fade(ctx, open_id, pending, 0.22);
    let clip = ui.clip_rect();
    let r = pill(anchor, clip, s, open);
    if !r.intersects(clip) {
        return (false, Rect::NOTHING);
    }
    // Distinct ids prevent a held Undo from becoming a destructive click
    // when its deadline expires under the pointer.
    let live = enabled && ui.is_enabled() && undo.map_or(count > 0 && open == 0., |v| v > 0.);
    let response = ui.interact(
        r,
        id.with(pending),
        if live { Sense::click() } else { Sense::hover() },
    );
    let transform = ctx
        .layer_transform_to_global(ui.layer_id())
        .unwrap_or_default();
    let pointer = ctx
        .input(|i| i.pointer.interact_pos())
        .map(|v| transform.inverse() * v);
    let over = live && response.hovered() && pointer.is_some_and(|point| inside(r, point));
    if over {
        ctx.set_cursor_icon(CursorIcon::PointingHand);
    }
    let hot = fade(ctx, id.with("hot"), over, 0.16);
    let down = fade(
        ctx,
        id.with("down"),
        live && response.is_pointer_button_down_on(),
        0.075,
    );
    let t = fade(ctx, id.with("swing"), over && !pending, 0.41);
    let sweep = (TAU * t).sin() * (PI * t).sin();
    let cropped = desktop::clips_drawing();
    let p = ui.painter();
    let center = r.right_center() - vec2(RADIUS * s, 0.);
    let hook = pos2(center.x, r.top() + 3. * s);
    stroke(p, anchor, hook, 3.3 * s, rgb(0xa36432));
    stroke(
        p,
        anchor - vec2(0.5 * s, 0.),
        hook - vec2(0.5 * s, 0.),
        1.4 * s,
        rgb(0xffd398),
    );
    p.circle_stroke(anchor, 3.2 * s, Stroke::new(1.7 * s, rgb(0xc38243)));
    p.circle_filled(anchor, 1.7 * s, rgb(0xffdda6));
    let body = r.shrink((1.6 * down - 0.6 * hot) * s);
    let round = (body.height() * 0.5).round() as u8;
    if !cropped {
        let shadow = Shadow {
            offset: [0, 3],
            blur: 9,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(16, 39, 62, 55),
        };
        p.add(shadow.as_shape(body, round));
    }
    let fill = mix(rgb(0xfffbef), rgb(0xeffffb), open);
    p.rect_filled(body, round, mix(WHITE, fill, 0.65 + hot * 0.35));
    p.rect_stroke(
        body,
        round,
        Stroke::new(1.45 * s, mix(WHITE, rgb(0x8bd8ca), hot)),
        StrokeKind::Inside,
    );
    if open < 1. {
        let mut brush = p.clone();
        brush.multiply_opacity((1. - open) * if count > 0 { 1. } else { 0.44 });
        broom(
            &brush,
            center,
            s * (1. + 0.05 * hot - 0.09 * down),
            hot,
            sweep,
        );
    }
    if let Some(seconds) = undo.filter(|t| *t > 0.) {
        // Sleep until the next countdown tick except during a transition.
        ctx.request_repaint_after(Duration::from_secs_f32(
            (seconds - seconds.ceil() + 1.).max(0.001),
        ));
    }
    if open > 0. {
        let seconds = undo.or_else(|| last.map(|(_, n)| n)).unwrap_or(0.);
        ctx.data_mut(|d| d.insert_temp(id, (pass, seconds)));
        let mut timer_p = p.with_clip_rect(r);
        timer_p.multiply_opacity(open);
        timer(&timer_p, r, s, seconds, hot);
    } else if last.is_some() {
        ctx.data_mut(|d| d.remove::<(u64, f32)>(id));
    }
    let mut hits = if cropped {
        r.expand(1.)
            .union(Rect::from_center_size(anchor, Vec2::splat(9. * s)))
    } else {
        r
    };
    let hint = fade(ctx, id.with("caption"), over && !pending, 0.11);
    if !pending && count > 0 && hint > 0. {
        let tip = caption(p, r, s, count, hint);
        if cropped {
            hits = hits.union(tip);
        }
    }
    // A movement after release can be batched into the same frame. Test
    // the release itself, not the final pointer position in that frame.
    let fired = live
        && response.clicked()
        && ui.input(|i| {
            let release = i.events.iter().rev().find_map(|event| match event {
                Event::PointerButton {
                    pos,
                    pressed: false,
                    button: PointerButton::Primary,
                    ..
                } => Some(*pos),
                _ => None,
            });
            release.is_none_or(|pos| inside(r, transform.inverse() * pos))
        });
    (fired, transform * hits.intersect(clip))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdown_expands_left_without_moving_the_hook_or_blocking_the_rope() {
        for width in [620., 850., 1440.] {
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(width, 220.));
            for s in [0.84, 1., 1.12] {
                let anchor = pos2(width - 32. * s, 29.);
                let start = pill(anchor, screen, s, 0.);
                for t in [0., 0.4, 1.] {
                    let body = pill(anchor, screen, s, t);
                    assert!(screen.contains_rect(body));
                    assert_eq!(body.right(), start.right());
                    assert!(body.top() > anchor.y + 6.5);
                    assert!(inside(body, start.center()));
                    assert!(!inside(body, body.left_top() + Vec2::splat(1.)));
                }
            }
        }
    }

    #[test]
    fn an_empty_rope_does_not_replay_the_previous_timer_on_a_new_card() {
        let ctx = Context::default();
        crate::art::init(&ctx);
        let draw = |time, undo| {
            let mut bounds = Rect::NOTHING;
            let _ = ctx.run(
                RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        bounds = show(ui, pos2(410., 30.), 1., 1, undo, true).1;
                    });
                },
            );
            bounds.width()
        };
        assert!(draw(1., Some(0.3)) > 100.);
        let _ = ctx.run(
            RawInput {
                time: Some(1.3),
                ..Default::default()
            },
            |_| {},
        );
        assert!(draw(50., None) < 50.);
    }

    #[test]
    fn clear_and_undo_have_separate_press_owners_even_without_animations() {
        let ctx = Context::default();
        crate::art::init(&ctx);
        crate::motion::set_enabled(&ctx, false);
        let frame = |count, undo, enabled, events| {
            let mut hit = false;
            let _ = ctx.run(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        hit = show(ui, pos2(410., 30.), 1., count, undo, enabled).0;
                    });
                },
            );
            hit
        };
        let event = |x, pressed| Event::PointerButton {
            pos: pos2(x, 60.),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let click = |x| vec![event(x, true), event(x, false)];
        frame(7, None, true, vec![]);
        assert!(frame(7, None, true, click(410.)));
        frame(0, Some(9.8), true, vec![]);
        assert!(frame(0, Some(9.5), true, click(343.)));
        assert!(!frame(0, Some(9.4), true, vec![event(343., true)]));
        assert!(frame(
            0,
            Some(9.3),
            true,
            vec![event(343., false), Event::PointerMoved(pos2(40., 160.))]
        ));
        assert!(!frame(1, Some(0.05), true, vec![event(410., true)]));
        assert!(!frame(1, None, true, vec![event(410., false)]));
        assert!(!frame(0, None, true, click(410.)));
        assert!(!frame(7, None, false, click(410.)));
    }
}
