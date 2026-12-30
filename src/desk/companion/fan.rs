//! The fan lives in pet coordinates in either desktop window. Only the
//! individual circles are added to the native input mask.
use super::*;
#[path = "fan_icons.rs"]
mod icons;
pub(super) use icons::Badge;

pub(super) const COUNT: usize = 7;
pub(super) const STICKY: usize = 2;
pub(super) const BALL: usize = 4;
const REACH: f32 = 94.;
const OUTER: f32 = 148.;
const RADIUS: f32 = 16.5;
const ACCENTS: [u32; COUNT] = [
    0x438aff, 0x8180ef, 0xffbe28, 0xff7f9c, 0xff974f, 0x19ae95, 0x7793c3,
];

#[derive(Clone, Copy)]
pub(super) struct Bubble {
    pub(super) center: Pos2,
    radius: f32,
    pub(super) alpha: f32,
}

impl Bubble {
    fn bounds(self) -> Rect {
        Rect::from_center_size(self.center, Vec2::splat(2. * self.radius))
    }

    // Use the very same pixel-aligned rows for both native windows. If an
    // edge were fractional, each window could round it outwards and claim
    // the same pixel on Windows or X11.
    fn rows(self, density: f32) -> impl Iterator<Item = Rect> {
        let c = self.center * density;
        let r = self.radius * density;
        let top = (c.y - r).round() as i32;
        let bottom = (c.y + r).round() as i32;
        (top..bottom).map(move |y| {
            let y = y as f32;
            let half = (r * r - (y + 0.5 - c.y).powi(2)).max(0.).sqrt();
            Rect::from_min_max(
                pos2((c.x - half).round(), y) / density,
                pos2((c.x + half).round(), y + 1.) / density,
            )
        })
    }

    pub(super) fn contains(self, p: Pos2) -> bool {
        // A circle doesn't need a shrunken bounding rect. Its edges can
        // round past each other at fractional desktop coordinates.
        self.alpha > 0.001 && self.center.distance_sq(p) <= self.radius * self.radius
    }

    pub(super) fn draw(
        self,
        ui: &Ui,
        i: usize,
        glyph: &str,
        selected: bool,
        hits: &mut Vec<Rect>,
    ) -> Response {
        let r = self.bounds();
        let ctx = ui.ctx();
        hits.extend(self.rows(ctx.pixels_per_point()));
        let sense = if i == BALL {
            Sense::click_and_drag()
        } else {
            Sense::click()
        };
        let cursor = if i == BALL {
            CursorIcon::Grab
        } else {
            CursorIcon::PointingHand
        };
        let res = ui
            .interact(r, ui.id().with(i), sense)
            .on_hover_cursor(cursor);
        let hot = hover(ctx, res.id.with("hot"), res.hovered());
        let active = motion::fade(ctx, res.id.with("active"), selected, 0.16);
        let press = motion::fade(
            ctx,
            res.id.with("press"),
            res.is_pointer_button_down_on(),
            0.08,
        );
        let mut p = ui.painter().clone();
        p.multiply_opacity(self.alpha);
        let accent = rgb(ACCENTS[i]);
        let fill = mix(WHITE, accent, 0.055 + 0.085 * hot + 0.15 * active);
        let radius = self.radius - press * 1.45;
        let center = self.center + vec2(0., press * 0.65);
        if !desktop::clips_drawing() {
            p.add(
                Shadow {
                    offset: [0, 3],
                    blur: 9,
                    spread: 0,
                    color: Color32::from_rgba_unmultiplied(14, 34, 65, 57),
                }
                .as_shape(r, radius.round() as u8),
            );
        }
        p.circle_filled(center, radius, mix(fill, accent, 0.24 + 0.18 * hot));
        p.circle_filled(center - vec2(0., 0.85), radius - 0.95, fill);
        p.circle_stroke(
            center,
            radius - 0.7,
            Stroke::new(
                1.25_f32,
                mix(WHITE, accent, (0.35 * hot + 0.64 * active).min(1.)),
            ),
        );
        let c = center - vec2(0., hot * 0.8);
        let size =
            (radius / RADIUS) * (1. + hot * 0.07 + (active * std::f32::consts::PI).sin() * 0.08);
        icons::draw(&p, glyph, c, size, hot, press);
        res
    }
}

