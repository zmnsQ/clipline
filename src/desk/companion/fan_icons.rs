//! Small, hand-drawn glyphs. Coordinates are in points about the centre of
//! a button, so the same artwork stays crisp at desktop and Retina scales.
use super::*;

pub(crate) fn draw(p: &Painter, glyph: &str, c: Pos2, scale: f32, hot: f32, press: f32) {
    let at = |x, y| c + vec2(x, y) * scale;
    let block = |x, y, w, h, rounding, color| {
        p.rect_filled(
            Rect::from_center_size(at(x, y), vec2(w, h) * scale),
            rounding,
            color,
        );
    };
    let dot = |x, y, radius: f32, color| {
        p.circle_filled(at(x, y), radius * scale, color);
    };
    match glyph {
        "panels-top-left" => {
            // A blue window, with a miniature sidebar and two paper tabs.
            block(0., 0.5, 19., 16., 4, rgb(0x316bdb));
            block(0., 0., 19., 15., 4, rgb(0x5697ff));
            block(0., 1.7, 15.5, 8.9, 2, WHITE);
            block(-5.1, 1.7, 3.3, 7., 1, rgb(0x9fc6ff));
            for x in [-5.9, -3.1] {
                dot(x, -5., 0.85, WHITE);
            }
            block(1.55, 0.1, 6., 1.65, 1, rgb(0x669bfa));
            block(0.9, 3.1, 4.7, 1.45, 1, rgb(0xffae58));
        }
        "scan" => {
            // Instant camera with a glass lens, flash and shutter button.
            block(-4., -6.4 - 0.65 * hot, 5.5, 3.8, 1, rgb(0x5065cd));
            block(0., 0.9, 19., 14.5, 4, rgb(0x495cc3));
            block(0., 0.1, 19., 13.6, 4, rgb(0x808df0));
            dot(0., 0.4, 5.15, WHITE);
            dot(0., 0.4, 3.6, rgb(0x485db8));
            dot(0.2, 1.15, 2.15, rgb(0x5ebde3));
            dot(-0.95, -0.9, 1.1, WHITE);
            dot(6.5, -3.6, 1.25, mix(rgb(0xffcf6c), WHITE, hot));
        }
        "sticky" => sticky(p, c, scale, hot, press),
        "paw" => {
            let shadow = rgb(0xdf557d);
            let pink = rgb(0xff84a1);
            play::paw(p, at(0., 0.7), scale, shadow);
            play::paw(p, at(0., -0.3), scale, pink);
            for (x, y) in [(-7.5, -2.1), (-3.3, -7.1), (2.3, -7.1), (6.5, -2.1)] {
                dot(x, y, 0.72, white(175));
            }
            dot(-1.7, 1.45, 1.1, white(158));
        }
        "tools" => toolbox(p, c, 0.85 * scale, hot - press),
        "ball" => {
            play::toy(p, c, scale * 9.4, 0.58 + hot * 0.83 + press * 0.44);
            dot(-3.9, -4.8, 1.65, white(200));
        }
        "line" => summon::glyph(p, c, scale, hot - press),
        "relay-contents" => contents(p, c, scale, hot, press),
        "relay-empty" => empty(p, c, scale, hot, press),
        _ => {
            // A sliding rail and its direction, readable in either state.
            let direction = if glyph == "chevron-down" { 1. } else { -1. };
            let color = rgb(0x526c9c);
            block(0., -6. * direction, 16.5, 2.45, 1, rgb(0x93a9cd));
            let y = (1.6 + hot * 1.2 - press) * direction;
            let a = at(-6., y - 2. * direction);
            let b = at(0., y + 3. * direction);
            let d = at(6., y - 2. * direction);
            p.add(Shape::line(vec![a, b, d], Stroke::new(2.9 * scale, color)));
            for tip in [a, d] {
                p.circle_filled(tip, 1.45 * scale, color);
            }
        }
    }
}

