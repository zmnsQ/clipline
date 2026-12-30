use super::*;
use crate::motion;
use std::f32::consts::TAU;

pub(crate) fn tomato(p: &Painter, c: Pos2, scale: f32, hot: f32) {
    let at = |x, y| c + vec2(x, y) * scale;
    let red = rgb(0xef5152);
    p.circle_filled(at(-2.2, 1.8), 8.5 * scale, rgb(0xfd6955));
    p.circle_filled(at(2.2, 1.8), 8.5 * scale, red);
    p.circle_filled(at(-5.5, -0.6), 1.6 * scale, white(195));
    let green = rgb(0x2baa77);
    let stem = at(0., -5.3);
    for (x, y) in [(-6.6, -8.8), (1.6, -11.2), (6.2, -8.)] {
        let tip = at(x, y - hot * 1.4);
        let side = (tip - stem).normalized().rot90() * (2.1 * scale);
        let mid = stem.lerp(tip, 0.47);
        p.add(Shape::convex_polygon(
            vec![stem, mid + side, tip, mid - side],
            green,
            Stroke::NONE,
        ));
    }
    p.circle_filled(stem, 1.8 * scale, green);
}

impl Phase {
    fn accent(self) -> Color32 {
        match self {
            Self::Focus => rgb(0xe74f4d),
            Self::Short => rgb(0x09967d),
            Self::Long => rgb(0x6962d9),
        }
    }
}

impl Timer {
    pub(in crate::toolbox) fn entry(
        &self,
        ui: &Ui,
        p: &Painter,
        c: Pos2,
        minutes: &[u8; 3],
    ) -> bool {
        let r = Rect::from_center_size(c, vec2(136., 32.));
        let response = area(ui, "pomodoro-entry", r, "");
        let hot = hover(ui.ctx(), response.id.with("hot"), response.hovered());
        let ink = self.phase.accent();
        p.rect_filled(r, 12, mix(WHITE, ink, 0.115 + hot * 0.06));
        let active = self.active() || self.finished;
        let name = if active {
            let mode = if matches!(self.state, State::Paused(_)) {
                "已暂停"
            } else {
                self.phase.name()
            };
            format!("{mode}  {}", clock(self.remaining(Instant::now(), minutes)))
        } else {
            "番茄钟".into()
        };
        let x = if active { 16. } else { 27. };
        tomato(p, r.left_center() + vec2(x, 0.), 0.86 + 0.06 * hot, hot);
        label(
            p,
            r.left_center() + vec2(x + 16., 0.),
            &name,
            if active { 13. } else { 14. },
            ink,
        );
        icon(
            p,
            "chevron-right",
            r.right_center() - vec2(14. - hot, 0.),
            13.,
            ink,
        );
        response.clicked()
    }

