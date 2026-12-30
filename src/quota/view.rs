use super::public::Effect;
use super::*;
use crate::{App, art::*, desk::rounded_hits, motion};
use egui::*;
use std::f32::consts::{FRAC_PI_2, TAU};

// All sizes are in viewport points. Keep the progress strokes away from the
// native circular input mask: on Windows that mask can also clip the paint.
const BADGE: f32 = 21.;
const SPACING: f32 = 48.;
const NUMBER_SPACING: f32 = 57.;
const NUMBER_WIDTH: f32 = 51.;
const BELOW_PET: f32 = 94.;
const HALF_ROW: f32 = BADGE + 1.5 * SPACING;
const OUTER_RADIUS: f32 = 16.;
const OUTER_WIDTH: f32 = 2.9;
const INNER_RADIUS: f32 = 11.3;
const INNER_WIDTH: f32 = 2.35;

impl Provider {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Codex => "ChatGPT",
            Self::Antigravity => "Antigravity",
            Self::Claude => "Claude",
            Self::Grok => "Grok",
        }
    }
    fn color(self) -> Color32 {
        rgb(match self {
            Self::Codex => 0x101010,
            Self::Antigravity => 0x365fde,
            Self::Claude => 0xba4927,
            Self::Grok => 0x283449,
        })
    }
    // A second hue stays legible on the pale track even at low fill levels.
    fn inner_color(self) -> Color32 {
        rgb(match self {
            Self::Codex => 0x70737a,
            Self::Antigravity => 0x8856d3,
            Self::Claude => 0xc6691c,
            Self::Grok => 0x5e7197,
        })
    }
    fn source(self) -> &'static str {
        match self {
            Self::Codex => "Codex CLI 或 Quosparr",
            Self::Antigravity => "Antigravity CLI 或 Quosparr",
            Self::Claude => "Claude Code 状态行或 Quosparr",
            Self::Grok => "Quosparr",
        }
    }

    fn glyph(self, p: &Painter, c: Pos2, scale: f32) {
        let color = self.color();
        match self {
            Self::Codex => {
                for i in 0..6 {
                    let a = TAU * i as f32 / 6.;
                    let point = |x, y| c + emath::Rot2::from_angle(a) * vec2(x, y) * scale;
                    p.add(Shape::line(
                        vec![
                            point(2., -1.2),
                            point(2., -5.9),
                            point(4.3, -6.9),
                            point(6.9, -5.2),
                            point(7., -2.2),
                            point(4.5, -0.8),
                        ],
                        Stroke::new(1.55 * scale, color),
                    ));
                }
            }
            Self::Antigravity => {
                // A small arch with a blue underside. Interpolate vertex
                // colors in the existing egui mesh, without a new texture.
                let mut mesh = Mesh::default();
                for (i, (x, top, base, tint)) in [
                    (-9., 7., 8., 0x4285ff),
                    (-7., 4.4, 7.4, 0x4285ff),
                    (-5., -1.7, 5.4, 0x369aec),
                    (-3.4, -6.4, 2.3, 0x61be73),
                    (-1.8, -8.1, 0.9, 0xfac02a),
                    (0., -8.6, 0.6, 0xff9b2f),
                    (1.8, -8.1, 0.9, 0xf55342),
                    (3.4, -6.4, 2.3, 0xea4d5b),
                    (5., -1.7, 5.4, 0x976ac9),
                    (7., 4.4, 7.4, 0x4285ff),
                    (9., 7., 8., 0x4285ff),
                ]
                .into_iter()
                .enumerate()
                {
                    mesh.colored_vertex(c + vec2(x, top) * scale, rgb(tint));
                    mesh.colored_vertex(c + vec2(x, base) * scale, rgb(0x357cff));
                    let n = i as u32 * 2;
                    if i > 0 {
                        mesh.add_triangle(n - 2, n - 1, n);
                        mesh.add_triangle(n, n - 1, n + 1);
                    }
                }
                p.add(Shape::mesh(mesh));
            }
            Self::Claude => {
                for i in 0..13 {
                    let d = Vec2::angled(i as f32 * TAU / 13.) * scale;
                    p.line_segment(
                        [c, c + d * (7.8 + 0.8 * (i % 2) as f32)],
                        Stroke::new(2.1 * scale, color),
                    );
                }
            }
            Self::Grok => {
                p.circle_stroke(c, 6.4 * scale, Stroke::new(2. * scale, color));
                p.line_segment(
                    [c + vec2(-6., 6.) * scale, c + vec2(6., -6.) * scale],
                    Stroke::new(2.2 * scale, color),
                );
            }
        }
    }
}

