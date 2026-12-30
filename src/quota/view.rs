use super::*;
use crate::{App, art::*, desk::rounded_hits, motion};
use egui::*;
use std::f32::consts::{FRAC_PI_2, TAU};

impl Provider {
    fn name(self) -> &'static str {
        match self {
            Self::Codex => "ChatGPT",
            Self::Gemini => "Gemini",
            Self::Claude => "Claude",
            Self::Grok => "Grok",
        }
    }
    fn color(self) -> Color32 {
        rgb(match self {
            Self::Codex => 0x0a9475,
            Self::Gemini => 0x456ced,
            Self::Claude => 0xd36740,
            Self::Grok => 0x283449,
        })
    }
    fn source(self) -> &'static str {
        match self {
            Self::Codex => "Codex CLI 或 Quosparr",
            Self::Gemini => "Antigravity CLI 或 Quosparr",
            Self::Claude => "Claude Code 状态行或 Quosparr",
            Self::Grok => "Quosparr",
        }
    }

    fn glyph(self, p: &Painter, c: Pos2) {
        let color = self.color();
        match self {
            Self::Codex => {
                for i in 0..6 {
                    let a = TAU * i as f32 / 6.;
                    let point = |x, y| c + emath::Rot2::from_angle(a) * vec2(x, y);
                    p.add(Shape::line(
                        vec![
                            point(2., -1.2),
                            point(2., -5.9),
                            point(4.3, -6.9),
                            point(6.9, -5.2),
                            point(7., -2.2),
                            point(4.5, -0.8),
                        ],
                        Stroke::new(1.55_f32, color),
                    ));
                }
            }
            Self::Gemini => {
                for (i, ink) in [0x4485f7, 0x7e74f7, 0xb372e7, 0x547dfa]
                    .into_iter()
                    .enumerate()
                {
                    let point =
                        |x, y| c + emath::Rot2::from_angle(i as f32 * FRAC_PI_2) * vec2(x, y);
                    for (x, y, a, b) in [(9., 0., 4., 1.7), (4., 1.7, 1.7, 4.), (1.7, 4., 0., 9.)] {
                        p.add(Shape::convex_polygon(
                            vec![c, point(x, y), point(a, b)],
                            rgb(ink),
                            Stroke::NONE,
                        ));
                    }
                }
            }
            Self::Claude => {
                for i in 0..13 {
                    let d = Vec2::angled(i as f32 * TAU / 13.);
                    p.line_segment(
                        [c, c + d * (7.8 + 0.8 * (i % 2) as f32)],
                        Stroke::new(2.1_f32, color),
                    );
                }
            }
            Self::Grok => {
                p.circle_stroke(c, 6.4, Stroke::new(2_f32, color));
                p.line_segment(
                    [c + vec2(-7., 7.), c + vec2(7., -7.)],
                    Stroke::new(2.2_f32, color),
                );
            }
        }
    }
}

fn detail(reading: &Reading, stamp: u64) -> String {
    let time = match reading.reset {
        Some(deadline) => {
            let minutes = deadline.saturating_sub(stamp).div_ceil(60);
            match minutes {
                0 => "即将重置".into(),
                1..60 => format!("{minutes} 分后重置"),
                60..1440 if minutes.is_multiple_of(60) => format!("{} 小时后重置", minutes / 60),
                60..1440 => format!("{} 时 {} 分后重置", minutes / 60, minutes % 60),
                _ if (minutes / 60).is_multiple_of(24) => format!("{} 天后重置", minutes / 1440),
                _ => format!("{} 天 {} 时后重置", minutes / 1440, minutes / 60 % 24),
            }
        }
        None => "重置时间未知".into(),
    };
    format!(
        "{} · 剩余 {:.0}% · {time}",
        reading.label, reading.remaining
    )
}

