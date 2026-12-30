//! Same keyline and soft tile for every tool, with individual hover gestures.
use super::*;

impl Tool {
    pub(super) fn color(self) -> Color32 {
        rgb(match self {
            Self::Focus => 0xef5350,
            Self::Wellness => 0xe7951c,
            Self::Icons => 0x397df0,
            Self::Ask(Confirm::Lid) => 0x269c91,
            Self::Ask(Confirm::Display) => 0x655ad8,
            Self::Storage => 0x2e89bd,
            Self::Ask(Confirm::Clean) => 0x10a78f,
            Self::Ask(Confirm::Update) => 0x8260e9,
        })
    }

    pub(super) fn symbol(self, p: &Painter, c: Pos2, hot: f32) {
        let at = |x, y| c + vec2(x, y);
        let bar = |x, y, w, h, rounding, ink| {
            p.rect_filled(Rect::from_center_size(at(x, y), vec2(w, h)), rounding, ink);
        };
        let color = self.color();
        let bg = mix(WHITE, color, 0.13 + hot * 0.05);
        let luminous = mix(color, WHITE, 0.27);
        bar(0., 0., 35., 35., 11, bg);
        match self {
            Self::Focus => tomato(p, c, 1.02 + 0.07 * hot, hot),
            Self::Wellness => {
                crate::wellness::bell(p, c, hot);
                for side in [-1., 1.] {
                    let offset = side * (9. + hot);
                    p.line_segment(
                        [at(offset, -3.), at(offset + side * 1.4, -0.5)],
                        Stroke::new(1.6_f32, color),
                    );
                    p.line_segment(
                        [at(offset, -6.), at(offset + side * 1.4, -3.5)],
                        Stroke::new(1.6_f32, luminous),
                    );
                }
            }
            Self::Storage => {
                // Compact external drive with blue top, front slot and status LED.
                bar(0., 1., 23., 18., 5, rgb(0x246296));
                bar(0., -1.5 - hot, 23., 15., 5, color);
                bar(0., -3. - hot, 21., 10., 3, luminous);
                bar(-3.4, 6., 9., 1.7, 1, white(230));
                p.circle_filled(at(7., 6.), 1.5, rgb(0x8bf1ca));
                icon(p, "download", at(0., -3. - hot), 11., WHITE);
            }
            Self::Ask(Confirm::Display) => {
                let y = -0.3 - hot * 1.3;
                p.circle_filled(at(-1., y), 9.7, color);
                p.circle_filled(at(3.8, y - 4.1), 8.5, bg);
                sparkle(p, at(6.5, -6. + hot), 3.5, rgb(0x9884fa));
                p.circle_filled(at(8.5, 3. + hot), 1.7, luminous);
            }
            Self::Ask(Confirm::Clean) => {
                bar(0., 2., 25., 16., 4, color);
                for y in [-2., 2.] {
                    for x in [-8., -4., 0., 4., 8.] {
                        bar(x, y, 2.4, 2.2, 1, WHITE);
                    }
                }
                bar(0., 6., 12., 1.8, 1, WHITE);
                sparkle(p, at(7., -8. - hot * 2.), 4., rgb(0xffac22));
                p.circle_filled(at(-4., -9.), 1.7, luminous);
            }
            Self::Ask(Confirm::Lid) => {
                let y = -1. - hot;
                bar(0., y, 22., 15., 3, color);
                bar(0., y, 18., 11., 2, rgb(0xecfdfa));
                bar(0., 8., 27., 2.7, 2, color);
                p.circle_filled(at(0., y), 4., color);
                p.circle_filled(at(2., y - 2.), 3.5, rgb(0xecfdfa));
            }
            Self::Icons | Self::Ask(Confirm::Update) => {
                bar(0., 6., 3., 6., 1, color);
                bar(0., 9., 12., 2.3, 1, color);
                bar(0., -2., 23., 15., 4, color);
                bar(0., -5.3, 19., 4.3, 2, mix(color, WHITE, 0.10));
                if self == Self::Icons {
                    for y in [-5., 0.] {
                        for x in [-7., -2.] {
                            bar(x, y, 3.2, 3.2, 1, white((245. - hot * 178.) as u8));
                        }
                    }
                } else {
                    bar(0., -2., 15., 2.6, 1, white(102));
                    let w = 7. + hot * 5.;
                    bar(-7.5 + w / 2., -2., w, 2.6, 1, WHITE);
                }
            }
        }
    }
}

fn sparkle(p: &Painter, c: Pos2, radius: f32, color: Color32) {
    for d in [Vec2::X, Vec2::Y] {
        p.line_segment(
            [c - d * radius, c + d * radius],
            Stroke::new(1.7_f32, color),
        );
    }
    p.circle_filled(c, 1.55, color);
}
