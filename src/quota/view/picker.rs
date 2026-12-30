//! Compact pet popover and full-size preferences share one set of controls.
use super::*;
use crate::{
    dialogs::setting_switch,
    motion::{hover, mix},
};

impl App {
    fn quota_switches(&mut self, ui: &Ui, p: &Painter, r: Rect) {
        let ctx = ui.ctx();
        let choices = [
            (
                "显示数字",
                "在圆环下方显示剩余百分比，可按周期隐藏",
                self.store.data.quota_numbers,
            ),
            (
                "桌宠提醒",
                "额度较低、即将重置或恢复时提醒",
                self.store.data.quota_alerts,
            ),
            (
                "重置动态",
                "仅查询已开启的 ChatGPT 和 Antigravity，每 3 分钟匿名访问 didcodexreset.com 和 agyreset.com",
                self.store.data.public_resets,
            ),
        ];
        for (i, (name, hint, on)) in choices.into_iter().enumerate() {
            let c = r.left_center() + vec2(r.width() * (i as f32 + 0.5) / 3., 0.);
            let row = area(
                ui,
                ("quota-switch", i),
                Rect::from_center_size(c, vec2(r.width() / 3. - 7., 34.)),
                hint,
            );
            let hot = hover(ctx, row.id.with("hot"), row.hovered());
            label(p, c - vec2(54., 0.), name, 13., SUB);
            setting_switch(p, &row, c + vec2(32., 0.), on, hot);
            if row.clicked() {
                match i {
                    0 => {
                        self.change(|s| s.quota_numbers = !on);
                    }
                    1 => {
                        if self.change(|s| s.quota_alerts = !on) {
                            self.quotas.clear_alerts();
                        }
                    }
                    _ => {
                        if self.change(|s| s.public_resets = !on) {
                            for m in &mut self.quotas.meters {
                                m.feed = None;
                            }
                        }
                    }
                }
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        }
    }

    fn quota_frequency(&mut self, ui: &Ui, p: &Painter, r: Rect, wide: bool) {
        let width = if wide { 74. } else { 59. };
        let step = if wide { 72. } else { 45. };
        for (i, provider) in ALL.into_iter().enumerate() {
            let mid = r.left_top() + vec2(0., if wide { 90. } else { 74. } + step * i as f32);
            provider.glyph(p, mid + vec2(30., 0.), 1.2);
            label(p, mid + vec2(51., 0.), provider.name(), 14., INK);
            let rail = center(
                r.right() - 17. - width * 2.,
                mid.y,
                width * 4.,
                if wide { 40. } else { 33. },
            );
            p.rect_filled(rail, 11, rgb(0xeff3f8));
            for (j, interval) in INTERVALS.into_iter().enumerate() {
                let at = rail.left_center() + vec2((j as f32 + 0.5) * width, 0.);
                let rect = Rect::from_center_size(at, vec2(width - 4., rail.height() - 5.));
                let row = area(ui, ("quota-minutes", i, j), rect, "");
                let on = minutes(self.store.data.quota_minutes[i]) == interval;
                if on {
                    shadow(p, rect, 9);
                    p.rect_filled(rect, 9, WHITE);
                }
                centered(
                    p,
                    at,
                    &format!("{interval} 分钟"),
                    13.,
                    if on || row.hovered() { BLUE } else { SUB },
                );
                if row.clicked() && !on && self.change(|s| s.quota_minutes[i] = interval) {
                    ui.ctx().request_repaint_of(ViewportId::ROOT);
                }
            }
        }
    }

    pub(crate) fn quota_picker(&mut self, ui: &Ui, p: &Painter, r: Rect) {
        let wide = r.height() > 350.;
        let ctx = ui.ctx();
        let settings_id = ui.id().with("quota-scheduling");
        let editing = ctx.data(|d| d.get_temp::<bool>(settings_id).unwrap_or(false));
        let header = r.left_top() + vec2(if wide { 16. } else { 49. }, 27.);
        p.text(
            header,
            Align2::LEFT_CENTER,
            if editing {
                "显示与刷新"
            } else if wide {
                "额度服务"
            } else {
                "AI 额度"
            },
            bold(16.),
            INK,
        );
        let toggle = area(
            ui,
            "quota-edit",
            center(
                r.right() - if editing { 58. } else { 160. },
                header.y,
                if editing { 82. } else { 118. },
                32.,
            ),
            "",
        );
        p.rect_filled(
            toggle.rect,
            10,
            if toggle.hovered() {
                rgb(0xddeaff)
            } else {
                FAINT
            },
        );
        icon(
            p,
            if editing { "check" } else { "settings-2" },
            toggle.rect.left_center() + vec2(19., 0.),
            16.,
            BLUE,
        );
        centered(
            p,
            toggle.rect.center() + vec2(10., 0.),
            if editing { "完成" } else { "显示与刷新" },
            13.,
            BLUE,
        );
        if toggle.clicked() {
            ctx.data_mut(|d| d.insert_temp(settings_id, !editing));
            ctx.request_repaint();
        }
        let options = Rect::from_center_size(
            r.center_bottom() - vec2(0., if wide { 30. } else { 25. }),
            vec2(r.width() - 16., 45.),
        );
        if wide || editing {
            p.hline(
                r.left() + 16. ..=r.right() - 16.,
                options.top() - 3.,
                Stroke::new(1_f32, EDGE),
            );
            self.quota_switches(ui, p, options);
        }
        if editing {
            self.quota_frequency(ui, p, r, wide);
            return;
        }
        let refresh = area(
            ui,
            "quota-refresh",
            center(r.right() - 54., header.y, 78., 32.),
            "刷新所有已开启的服务",
        );
        let pending = self.quotas.meters.iter().any(|m| m.pending.is_some());
        let tone = if pending { DIM } else { BLUE };
        p.rect_filled(
            refresh.rect,
            10,
            if refresh.hovered() {
                rgb(0xddeaff)
            } else {
                FAINT
            },
        );
        icon(
            p,
            "rotate-ccw",
            refresh.rect.center() - vec2(21., 0.),
            15.,
            tone,
        );
        centered(
            p,
            refresh.rect.center() + vec2(9., 0.),
            if pending { "读取中" } else { "刷新" },
            12.5,
            tone,
        );
        if refresh.clicked() {
            for m in &mut self.quotas.meters {
                if m.pending.is_none() {
                    m.next = None;
                }
            }
            self.quotas.details.refresh();
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        let codex = self.store.data.pet_quotas[0];
        let info = if !codex {
            0.
        } else if wide {
            47.
        } else {
            28.
        };
        let spacing = if wide {
            (r.height() - 128. - info) / 4.
        } else {
            (r.height() - 57. - info) / 4.
        };
        for (i, provider) in ALL.into_iter().enumerate() {
            let meter = &self.quotas.meters[i];
            let enabled = self.store.data.pet_quotas[i];
            let hit = center(
                r.center().x,
                r.top() + 51. + spacing * (i as f32 + 0.5) + if i > 0 { info } else { 0. },
                r.width() - 28.,
                spacing - 3.,
            );
            let controls = meter
                .reading
                .as_ref()
                .filter(|_| enabled && self.store.data.quota_numbers);
            let install = provider == Provider::Antigravity
                && enabled
                && meter
                    .issue
                    .is_some_and(|s| s.contains("安装") || s.contains("升级"));
            let row = area(
                ui,
                ("quota-choice", i),
                service_control(hit, controls.is_some() || install),
                "",
            );
            let hot = hover(ctx, row.id.with("over"), row.hovered());
            let a = hit.left_center();
            let mut fill = hit;
            if i == 0 {
                fill.max.y += info;
            }
            p.rect_filled(
                fill,
                13,
                mix(
                    if enabled {
                        rgb(0xf1f6ff)
                    } else {
                        rgb(0xf6f8fb)
                    },
                    FAINT,
                    hot,
                ),
            );
            let mut slot = None;
            if enabled {
                meter.paint(p, provider, a + vec2(24., 0.), 0., row.id);
            } else {
                p.circle_filled(a + vec2(24., 0.), 17., WHITE);
                provider.glyph(p, a + vec2(24., 0.), 1.18);
            }
            let title = a + vec2(53., if enabled { -10. } else { 0. });
            let name = p.text(title, Align2::LEFT_CENTER, provider.name(), bold(14.), INK);
            if enabled {
                if let Some(feed) = &meter.feed {
                    let x = name.right() + 12.;
                    let status = short(p, &feed.summary(now()), font(11.5), hit.right() - 72. - x);
                    label(
                        p,
                        pos2(x, title.y),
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
                    for (j, (period, reading)) in limits.number_rows().enumerate() {
                        let visible = self.store.data.quota_visible[i][period];
                        if number_button(
                            ui,
                            p,
                            row.id.with(("number", period)),
                            number_control(hit, j),
                            reading,
                            visible,
                        ) {
                            slot = Some((period, !visible));
                        }
                    }
                } else {
                    let status = if meter.pending.is_some()
                        || meter.reading.is_some()
                        || meter.issue.is_some()
                    {
                        meter.summary()
                    } else {
                        match provider {
                            Provider::Codex => "请先登录 Codex，再刷新",
                            Provider::Claude => "等待 Claude Code 状态行更新",
                            Provider::Antigravity => "请先登录 Antigravity，再刷新",
                            Provider::Grok => "请先安装并登录 Grok Build",
                        }
                        .into()
                    };
                    let text = short(p, &status, font(12.), hit.width() - 124.);
                    label(
                        p,
                        a + vec2(53., 10.),
                        &text,
                        12.,
                        if install { BLUE } else { SUB },
                    );
                    if install {
                        icon(
                            p,
                            "external-link",
                            a + vec2(62. + p.layout_no_wrap(text, font(12.), SUB).size().x, 10.),
                            13.,
                            BLUE,
                        );
                        if area(
                            ui,
                            "agy-help",
                            rect(a.x + 50., a.y, 230., 22.),
                            "打开官方安装说明",
                        )
                        .clicked()
                        {
                            let _ = open::that_detached(agy::INSTALL_URL);
                        }
                    }
                }
            }
            if i == 0 && enabled {
                let (expiry, cards) =
                    self.quotas
                        .details
                        .display(ctx, meter.account, meter.pending.is_some());
                let c = a + vec2(0., hit.height() / 2. + info / 2. - 2.);
                label(
                    p,
                    c + vec2(15., 0.),
                    &format!("订阅到期  {expiry}"),
                    12.,
                    SUB,
                );
                p.text(
                    pos2(hit.right() - 15., c.y),
                    Align2::RIGHT_CENTER,
                    format!("剩余重置卡  {cards}"),
                    font(12.),
                    INK,
                );
            }
            setting_switch(p, &row, hit.right_center() - vec2(35., 0.), enabled, hot);
            if let Some((j, value)) = slot
                && self.change(|s| s.quota_visible[i][j] = value)
            {
                ctx.request_repaint_of(ViewportId::ROOT);
            }
            if row.clicked() && self.change(|s| s.pet_quotas[i] = !enabled) {
                self.quotas.meters[i] = Meter::default();
                if i == 0 {
                    self.quotas.details = Default::default();
                }
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        }
    }
}
