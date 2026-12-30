//! The pet panel has a native input mask. Keep the list, hover details and
//! their hit targets on this surface, even when the last row opens upwards.
use super::*;
mod balance;

#[derive(Clone, Copy)]
struct Menu {
    service: usize,
    frame: u64,
}

fn id(ctx: &Context, wide: bool) -> Id {
    Id::new(("quota-frequency", ctx.viewport_id(), wide))
}

pub(super) fn opened(ctx: &Context, wide: bool) -> Option<usize> {
    let key = id(ctx, wide);
    let menu = ctx.data(|d| d.get_temp::<Menu>(key))?;
    // A switch to another settings page or a closed panel ends this menu.
    (ctx.cumulative_frame_nr().saturating_sub(menu.frame) <= 1).then_some(menu.service)
}

fn close(ctx: &Context, wide: bool) {
    let key = id(ctx, wide);
    ctx.data_mut(|d| d.remove::<Menu>(key));
    ctx.request_repaint();
}

impl Quotas {
    // The desktop surface processes Escape before painting the pet.
    pub(crate) fn dismiss_frequency(&self, ctx: &Context) -> bool {
        if !self.panel || opened(ctx, false).is_none() {
            return false;
        }
        close(ctx, false);
        ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        true
    }
}

fn anchor(panel: Rect, index: usize) -> Rect {
    let (first, step, w, h) = if panel.width() > 490. {
        (94., 85., 96., 36.)
    } else {
        (85., 73., 86., 32.)
    };
    center(
        panel.right() - 24. - w * 0.5,
        panel.top() + first + step * index as f32,
        w,
        h,
    )
}

fn place(panel: Rect, from: Rect, size: Vec2) -> Rect {
    let inside = panel.shrink(9.);
    let x = from.center().x - size.x * 0.5;
    let y = if from.center().y < inside.center().y {
        from.bottom() + 5.
    } else {
        from.top() - size.y - 5.
    };
    let size = size.min(inside.size());
    let start = pos2(x, y).clamp(inside.min, (inside.max - size).max(inside.min));
    Rect::from_min_size(start, size)
}

pub(super) fn hint(p: &Painter, panel: Rect, from: Rect, text: &str) {
    let text = p.layout(text.to_owned(), font(12.5), WHITE, panel.width() - 66.);
    let bounds = place(panel, from, text.size() + vec2(24., 15.));
    let p = p.with_clip_rect(panel.shrink(7.));
    shadow(&p, bounds, 10);
    p.rect_filled(bounds, 10, INK);
    p.galley(bounds.min + vec2(12., 7.5), text, WHITE);
}

fn list_bounds(panel: Rect, index: usize) -> Rect {
    let step = if panel.width() > 490. { 32. } else { 27. };
    let button = anchor(panel, index);
    let size = vec2(116., INTERVALS.len() as f32 * step + 8.);
    place(panel, button, size)
}

fn option(list: Rect, index: usize) -> Rect {
    let inner = list.shrink(4.);
    let step = inner.height() / INTERVALS.len() as f32;
    rect(
        inner.left(),
        inner.top() + index as f32 * step,
        inner.width(),
        step,
    )
}

impl Meter {
    fn account_detail(&self, provider: Provider, enabled: bool) -> String {
        if !enabled {
            return "未开启".into();
        }
        if let Some(limits) = &self.reading {
            if let Some(hint) = &limits.account_hint {
                return hint.clone();
            }
            let mut status = format!("已连接 · {}", number_text(&limits.outer));
            if let Some(inner) = limits.inner.as_ref() {
                status.push_str(" · ");
                status.push_str(&number_text(inner));
            }
            return status;
        }
        if self.pending.is_some() || self.issue.is_some() {
            return self.status().into();
        }
        match provider {
            Provider::Codex => "请确认已登录 Codex",
            Provider::Antigravity => "等待 Antigravity 更新",
            Provider::Claude => "等待 Claude Code 状态行更新",
            Provider::Grok => "请确认已登录 Grok Build",
        }
        .into()
    }
}