// The two sheets fan apart on hover and tuck together under the pointer.
fn contents(p: &Painter, c: Pos2, s: f32, hot: f32, press: f32) {
    let spread = hot * (1. - press);
    let tilt = emath::Rot2::from_angle(-0.12 - 0.15 * spread);
    let rear = |x, y| c + (vec2(-2.4 - 0.55 * spread, -1.7) + tilt * vec2(x, y)) * s;
    p.add(Shape::convex_polygon(
        vec![
            rear(-3.8, -7.6),
            rear(3.8, -7.6),
            rear(5.5, -7.),
            rear(6.2, -5.5),
            rear(6.2, 5.8),
            rear(4.6, 7.6),
            rear(-3.8, 7.6),
            rear(-5.5, 7.),
            rear(-6.2, 5.5),
            rear(-6.2, -5.5),
            rear(-5.5, -7.),
        ],
        rgb(0x6badff),
        Stroke::NONE,
    ));
    p.line_segment(
        [rear(-4., -6.1), rear(3., -6.1)],
        Stroke::new(1.05 * s, white(172)),
    );
    let at = |x, y| c + vec2(1.95 + 0.6 * spread + x, 1.4 - 0.75 * spread + y) * s;
    for (dy, color) in [(0.8, 0x5341bf), (0., 0x7965ed)] {
        p.rect_filled(
            Rect::from_center_size(at(0., dy), vec2(13.5, 15.3) * s),
            3,
            rgb(color),
        );
    }
    for (y, width, color) in [
        (-3.5, 5., rgb(0xffdf97)),
        (0., 8.1, WHITE),
        (3.4, 5.5 + 1.6 * spread, WHITE),
    ] {
        p.rect_filled(
            Rect::from_center_size(at(-4.05 + width / 2., y), vec2(width, 1.7) * s),
            1,
            color,
        );
    }
}

// The handle follows the lid as it hinges up from the left.
fn empty(p: &Painter, c: Pos2, s: f32, hot: f32, press: f32) {
    let at = |x, y| c + vec2(x, y) * s;
    for (dy, color) in [(0.8, 0xc93e61), (0., 0xf76583)] {
        p.add(Shape::convex_polygon(
            vec![
                at(-7.1, -3.8 + dy),
                at(7.1, -3.8 + dy),
                at(6.2, 6.1 + dy),
                at(5.5, 7.7 + dy),
                at(3.8, 8.3 + dy),
                at(-3.8, 8.3 + dy),
                at(-5.5, 7.7 + dy),
                at(-6.2, 6.1 + dy),
            ],
            rgb(color),
            Stroke::NONE,
        ));
    }
    for x in [-2.25, 2.25] {
        p.rect_filled(
            Rect::from_center_size(at(x, 2.3), vec2(1.85, 7.1) * s),
            1,
            white(239),
        );
    }
    let lift = hot * (1. - press);
    let tilt = emath::Rot2::from_angle(-0.165 * lift);
    let lid = |x: f32, y: f32| at(-6.7, -5.05 - 0.2 * lift) + tilt * vec2(x + 6.7, y) * s;
    let bar = |a: Pos2, b: Pos2, r: f32, color| {
        p.line_segment([a, b], Stroke::new(2. * r * s, color));
        for end in [a, b] {
            p.circle_filled(end, r * s, color);
        }
    };
    bar(lid(-2., -2.3), lid(2., -2.3), 1.45, rgb(0xd54167));
    bar(lid(-7.4, 0.), lid(7.4, 0.), 1.45, rgb(0xf05072));
    bar(lid(-6.8, -0.5), lid(5.8, -0.5), 0.45, white(155));
}