    pub(in crate::toolbox) fn picker(
        &mut self,
        ui: &Ui,
        p: &Painter,
        r: Rect,
        enabled: bool,
        minutes: &mut [u8; 3],
    ) {
        let at = |x, y| r.min + vec2(x, y);
        let ctx = ui.ctx();
        if enabled {
            // The completed state is already visible here. Do not repeat it
            // as a pet bubble when the user closes the panel.
            self.pending = None;
        }
        p.text(at(50., 29.), Align2::LEFT_CENTER, "番茄钟", bold(17.), INK);
        let filled = if self.completed == 0 {
            0
        } else {
            1 + (self.completed - 1) % 4
        };
        for i in 0..4 {
            let c = at(258. + i as f32 * 20., 28.);
            if i < filled {
                tomato(p, c, 0.72, 0.);
            } else {
                p.circle_filled(c, 6.5, rgb(0xe8eef6));
            }
        }
        p.text(
            at(417., 28.),
            Align2::RIGHT_CENTER,
            format!("已完成 {} 轮", self.completed),
            font(13.),
            SUB,
        );
        let editable = enabled && !self.active();
        let modes = [Phase::Focus, Phase::Short, Phase::Long];
        p.rect_filled(
            Rect::from_center_size(at(219., 72.), vec2(408., 39.)),
            14,
            rgb(0xeff3f9),
        );
        let tabs = modes.map(|mode| {
            let tab =
                Rect::from_center_size(at(84. + 135. * mode as usize as f32, 72.), vec2(133., 33.));
            if editable && area(ui, ("tomato-tab", mode as usize), tab, "").clicked() {
                self.reset();
                self.phase = mode;
            }
            tab
        });
        let pos = motion::glide(
            ctx,
            ui.id().with("tomato-slide"),
            self.phase as usize as f32,
            0.18,
        );
        let highlight = Rect::from_center_size(at(84. + 135. * pos, 72.), vec2(132., 32.));
        shadow(p, highlight, 11);
        p.rect_filled(highlight, 11, WHITE);
        let ink = self.phase.accent();
        for (mode, tab) in modes.into_iter().zip(tabs) {
            centered(
                p,
                tab.center(),
                mode.name(),
                14.,
                if self.phase == mode {
                    ink
                } else if editable {
                    SUB
                } else {
                    DIM
                },
            );
        }
        let now = Instant::now();
        let status = match self.state {
            State::Paused(_) => "已暂停",
            State::Running(_) if self.phase == Phase::Focus => "专注中",
            State::Running(_) => "休息中",
            State::Ready if self.finished && self.phase == Phase::Focus => "休息结束",
            State::Ready if self.finished => "专注完成",
            State::Ready => "待开始",
        };
        let duration = self.phase.minutes(minutes);
        let left = self.remaining(now, minutes);
        let ratio = left.as_secs_f32() / (f32::from(duration) * 60.);
        dial(p, at(111., 186.), ink, ratio);
        tomato(p, at(111., 151.), 1.04, 0.);
        // Fixed digit centres keep the clock still as proportional digits change.
        for (ch, x) in clock(left).chars().zip([-39., -17., 0., 17., 39.]) {
            p.text(
                at(111. + x, 184.),
                Align2::CENTER_CENTER,
                ch,
                bold(33.),
                INK,
            );
        }
        centered(p, at(111., 219.), status, 13.5, ink);
        let stepper = Rect::from_center_size(at(313., 139.), vec2(208., 46.));
        p.rect_filled(stepper, 15, rgb(0xf0f4fa));
        for (sign, x, glyph) in [(-1, 234., "minus"), (1, 392., "plus")] {
            let c = at(x, 139.);
            let next = duration
                .saturating_add_signed(sign)
                .clamp(1, self.phase.max());
            let can = editable && next != duration;
            let hot = if can {
                let res = area(
                    ui,
                    ("tomato-step", sign),
                    Rect::from_center_size(c, vec2(44., 42.)),
                    "",
                );
                if res.clicked() {
                    minutes[self.phase as usize] = next;
                    ctx.request_repaint_of(ViewportId::ROOT);
                }
                hover(ctx, res.id.with("hot"), res.hovered())
            } else {
                0.
            };
            if can {
                p.circle_filled(c, 15., mix(WHITE, ink, 0.12 * hot));
            }
            icon(
                p,
                glyph,
                c,
                16. + hot,
                if can { ink } else { rgb(0xb7c3d3) },
            );
        }
        centered(p, at(313., 139.), &format!("{duration} 分钟"), 16., INK);
        let (title, symbol) = match self.state {
            State::Ready if self.phase == Phase::Focus => ("开始专注", "play"),
            State::Ready => ("开始休息", "play"),
            State::Running(_) => ("暂停", "pause"),
            State::Paused(_) => ("继续", "play"),
        };
        let play = Rect::from_center_size(at(285., 201.), vec2(152., 44.));
        let run = area(ui, "tomato-run", play, "");
        let hot = hover(ctx, run.id.with("hot"), run.hovered());
        let down = motion::fade(
            ctx,
            run.id.with("down"),
            run.is_pointer_button_down_on(),
            0.08,
        );
        p.rect_filled(play.shrink(down * 1.5), 15, mix(ink, INK, 0.12 * hot));
        let offset = if self.state == State::Ready { 39. } else { 24. };
        icon(p, symbol, play.center() - vec2(offset, 0.), 17., WHITE);
        centered(p, play.center() + vec2(11., 0.), title, 15., WHITE);
        let reset = Rect::from_center_size(at(394., 201.), vec2(46., 44.));
        let restart = area(ui, "tomato-reset", reset, "重置本轮");
        let over = hover(ctx, restart.id.with("hot"), restart.hovered());
        p.rect_filled(reset, 15, mix(rgb(0xeff3f9), EDGE, over));
        icon(p, "rotate-ccw", reset.center(), 19. + over, SUB);
        if enabled && (run.clicked() || restart.clicked()) {
            if run.clicked() {
                self.toggle(now, minutes);
            } else {
                self.reset();
            }
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        let next = self.phase.following(self.completed);
        let info = format!("接下来  ·  {} {} 分钟", next.name(), next.minutes(minutes));
        centered(p, at(313., 251.), &info, 13., SUB);
    }
}

fn dial(p: &Painter, c: Pos2, ink: Color32, ratio: f32) {
    let radial = |t: f32| vec2((t * TAU).sin(), -(t * TAU).cos());
    let radius = 74.;
    p.circle_filled(c, radius, mix(WHITE, ink, 0.035));
    p.circle_stroke(c, radius, Stroke::new(6_f32, mix(WHITE, ink, 0.15)));
    for i in 0..60 {
        let d = radial(i as f32 / 60.);
        let major = i % 5 == 0;
        let inner = if major { 59. } else { 62. };
        let color = mix(WHITE, ink, if major { 0.64 } else { 0.24 });
        p.line_segment(
            [c + d * inner, c + d * 65.],
            Stroke::new(if major { 1.65_f32 } else { 1. }, color),
        );
    }
    let fraction = ratio.clamp(0., 1.);
    let steps = (fraction * 128.).ceil().max(1.);
    let point = |i| c + radial(fraction * i as f32 / steps) * radius;
    p.add(Shape::line(
        (0..=steps as u32).map(point).collect(),
        Stroke::new(6_f32, ink),
    ));
    p.circle_filled(point(0), 3., ink);
    let knob = point(steps as u32);
    p.circle_filled(knob, 5.7, ink);
    p.circle_filled(knob, 2.6, WHITE);
}

impl Toolbox {
    pub(crate) fn library_timer(&mut self, ui: &Ui, p: &Painter, r: Rect, minutes: &mut [u8; 3]) {
        self.timer.picker(ui, p, r, true, minutes);
    }
    pub(crate) fn timer_badge(
        &self,
        ui: &Ui,
        pet: Pos2,
        meters: bool,
        minutes: [u8; 3],
        hits: &mut Vec<Rect>,
    ) -> bool {
        if !self.timer.active() {
            return false;
        }
        let paused = matches!(self.timer.state, State::Paused(_));
        let left = self.timer.remaining(Instant::now(), &minutes);
        let ink = self.timer.phase.accent();
        let below = pet.y - if meters { 144. } else { 96. };
        let r = center(pet.x, below, 116., 36.);
        crate::desk::rounded_hits(hits, r, 18., ui.ctx().pixels_per_point());
        let res = area(ui, "pet-timer", r, "");
        let hot = hover(ui.ctx(), res.id.with("hot"), res.hovered());
        let p = ui.painter();
        shadow(p, r, 18);
        p.rect_filled(r, 18, mix(WHITE, ink, 0.035 + 0.06 * hot));
        let c = r.center();
        tomato(p, c - vec2(37., 0.), 0.85 + hot * 0.08, hot);
        let count = c + vec2(5., -3.);
        p.text(count, Align2::CENTER_CENTER, clock(left), bold(14.), INK);
        let bar = center(count.x, c.y + 8., 52., 3.);
        p.rect_filled(bar, 2, mix(WHITE, ink, 0.17));
        let frac = left.as_secs_f32() / (f32::from(self.timer.phase.minutes(&minutes)) * 60.);
        p.rect_filled(Rect::from_min_size(bar.min, vec2(52. * frac, 3.)), 2, ink);
        icon(
            p,
            if paused { "pause" } else { "chevron-right" },
            c + vec2(42., 0.),
            14.,
            ink,
        );
        res.clicked()
    }
}