fn detail(reading: &Reading, stamp: u64) -> String {
    format!("{} · {}", reading.label, reading.description(stamp))
}

// The weekly slot stays stable if the short window expires. Two other
// periods (e.g. two model quotas) must still have distinct switches.
impl Limits {
    fn number_rows(&self) -> impl Iterator<Item = (usize, &Reading)> {
        let first = usize::from(self.outer.label.ends_with("每周"));
        std::iter::once((first, &self.outer))
            .chain(self.inner.as_ref().map(move |other| (1 - first, other)))
    }
}

fn number_label(reading: &Reading) -> String {
    match reading.label.as_str() {
        "每周" => "1w".to_owned(),
        "每月" => "月".to_owned(),
        "每日" => "日".to_owned(),
        "本周期" => "本期".to_owned(),
        "主额度" | "主窗口" => "主".to_owned(),
        "次额度" | "次窗口" => "次".to_owned(),
        "模型额度" => "模型".to_owned(),
        "Opus 每周" => "O·1w".to_owned(),
        "Sonnet 每周" => "S·1w".to_owned(),
        other => other
            .replace(" 小时", "h")
            .replace(" 分钟", "m")
            .replace(" 天", "天"),
    }
}

fn number_text(reading: &Reading) -> String {
    let label = number_label(reading);
    let percent = if reading.remaining > 0. && reading.remaining < 1. {
        "<1%".to_owned()
    } else {
        reading.percent()
    };
    format!("{label} {percent}")
}

fn number_control(row: Rect, index: usize) -> Rect {
    center(
        row.left() + 103. + index as f32 * 106.,
        row.center().y + 10.5,
        100.,
        24.,
    )
}

fn service_control(row: Rect, has_numbers: bool) -> Rect {
    if has_numbers {
        Rect::from_min_max(pos2(row.right() - 74., row.top()), row.max)
    } else {
        row
    }
}

fn number_button(ui: &Ui, p: &Painter, id: Id, hit: Rect, reading: &Reading, shown: bool) -> bool {
    let action = if shown { "隐藏" } else { "显示" };
    let hint = format!("在桌宠下方{action}{}的剩余百分比", reading.label);
    let button = area(ui, id, hit, &hint);
    let over = motion::hover(ui.ctx(), id.with("over"), button.hovered());
    let on = motion::fade(ui.ctx(), id.with("shown"), shown, 0.14);
    let base = motion::mix(rgb(0xe9edf4), rgb(0xe3edff), on);
    let bg = motion::mix(base, rgb(0xd4e5ff), over);
    let ink = motion::mix(DIM, rgb(0x245bc0), on.max(over));
    p.rect_filled(hit.shrink2(vec2(0., 1.5)), 7, bg);
    let eye = hit.left_center() + vec2(16., 0.);
    icon(p, "eye", eye, 15., ink);
    if !shown {
        let d = vec2(5., 5.);
        p.line_segment([eye - d, eye + d], Stroke::new(3_f32, bg));
        p.line_segment([eye - d, eye + d], Stroke::new(1.3_f32, ink));
    }
    let text = if shown {
        number_text(reading)
    } else {
        number_label(reading)
    };
    let text = short(p, &text, font(12.), hit.width() - 31.);
    label(p, hit.left_center() + vec2(29., 0.), &text, 12., ink);
    button.clicked()
}