// The paper straightens and the corner lifts as the cursor approaches.
fn sticky(p: &Painter, c: Pos2, scale: f32, hot: f32, press: f32) {
    let tilt = emath::Rot2::from_angle(-0.10 * (1. - hot) + 0.035 * press);
    let at = |x, y| c + tilt * vec2(x, y) * scale;
    let fold = 3.8 - 1.65 * hot + 0.8 * press;
    let paper = |dy: f32| {
        vec![
            at(-6.5, -9. + dy),
            at(6.5, -9. + dy),
            at(8.4, -8.4 + dy),
            at(9., -6.5 + dy),
            at(9., fold + dy),
            at(fold, 9. + dy),
            at(-6.5, 9. + dy),
            at(-8.4, 8.4 + dy),
            at(-9., 6.5 + dy),
            at(-9., -6.5 + dy),
            at(-8.4, -8.4 + dy),
        ]
    };
    p.add(Shape::convex_polygon(
        paper(0.9),
        rgb(0xd59114),
        Stroke::NONE,
    ));
    p.add(Shape::convex_polygon(
        paper(0.),
        rgb(0xffd449),
        Stroke::NONE,
    ));
    p.line_segment(
        [at(-6., -7.7), at(6., -7.7)],
        Stroke::new(scale, white(164)),
    );
    for (y, end) in [(-3., 5.), (0.8, 1.)] {
        p.line_segment(
            [at(-5., y), at(end, y)],
            Stroke::new(1.7 * scale, rgb(0xa55e12)),
        );
    }
    // A narrow amber seam below the pale reverse of the sheet.
    for (edge, color) in [(fold - 0.95, 0xe6a227), (fold, 0xfff7ca)] {
        p.add(Shape::convex_polygon(
            vec![
                at(9., fold),
                at(fold, 9.),
                at(edge, edge + 1.25),
                at(edge + 1.25, edge),
            ],
            rgb(color),
            Stroke::NONE,
        ));
    }
}

// The lid and handle lift together as the pointer arrives.
fn toolbox(p: &Painter, c: Pos2, s: f32, hot: f32) {
    let at = |x, y| c + vec2(x, y) * s;
    let handle = Rect::from_center_size(at(0., -6.8 - hot * 1.5), vec2(9., 5.) * s);
    p.rect_stroke(
        handle,
        2,
        Stroke::new(2.6 * s, rgb(0xa64d33)),
        StrokeKind::Middle,
    );
    p.rect_filled(
        Rect::from_center_size(at(0., 2.), vec2(21., 13.5) * s),
        3,
        rgb(0xe16a3a),
    );
    p.rect_filled(
        Rect::from_center_size(at(0., -2.5 - hot), vec2(22., 8.5) * s),
        2,
        rgb(0xff9852),
    );
    for x in [-5.5, 5.5] {
        p.rect_filled(
            Rect::from_center_size(at(x, 1.), vec2(3., 5.) * s),
            1,
            WHITE,
        );
    }
}

/// Shared artwork for the small picker actions and their detail pages.
#[derive(Clone, Copy)]
pub(in crate::desk::companion) enum Badge {
    Summon,
    Jump,
    Sleep,
    PetPin,
    LinePin,
    Quota,
    Metrics,
    Tools,
    Close,
    Back,
    Next,
}