fn tip_rect(screen: Rect, pet: Pos2, size: Vec2) -> Rect {
    let safe = screen.shrink(6.);
    let offset = 94. + size.x / 2.;
    let mut pos = pet
        + vec2(
            if pet.x > screen.center().x {
                -offset
            } else {
                offset
            },
            94.,
        );
    let lo = safe.min + size * 0.5;
    let hi = (safe.max - size * 0.5).max(lo);
    pos = pos.clamp(lo, hi);
    // Narrow screens may have room only above the row of four circles.
    if (pos.x - pet.x).abs() < 83. + size.x / 2. {
        pos.y = (pet.y + 71. - size.y / 2.).clamp(lo.y, hi.y);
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

    fn tooltip(&self, ui: &Ui, provider: Provider, pet: Pos2, hits: &mut Vec<Rect>) {
        let ctx = ui.ctx();
        let p = ctx.layer_painter(LayerId::new(Order::Tooltip, ui.id().with("quota-tip")));
        let stamp = now();
        let lines = match &self.reading {
            Some(limits) => match &limits.inner {
                Some(inner) => vec![
                    format!("外圈  {}", detail(&limits.outer, stamp)),
                    format!("内圈  {}", detail(inner, stamp)),
                ],
                None => vec![detail(&limits.outer, stamp)],
            },
            None => vec![self.status().to_owned()],
        };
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
            let accent = motion::mix(provider.color(), WHITE, if i == 0 { 0.16 } else { 0.62 });
            p.circle_filled(pos2(separator + 12., y), 3.2, accent);
            p.galley(pos2(separator + 21., y - row.size().y * 0.5), row, WHITE);
        }
    }

    fn paint(&self, p: &Painter, provider: Provider, c: Pos2, hot: f32, id: Id) {
        let accent = provider.color();
        p.circle_filled(c, 18., white(248));
        if let Some(limits) = &self.reading {
            let fraction = |key: &str, value: &Reading| {
                motion::glide(p.ctx(), id.with(key), value.remaining / 100., 0.26)
            };
            let outer = fraction("outer", &limits.outer);
            if let Some(inner) = &limits.inner {
                ring(
                    p,
                    c,
                    15.55 + hot * 0.45,
                    Stroke::new(2.45_f32, accent),
                    outer,
                );
                let lighter = motion::mix(accent, WHITE, 0.38);
                ring(
                    p,
                    c,
                    11.95 + hot * 0.3,
                    Stroke::new(2.15_f32, lighter),
                    fraction("inner", inner),
                );
            } else {
                let ink = if limits.outer.remaining <= 10. {
                    RED
                } else {
                    accent
                };
                ring(p, c, 14.6 + hot * 0.7, Stroke::new(2.85_f32, ink), outer);
            }
        } else {
            p.circle_stroke(c, 14.6 + hot * 0.7, Stroke::new(2.7_f32, EDGE));
        }
        provider.glyph(p, c);
        if self.reading.is_none() {
            let mark = c + vec2(11., 11.);
            p.circle_filled(mark, 5.5, if self.pending.is_some() { accent } else { DIM });
            p.line_segment(
                [mark - vec2(2.6, 0.), mark + vec2(2.6, 0.)],
                Stroke::new(1.4_f32, WHITE),
            );
        }
    }
}

impl Quotas {
    pub(crate) fn rings(
        &self,
        ui: &Ui,
        pet: Pos2,
        enabled: [bool; 4],
        hits: &mut Vec<Rect>,
    ) -> bool {
        let count = enabled.iter().filter(|v| **v).count();
        if count == 0 {
            return false;
        }
        let mut open = false;
        let mut left = pet.x - (count - 1) as f32 * 21.;
        for (i, provider) in ALL.into_iter().enumerate() {
            if !enabled[i] {
                continue;
            }
            let c = pos2(left, pet.y + 94.);
            left += 42.;
            let hit = Rect::from_center_size(c, Vec2::splat(36.));
            rounded_hits(hits, hit, 18., ui.ctx().pixels_per_point());
            let row = area(ui, ("quota", i), hit, "");
            let hot = motion::hover(ui.ctx(), row.id.with("hot"), row.hovered());
            self.meters[i].paint(ui.painter(), provider, c, hot, row.id);
            if row.hovered() {
                self.meters[i].tooltip(ui, provider, pet, hits);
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
            let row = area(ui, ("quota-choice", i), hit, "");
            let hot = motion::hover(ctx, row.id.with("over"), row.hovered());
            p.rect_filled(hit, 12, motion::mix(rgb(0xf4f7fb), FAINT, hot));
            let a = hit.left_center();
            meter.paint(p, provider, a + vec2(24., 0.), 0., row.id);
            label(p, a + vec2(53., -9.), provider.name(), 14., INK);
            let text = if enabled && (meter.reading.is_some() || meter.pending.is_some()) {
                meter.summary()
            } else if enabled {
                format!("暂无数据 · {}", provider.source())
            } else {
                provider.source().to_owned()
            };
            label(p, a + vec2(53., 10.), &text, 12., SUB);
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
        centered(
            p,
            pos2(r.center().x, at.y + 270.),
            "圆环显示剩余额度 · 每 5 分钟从本机缓存或已登录的 CLI 更新",
            12.,
            SUB,
        );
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
        assert_eq!(detail(&five, 100), "5 小时 · 剩余 63% · 2 小时后重置");
        assert_eq!(detail(&weekly, 100), "每周 · 剩余 19% · 2 天 2 时后重置");
        let mut meter = Meter {
            reading: Limits::pair(Some(weekly), Some(five)),
            ..Default::default()
        };
        assert_eq!(meter.summary(), "剩余  5 小时 63%   ·   每周 19%");
        meter.reading = Some(Limits::single(window("每周", 20., None)));
        assert_eq!(meter.summary(), "每周 · 剩余 20% · 重置时间未知");
    }

    #[test]
    fn paired_tooltip_avoids_other_meters_and_fits_the_desktop_edges() {
        for width in [720., 1440.] {
            let screen = rect(0., 0., width, 899.);
            for x in [108., width / 2., width - 108.] {
                let pet = pos2(x, 774.);
                let bounds = tip_rect(screen, pet, vec2(350., 54.));
                let row = center(x, pet.y + 94., 162., 36.);
                assert!(screen.shrink(6.).contains_rect(bounds));
                assert!(!bounds.intersects(row));
            }
        }
    }
}