fn tip_rect(screen: Rect, pet: Pos2, size: Vec2, numbers: bool) -> Rect {
    let half_row = if numbers {
        NUMBER_WIDTH * 0.5 + 1.5 * NUMBER_SPACING
    } else {
        HALF_ROW
    };
    let safe = screen.shrink(6.);
    let offset = half_row + 10. + size.x / 2.;
    let mut pos = pet
        + vec2(
            if pet.x > screen.center().x {
                -offset
            } else {
                offset
            },
            BELOW_PET,
        );
    let lo = safe.min + size * 0.5;
    let hi = (safe.max - size * 0.5).max(lo);
    pos = pos.clamp(lo, hi);
    // Narrow screens may have room only above the row of four circles.
    if (pos.x - pet.x).abs() < half_row + 4. + size.x / 2. {
        pos.y = (pet.y + BELOW_PET - BADGE - 6. - size.y / 2.).clamp(lo.y, hi.y);
    }
    Rect::from_center_size(pos, size)
}

fn ring(p: &Painter, c: Pos2, radius: f32, stroke: Stroke, fraction: f32) {
    p.circle_stroke(c, radius, Stroke::new(stroke.width, EDGE));
    if fraction >= 1. {
        p.circle_stroke(c, radius, stroke);
    } else if fraction > 0. {
        let steps = (fraction * 56.).ceil() as usize;
        let point =
            |i| c + Vec2::angled(TAU * fraction * i as f32 / steps as f32 - FRAC_PI_2) * radius;
        p.add(Shape::line((0..=steps).map(point).collect(), stroke));
        for end in [point(0), point(steps)] {
            p.circle_filled(end, stroke.width * 0.5, stroke.color);
        }
    }
}