impl Badge {
    pub(in crate::desk::companion) fn draw(self, p: &Painter, c: Pos2, size: f32, hot: f32) {
        let s = size / 32.;
        let at = |x, y| c + vec2(x, y) * s;
        let bg = rgb(match self {
            Self::Summon | Self::LinePin => 0xd7f7ef,
            Self::Jump => 0xffe7d7,
            Self::Sleep => 0xebe5ff,
            Self::PetPin => 0xdcecff,
            Self::Quota => 0xe8e6ff,
            Self::Metrics => 0xdbeeff,
            Self::Tools => 0xffe8d6,
            _ => 0xe6edf6,
        });
        let bg = mix(bg, WHITE, 0.5 * hot);
        p.circle_filled(c, size * 0.5, bg);
        let rope = |ink| {
            let line = (-6..=6)
                .map(|i| {
                    let x = i as f32 / 6.;
                    at(x * 11.4, 8.6 - x * x * (3. + hot))
                })
                .collect();
            p.add(Shape::line(line, Stroke::new(2.3 * s, ink)));
        };
        match self {
            Self::Summon => summon::glyph(p, c, 1.19 * s, hot),
            Self::Jump => {
                rope(rgb(0xd58c45));
                let paw = at(0.6, -1.7 - 1.8 * hot);
                play::paw(p, paw + vec2(0., s), s, rgb(0xdf5844));
                play::paw(p, paw, s, rgb(0xff8054));
                p.circle_filled(paw + vec2(-1.7, 1.6) * s, s, white(184));
            }
            Self::Sleep => {
                rope(rgb(0x8065cc));
                let moon = at(-1.8, -1.4 - hot);
                p.circle_filled(moon, 8.4 * s, rgb(0x8564e9));
                p.circle_filled(moon + vec2(3.6, -3.5) * s, 7.3 * s, bg);
                let star = at(5.2, -5.);
                let k = s * (1. + hot * 0.22);
                for d in [Vec2::X, Vec2::Y] {
                    let v = d * 4.8 * k;
                    p.line_segment([star - v, star + v], Stroke::new(2.3 * k, rgb(0xffab26)));
                }
                p.circle_filled(star, 2.35 * k, rgb(0xffbb26));
            }
            Self::PetPin => {
                let head = at(1.8, -1.8 - 1.15 * hot);
                p.line_segment([at(-8., 10.), head], Stroke::new(2.9 * s, rgb(0x466498)));
                p.circle_filled(head + vec2(0., 1.3 * s), 8.4 * s, rgb(0x2964c9));
                p.circle_filled(head, 8.4 * s, rgb(0x5299ff));
                play::paw(p, head, 0.65 * s, WHITE);
            }
            Self::LinePin => {
                rope(rgb(0x468886));
                let pin = at(0., -2.2 - hot * 1.45);
                p.line_segment([pin, at(0., 8.)], Stroke::new(2.6 * s, rgb(0x426f76)));
                for (offset, width, height, color) in [
                    (-1., 8., 10., 0x13a995),
                    (-6., 13., 5., 0x2ac9ad),
                    (3., 16., 4.5, 0x079282),
                ] {
                    let r =
                        Rect::from_center_size(pin + vec2(0., offset * s), vec2(width, height) * s);
                    p.rect_filled(r, 2, rgb(color));
                }
                p.circle_filled(pin + vec2(-2.9, -6.1) * s, 1.2 * s, white(186));
            }
            Self::Tools => toolbox(p, c, s, hot),
            Self::Metrics => {
                let ripple = vec![
                    at(-10., 1.),
                    at(-6., 1.),
                    at(-3., -7. - hot * 2.),
                    at(2., 7.),
                    at(5., -2.),
                    at(7., 1.),
                    at(10., 1.),
                ];
                p.add(Shape::line(ripple, Stroke::new(2.6 * s, rgb(0x3477eb))));
            }
            Self::Quota => {
                let start = -std::f32::consts::FRAC_PI_2 + 0.35 * hot;
                for (radius, sweep, color) in [(10., 4.95, 0x7762ee), (5.35, 3.95, 0x15b99d)] {
                    let point = |i| c + Vec2::angled(start + sweep * i as f32 / 30.) * (radius * s);
                    let line = (0..=30).map(point).collect();
                    p.add(Shape::line(line, Stroke::new(3.4 * s, rgb(color))));
                    for tip in [0, 30] {
                        p.circle_filled(point(tip), 1.7 * s, rgb(color));
                    }
                }
                p.circle_filled(at(-6., -7.7), 2.25 * s, rgb(0xffad46));
            }
            Self::Close | Self::Back | Self::Next => {
                let stroke = Stroke::new(2.65 * s, mix(SUB, BLUE, hot));
                if matches!(self, Self::Close) {
                    for dx in [-5.4, 5.4] {
                        p.line_segment([at(-dx, -5.4), at(dx, 5.4)], stroke);
                    }
                } else {
                    let sign = if matches!(self, Self::Back) { -1. } else { 1. };
                    p.add(Shape::line(
                        vec![
                            at(-2.7 * sign, -6.),
                            at(3.5 * sign, 0.),
                            at(-2.7 * sign, 6.),
                        ],
                        stroke,
                    ));
                }
            }
        }
    }
}
