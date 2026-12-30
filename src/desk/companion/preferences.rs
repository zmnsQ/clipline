//! The library and the pet use the same settings controls. Navigation is
//! local to this dialog and never opens or takes over a desktop panel.
use super::*;

impl App {
    pub(crate) fn library_pet_settings(&mut self, ui: &mut Ui, r: Rect, page: &mut usize) {
        let p = &ui.painter().clone();
        let at = |x, y| r.min + vec2(x, y);
        let ctx = &ui.ctx().clone();
        let immersive = self.store.data.immersive;
        let panel = Rect::from_center_size(at(255., 368.), vec2(438., 290.));
        if *page == 2 {
            if !immersive {
                let s = &self.store.data;
                self.quotas.tick(
                    ctx,
                    s.pet_quotas,
                    s.quota_minutes,
                    s.public_resets,
                    s.quota_alerts,
                );
            }
            self.quota_picker(
                ui,
                p,
                Rect::from_min_max(at(-12., 58.), r.max + vec2(12., 0.)),
            );
            return;
        }
        let stage = Rect::from_min_size(at(0., 66.), vec2(510., 148.));
        Rotation {
            origin: stage.center(),
            angle: 0.,
        }
        .photo(p, &self.art.sky, stage, 16.);
        let dark = *page == 3;
        if dark {
            p.rect_filled(stage, 16, Color32::from_rgba_unmultiplied(19, 49, 90, 182));
        }
        let kind = self.store.data.pet;
        let pet_center = at(393., 154.);
        let (title, caption, icon_name) = match *page {
            0 => (
                pet::NAMES[kind.min(3) as usize],
                "把文件拖给我，我会帮你挂上绳。",
                "paw",
            ),
            1 => ("绳上的小憩", "你也可以亲手把桌宠放到绳上。", "line"),
            3 => (
                "实时预览",
                "指针靠近时，工具会让出空间。",
                "panels-top-left",
            ),
            4 => ("随音乐律动", "播放时显示曲名和封面，暂停时收起。", "ball"),
            5 => ("休息一下", "提醒会短暂出现在桌宠身旁。", "sticky"),
            _ => ("专注时光", "点击桌宠头顶的时钟可管理计时。", "tools"),
        };
        p.text(
            at(25., 119.),
            Align2::LEFT_CENTER,
            title,
            bold(21.),
            if dark { WHITE } else { rgb(0x233d69) },
        );
        label(
            p,
            at(25., 153.),
            caption,
            13.5,
            if dark { white(221) } else { rgb(0x455f81) },
        );
        let portrait = if *page == 3 {
            at(389., 182.)
        } else {
            pet_center
        };
        let size = match *page {
            3 => 65.,
            6 => 95.,
            _ => 112.,
        };
        if *page == 1 {
            p.image(
                self.art.rope.id(),
                rect(stage.left(), stage.top() + 105., stage.width(), 39.),
                rect(0., 0., 1., 1.),
                WHITE,
            );
        } else {
            p.add(Shape::ellipse_filled(
                portrait + vec2(-2., size * 0.43),
                vec2(size * 0.38, size * 0.042),
                Color32::from_black_alpha(16),
            ));
        }
        let hot = hover(
            ctx,
            ui.id().with("pref-pet"),
            ui.rect_contains_pointer(Rect::from_center_size(portrait, Vec2::splat(size))),
        );
        pet::paint(
            p,
            kind,
            portrait,
            size,
            pet::Pose {
                welcome: hot,
                look: vec2(-0.45, -0.25),
                ..Default::default()
            },
        );
        if *page == 3 {
            let data = &self.store.data;
            let enabled = data.sample_metrics();
            if !immersive {
                self.desk.usage = self.desk.sampler.sample(ctx, enabled);
            }
            if enabled.contains(&true) {
                let mut gauge = p.clone();
                gauge.multiply_opacity(0.96);
                system::arc(
                    &gauge,
                    portrait,
                    enabled,
                    data.metric_numbers,
                    self.desk.usage,
                    f32::from(self.desk.metric_opacity(data)) / 100.,
                    &mut Vec::new(),
                );
            } else {
                centered(
                    p,
                    portrait - vec2(0., 73.),
                    "开启下方任一指标",
                    12.5,
                    white(230),
                );
            }
        } else if *page == 6 {
            if self.toolbox.timer_badge(
                ui,
                pet_center + vec2(0., 29.),
                false,
                self.store.data.pomodoro_minutes,
                &mut Vec::new(),
            ) {
                self.toolbox
                    .toggle_library_timer(&self.store.data.pomodoro_minutes);
                ctx.request_repaint();
            }
        } else {
            let badge = at(319., 108. - 3. * hot);
            p.circle_filled(badge, 19., WHITE);
            welcome_icon(p, icon_name, badge, 1.05, hot, 0.);
        }
        icon(p, pages_icon(*page), panel.min + vec2(26., 29.), 18., BLUE);
        match *page {
            0 => {
                label(p, panel.min + vec2(49., 29.), "选择伙伴", 17., INK);
                self.pet_choices(ui, p, panel, true);
                let c = panel.min + vec2(219., 258.);
                let row = area(
                    ui,
                    "animate-pet",
                    Rect::from_center_size(c, vec2(409., 33.)),
                    "",
                );
                let animate = !self.store.data.pet_still;
                let hot = hover(ctx, row.id.with("over"), row.hovered());
                label(p, c - vec2(191., 0.), "桌宠互动动画", 14., INK);
                if self.store.data.reduce_motion {
                    label(p, c - vec2(70., 0.), "已开启减少动态效果", 12., DIM);
                }
                crate::dialogs::setting_switch(p, &row, c + vec2(170., 0.), animate, hot);
                if row.clicked() {
                    self.change(|s| s.pet_still = animate);
                }
            }
            1 => self.perch_picker(ui, p, panel, true),
            3 => {
                label(p, panel.min + vec2(49., 29.), "监测项目", 17., INK);
                self.metric_controls(ui, p, panel, true);
            }
            4 => self.media_picker(ui, p, panel, true),
            5 => self.wellness_settings(ui, p, panel),
            _ => {
                let mut minutes = self.store.data.pomodoro_minutes;
                self.toolbox.library_timer(ui, p, panel, &mut minutes);
                if minutes != self.store.data.pomodoro_minutes {
                    self.change(|s| s.pomodoro_minutes = minutes);
                }
            }
        }
    }
}

fn pages_icon(page: usize) -> &'static str {
    [
        "house",
        "move-up-right",
        "circle",
        "panels-top-left",
        "play",
        "clock-3",
        "history",
    ][page]
}