impl Meter {
    fn status(&self) -> &'static str {
        if self.pending.is_some() {
            "读取中…"
        } else {
            "暂无数据"
        }
    }

    fn summary(&self) -> String {
        let Some(limits) = &self.reading else {
            return self.status().to_owned();
        };
        let outer = &limits.outer;
        if let Some(inner) = &limits.inner {
            format!(
                "剩余  {} {:.0}%   ·   {} {:.0}%",
                outer.label, outer.remaining, inner.label, inner.remaining
            )
        } else {
            detail(outer, now())
        }
    }

    fn numbers(&self, p: &Painter, c: Pos2, visible: [bool; 2], hits: &mut Vec<Rect>) {
        let Some(limits) = &self.reading else { return };
        let pixel = 1. / p.ctx().pixels_per_point();
        for (index, (_, reading)) in limits
            .number_rows()
            .filter(|(slot, _)| visible[*slot])
            .enumerate()
        {
            let text = number_text(reading);
            let mut galley = p.layout_no_wrap(text.clone(), bold(11.5), WHITE);
            if galley.size().x > NUMBER_WIDTH {
                let size = (11.5 * NUMBER_WIDTH / galley.size().x).max(9.);
                // Trim an unusually long period label before the percentage.
                let (period, percent) = text.rsplit_once(' ').unwrap_or(("", &text));
                let suffix = format!(" {percent}");
                let room =
                    NUMBER_WIDTH - p.layout_no_wrap(suffix.clone(), bold(size), WHITE).size().x;
                let period = short(p, period, bold(size), room);
                galley = p.layout_no_wrap(format!("{period}{suffix}"), bold(size), WHITE);
            }
            let at = c + vec2(0., BADGE + 12. + index as f32 * 17.);
            let bounds = Rect::from_center_size(at, galley.size());
            if crate::platform::desktop::clips_drawing() {
                // Native regions also crop the painted glyphs on Windows.
                let ink = galley.mesh_bounds.translate(bounds.min.to_vec2());
                hits.push(
                    ink.union(ink.translate(Vec2::Y * pixel))
                        .expand(pixel * 0.5),
                );
            }
            p.galley_with_override_text_color(
                bounds.min + Vec2::Y * pixel,
                galley.clone(),
                Color32::from_black_alpha(90),
            );
            p.galley(bounds.min, galley, WHITE);
        }
    }

    fn tooltip(&self, ui: &Ui, provider: Provider, pet: Pos2, numbers: bool, hits: &mut Vec<Rect>) {
        let ctx = ui.ctx();
        let p = ctx.layer_painter(LayerId::new(Order::Tooltip, ui.id().with("quota-tip")));
        let stamp = now();
        let mut lines = match &self.reading {
            Some(limits) => match &limits.inner {
                Some(inner) => vec![
                    format!("外圈  {}", detail(&limits.outer, stamp)),
                    format!("内圈  {}", detail(inner, stamp)),
                ],
                None => vec![detail(&limits.outer, stamp)],
            },
            None => vec![self.status().to_owned()],
        };
        let notice = self.feed.as_ref().map(|feed| {
            lines.push(feed.summary(stamp));
            lines.len() - 1
        });
        let name = p.layout_no_wrap(provider.name().to_owned(), bold(13.), WHITE);
        let rows: Vec<_> = lines
            .into_iter()
            .map(|line| p.layout_no_wrap(line, font(12.5), WHITE))
            .collect();
        let width = rows.iter().map(|r| r.size().x).fold(0., f32::max);
        let bounds = tip_rect(
            ui.max_rect(),
            pet,
            vec2(name.size().x + width + 58., 14. + rows.len() as f32 * 20.),
            numbers,
        );
        if crate::platform::desktop::clips_drawing() {
            rounded_hits(hits, bounds, 14., ctx.pixels_per_point());
        }
        p.rect_filled(bounds, 14, rgb(0x24334a));
        let separator = bounds.left() + name.size().x + 24.;
        p.galley(
            bounds.left_center() + vec2(14., -name.size().y / 2.),
            name,
            WHITE,
        );
        p.vline(
            separator,
            bounds.top() + 9. ..=bounds.bottom() - 9.,
            Stroke::new(1_f32, white(52)),
        );
        for (i, row) in rows.into_iter().enumerate() {
            let y = bounds.top() + 17. + i as f32 * 20.;
            let accent = if notice == Some(i) {
                if provider == Provider::Codex {
                    WHITE
                } else {
                    rgb(0xffca69)
                }
            } else if i == 0 {
                motion::mix(
                    provider.color(),
                    WHITE,
                    if provider == Provider::Codex {
                        0.84
                    } else {
                        0.32
                    },
                )
            } else {
                motion::mix(provider.inner_color(), WHITE, 0.5)
            };
            p.circle_filled(pos2(separator + 12., y), 3.2, accent);
            p.galley(pos2(separator + 21., y - row.size().y * 0.5), row, WHITE);
        }
    }

    fn paint(&self, p: &Painter, provider: Provider, c: Pos2, hot: f32, id: Id) {
        let accent = provider.color();
        // Give the glyph a little movement on hover, keeping both strokes
        // and the surrounding white margin stationary.
        p.circle_filled(c, BADGE, motion::mix(WHITE, accent, 0.055 * hot));
        let paired = self.reading.as_ref().is_some_and(|r| r.inner.is_some());
        if let Some(limits) = &self.reading {
            let fraction = |key: &str, value: &Reading| {
                motion::glide(p.ctx(), id.with(key), value.remaining / 100., 0.26)
            };
            let ink = if !paired && limits.outer.remaining <= 10. {
                RED
            } else {
                accent
            };
            ring(
                p,
                c,
                OUTER_RADIUS,
                Stroke::new(OUTER_WIDTH, ink),
                fraction("outer", &limits.outer),
            );
            if let Some(inner) = &limits.inner {
                ring(
                    p,
                    c,
                    INNER_RADIUS,
                    Stroke::new(INNER_WIDTH, provider.inner_color()),
                    fraction("inner", inner),
                );
            }
        } else {
            p.circle_stroke(c, OUTER_RADIUS, Stroke::new(OUTER_WIDTH, EDGE));
        }
        let scale = if paired { 0.84 } else { 1. };
        provider.glyph(p, c, scale + 0.04 * hot);
        if self.reading.is_none() {
            let mark = c + vec2(10., 10.);
            p.circle_filled(mark, 5.5, if self.pending.is_some() { accent } else { DIM });
            p.line_segment(
                [mark - vec2(2.6, 0.), mark + vec2(2.6, 0.)],
                Stroke::new(1.4_f32, WHITE),
            );
        }
        self.reset_badge(p, c, id, provider);
    }

    fn effect(&self) -> Option<Effect> {
        self.feed.as_ref()?.effect(now())
    }

    // A separate marker leaves the actual percentages and brand intact.
    // Sweep once on a new state, then keep only the still icon.
    fn reset_badge(&self, p: &Painter, c: Pos2, id: Id, provider: Provider) {
        let key = id.with("public-reset");
        let Some(effect) = self.effect() else {
            if self.feed.is_some() {
                p.ctx().data_mut(|d| d.remove::<(Effect, f64)>(key));
            }
            return;
        };
        let (ink, glyph) = match effect {
            Effect::Scheduled => (rgb(0xbc6409), "clock-3"),
            Effect::Completed => (rgb(0x2466e9), "star-filled"),
        };
        let ink = if provider == Provider::Codex {
            provider.color()
        } else {
            ink
        };
        let ctx = p.ctx();
        let time = ctx.input(|i| i.time);
        let t = ctx.data_mut(|d| {
            let state = d.get_temp_mut_or_insert_with(key, || (effect, time));
            if state.0 != effect {
                *state = (effect, time);
            }
            ((time - state.1) as f32 / 1.55).clamp(0., 1.)
        });
        let mut bump = 0.;
        if t < 1. && motion::enabled(ctx) {
            ctx.request_repaint();
            bump = (t * std::f32::consts::PI).sin().powi(2);
            let theta = TAU * motion::smooth(t) - FRAC_PI_2;
            // The moving stroke sits entirely in the white margin.
            let tail = (0..=22)
                .map(|i| c + Vec2::angled(theta - (22 - i) as f32 * 0.072) * 19.2)
                .collect();
            p.add(Shape::line(
                tail,
                Stroke::new(1.6_f32, ink.gamma_multiply(bump)),
            ));
        }
        let mark = c + vec2(16., -16.);
        p.circle_filled(mark, 6.8, WHITE);
        p.circle_filled(mark, 5.7, ink);
        icon(p, glyph, mark, 8.6 + 1.1 * bump, WHITE);
    }
}

