//! The fan lives in pet coordinates in either desktop window. Only the
//! individual circles are added to the native input mask.
use super::*;
#[path = "fan_icons.rs"]
mod icons;
pub(super) use icons::Badge;
pub(crate) use icons::draw as welcome_icon;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(super) enum Control {
    Library,
    Capture,
    Sticky,
    Pet,
    Tools,
    Ball,
    Summon,
    Fold,
    Contents,
    Empty,
}

pub(super) const CONTROLS: [Control; 8] = [
    Control::Library,
    Control::Capture,
    Control::Sticky,
    Control::Pet,
    Control::Tools,
    Control::Ball,
    Control::Summon,
    Control::Fold,
];

impl Control {
    pub(super) fn appearance(
        self,
        folded: bool,
    ) -> (&'static str, &'static str, Option<Shortcut>, u32) {
        match self {
            Self::Library => (
                "panels-top-left",
                "打开主窗口",
                Some(Shortcut::Show),
                0x438aff,
            ),
            Self::Capture => ("scan", "截图", Some(Shortcut::Capture), 0x8180ef),
            Self::Sticky => ("sticky", "新建便利贴", Some(Shortcut::Sticky), 0xffbe28),
            Self::Pet => ("paw", "我的桌宠", None, 0xff7f9c),
            Self::Tools => ("tools", "工具箱", None, 0xf37353),
            Self::Ball => ("ball", "点击抛球 · 拖动指定落点", None, 0xff974f),
            Self::Summon => ("line", "唤起绳子", Some(Shortcut::Summon), 0x19ae95),
            Self::Fold if folded => ("chevron-down", "展开绳子", None, 0x7793c3),
            Self::Fold => ("minus", "收起绳子", None, 0x7793c3),
            Self::Contents => ("relay-contents", "查看接力袋", None, 0x7965ed),
            Self::Empty => ("relay-empty", "清空接力袋", None, 0xf15878),
        }
    }
}

const REACH: f32 = 94.;
const OUTER: f32 = 148.;
const RADIUS: f32 = 15.5;
const STEP: f32 = 20.5;
const LAST: f32 = (CONTROLS.len() - 1) as f32 * 0.5;

// Reserve the text, its pointer and the spring overshoot even at the
// top of the work area. The normalized user position stays unchanged.
pub(in crate::desk) fn headroom(expanded: bool) -> f32 {
    (if expanded { OUTER } else { REACH }) + RADIUS + 46.5
}

#[derive(Clone, Copy)]
pub(super) struct Bubble {
    pub(super) center: Pos2,
    radius: f32,
    pub(super) alpha: f32,
}

impl Bubble {
    // Continue the arc down at each end without widening the fan. Even
    // during the spring overshoot the default desktop margins still fit.
    fn on_arc(origin: Pos2, extent: f32, offset: f32, progress: f32, expanded: f32) -> Self {
        let x = (offset.clamp(-LAST, LAST) * STEP).to_radians().sin();
        let y = -(offset * STEP).to_radians().cos();
        let delay = offset.abs() * 0.055;
        let t = ((progress - delay) / (1. - delay)).clamp(0., 1.);
        let spring = (std::f32::consts::PI * t).sin() * t;
        let reach = extent - (21. - 17. * expanded) * (1. - ease_out(t)) + 3.5 * spring;
        Self {
            center: origin + vec2(x, y) * reach,
            radius: RADIUS * (0.66 + 0.34 * ease_out(t)) + spring,
            alpha: smooth(t * 1.45),
        }
    }

    fn bounds(self) -> Rect {
        Rect::from_center_size(self.center, Vec2::splat(2. * self.radius))
    }