// Keep the caption away from the face, neighbouring controls and the
// path to them. The native window can clip an ordinary egui tooltip.
pub(super) fn caption(ui: &Ui, origin: Pos2, text: String, hits: &mut Vec<Rect>) {
    let p = ui.painter();
    let galley = p.layout_no_wrap(text, font(12.5), WHITE);
    let size = galley.size() + vec2(22., 11.);
    let screen = ui.max_rect().shrink(6.);
    let left =
        (origin.x - size.x / 2.).clamp(screen.left(), (screen.right() - size.x).max(screen.left()));
    let r = Rect::from_min_size(pos2(left, origin.y + 76.), size);
    if desktop::clips_drawing() {
        rounded_hits(hits, r, 12., ui.ctx().pixels_per_point());
    }
    p.rect_filled(r, 12, rgb(0x22334d).gamma_multiply(0.91));
    p.galley(r.min + vec2(11., 5.5), galley, WHITE);
}

#[derive(Clone, Copy)]
pub(super) struct Fan {
    origin: Pos2,
    reach: f32,
    pub(super) buttons: [Bubble; COUNT],
}

impl Fan {
    // Centre first, then each pair opens out from the ears. A single
    // reversible progress value also handles interrupted fade-outs.
    #[cfg(test)]
    pub(super) fn new(origin: Pos2, progress: f32) -> Self {
        Self::at(origin, progress, 0.)
    }
    pub(super) fn at(origin: Pos2, progress: f32, expanded: f32) -> Self {
        let extent = egui::lerp(REACH..=OUTER, expanded);
        let buttons = std::array::from_fn(|i| {
            let offset = i as f32 - (COUNT - 1) as f32 * 0.5;
            let angle = (offset * 23.).to_radians();
            let delay = offset.abs() * 0.055;
            let t = ((progress - delay) / (1. - delay)).clamp(0., 1.);
            let spring = (std::f32::consts::PI * t).sin() * t;
            let reach = extent - (21. - 17. * expanded) * (1. - ease_out(t)) + 3.5 * spring;
            Bubble {
                center: origin + vec2(angle.sin(), -angle.cos()) * reach,
                radius: RADIUS * (0.66 + 0.34 * ease_out(t)) + spring,
                alpha: smooth(t * 1.45),
            }
        });
        Self {
            origin,
            reach: extent,
            buttons,
        }
    }
}

#[derive(Default)]
pub(in crate::desk) struct Toolbar {
    pub(super) visible: Option<Fan>,
    pub(super) leaving: Option<f64>,
    pub(in crate::desk) parked: Option<Pos2>,
}

impl Toolbar {
    pub(in crate::desk) fn is_open(&self) -> bool {
        self.visible.is_some()
    }

    // A separately pinned or summoned line can cross the unpinned pet's
    // controls. Only yield those circles, never the whole hover corridor.
    pub(in crate::desk) fn yield_buttons(&self, hits: &mut Vec<Rect>, ctx: &Context) {
        use eframe::{
            egui_glow,
            glow::{self, HasContext as _},
        };
        let cuts = self.exclude_buttons(hits, ctx.pixels_per_point());
        if cuts.is_empty() || desktop::clips_drawing() {
            return;
        }
        // macOS and composited X11 keep visual and input masks separate.
        // Clear only the line pixels handed over to the other window.
        let callback = egui_glow::CallbackFn::new(move |mut info, painter| {
            let gl = painter.gl();
            for &cut in &cuts {
                info.clip_rect = cut;
                let px = info.clip_rect_in_pixels();
                // SAFETY: eframe calls us on the current GL context with
                // scissoring enabled and the app's transparent clear color.
                // Its painter resets the clip before the next primitive.
                unsafe {
                    gl.scissor(px.left_px, px.from_bottom_px, px.width_px, px.height_px);
                    gl.clear(glow::COLOR_BUFFER_BIT);
                }
            }
        });
        ctx.layer_painter(LayerId::new(Order::Middle, Id::new("fan-cut")))
            .add(PaintCallback {
                rect: ctx.screen_rect(),
                callback: std::sync::Arc::new(callback),
            });
    }

