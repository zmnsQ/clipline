//! Small reminder artwork in an 18-point design square.
use crate::art::{WHITE, rgb};
use egui::{Painter, Pos2, Shape, Stroke, emath::Rot2, vec2};

pub(crate) fn glyph(p: &Painter, c: Pos2, index: usize, scale: f32) {
    let at = |x, y| c + vec2(x, y) * scale;
    let dot = |x, y, r: f32, color| {
        p.circle_filled(at(x, y), r * scale, color);
    };
    let bar = |a: Pos2, b: Pos2, width: f32, color| {
        let w = width * scale;
        p.line_segment([a, b], Stroke::new(w, color));
        for end in [a, b] {
            p.circle_filled(end, w / 2., color);
        }
    };
    let fill = |points, color| {
        p.add(Shape::convex_polygon(points, color, Stroke::NONE));
    };
    // The curved tops of an umbrella and a setting sun share a silhouette.
    let dome = |w: f32, h: f32, y: f32, color| {
        let points = (0..=12)
            .map(|i| {
                let t = i as f32 * std::f32::consts::PI / 12.;
                at(-w * t.cos(), y - h * t.sin())
            })
            .collect();
        fill(points, color);
    };
    match index {
        0 => {
            fill(
                vec![
                    at(0., -8.8),
                    at(5.8, -0.9),
                    at(6.6, 2.),
                    at(5.7, 5.3),
                    at(3.3, 7.7),
                    at(0., 8.5),
                    at(-3.3, 7.7),
                    at(-5.7, 5.3),
                    at(-6.6, 2.),
                    at(-5.8, -0.9),
                ],
                rgb(0x16b5d6),
            );
            dot(-0.4, 2., 5.6, rgb(0x2fcbe4));
            bar(at(-3.8, 1.2), at(-2.3, -1.2), 1.9, WHITE);
        }
        1 => {
            let mint = rgb(0x19ac78);
            dot(0., -5.7, 2.55, mint);
            for side in [-1., 1.] {
                bar(at(0., 1.4), at(3.6 * side, 7.1), 2.9, rgb(0x128665));
                bar(at(0., -0.6), at(4.4 * side, -2.), 2.6, mint);
                bar(at(4.4 * side, -2.), at(7.1 * side, -5.7), 2.6, mint);
            }
            bar(at(0., -0.5), at(0., 2.), 4.4, mint);
        }
        2 => {
            let violet = rgb(0x795cdd);
            bar(at(-4., -5.7), at(-4., 4.), 5.9, violet);
            dot(-4., 4.3, 4.25, violet);
            bar(at(-4., -5.5), at(-4., 4.), 2.2, WHITE);
            dot(-4., 4.3, 2.1, WHITE);
            let blue = rgb(0x448ef1);
            bar(at(4.4, -5.7), at(4.4, 4.3), 2.4, blue);
            for x in [1.5, 7.3] {
                bar(at(x, 1.4), at(4.4, 4.4), 2.4, blue);
            }
        }
        3 => {
            let navy = rgb(0x3557b1);
            bar(at(0., -7.6), at(0., 5.), 2., navy);
            let hook = (0..=8)
                .map(|i| {
                    let t = i as f32 * std::f32::consts::PI / 8.;
                    at(-2.6 + 2.6 * t.cos(), 5. + 2.6 * t.sin())
                })
                .collect();
            p.add(Shape::line(hook, Stroke::new(2. * scale, navy)));
            dot(-5.2, 5., 1., navy);
            dome(8.75, 7.5, 0.5, rgb(0x397aec));
            dome(3.8, 7.5, 0.5, rgb(0x61bcff));
        }
        4 => {
            let cloud = rgb(0xf09527);
            dot(-4.6, -1.6, 3.95, cloud);
            dot(-0.3, -3.2, 5.35, cloud);
            dot(4.8, -1.4, 3.75, cloud);
            bar(at(-4.5, 0.), at(4.8, 0.), 4.6, cloud);
            fill(
                vec![at(0., -3.), at(4.5, -3.), at(0.4, 3.8), at(-4.4, 3.8)],
                rgb(0xffdb52),
            );
            fill(
                vec![at(-0.4, 1.), at(4.6, 1.), at(-2.6, 8.9)],
                rgb(0xffc120),
            );
        }
        5 => {
            let coral = rgb(0xf07142);
            for (x, y) in [(0., -1.), (-0.73, -0.68), (0.73, -0.68)] {
                bar(
                    at(x * 7., 1. + y * 7.),
                    at(x * 8.8, 1. + y * 8.8),
                    1.9,
                    coral,
                );
            }
            dome(5.8, 5.45, 1.3, rgb(0xffb12b));
            bar(at(-7.75, 1.5), at(7.75, 1.5), 2., coral);
            bar(at(-4.4, 5.), at(4.4, 5.), 1.9, rgb(0xff9952));
            bar(at(-1.8, 8.), at(1.8, 8.), 1.7, rgb(0xffb12b));
        }
        _ => {}
    }
}

pub(crate) fn bell(p: &Painter, c: Pos2, hot: f32) {
    let tilt = Rot2::from_angle(0.18 * hot.clamp(0., 1.));
    let at = |x, y| c + tilt * vec2(x, y);
    let amber = rgb(0xe58a16);
    p.circle_filled(at(0., -6.7), 1.7, amber);
    p.circle_filled(at(-hot, 5.7), 2.35, amber);
    let gold = rgb(0xffb62e);
    p.circle_filled(at(0., -1.3), 5.5, gold);
    p.add(Shape::convex_polygon(
        vec![at(-5.5, -1.3), at(5.5, -1.3), at(6.7, 4.1), at(-6.7, 4.1)],
        gold,
        Stroke::NONE,
    ));
    p.line_segment([at(-6.7, 4.), at(6.7, 4.)], Stroke::new(2.2_f32, amber));
    for x in [-6.7, 6.7] {
        p.circle_filled(at(x, 4.), 1.1, amber);
    }
    p.circle_filled(at(-2.3, -3.), 1.1, WHITE);
}