    // Use the very same pixel-aligned rows for both native windows. If an
    // edge were fractional, each window could round it outwards and claim
    // the same pixel on Windows or X11.
    fn rows(self, density: f32) -> impl Iterator<Item = Rect> + Clone {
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
        control: Control,
        folded: bool,
        selected: bool,
        hits: &mut Vec<Rect>,
    ) -> Response {
        let r = self.bounds();
        let ctx = ui.ctx();
        hits.extend(self.rows(ctx.pixels_per_point()));
        let sense = if control == Control::Ball {
            Sense::click_and_drag()
        } else {
            Sense::click()
        };
        let cursor = if control == Control::Ball {
            CursorIcon::Grab
        } else {
            CursorIcon::PointingHand
        };
        let res = ui
            .interact(r, ui.id().with(control), sense)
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
        let (glyph, _, _, accent) = control.appearance(folded);
        let accent = rgb(accent);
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

#[derive(Clone, Copy)]
pub(super) struct Caption {
    body: Rect,
    arrow: Pos2,
}

impl Caption {
    fn append_rows(self, rows: &mut Vec<Rect>, density: f32) {
        rounded_hits(rows, self.body, 10., density);
        for y in 0..4 {
            let half = (4 - y) as f32;
            rows.push(rect(
                self.arrow.x - half,
                self.arrow.y + y as f32,
                2. * half,
                1.,
            ));
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Fan {
    origin: Pos2,
    reach: f32,
    pub(super) buttons: [Bubble; CONTROLS.len()],
    relay: Option<[Bubble; 2]>,
}

impl Fan {
    pub(super) fn with_relay(mut self, progress: f32, expanded: f32) -> Self {
        self.relay = Some(
            [-LAST - 1., LAST + 1.]
                .map(|offset| Bubble::on_arc(self.origin, self.reach, offset, progress, expanded)),
        );
        self
    }

    pub(super) fn actions(self) -> impl Iterator<Item = (Bubble, Control)> {
        self.relay
            .map(|[left, _]| (left, Control::Contents))
            .into_iter()
            .chain(self.buttons.into_iter().zip(CONTROLS))
            .chain(self.relay.map(|[_, right]| (right, Control::Empty)))
    }

    // Follow the chosen bubble horizontally. Clear every other bubble
    // under a wide label (including a customized shortcut) before drawing.
    fn label_position(self, button: Bubble, size: Vec2, screen: Rect) -> Caption {
        let safe = screen.shrink(6.);
        let left = (button.center.x - size.x * 0.5)
            .clamp(safe.left(), (safe.right() - size.x).max(safe.left()));
        let right = left + size.x;
        let top = self
            .actions()
            .map(|(b, _)| b)
            .filter(|b| {
                b.alpha > 0.001 && b.bounds().right() + 3. > left && b.bounds().left() - 3. < right
            })
            .map(|b| b.bounds().top())
            .fold(button.bounds().top(), f32::min);
        let body = Rect::from_min_size(pos2(left, (top - 9. - size.y).max(safe.top())), size);
        let arrow = pos2(
            button.center.x.clamp(left + 12., right - 12.),
            body.bottom(),
        );
        Caption { body, arrow }
    }

    pub(super) fn caption(
        self,
        ui: &Ui,
        button: Bubble,
        text: String,
        hits: &mut Vec<Rect>,
    ) -> Caption {
        let mut p = ui.painter().clone();
        p.multiply_opacity(button.alpha);
        let galley = p.layout_no_wrap(text, font(12.5), WHITE);
        let caption = self.label_position(button, galley.size() + vec2(22., 10.), ui.max_rect());
        let Caption { body, arrow } = caption;
        if desktop::clips_drawing() {
            caption.append_rows(hits, ui.ctx().pixels_per_point());
        }
        let ink = rgb(0x22334d).gamma_multiply(0.94);
        p.rect_filled(body, 10, ink);
        p.add(Shape::convex_polygon(
            vec![
                arrow - vec2(5., 0.),
                arrow + vec2(5., 0.),
                arrow + vec2(0., 4.),
            ],
            ink,
            Stroke::NONE,
        ));
        p.galley(body.min + vec2(11., 5.), galley, WHITE);
        caption
    }

    // Centre first, then each pair opens out from the ears. A single
    // reversible progress value also handles interrupted fade-outs.
    #[cfg(test)]
    pub(super) fn new(origin: Pos2, progress: f32) -> Self {
        Self::at(origin, progress, 0.)
    }
    pub(super) fn at(origin: Pos2, progress: f32, expanded: f32) -> Self {
        let extent = egui::lerp(REACH..=OUTER, expanded);
        let buttons = std::array::from_fn(|i| {
            Bubble::on_arc(origin, extent, i as f32 - LAST, progress, expanded)
        });
        Self {
            origin,
            reach: extent,
            buttons,
            relay: None,
        }
    }
}

#[derive(Default)]
pub(in crate::desk) struct Toolbar {
    pub(super) visible: Option<Fan>,
    pub(super) caption: Option<Caption>,
    pub(super) leaving: Option<f64>,
    pub(in crate::desk) parked: Option<Pos2>,
}

impl Toolbar {
    pub(in crate::desk) fn is_open(&self) -> bool {
        self.visible.is_some()
    }

    // A separately pinned or summoned line can cross the unpinned pet's
    // controls. Yield the circles and caption, never the hover corridor.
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
        fn exclude(
            hits: &mut Vec<Rect>,
            cuts: &mut Vec<Rect>,
            bounds: Rect,
            rows: impl Iterator<Item = Rect> + Clone,
        ) {
            for i in (0..hits.len()).rev() {
                if !bounds.intersects(hits[i]) {
                    continue;
                }
                let mut rest = hits.swap_remove(i);
                for row in rows.clone() {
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
        for (button, _) in fan.actions().filter(|(b, _)| b.alpha > 0.001) {
            exclude(hits, &mut cuts, button.bounds(), button.rows(density));
        }
        if let Some(caption) = self.caption {
            let bounds = caption.body.expand(4.);
            if hits.iter().any(|hit| hit.intersects(bounds)) {
                let mut rows = Vec::new();
                caption.append_rows(&mut rows, density);
                rows.sort_unstable_by(|a, b| a.top().total_cmp(&b.top()));
                exclude(hits, &mut cuts, bounds, rows.iter().copied());
            }
        }
        cuts
    }

    pub(in crate::desk) fn contains(&self, p: Pos2) -> bool {
        self.visible
            .is_some_and(|fan| fan.actions().any(|(b, _)| b.contains(p)))
    }

    // Only an already open fan may stay open in the space between buttons.
    // This hover corridor is never a native input region.
    fn crossing(&self, p: Pos2) -> bool {
        self.visible.is_some_and(|fan| {
            let delta = p - fan.origin;
            let to_relay = fan.relay.is_some() && delta.x.abs() >= 30. && delta.y <= RADIUS + 10.;
            (delta.y <= 6. || to_relay) && delta.length_sq() <= (fan.reach + RADIUS + 5.).powi(2)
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
    fn captions_clear_the_whole_fan_at_every_screen_corner() {
        let size = vec2(1440., 900.);
        let screen = Rect::from_min_size(Pos2::ZERO, size);
        for expanded in [false, true] {
            let desk = Desk {
                system_arc: expanded,
                ..Default::default()
            };
            for saved in [[0., 0.], [0., 1.], [1., 0.], [1., 1.]] {
                let c = desk.allow_room(size, position(size, saved));
                for step in 1..=20 {
                    let progress = step as f32 / 20.;
                    let arc = u8::from(expanded) as f32;
                    let fan = Fan::at(c, progress, arc).with_relay(progress, arc);
                    for (b, _) in fan.actions().filter(|(b, _)| b.alpha > 0.001) {
                        // Include a long customized key combination.
                        for width in [60., 168., 274.] {
                            let caption = fan.label_position(b, vec2(width, 28.), screen);
                            assert!(screen.shrink(5.).contains_rect(caption.body));
                            assert!(caption.arrow.y + 4. < b.bounds().top());
                            assert!((caption.arrow.x - b.center.x).abs() <= 2.);
                            assert!(fan.actions().all(|(other, _)| {
                                other.alpha <= 0.001 || !other.bounds().intersects(caption.body)
                            }));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn relay_extends_the_fan_without_rearranging_existing_buttons() {
        let screen = rect(0., 0., 1440., 900.);
        for arc in [0., 0.5, 1.] {
            let margin = egui::lerp(108.0..=161., arc);
            for x in [margin, screen.width() - margin] {
                let c = pos2(x, 520.);
                for step in 0..=100 {
                    let progress = step as f32 / 100.;
                    let original = Fan::at(c, progress, arc);
                    let fan = original.with_relay(progress, arc);
                    let actions = fan.actions().collect::<Vec<_>>();
                    assert_eq!(original.actions().count(), 8);
                    assert_eq!(actions.len(), 10);
                    assert_eq!(actions[0].1, Control::Contents);
                    assert_eq!(actions[9].1, Control::Empty);
                    for (index, (b, control)) in original.actions().enumerate() {
                        assert_eq!(actions[index + 1].0.center, b.center);
                        assert_eq!(actions[index + 1].1, control);
                    }
                    for (end, neighbor) in [(0, 1), (9, 8)] {
                        let b = actions[end].0;
                        let old = actions[neighbor].0;
                        assert!(screen.contains_rect(b.bounds()));
                        assert!(b.center.y > old.center.y);
                        assert!(b.center.distance(old.center) > b.radius + old.radius);
                        assert!(b.alpha <= old.alpha + 1e-5);
                    }
                }
            }
        }
    }

    #[test]
    fn relay_slow_approach_keeps_buttons_open_but_only_circles_cut_the_line() {
        let c = pos2(400., 350.);
        for arc in [0., 1.] {
            let fan = Fan::at(c, 1., arc).with_relay(1., arc);
            for b in fan.relay.unwrap() {
                let side = (b.center.x - c.x).signum();
                let mut menu = Toolbar {
                    visible: Some(fan),
                    ..Default::default()
                };
                let gap = c + vec2(62. * side, 18.);
                assert!(!menu.contains(gap));
                assert!(menu.reveal(1., false, Some(gap)));
                assert!(menu.reveal(2., false, Some(gap)));
                assert!(menu.reveal(3., false, Some(b.center)));
                assert!(menu.reveal(100., false, None));
                assert_eq!(menu.parked, Some(b.center));
                assert!(!menu.contains(b.bounds().min));
                for density in [1., 1.25, 1.5, 2.] {
                    let mut line = vec![b.bounds().union(Rect::from_pos(gap)).expand(2.)];
                    let cuts = menu.exclude_buttons(&mut line, density);
                    assert!(cuts.iter().any(|r| r.contains(b.center)));
                    assert!(!line.iter().any(|r| r.contains(b.center)));
                    assert!(line.iter().any(|r| r.contains(gap)));
                    assert!(line.iter().any(|r| r.contains(b.bounds().min)));
                }
            }
        }
    }

    #[test]
    fn a_pinned_line_yields_the_caption_without_making_it_a_button() {
        let fan = Fan::new(pos2(600., headroom(false)), 1.);
        let caption = fan.label_position(fan.buttons[4], vec2(60., 26.), rect(0., 0., 1200., 800.));
        let menu = Toolbar {
            visible: Some(fan),
            caption: Some(caption),
            ..Default::default()
        };
        let c = caption.body.center();
        assert!(!menu.contains(c));
        for density in [1., 1.25, 1.5, 2.] {
            let mut line = vec![caption.body.expand(5.)];
            let cuts = menu.exclude_buttons(&mut line, density);
            assert!(cuts.iter().any(|r| r.contains(c)));
            assert!(!line.iter().any(|r| r.contains(c)));
            assert!(line.iter().any(|r| r.contains(caption.body.min)));
        }
    }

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