impl Quotas {
    pub(crate) fn rings(
        &self,
        ui: &Ui,
        pet: Pos2,
        enabled: [bool; 4],
        numbers: Option<[[bool; 2]; 4]>,
        hits: &mut Vec<Rect>,
    ) -> bool {
        let count = enabled.iter().filter(|v| **v).count();
        if count == 0 {
            return false;
        }
        let mut open = false;
        let spacing = if numbers.is_some() {
            NUMBER_SPACING
        } else {
            SPACING
        };
        let mut left = pet.x - (count - 1) as f32 * spacing * 0.5;
        for (i, provider) in ALL.into_iter().enumerate() {
            if !enabled[i] {
                continue;
            }
            let c = pos2(left, pet.y + BELOW_PET);
            left += spacing;
            let hit = Rect::from_center_size(c, Vec2::splat(2. * BADGE));
            rounded_hits(hits, hit, BADGE, ui.ctx().pixels_per_point());
            if self.meters[i].effect().is_some() && crate::platform::desktop::clips_drawing() {
                rounded_hits(
                    hits,
                    Rect::from_center_size(c + vec2(16., -16.), Vec2::splat(14.)),
                    7.,
                    ui.ctx().pixels_per_point(),
                );
            }
            let row = area(ui, ("quota", i), hit.expand(2.), "");
            let hot = motion::hover(ui.ctx(), row.id.with("hot"), row.hovered());
            self.meters[i].paint(ui.painter(), provider, c, hot, row.id);
            if let Some(visible) = numbers {
                self.meters[i].numbers(ui.painter(), c, visible[i], hits);
            }
            if row.hovered() && !self.panel {
                self.meters[i].tooltip(ui, provider, pet, numbers.is_some(), hits);
            }
            open |= row.clicked();
        }
        open
    }
}