impl App {
    pub(super) fn quota_frequency(
        &mut self,
        ui: &Ui,
        p: &Painter,
        panel: Rect,
        menu: Option<usize>,
        options: Rect,
    ) {
        let ctx = ui.ctx();
        let wide = panel.width() > 490.;
        let mut open = menu;
        let mut tip = None;
        for (i, provider) in ALL.into_iter().enumerate() {
            let button = anchor(panel, i);
            let row = center(
                panel.center().x,
                button.center().y,
                panel.width() - 28.,
                if wide { 78. } else { 68. },
            );
            let select = area(ui, ("quota-interval", i), button, "");
            if menu.is_none() && select.clicked() {
                open = Some(i);
                ctx.request_repaint();
            }
            let active = open == Some(i);
            let over = hover(
                ctx,
                select.id.with("hot"),
                active || (open.is_none() && select.hovered()),
            );
            let left = row.left_center();
            p.rect_filled(row, 12, mix(rgb(0xf5f7fb), rgb(0xeff5ff), over));
            let badge = left + vec2(if wide { 25. } else { 21. }, 0.);
            p.circle_filled(badge, if wide { 17. } else { 15. }, WHITE);
            provider.glyph(p, badge, if wide { 1.2 } else { 1.08 });
            p.text(
                left + vec2(if wide { 51. } else { 43. }, 0.),
                Align2::LEFT_CENTER,
                provider.name(),
                bold(if wide { 14. } else { 13. }),
                INK,
            );

            let enabled = self.store.data.pet_quotas[i];
            let meter = &self.quotas.meters[i];
            let field = Rect::from_min_max(
                row.min + vec2(if wide { 150. } else { 127. }, 3.),
                pos2(
                    button.left() - if wide { 19. } else { 13. },
                    row.bottom() - 3.,
                ),
            );
            let account = if enabled && provider == Provider::Codex {
                Some(
                    self.quotas
                        .details
                        .display(ctx, meter.account, meter.pending.is_some()),
                )
            } else {
                None
            };
            let detail = balance::paint(p, field, provider, meter, enabled, account, select.id);
            if open.is_none() && ui.rect_contains_pointer(field) {
                let elapsed = ctx.input(|i| i.pointer.time_since_last_movement());
                if elapsed >= 0.55 {
                    tip = Some((field, detail));
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_secs_f32(0.55 - elapsed));
                }
            }

            p.rect_filled(button, 9, WHITE);
            p.rect_stroke(
                button,
                9,
                Stroke::new(1_f32, mix(rgb(0xd4e0f0), BLUE, over)),
                StrokeKind::Inside,
            );
            let period = minutes(self.store.data.quota_minutes[i]);
            centered(
                p,
                button.center() - vec2(10., 0.),
                &format!("{period} 分钟"),
                13.,
                mix(INK, BLUE, over),
            );
            let c = button.right_center() - vec2(17., 0.);
            let turn = motion::fade(ctx, select.id.with("turn"), active, 0.13);
            let dy = 2. - 4. * turn;
            p.add(Shape::line(
                vec![c - vec2(4., dy), c + vec2(0., dy), c + vec2(4., -dy)],
                Stroke::new(1.6_f32, mix(SUB, BLUE, over)),
            ));
        }
        self.quota_switches(ui, p, options, panel, open.is_none());
        if let Some(i) = open {
            self.frequency_menu(ui, p, panel, i, menu.is_none());
        } else if let Some((from, detail)) = tip {
            hint(p, panel, from, &detail);
        }
    }

    fn frequency_menu(&mut self, ui: &Ui, p: &Painter, panel: Rect, i: usize, opening: bool) {
        let ctx = ui.ctx();
        let wide = panel.width() > 490.;
        let list = list_bounds(panel, i);
        let key = id(ctx, wide);
        // Register the shield after all controls, before the list, so clicking
        // through a menu never changes a switch or another provider's timing.
        ui.interact(panel.shrink(8.), key.with("shield"), Sense::click());
        let dismiss = ctx.input_mut(|s| {
            s.consume_key(Modifiers::NONE, Key::Escape)
                || s.events
                    .iter()
                    .any(|e| matches!(e, Event::WindowFocused(false)))
                || (!opening
                    && s.pointer.any_released()
                    && s.pointer
                        .interact_pos()
                        .is_none_or(|pos| !list.contains(pos)))
        });
        if dismiss {
            close(ctx, wide);
            return;
        }
        let state = Menu {
            service: i,
            frame: ctx.cumulative_frame_nr(),
        };
        ctx.data_mut(|d| d.insert_temp(key, state));
        let p = &p.with_clip_rect(panel.shrink(4.));
        shadow(p, list, 12);
        p.rect_filled(list, 12, WHITE);
        p.rect_stroke(
            list,
            12,
            Stroke::new(1_f32, rgb(0xd4e0f0)),
            StrokeKind::Inside,
        );
        for (j, period) in INTERVALS.into_iter().enumerate() {
            let hit = option(list, j);
            let choice = area(ui, ("quota-minutes", i, j), hit, "");
            let on = minutes(self.store.data.quota_minutes[i]) == period;
            let hot = hover(ctx, choice.id.with("hot"), choice.hovered());
            if on || hot > 0. {
                p.rect_filled(
                    hit,
                    8,
                    mix(if on { FAINT } else { WHITE }, rgb(0xe0ecff), hot),
                );
            }
            let ink = if on { BLUE } else { INK };
            label(
                p,
                hit.left_center() + vec2(10., 0.),
                &format!("{period} 分钟"),
                13.,
                ink,
            );
            if on {
                icon(p, "check", hit.right_center() - vec2(15., 0.), 15., BLUE);
            }
            if choice.clicked() {
                if !on && self.change(|s| s.quota_minutes[i] = period) {
                    ctx.request_repaint_of(ViewportId::ROOT);
                }
                close(ctx, wide);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_fallback_obeys_switches_and_only_uses_available_windows() {
        let reading = |label: &str, remaining| Reading {
            remaining,
            label: label.into(),
            reset: None,
            updated: None,
        };
        let mut meter = Meter {
            reading: Limits::pair(Some(reading("每周", 65.)), Some(reading("5 小时", 90.))),
            ..Default::default()
        };
        let provider = Provider::Antigravity;
        assert_eq!(meter.account_detail(provider, false), "未开启");
        assert_eq!(
            meter.account_detail(provider, true),
            "已连接 · 5h 90% · 1w 65%"
        );
        meter.reading = Some(Limits::single(reading("每周", 0.)));
        assert_eq!(meter.account_detail(provider, true), "已连接 · 1w 0%");
        meter.reading = None;
        meter.issue = Some("请安装官方 agy");
        assert_eq!(meter.account_detail(provider, true), "请安装官方 agy");
    }

    #[test]
    fn each_interval_is_clickable_inside_the_panel() {
        for panel in [
            rect(200., 310., 438., Quotas::SCHEDULE_HEIGHT),
            rect(20., 24., 534., 458.),
        ] {
            for i in 0..ALL.len() {
                let trigger = anchor(panel, i);
                let list = list_bounds(panel, i);
                assert!(panel.shrink(9.).contains_rect(list));
                assert!(!trigger.intersects(list));
                assert_eq!(trigger.bottom() < list.top(), i < 2);
                for j in 0..INTERVALS.len() {
                    let item = option(list, j);
                    assert!(list.contains_rect(item));
                    assert!(item.height() >= 27.);
                    if j > 0 {
                        assert!(option(list, j - 1).bottom() <= item.top());
                    }
                }
            }
        }
    }
}