    fn exclude_buttons(&self, hits: &mut Vec<Rect>, density: f32) -> Vec<Rect> {
        let mut cuts = Vec::new();
        let Some(fan) = self.visible else { return cuts };
        for button in fan.buttons.into_iter().filter(|b| b.alpha > 0.001) {
            let bounds = button.bounds();
            for i in (0..hits.len()).rev() {
                if !bounds.intersects(hits[i]) {
                    continue;
                }
                let mut rest = hits.swap_remove(i);
                for row in button.rows(density) {
                    let cut = rest.intersect(row);
                    if !cut.is_positive() {
                        continue;
                    }
                    cuts.push(cut);
                    let (above, below) = rest.split_top_bottom_at_y(cut.top());
                    let (band, tail) = below.split_top_bottom_at_y(cut.bottom());
                    let (left, _) = band.split_left_right_at_x(cut.left());
                    let (_, right) = band.split_left_right_at_x(cut.right());
                    hits.extend([above, left, right].into_iter().filter(Rect::is_positive));
                    rest = tail;
                }
                if rest.is_positive() {
                    hits.push(rest);
                }
            }
        }
        cuts
    }

    pub(in crate::desk) fn contains(&self, p: Pos2) -> bool {
        self.visible
            .is_some_and(|fan| fan.buttons.iter().any(|b| b.contains(p)))
    }

    // Only an already open fan may stay open in the space between buttons.
    // This hover corridor is never a native input region.
    fn crossing(&self, p: Pos2) -> bool {
        self.visible.is_some_and(|fan| {
            let delta = p - fan.origin;
            delta.y <= 6. && delta.length_sq() <= (fan.reach + RADIUS + 5.).powi(2)
        })
    }