impl App {
    pub(crate) fn quota_picker(&mut self, ui: &Ui, p: &Painter, r: Rect) {
        let at = r.min;
        let ctx = ui.ctx();
        p.text(
            at + vec2(49., 29.),
            Align2::LEFT_CENTER,
            "AI 额度",
            bold(17.),
            INK,
        );
        let switch = |id, x, title: &str, hint, enabled| {
            let toggle = area(ui, id, center(r.right() - x, at.y + 29., 112., 34.), hint);
            let over = motion::hover(ctx, toggle.id.with("hot"), toggle.hovered());
            label(p, toggle.rect.left_center() + vec2(3., 0.), title, 13., SUB);
            crate::dialogs::setting_switch(
                p,
                &toggle,
                toggle.rect.right_center() - vec2(26., 0.),
                enabled,
                over,
            );
            toggle.clicked()
        };
        let numbers = self.store.data.quota_numbers;
        if switch(
            "quota-numbers",
            268.,
            "显示数字",
            "在圆环下方显示各周期的剩余百分比",
            numbers,
        ) && self.change(|data| data.quota_numbers = !numbers)
        {
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        let enabled = self.store.data.quota_alerts;
        if switch(
            "quota-alerts",
            152.,
            "桌宠提醒",
            "额度较低、即将重置或恢复时，让桌宠短暂提醒",
            enabled,
        ) && self.change(|data| data.quota_alerts = !enabled)
        {
            self.quotas.clear_alerts();
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        let refresh = area(
            ui,
            "quota-refresh",
            center(r.right() - 54., r.top() + 29., 78., 30.),
            "",
        );
        p.rect_filled(
            refresh.rect,
            15,
            if refresh.hovered() {
                rgb(0xdceafe)
            } else {
                FAINT
            },
        );
        icon(
            p,
            "rotate-ccw",
            refresh.rect.center() - vec2(21., 0.),
            14.,
            BLUE,
        );
        centered(p, refresh.rect.center() + vec2(8., 0.), "刷新", 13., BLUE);
        if refresh.clicked() {
            for m in &mut self.quotas.meters {
                if m.pending.is_none() {
                    m.next = None;
                }
            }
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        for (i, provider) in ALL.into_iter().enumerate() {
            let meter = &self.quotas.meters[i];
            let enabled = self.store.data.pet_quotas[i];
            let hit = center(
                r.center().x,
                at.y + 78. + i as f32 * 51.,
                r.width() - 32.,
                47.,
            );
            let controls = meter.reading.as_ref().filter(|_| enabled && numbers);
            let row = area(
                ui,
                ("quota-choice", i),
                service_control(hit, controls.is_some()),
                "",
            );
            let hot = motion::hover(ctx, row.id.with("over"), row.hovered());
            p.rect_filled(hit, 12, motion::mix(rgb(0xf4f7fb), FAINT, hot));
            let a = hit.left_center();
            meter.paint(p, provider, a + vec2(24., 0.), 0., row.id);
            let title_y = if controls.is_some() { -11. } else { -9. };
            label(p, a + vec2(53., title_y), provider.name(), 14., INK);
            if let Some(feed) = &meter.feed {
                let x = a.x
                    + if provider == Provider::Codex {
                        131.
                    } else {
                        148.
                    };
                let available = hit.right() - 74. - x;
                let status = short(p, &feed.summary(now()), font(11.5), available);
                label(
                    p,
                    pos2(x, a.y + title_y),
                    &status,
                    11.5,
                    match meter.effect() {
                        Some(_) if provider == Provider::Codex => provider.color(),
                        Some(Effect::Completed) => BLUE,
                        Some(Effect::Scheduled) => rgb(0xa05a04),
                        None => SUB,
                    },
                );
            }
            if let Some(limits) = controls {
                let visible = self.store.data.quota_visible[i];
                let mut change = None;
                for (index, (slot, reading)) in limits.number_rows().enumerate() {
                    if number_button(
                        ui,
                        p,
                        row.id.with(("number", slot)),
                        number_control(hit, index),
                        reading,
                        visible[slot],
                    ) {
                        change = Some(slot);
                    }
                }
                if let Some(slot) = change
                    && self.change(|data| data.quota_visible[i][slot] = !visible[slot])
                {
                    ctx.request_repaint_of(ViewportId::ROOT);
                }
            } else {
                let text = if enabled && (meter.reading.is_some() || meter.pending.is_some()) {
                    meter.summary()
                } else if enabled {
                    format!("暂无数据 · {}", provider.source())
                } else {
                    provider.source().to_owned()
                };
                let text = short(p, &text, font(12.), hit.width() - 125.);
                label(p, a + vec2(53., 10.), &text, 12., SUB);
            }
            crate::dialogs::setting_switch(
                p,
                &row,
                hit.right_center() - vec2(37., 0.),
                enabled,
                hot,
            );
            if row.clicked() && self.change(|data| data.pet_quotas[i] = !enabled) {
                self.quotas.meters[i] = Meter::default();
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        }
        let on = self.store.data.public_resets;
        let control = area(
            ui,
            "public-resets",
            center(r.center().x, at.y + 269., r.width() - 32., 32.),
            "仅查询已开启的 ChatGPT 和 Antigravity，每 3 分钟匿名访问 didcodexreset.com 和 agyreset.com",
        );
        let over = motion::hover(ctx, control.id.with("over"), control.hovered());
        let left = control.rect.left_center();
        icon(
            p,
            "globe",
            left + vec2(13., 0.),
            16.,
            if on { BLUE } else { SUB },
        );
        label(p, left + vec2(28., 0.), "平台重置动态", 13., INK);
        label(
            p,
            left + vec2(123., 0.),
            "Did Codex Reset  ·  AgyReset",
            12.,
            SUB,
        );
        crate::dialogs::setting_switch(
            p,
            &control,
            control.rect.right_center() - vec2(37., 0.),
            on,
            over,
        );
        if control.clicked() && self.change(|s| s.public_resets = !on) {
            for meter in &mut self.quotas.meters {
                meter.feed = None;
            }
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_and_weekly_periods_stay_distinct_in_the_picker_and_tooltip() {
        let window = |label: &str, remaining, reset| Reading {
            label: label.to_owned(),
            remaining,
            reset,
            updated: None,
        };
        let five = window("5 小时", 63., Some(7300));
        let weekly = window("每周", 19., Some(180100));
        assert_eq!(detail(&five, 100), "5 小时 · 还剩 63%，距离重置还有 2 小时");
        assert_eq!(
            detail(&weekly, 100),
            "每周 · 还剩 19%，距离重置还有 2 天 2 小时"
        );
        let mut meter = Meter {
            reading: Limits::pair(Some(weekly), Some(five)),
            ..Default::default()
        };
        assert_eq!(meter.summary(), "剩余  5 小时 63%   ·   每周 19%");
        meter.reading = Some(Limits::single(window("每周", 20., None)));
        assert_eq!(meter.summary(), "每周 · 还剩 20%，暂时查不到重置时间");
    }

    #[test]
    fn number_rows_match_visible_periods_and_preserve_small_amounts() {
        let reading = |label: &str, remaining| Reading {
            label: label.into(),
            remaining,
            reset: None,
            updated: None,
        };
        let ctx = Context::default();
        crate::art::init(&ctx);
        let c = pos2(70., 80.);
        let both = || Limits::pair(Some(reading("每周", 56.)), Some(reading("5 小时", 79.)));
        let weekly = || Some(Limits::single(reading("每周", 56.)));
        for (reading, visible, expected) in [
            (None, [true, true], vec![]),
            (weekly(), [false, true], vec!["1w 56%"]),
            (weekly(), [true, false], vec![]),
            (both(), [true, true], vec!["5h 79%", "1w 56%"]),
            (both(), [true, false], vec!["5h 79%"]),
            (both(), [false, true], vec!["1w 56%"]),
            (both(), [false, false], vec![]),
            (
                Limits::pair(Some(reading("每日", 0.4)), Some(reading("每月", 100.))),
                [true, true],
                vec!["日 <1%", "月 100%"],
            ),
            (
                Limits::pair(Some(reading("Flash", 54.)), Some(reading("Pro", 12.))),
                [false, true],
                vec!["Pro 12%"],
            ),
        ] {
            let meter = Meter {
                reading,
                ..Default::default()
            };
            let frame = ctx.run(RawInput::default(), |ctx| {
                let painter = ctx.layer_painter(LayerId::background());
                meter.numbers(&painter, c, visible, &mut vec![]);
            });
            let mut actual = vec![];
            let mut bottom = c.y + BADGE;
            for shape in &frame.shapes {
                if let Shape::Text(t) = &shape.shape
                    && t.override_text_color.is_none()
                {
                    let ink = t.galley.mesh_bounds.translate(t.pos.to_vec2());
                    assert!(ink.top() > bottom && ink.width() < NUMBER_SPACING);
                    if actual.is_empty() {
                        // Hiding the outer reading leaves no empty first line.
                        assert!(ink.top() < c.y + BADGE + 16.);
                    }
                    bottom = ink.bottom();
                    actual.push(t.galley.text());
                }
            }
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn number_controls_are_independent_of_the_service_switch() {
        for i in 0..4 {
            let row = center(219., 78. + i as f32 * 51., 406., 47.);
            let service = service_control(row, true);
            assert_eq!(service_control(row, false), row);
            assert!(service.contains(row.right_center() - vec2(37., 0.)));
            let buttons = [number_control(row, 0), number_control(row, 1)];
            assert!(!buttons[0].intersects(buttons[1]));
            for hit in buttons {
                assert!(!hit.intersects(service));
                assert!(row.contains_rect(hit));
                assert!(hit.width() >= 88. && hit.height() >= 24.);
            }
        }
    }

    #[test]
    fn tooltip_does_not_cover_the_wider_numeric_row() {
        for width in [720., 1440.] {
            let screen = rect(0., 0., width, 899.);
            for x in [125., width / 2., width - 125.] {
                let pet = pos2(x, 727.);
                let tip = tip_rect(screen, pet, vec2(370., 74.), true);
                let row = center(
                    x,
                    pet.y + BELOW_PET + 19.,
                    3. * NUMBER_SPACING + NUMBER_WIDTH,
                    80.,
                );
                assert!(screen.shrink(6.).contains_rect(tip));
                assert!(screen.shrink(6.).contains_rect(row));
                assert!(!tip.intersects(row));
            }
        }
    }

    #[test]
    fn paired_rings_keep_their_white_margin_and_gap_during_hover() {
        let reading = |label: &str| Reading {
            label: label.to_owned(),
            remaining: 100.,
            reset: None,
            updated: None,
        };
        let meter = Meter {
            reading: Limits::pair(Some(reading("5 小时")), Some(reading("每周"))),
            ..Default::default()
        };
        let ctx = Context::default();
        let center = pos2(60., 60.);
        for hot in [0., 0.5, 1.] {
            let frame = ctx.run(RawInput::default(), |ctx| {
                let painter = ctx.layer_painter(LayerId::background());
                meter.paint(&painter, Provider::Codex, center, hot, Id::new("quota"));
            });
            let mut circles = frame.shapes.iter().filter_map(|shape| match &shape.shape {
                Shape::Circle(circle) if circle.center == center && circle.stroke.color != EDGE => {
                    Some(circle)
                }
                _ => None,
            });
            let disc = circles.next().unwrap();
            let outer = circles.next().unwrap();
            let inner = circles.next().unwrap();
            let margin = disc.radius - outer.radius - outer.stroke.width * 0.5;
            let gap = outer.radius - inner.radius - (outer.stroke.width + inner.stroke.width) * 0.5;
            assert!(margin >= 3.5, "white margin shrank to {margin}");
            assert!(gap >= 2., "gap shrank to {gap}");
        }
    }

    #[test]
    fn progress_colors_contrast_with_the_unused_track() {
        let luminance = |color: Color32| {
            let [r, g, b, _] = Rgba::from(color).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        for provider in ALL {
            for color in [provider.color(), provider.inner_color()] {
                let contrast = (luminance(EDGE) + 0.05) / (luminance(color) + 0.05);
                assert!(contrast >= 3., "{provider:?} track contrast {contrast}");
            }
        }
    }

    #[test]
    fn paired_tooltip_avoids_other_meters_and_fits_the_desktop_edges() {
        for width in [720., 1440.] {
            let screen = rect(0., 0., width, 899.);
            for x in [108., width / 2., width - 108.] {
                let pet = pos2(x, 774.);
                let bounds = tip_rect(screen, pet, vec2(350., 54.), false);
                let row = center(x, pet.y + BELOW_PET, 2. * HALF_ROW, 2. * BADGE);
                assert!(screen.shrink(6.).contains_rect(bounds));
                assert!(screen.shrink(6.).contains_rect(row));
                assert!(!bounds.intersects(row));
            }
        }
    }
}