    pub(super) fn reveal(&mut self, now: f64, over_body: bool, pointer: Option<Pos2>) -> bool {
        // A repaint without a cursor sample (e.g. when changing the pet's
        // window level) is not evidence that the pointer left.
        self.parked = pointer.or(self.parked).filter(|p| self.contains(*p));
        if self.parked.is_some() || over_body || pointer.is_some_and(|p| self.crossing(p)) {
            self.leaving = None;
            true
        } else if self.visible.is_some() {
            now < *self.leaving.get_or_insert(now + 0.26)
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_line_yields_only_the_visible_pixels_of_the_rear_buttons() {
        let origin = pos2(1332., 122.);
        let line = [
            rect(1210., 26., 121., 13.),
            rect(1328., 24., 111., 13.),
            rect(1215., 55., 77., 91.),
        ];
        let owns = |regions: &[Rect], p: Pos2| {
            regions
                .iter()
                .any(|r| p.x >= r.left() && p.x < r.right() && p.y >= r.top() && p.y < r.bottom())
        };
        for density in [1., 1.25, 1.5, 2.] {
            for progress in [0., 0.1, 0.5, 1.] {
                let menu = Toolbar {
                    visible: Some(Fan::new(origin, progress)),
                    ..Default::default()
                };
                let mut remaining = line.to_vec();
                let cuts = menu.exclude_buttons(&mut remaining, density);
                assert!(remaining.iter().all(Rect::is_positive));
                for y in (22..110).step_by(2) {
                    for x in 1209..1440 {
                        let pixel = (pos2(x as f32, y as f32) * density).floor();
                        let p = (pixel + Vec2::splat(0.5)) / density;
                        assert_eq!(owns(&cuts, p), owns(&line, p) && menu.contains(p));
                        assert_eq!(
                            owns(&remaining, p),
                            owns(&line, p) && !menu.contains(p),
                            "{p:?} at {density}x, progress {progress}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn fractional_desktop_positions_remain_safe_through_the_entire_fan_animation() {
        for y in [145.003, 155., 409., 921.] {
            let cat = pos2(1200., y);
            for step in 0..=1000 {
                let fan = Fan::new(cat, step as f32 / 1000.);
                let bar = Toolbar {
                    visible: Some(fan),
                    ..Default::default()
                };
                assert!(!bar.contains(cat));
                for b in fan.buttons {
                    assert_eq!(bar.contains(b.center), b.alpha > 0.001);
                }
            }
        }
    }

    #[test]
    fn all_bubbles_fit_above_the_pet_at_every_corner_and_keep_gaps_open() {
        let screen = rect(0., 0., 1440., 900.);
        for x in [108., 1332.] {
            for y in [122., 774.] {
                let origin = pos2(x, y);
                for step in 0..=100 {
                    let fan = Fan::new(origin, step as f32 / 100.);
                    let bar = Toolbar {
                        visible: Some(fan),
                        ..Default::default()
                    };
                    for b in fan.buttons {
                        assert!(screen.shrink(b.radius).contains(b.center));
                        assert!(b.center.y + b.radius < origin.y);
                    }
                    for pair in fan.buttons.windows(2) {
                        let [a, b] = [pair[0], pair[1]];
                        assert!(!bar.contains(a.center.lerp(b.center, 0.5)));
                    }
                }
            }
        }
    }

    #[test]
    fn slow_crossing_and_stationary_hover_do_not_depend_on_a_timer() {
        let cat = pos2(340., 320.);
        let fan = Fan::new(cat, 1.);
        for b in fan.buttons {
            let mut menu = Toolbar::default();
            assert!(!menu.reveal(0., false, Some(b.center)));
            assert!(menu.reveal(1., true, Some(cat)));
            menu.visible = Some(fan);
            for n in 1..=20 {
                let at = cat.lerp(b.center, n as f32 / 20.);
                assert!(menu.reveal(n as f64, false, Some(at)));
                if n <= 16 {
                    assert!(!menu.contains(at));
                }
            }
            assert!(menu.reveal(80., false, Some(b.center)));
            assert_eq!(menu.parked, Some(b.center));
            assert!(menu.reveal(90., false, None));
            assert!(menu.reveal(91., false, Some(pos2(20., 20.))));
            assert!(!menu.reveal(92., false, None));
            assert!(menu.reveal(92.05, false, Some(b.center)));
            assert!(menu.leaving.is_none());
        }
    }
}

#[cfg(test)]
mod expanded_tests {
    use super::*;
    #[test]
    fn expanded_buttons_clear_the_meters_and_screen_at_all_four_corners() {
        let desk = Desk {
            system_arc: true,
            number_rows: true,
            ..Default::default()
        };
        for size in [vec2(720., 450.), vec2(1920., 1080.)] {
            let screen = Rect::from_min_size(Pos2::ZERO, size);
            for saved in [[0., 0.], [0., 1.], [1., 0.], [1., 1.]] {
                let c = desk.allow_room(size, position(size, saved));
                assert!(screen.contains_rect(center(c.x, c.y + 110., 224., 100.)));
                for step in 1..=20 {
                    let fan = Fan::at(c, step as f32 / 20., 1.);
                    for item in fan.buttons {
                        assert!(screen.contains_rect(item.bounds()));
                        assert!(item.center.distance(c) - item.radius > 119.);
                        let mut menu = Toolbar {
                            visible: Some(fan),
                            ..Default::default()
                        };
                        if item.alpha > 0.001 {
                            assert!(menu.reveal(1., false, Some(c.lerp(item.center, 0.79))));
                            assert!(menu.reveal(5., false, Some(item.center)));
                        }
                    }
                }
            }
        }
    }
}
